//! Kotlin admission and source-neighbour planning using the pinned PSI parser's lexer.
use ktrs_syntax::{ElementId, SyntaxKind as K, Tree};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
};

const MAX_TOKENS: usize = 100_000;
const MAX_DEPTH: usize = 48;
const MAX_CHAIN: usize = 256;

pub(super) struct Parsed {
    pub tree: Rc<Tree>,
    removed_crs: Vec<usize>,
}
impl Parsed {
    pub fn range(&self, id: ElementId) -> Range<usize> {
        let range = self.tree.text_range(id);
        self.original(u32::from(range.start()) as usize)
            ..self.original(u32::from(range.end()) as usize)
    }
    pub fn original(&self, offset: usize) -> usize {
        offset
            + self
                .removed_crs
                .partition_point(|removed| *removed < offset)
    }
}
fn normalize(text: &str) -> (String, Vec<usize>) {
    let mut output = String::with_capacity(text.len());
    let mut removed = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                removed.push(output.len());
                chars.next();
            }
            output.push('\n');
        } else {
            output.push(ch);
        }
    }
    (output, removed)
}
fn preflight(text: &str) -> Result<(), String> {
    let mut stack = Vec::new();
    let mut segment = 0usize;
    let mut controls = 0usize;
    let mut angles = 0usize;
    let mut offset = 0usize;
    let mut previous = K::SEMICOLON;
    for (count, token) in ktrs_lexer::tokens_of(text).enumerate() {
        if count >= MAX_TOKENS {
            return Err("kotlin-token-limit: more than 100000 tokens".into());
        }
        let end = offset + token.len as usize;
        let raw = &text[offset..end];
        offset = end;
        if token.kind == K::BAD_CHARACTER {
            return Err(format!("unsupported Kotlin character near byte {offset}"));
        }
        if token.kind == K::DANGLING_NEWLINE {
            return Err(format!("unterminated Kotlin string near byte {offset}"));
        }
        if matches!(token.kind, K::BLOCK_COMMENT | K::DOC_COMMENT) && !raw.ends_with("*/") {
            return Err(format!("unterminated Kotlin comment near byte {offset}"));
        }
        if token.kind.is_trivia() {
            if raw.contains('\n')
                && stack.iter().all(|kind| *kind == K::LBRACE)
                && angles == 0
                && !matches!(
                    previous,
                    K::EXCL
                        | K::PLUS
                        | K::MINUS
                        | K::EQ
                        | K::ELVIS
                        | K::ANDAND
                        | K::OROR
                        | K::DOT
                        | K::SAFE_ACCESS
                        | K::ARROW
                )
            {
                segment = 0;
            }
            continue;
        }
        segment += 1;
        match token.kind {
            K::LPAR | K::LBRACKET | K::LBRACE | K::LONG_TEMPLATE_ENTRY_START => {
                stack.push(token.kind);
                if stack.len() > MAX_DEPTH {
                    return Err("kotlin-depth-limit: delimiter nesting exceeds 48".into());
                }
            }
            K::RPAR | K::RBRACKET | K::RBRACE | K::LONG_TEMPLATE_ENTRY_END => {
                let open = match token.kind {
                    K::RPAR => K::LPAR,
                    K::RBRACKET => K::LBRACKET,
                    K::LONG_TEMPLATE_ENTRY_END => K::LONG_TEMPLATE_ENTRY_START,
                    _ => K::LBRACE,
                };
                if stack.pop() != Some(open) {
                    return Err(format!("unbalanced Kotlin delimiter near byte {offset}"));
                }
                if token.kind == K::RPAR {
                    angles = 0;
                }
            }
            K::LT => {
                angles += 1;
                if angles > MAX_DEPTH {
                    return Err(
                        "kotlin-depth-limit: nested generic/comparison chain exceeds 48".into(),
                    );
                }
            }
            K::GT => angles = angles.saturating_sub(1),
            K::IF_KEYWORD | K::FOR_KEYWORD | K::WHILE_KEYWORD | K::TRY_KEYWORD => {
                controls += 1;
                if controls > MAX_DEPTH {
                    return Err("kotlin-depth-limit: unbraced control chain exceeds 48".into());
                }
            }
            _ => {}
        }
        if matches!(token.kind, K::SEMICOLON | K::LBRACE | K::RBRACE) {
            segment = 0;
            controls = 0;
            angles = 0;
        } else if matches!(
            token.kind,
            K::FUN_KEYWORD
                | K::CLASS_KEYWORD
                | K::INTERFACE_KEYWORD
                | K::OBJECT_KEYWORD
                | K::VAL_KEYWORD
                | K::VAR_KEYWORD
                | K::TYPE_ALIAS_KEYWORD
        ) {
            segment = 1;
            angles = 0;
        } else if segment > MAX_CHAIN {
            return Err("kotlin-expression-limit: a statement/header exceeds 256 tokens".into());
        }
        previous = token.kind;
    }
    if !stack.is_empty() {
        return Err("unclosed Kotlin delimiter".into());
    }
    Ok(())
}
pub(super) fn parse(text: &str, script: bool) -> Result<Parsed, String> {
    let (normalized, removed_crs) = normalize(text);
    preflight(&normalized)?;
    let parsed = ktrs_parser::parse_file(
        &normalized,
        if script {
            ktrs_parser::FileKind::Script
        } else {
            ktrs_parser::FileKind::Source
        },
    );
    if parsed.has_errors() || !parsed.missed_tokens.is_empty() {
        let mut errors: Vec<String> = parsed.error_messages.into_iter().take(8).collect();
        if !parsed.missed_tokens.is_empty() {
            errors.push("parser did not retain all supplied tokens".into());
        }
        return Err(errors.join("; "));
    }
    if parsed.tree.len() > 400_000 {
        return Err("kotlin-tree-limit: more than 400000 syntax elements".into());
    }
    Ok(Parsed {
        tree: parsed.tree,
        removed_crs,
    })
}
pub(super) fn identifier(text: &str) -> String {
    text.trim().trim_matches('\u{0060}').to_owned()
}
#[derive(Clone, Debug)]
pub(super) struct Import {
    pub name: String,
    pub alias: Option<String>,
    pub wildcard: bool,
    pub range: Range<usize>,
}
#[derive(Default)]
pub(super) struct Header {
    pub package: String,
    pub imports: Vec<Import>,
}
pub(super) fn header(parsed: &Parsed) -> Header {
    let tree = &parsed.tree;
    let mut result = Header::default();
    for id in 0..tree.len() as u32 {
        match tree.kind(id) {
            K::PACKAGE_DIRECTIVE => result.package = tokens_path(tree, id, &[K::PACKAGE_KEYWORD]),
            K::IMPORT_DIRECTIVE => {
                let alias_id = tree
                    .children(id)
                    .find(|child| tree.kind(*child) == K::IMPORT_ALIAS);
                let alias = alias_id
                    .and_then(|alias| {
                        tree.children(alias)
                            .find(|child| tree.kind(*child) == K::IDENTIFIER)
                    })
                    .map(|name| identifier(tree.text_of(name)));
                let mut name = String::new();
                let mut wildcard = false;
                for at in id..tree.subtree_end(id) {
                    if alias_id.is_some_and(|alias| at >= alias) {
                        break;
                    }
                    if tree.is_token(at) {
                        match tree.kind(at) {
                            K::IDENTIFIER => name.push_str(&identifier(tree.text_of(at))),
                            K::DOT => name.push('.'),
                            K::MUL => wildcard = true,
                            _ => {}
                        }
                    }
                }
                result.imports.push(Import {
                    name: name.trim_end_matches('.').into(),
                    alias,
                    wildcard,
                    range: parsed.range(id),
                });
            }
            _ => {}
        }
    }
    result
}
pub(super) fn tokens_path(tree: &Tree, id: ElementId, skip: &[K]) -> String {
    let mut result = String::new();
    for at in id..tree.subtree_end(id) {
        if !tree.is_token(at) || skip.contains(&tree.kind(at)) {
            continue;
        }
        match tree.kind(at) {
            K::IDENTIFIER => result.push_str(&identifier(tree.text_of(at))),
            K::DOT => result.push('.'),
            _ => {}
        }
    }
    result
}
#[derive(Default)]
struct LexHeader {
    package: String,
    imports: Vec<(String, bool)>,
}
fn lexical_header(text: &str) -> Option<LexHeader> {
    let mut tokens = Vec::new();
    let mut offset = 0;
    for (count, token) in ktrs_lexer::tokens_of(text).enumerate() {
        if count >= MAX_TOKENS {
            return None;
        }
        let end = offset + token.len as usize;
        let raw = &text[offset..end];
        offset = end;
        if token.kind == K::WHITE_SPACE && raw.contains(['\n', '\r']) {
            tokens.push((K::SEMICOLON, ""));
        } else if !token.kind.is_trivia() {
            tokens.push((token.kind, raw));
        }
    }
    let mut header = LexHeader::default();
    let mut at = 0usize;
    while at < tokens.len() {
        let (kind, text) = tokens[at];
        if kind == K::PACKAGE_KEYWORD || (kind == K::IDENTIFIER && text == "import") {
            let package = kind == K::PACKAGE_KEYWORD;
            at += 1;
            let mut name = String::new();
            let mut star = false;
            while let Some((kind, text)) = tokens.get(at) {
                match kind {
                    K::IDENTIFIER => name.push_str(&identifier(text)),
                    K::DOT => name.push('.'),
                    K::MUL => star = true,
                    _ => break,
                }
                at += 1;
            }
            if package {
                header.package = name;
            } else if header.imports.len() < 128 {
                header
                    .imports
                    .push((name.trim_end_matches('.').into(), star));
            }
        } else {
            at += 1;
        }
    }
    Some(header)
}
/// Top-level Kotlin declarations need not share their filename. Only caller-supplied
/// paths in a bounded same/imported package window are admitted; AST resolution checks identity.
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Some(header) = lexical_header(text) else {
        return vec![];
    };
    let mut directories = BTreeSet::from([header.package.replace('.', "/")]);
    let mut suffixes = BTreeSet::new();
    for (name, star) in header.imports.iter().take(128) {
        let mut name = name.clone();
        for _ in 0..6 {
            if name.is_empty() {
                break;
            }
            if *star {
                directories.insert(name.replace('.', "/"));
            } else {
                suffixes.insert(name.replace('.', "/"));
                if let Some((parent, _)) = name.rsplit_once('.') {
                    directories.insert(parent.replace('.', "/"));
                }
            }
            let Some((parent, _)) = name.rsplit_once('.') else {
                break;
            };
            name = parent.into();
            if *star {
                break;
            }
        }
    }
    let mut matching = BTreeMap::<(usize, String), String>::new();
    // Check path component suffixes against the index once; avoid known-files × imports expansion.
    let matches_suffix = |value: &str, candidates: &BTreeSet<String>| {
        candidates.contains(value)
            || value
                .match_indices('/')
                .take(128)
                .any(|(offset, _)| candidates.contains(&value[offset + 1..]))
    };
    let current_parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    for candidate in known {
        if candidate == path || !crate::language::is_jvm_path(candidate) {
            continue;
        }
        let parent = candidate.rsplit_once('/').map_or("", |(parent, _)| parent);
        let stem = candidate
            .rsplit_once('.')
            .map_or(candidate.as_str(), |(stem, _)| stem);
        let exact = matches_suffix(stem, &suffixes);
        let directory_match = matches_suffix(parent, &directories)
            || directories.contains("") && parent == current_parent;
        if exact || directory_match {
            let priority = if parent == current_parent {
                0
            } else if exact {
                1
            } else {
                2
            };
            matching.insert((priority, candidate.clone()), candidate.clone());
        }
        if matching.len() > 128 {
            matching.pop_last();
        }
    }
    matching.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kotlin_dependency_plan_loads_import_alias_and_top_functions_from_arbitrary_filenames() {
        let known: BTreeSet<String> = [
            "src/demo/Main.kt",
            "src/demo/Peer.kt",
            "src/tools/Arbitrary.kt",
            "src/tools/Helper.java",
            "src/tools/Script.groovy",
            "src/other/Helper.kt",
            "src/tools/build.gradle.kts",
            "src/tools/ignored.ts",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let found = dependency_paths(
            "src/demo/Main.kt",
            "package demo\nimport tools.Helper as H\nimport tools.compute as calculate\nfun main() = calculate()",
            &known,
        );
        for expected in [
            "src/demo/Peer.kt",
            "src/tools/Arbitrary.kt",
            "src/tools/Helper.java",
            "src/tools/Script.groovy",
        ] {
            assert!(
                found.iter().any(|path| path == expected),
                "{expected}: {found:?}"
            );
        }
        for excluded in [
            "src/demo/Main.kt",
            "src/other/Helper.kt",
            "src/tools/build.gradle.kts",
            "src/tools/ignored.ts",
        ] {
            assert!(
                !found.iter().any(|path| path == excluded),
                "{excluded}: {found:?}"
            );
        }
    }

    #[test]
    fn kotlin_dependency_plan_keeps_a_deterministic_bounded_package_window() {
        let known: BTreeSet<String> = (0..1000)
            .map(|index| format!("src/demo/Part{index:04}.kt"))
            .collect();
        let first = dependency_paths("src/demo/Main.kt", "package demo\nfun run() {}", &known);
        assert_eq!(first.len(), 128);
        assert_eq!(
            first,
            dependency_paths("src/demo/Main.kt", "package demo\nfun run() {}", &known)
        );
        assert_eq!(first[0], "src/demo/Part0000.kt");
        assert_eq!(first[127], "src/demo/Part0127.kt");
    }
}
