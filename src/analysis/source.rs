use crate::model::{InputFile, Position, SourceRange, content_hash};
use proc_macro2::Span;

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

pub(super) fn excluded(path: &str, configured: &[String]) -> bool {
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
