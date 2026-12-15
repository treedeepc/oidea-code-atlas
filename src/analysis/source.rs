use crate::model::{InputFile, Position, SourceRange, content_hash};
use proc_macro2::Span;

const MAX_RUST_SYNTAX_DEPTH: usize = 64;

/// Tokenize before invoking syn's recursive parser. proc-macro2's fallback lexer and
/// token-stream destructor use explicit stacks; literals and comments are not groups.
fn checked_rust_tokens(source: &str) -> syn::Result<proc_macro2::TokenStream> {
    let tokens = source
        .parse::<proc_macro2::TokenStream>()
        .map_err(|error| syn::Error::new(error.span(), error.to_string()))?;
    let mut pending = vec![(tokens.clone(), 0usize)];
    while let Some((stream, depth)) = pending.pop() {
        for token in stream {
            if let proc_macro2::TokenTree::Group(group) = token {
                let next = depth + 1;
                if next > MAX_RUST_SYNTAX_DEPTH {
                    return Err(syn::Error::new(
                        group.span(),
                        "syntax-depth-limit: Rust token nesting exceeds 64 groups; recursive parsing was not started",
                    ));
                }
                pending.push((group.stream(), next));
            }
        }
    }
    Ok(tokens)
}

/// Parse snippets through the same admission boundary as complete Rust source files.
pub(crate) fn parse_rust_item<T: syn::parse::Parse>(source: &str) -> syn::Result<T> {
    syn::parse2(checked_rust_tokens(source)?)
}

/// Preserve syn::parse_file's BOM/shebang behavior and original span offsets.
pub(crate) fn parse_rust_file(source: &str) -> syn::Result<syn::File> {
    let mut source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut shebang = None;
    if let Some(rest) = source.strip_prefix("#!")
        && !skip_rust_trivia(rest).starts_with('[')
    {
        let end = source.find('\n').unwrap_or(source.len());
        shebang = Some(source[..end].to_owned());
        source = &source[end..];
    }
    let mut file: syn::File = parse_rust_item(source)?;
    file.shebang = shebang;
    Ok(file)
}

// Inner attributes can contain ordinary comments between "#!" and "[".
// Match Rust trivia rules here so such attributes cannot bypass depth admission.
fn skip_rust_trivia(mut source: &str) -> &str {
    loop {
        source = source.trim_start_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, '\u{200e}' | '\u{200f}')
        });
        if source.starts_with("//")
            && (!source.starts_with("///") || source.starts_with("////"))
            && !source.starts_with("//!")
        {
            source = source.find('\n').map_or("", |end| &source[end + 1..]);
            continue;
        }
        if source.starts_with("/*")
            && (source.starts_with("/**/")
                || !source.starts_with("/**")
                || source.starts_with("/***"))
            && !source.starts_with("/*!")
        {
            let bytes = source.as_bytes();
            let mut at = 2;
            let mut depth = 1usize;
            while at + 1 < bytes.len() && depth != 0 {
                match &bytes[at..at + 2] {
                    b"/*" => {
                        depth += 1;
                        at += 2;
                    }
                    b"*/" => {
                        depth -= 1;
                        at += 2;
                    }
                    _ => at += 1,
                }
            }
            if depth == 0 {
                source = &source[at..];
                continue;
            }
        }
        return source;
    }
}

#[derive(Clone, Debug)]
pub(super) struct SourceFile {
    pub path: String,
    pub text: String,
    pub unsaved: bool,
    pub hash: String,
    pub span_offset: usize,
    line_starts: Vec<usize>,
}

impl SourceFile {
    pub fn new(path: String, file: &InputFile) -> Self {
        Self {
            path,
            text: file.text.clone(),
            unsaved: file.unsaved,
            hash: content_hash(&file.text),
            span_offset: 0,
            line_starts: std::iter::once(0)
                .chain(file.text.match_indices('\n').map(|(at, _)| at + 1))
                .collect(),
        }
    }

    pub fn span_bytes(&self, span: Span) -> std::ops::Range<usize> {
        let range = span.byte_range();
        let start = range
            .start
            .saturating_add(self.span_offset)
            .min(self.text.len());
        let end = range
            .end
            .saturating_add(self.span_offset)
            .min(self.text.len());
        // Syn/proc-macro2 给出字节范围；先按原文切片，再转换为编辑器使用的 UTF-16 列。
        let start = self.floor_boundary(start);
        let end = self.floor_boundary(end.max(start));
        start..end
    }

    fn floor_boundary(&self, mut byte: usize) -> usize {
        while !self.text.is_char_boundary(byte) {
            byte -= 1;
        }
        byte
    }

    pub fn position(&self, byte: usize) -> Position {
        let byte = self.floor_boundary(byte.min(self.text.len()));
        // 行起点预索引，避免每个节点都从文件开头扫描，导致大文件定位退化为平方开销。
        let line = self
            .line_starts
            .partition_point(|start| *start <= byte)
            .saturating_sub(1);
        let start = self.line_starts[line];
        Position {
            line: line as u32,
            character: self.text[start..byte].encode_utf16().count() as u32,
        }
    }

    pub fn range(&self, bytes: std::ops::Range<usize>) -> SourceRange {
        SourceRange {
            start: self.position(bytes.start),
            end: self.position(bytes.end),
        }
    }
}

/// 只接受项目内相对路径；归一化仅处理字符串，绝不访问磁盘或扩大读取范围。
pub(super) fn relative_path(path: &str) -> Option<String> {
    if path.contains('\0') || path.starts_with('/') || path.starts_with('\\') {
        return None;
    }
    let normalized = path.replace('\\', "/");
    let mut components = Vec::new();
    for component in normalized.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop()?;
            }
            value if value.contains(':') => return None,
            value => components.push(value),
        }
    }
    (!components.is_empty()).then(|| components.join("/"))
}

pub(super) fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

pub(super) fn join_relative(base: &str, child: &str) -> Option<String> {
    if child.starts_with('/') || child.starts_with('\\') || child.contains('\0') {
        return None;
    }
    let combined = if base.is_empty() {
        child.to_owned()
    } else {
        format!("{base}/{child}")
    };
    let normalized = combined.replace('\\', "/");
    let mut components = Vec::new();
    for component in normalized.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop()?;
            }
            value if value.contains(':') => return None,
            value => components.push(value),
        }
    }
    Some(components.join("/"))
}

pub(super) fn absolute_path(root: &str, relative: &str) -> String {
    format!("{}/{}", root.trim_end_matches('/'), relative)
}

pub(super) fn under_root(root: &str, absolute: &str) -> Option<String> {
    if !absolute.starts_with('/') {
        return relative_path(absolute);
    }
    absolute
        .strip_prefix(&format!("{}/", root.trim_end_matches('/')))
        .and_then(relative_path)
}

// 工作区成员与排除项共用有记忆的路径匹配，单星号不跨目录，双星号可跨目录。
pub(super) fn glob_matches(pattern: &str, value: &str) -> bool {
    fn matches(
        p: &[u8],
        s: &[u8],
        memo: &mut std::collections::BTreeMap<(usize, usize), bool>,
    ) -> bool {
        let key = (p.len(), s.len());
        if let Some(result) = memo.get(&key) {
            return *result;
        }
        let result = if p.is_empty() {
            s.is_empty()
        } else if p[0] == b'*' {
            let double = p.get(1) == Some(&b'*');
            let skip = if double { 2 } else { 1 };
            matches(&p[skip..], s, memo)
                || (!s.is_empty() && (double || s[0] != b'/') && matches(p, &s[1..], memo))
        } else if !s.is_empty() && (p[0] == s[0] || (p[0] == b'?' && s[0] != b'/')) {
            matches(&p[1..], &s[1..], memo)
        } else {
            false
        };
        memo.insert(key, result);
        result
    }
    matches(
        pattern.as_bytes(),
        value.as_bytes(),
        &mut Default::default(),
    )
}

pub(crate) fn excluded(path: &str, configured: &[String]) -> bool {
    const ALWAYS: &[&str] = &[".atlas", ".git", "target", "node_modules"];
    if path.split('/').any(|segment| ALWAYS.contains(&segment)) {
        return true;
    }
    configured.iter().any(|pattern| {
        let pattern = pattern.trim_matches('/');
        !pattern.is_empty()
            && (path == pattern
                || path.starts_with(&format!("{pattern}/"))
                || path.split('/').any(|segment| segment == pattern)
                || glob_matches(pattern, path))
    })
}
