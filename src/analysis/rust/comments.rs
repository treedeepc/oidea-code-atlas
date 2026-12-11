//! 普通注释只补充语法明确的相邻说明；使用既有 Rust token span 验证间隙，不猜测字符串中的标记。
use super::super::source::SourceFile;
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use std::ops::Range;

const MAX_COMMENT_GAP: usize = 16 * 1024;

pub(super) struct CommentIndex {
    code: Vec<Range<usize>>,
}

struct Comment {
    range: Range<usize>,
    text: String,
    indent: String,
}

impl CommentIndex {
    pub(super) fn new(file: &SourceFile, ast: &syn::File) -> Self {
        let mut code = Vec::new();
        let mut streams: Vec<TokenStream> = vec![ast.to_token_stream()];
        while let Some(tokens) = streams.pop() {
            for token in tokens {
                if let TokenTree::Group(group) = token {
                    code.push(file.span_bytes(group.span_open()));
                    code.push(file.span_bytes(group.span_close()));
                    streams.push(group.stream());
                } else {
                    code.push(file.span_bytes(token.span()));
                }
            }
        }
        code.retain(|range| !range.is_empty());
        code.sort_by_key(|range| (range.start, range.end));
        let mut merged: Vec<Range<usize>> = Vec::new();
        for range in code {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        Self { code: merged }
    }

    pub(super) fn leading(&self, file: &SourceFile, start: usize) -> String {
        let Some(indent) = indentation(&file.text, start) else {
            return String::new();
        };
        let before = self.code.partition_point(|range| range.end <= start);
        if self
            .code
            .get(before)
            .is_some_and(|range| range.start < start)
        {
            return String::new();
        }
        let floor = before
            .checked_sub(1)
            .map_or(file.span_offset, |at| self.code[at].end);
        let Some(comments) = parse_gap(&file.text, floor..start) else {
            return String::new();
        };
        let Some(last) = comments.last() else {
            return String::new();
        };
        // 声明与普通说明之间不跨空行；整段必须同缩进且在自己的源码行上。
        if last.indent != indent || newlines(&file.text[last.range.end..start]) != 1 {
            return String::new();
        }
        let mut first = comments.len() - 1;
        while first > 0 {
            let previous = &comments[first - 1];
            if previous.indent != indent
                || newlines(&file.text[previous.range.end..comments[first].range.start]) != 1
            {
                break;
            }
            first -= 1;
        }
        comments[first..]
            .iter()
            .map(|comment| comment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn file_header(&self, file: &SourceFile) -> String {
        let end = self
            .code
            .first()
            .map_or(file.text.len(), |range| range.start);
        let Some(comments) = parse_gap(&file.text, file.span_offset..end) else {
            return String::new();
        };
        if comments
            .first()
            .is_none_or(|comment| !comment.indent.is_empty())
        {
            return String::new();
        }
        let mut count = 1;
        while count < comments.len()
            && comments[count].indent.is_empty()
            && newlines(&file.text[comments[count - 1].range.end..comments[count].range.start]) == 1
        {
            count += 1;
        }
        let next = comments
            .get(count)
            .map_or(end, |comment| comment.range.start);
        // 顶部段落与后续声明/注释之间有空行才视为文件说明；紧邻首项的注释只归首项。
        if !self.code.is_empty() && newlines(&file.text[comments[count - 1].range.end..next]) < 2 {
            return String::new();
        }
        comments[..count]
            .iter()
            .map(|comment| comment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count()
}

fn indentation(text: &str, start: usize) -> Option<&str> {
    let line = text[..start].rfind('\n').map_or(0, |at| at + 1);
    let prefix = text[line..start]
        .strip_prefix('\u{feff}')
        .unwrap_or(&text[line..start]);
    prefix
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t'))
        .then_some(prefix)
}

fn parse_gap(text: &str, range: Range<usize>) -> Option<Vec<Comment>> {
    if range.end < range.start || range.len() > MAX_COMMENT_GAP {
        return None;
    }
    let bytes = text.as_bytes();
    let mut at = range.start;
    let mut comments = Vec::new();
    while at < range.end {
        while at < range.end && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at == range.end {
            break;
        }
        let start = at;
        let indent = indentation(text, start).map(str::to_owned);
        let rest = &text[start..range.end];
        let body;
        if rest.starts_with("//")
            && !(rest.starts_with("///") && !rest.starts_with("////"))
            && !rest.starts_with("//!")
        {
            at = text[start..range.end]
                .find('\n')
                .map_or(range.end, |n| start + n);
            body = text[start + 2..at].trim().to_owned();
        } else if rest.starts_with("/*")
            && !(rest.starts_with("/**") && !rest.starts_with("/***") && !rest.starts_with("/**/"))
            && !rest.starts_with("/*!")
        {
            at += 2;
            let body_start = at;
            let mut depth = 1usize;
            while at + 1 < range.end && depth != 0 {
                if &bytes[at..at + 2] == b"/*" {
                    depth += 1;
                    at += 2;
                } else if &bytes[at..at + 2] == b"*/" {
                    depth -= 1;
                    at += 2;
                } else {
                    at += 1;
                }
            }
            if depth != 0 {
                return None;
            }
            let raw_body = &text[body_start..at - 2];
            // /*** 是普通装饰块，只去掉开头与分隔符连写的星号；正文 **加粗** 原样保留。
            let raw_body = if rest.starts_with("/***") {
                raw_body.trim_start_matches('*')
            } else {
                raw_body
            };
            body = raw_body
                .lines()
                .map(|line| {
                    let line = line.trim();
                    if line == "*" {
                        ""
                    } else {
                        line.strip_prefix("* ")
                            .or_else(|| line.strip_prefix("*\t"))
                            .map_or(line, str::trim_start)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned();
            let line_end = text[at..range.end].find('\n').map_or(range.end, |n| at + n);
            if !text[at..line_end]
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
            {
                return None;
            }
        } else {
            return None;
        }
        if let Some(indent) = indent {
            comments.push(Comment {
                range: start..at,
                text: body,
                indent,
            });
        } else {
            // 前一声明的同行尾注不是新说明；它是边界，不应屏蔽后续真正整行注释。
            comments.clear();
        }
    }
    Some(comments)
}
