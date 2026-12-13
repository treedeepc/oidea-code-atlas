//! Bounded Java AST admission. The parser and this preflight never run Java/build code.
use java_lang::{CompilationUnit, Error, Parse, ParseStream, TokenKind};
use std::collections::{BTreeMap, BTreeSet};

const MAX_TOKENS: usize = 160_000;
const MAX_NESTING: usize = 48;
const MAX_SEGMENT_TOKENS: usize = 256;

pub(super) struct BoundedUnit(pub CompilationUnit);

impl Parse for BoundedUnit {
    fn parse(input: &ParseStream<'_>) -> java_lang::Result<Self> {
        let saved = input.save_state();
        let mut depth = 0usize;
        let mut parentheses = 0usize;
        let mut tokens = 0usize;
        let mut imports = 0usize;
        let mut segments = vec![0usize];
        let mut generic_depth = 0usize;
        while !input.is_empty() {
            let token = input.next();
            tokens += 1;
            if token.kind == TokenKind::Import {
                imports += 1;
                if imports > 256 {
                    return Err(Error::new(
                        token.span,
                        "java-import-limit: more than 256 import declarations",
                    ));
                }
            }
            *segments.last_mut().expect("root segment") += 1;
            if tokens > MAX_TOKENS {
                return Err(Error::new(
                    token.span,
                    "java-token-limit: more than 160000 tokens",
                ));
            }
            if *segments.last().expect("root segment") > MAX_SEGMENT_TOKENS {
                return Err(Error::new(
                    token.span,
                    "java-expression-limit: a statement/header exceeds 256 tokens",
                ));
            }
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => {
                    depth += 1;
                    if depth > MAX_NESTING {
                        return Err(Error::new(
                            token.span,
                            "java-depth-limit: nesting exceeds 48",
                        ));
                    }
                }
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1)
                }
                TokenKind::Lt => {
                    generic_depth += 1;
                    if generic_depth > MAX_NESTING {
                        return Err(Error::new(
                            token.span,
                            "java-depth-limit: generic/comparison nesting exceeds 48",
                        ));
                    }
                }
                TokenKind::Gt => generic_depth = generic_depth.saturating_sub(1),
                TokenKind::GtGt => generic_depth = generic_depth.saturating_sub(2),
                TokenKind::GtGtGt => generic_depth = generic_depth.saturating_sub(3),
                _ => {}
            }
            match token.kind {
                TokenKind::LParen => parentheses += 1,
                TokenKind::RParen => parentheses = parentheses.saturating_sub(1),
                TokenKind::LBrace => {
                    segments.push(0);
                    generic_depth = 0;
                }
                TokenKind::RBrace => {
                    if segments.len() <= 1 {
                        return Err(Error::new(token.span, "unmatched closing brace"));
                    }
                    segments.pop();
                    // Closing an anonymous body or an if arm may continue the same
                    // recursive expression/control chain. Keep its parent's count.
                    let continues = matches!(
                        input.peek().kind,
                        TokenKind::Else
                            | TokenKind::Dot
                            | TokenKind::LParen
                            | TokenKind::LBracket
                            | TokenKind::Comma
                            | TokenKind::RParen
                            | TokenKind::RBracket
                            | TokenKind::Question
                            | TokenKind::Colon
                            | TokenKind::Eq
                            | TokenKind::Plus
                            | TokenKind::Minus
                            | TokenKind::Star
                            | TokenKind::Slash
                            | TokenKind::Percent
                            | TokenKind::Amp
                            | TokenKind::Pipe
                            | TokenKind::Caret
                            | TokenKind::AmpAmp
                            | TokenKind::PipePipe
                            | TokenKind::EqEq
                            | TokenKind::BangEq
                    );
                    if !continues {
                        *segments.last_mut().expect("root segment") = 0;
                    }
                    generic_depth = 0;
                }
                TokenKind::Semicolon if parentheses == 0 => {
                    *segments.last_mut().expect("root segment") = 0;
                    generic_depth = 0;
                }
                _ => {}
            }
        }
        input.restore_state(&saved);
        Ok(Self(CompilationUnit::parse(input)?))
    }
}

/// Validate lexical constructs the upstream token lexer currently recovers silently.
/// This scanner is iterative and preserves all original UTF-8 offsets.
fn lexical_check(text: &str) -> Result<(), String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut tokens = 0usize;
    let mut in_word = false;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'u') {
            return Err(format!(
                "java-unicode-escape: byte {i}; source Unicode escapes need preprocessing and are not guessed"
            ));
        }
        if bytes[i..].starts_with(b"//") {
            tokens += 1;
            in_word = false;
            i += 2;
            while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
                if bytes[i..].starts_with(b"\\u") {
                    return Err(format!(
                        "java-unicode-escape: byte {i}; escaped line terminators are not guessed"
                    ));
                }
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            tokens += 1;
            in_word = false;
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !bytes[i..].starts_with(b"*/") {
                if bytes[i..].starts_with(b"\\u") {
                    return Err(format!(
                        "java-unicode-escape: byte {i}; escaped comment delimiters are not guessed"
                    ));
                }
                i += 1;
            }
            if i + 1 >= bytes.len() {
                return Err(format!("unterminated block comment at byte {start}"));
            }
            i += 2;
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            tokens += 1;
            in_word = false;
            let start = i;
            let quote = bytes[i];
            let block = bytes[i..].starts_with(b"\"\"\"");
            i += if block { 3 } else { 1 };
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    if bytes.get(i + 1) == Some(&b'u') {
                        return Err(format!(
                            "java-unicode-escape: byte {i}; Unicode-escaped literal delimiters are not guessed"
                        ));
                    }
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if (block && bytes[i..].starts_with(b"\"\"\"")) || (!block && bytes[i] == quote) {
                    i += if block { 3 } else { 1 };
                    closed = true;
                    break;
                }
                if !block && matches!(bytes[i], b'\n' | b'\r') {
                    return Err(format!("unterminated literal at byte {start}"));
                }
                i += 1;
            }
            if !closed {
                return Err(format!("unterminated literal at byte {start}"));
            }
        } else {
            let ch = text[i..].chars().next().expect("character boundary");
            let word = ch.is_alphanumeric() || matches!(ch, '_' | '$');
            if !ch.is_whitespace() && (!word || !in_word) {
                tokens += 1;
            }
            in_word = word;
            if ch == '\\'
                || ch == '\u{0060}'
                || ch == '\0'
                || (ch.is_control() && !ch.is_whitespace())
            {
                return Err(format!("unsupported source character at byte {i}"));
            }
            if ch.is_ascii()
                && !word
                && !ch.is_whitespace()
                && !"(){}[];,.@=><!~?:+-*/&|^%".contains(ch)
            {
                return Err(format!("invalid source character at byte {i}"));
            }
            i += ch.len_utf8();
        }
        if tokens > MAX_TOKENS {
            return Err(
                "java-token-limit: lexical token admission exceeded 160000 before allocation"
                    .into(),
            );
        }
    }
    Ok(())
}

pub(super) fn unit(text: &str) -> Result<CompilationUnit, String> {
    lexical_check(text)?;
    java_lang::parse_str::<BoundedUnit>(text)
        .map(|parsed| parsed.0)
        .map_err(|error| error.to_string())
}

pub(super) fn path_name(path: &java_lang::ast::Path) -> String {
    path.segments
        .iter()
        .map(|part| part.ident.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

#[derive(Default)]
struct LexicalDependencies {
    package: String,
    imports: Vec<(String, bool)>,
    names: BTreeSet<String>,
}
impl Parse for LexicalDependencies {
    fn parse(input: &ParseStream<'_>) -> java_lang::Result<Self> {
        let mut result = Self::default();
        let mut count = 0usize;
        while !input.is_empty() {
            let token = input.next();
            count += 1;
            if count > MAX_TOKENS {
                return Err(Error::new(token.span, "java-token-limit"));
            }
            if matches!(token.kind, TokenKind::Package | TokenKind::Import) {
                let package = matches!(token.kind, TokenKind::Package);
                let mut parts = Vec::new();
                let mut star = false;
                let mut is_static = false;
                while !input.is_empty() {
                    let next = input.next();
                    count += 1;
                    if count > MAX_TOKENS {
                        return Err(Error::new(next.span, "java-token-limit"));
                    }
                    if let Some(name) = identifier_token(&next.kind) {
                        parts.push(name);
                        if parts.len() > 64 {
                            return Err(Error::new(next.span, "java-import-depth-limit"));
                        }
                        continue;
                    }
                    match &next.kind {
                        TokenKind::Dot => {}
                        TokenKind::Static if !package => is_static = true,
                        TokenKind::Star => star = true,
                        TokenKind::Semicolon => break,
                        _ => break,
                    }
                }
                if package {
                    result.package = parts.join(".");
                } else {
                    if is_static && !star {
                        parts.pop();
                    }
                    if result.imports.len() < 256 {
                        result.imports.push((parts.join("."), star && !is_static));
                    }
                }
            } else if let Some(name) = identifier_token(&token.kind)
                && result.names.len() < 4096
            {
                result.names.insert(name);
            }
        }
        Ok(result)
    }
}

// Contextual keywords are legal identifiers in package/import names (JLS 3.9).
fn identifier_token(kind: &TokenKind) -> Option<String> {
    match kind {
        TokenKind::Ident(name) => Some(name.clone()),
        TokenKind::Module
        | TokenKind::Open
        | TokenKind::Opens
        | TokenKind::Exports
        | TokenKind::Requires
        | TokenKind::Transitive
        | TokenKind::To
        | TokenKind::Uses
        | TokenKind::Provides
        | TokenKind::With
        | TokenKind::Var
        | TokenKind::Yield
        | TokenKind::Record
        | TokenKind::Sealed
        | TokenKind::Permits
        | TokenKind::When => Some(kind.to_string()),
        _ => None,
    }
}

/// Resolve only names exposed by real tokens to caller-supplied project paths.
/// Duplicate module roots are kept ambiguous; no filesystem or classpath access occurs here.
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    if lexical_check(text).is_err() {
        return Vec::new();
    }
    let Ok(header) = java_lang::parse_str::<LexicalDependencies>(text) else {
        return Vec::new();
    };
    let package_path = header.package.replace('.', "/");
    let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
    let source_root = if package_path.is_empty() {
        Some(parent)
    } else {
        parent
            .strip_suffix(&package_path)
            .map(|root| root.trim_end_matches('/'))
    };
    let module_root = source_root.and_then(|root| {
        root.split_once("/src/")
            .map(|(module, _)| module)
            .or_else(|| root.starts_with("src/").then_some(""))
    });
    let choose = |mut candidates: Vec<String>| -> Option<String> {
        if let Some(root) = source_root {
            let prefix = if root.is_empty() {
                String::new()
            } else {
                format!("{root}/")
            };
            let preferred: Vec<_> = candidates
                .iter()
                .filter(|candidate| candidate.starts_with(&prefix))
                .cloned()
                .collect();
            if preferred.len() == 1 {
                return preferred.first().cloned();
            }
        }
        if let Some(root) = module_root {
            let prefix = if root.is_empty() {
                "src/".into()
            } else {
                format!("{root}/src/")
            };
            let preferred: Vec<_> = candidates
                .iter()
                .filter(|candidate| candidate.starts_with(&prefix))
                .cloned()
                .collect();
            if preferred.len() == 1 {
                return preferred.first().cloned();
            }
        }
        candidates.sort();
        candidates.dedup();
        (candidates.len() == 1).then(|| candidates.remove(0))
    };
    let mut by_file: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for known_path in known.iter().filter(|known| known.ends_with(".java")) {
        let name = known_path.rsplit('/').next().unwrap_or(known_path);
        by_file.entry(name).or_default().push(known_path);
    }
    let mut result = BTreeSet::new();
    let mut exact = BTreeSet::new();
    // Admission occurs while constructing candidates; a wildcard/name Cartesian
    // product can never allocate more than this fixed working queue.
    for (import, wildcard) in &header.imports {
        if *wildcard {
            for name in &header.names {
                if exact.len() >= 4096 {
                    break;
                }
                exact.insert(format!("{import}.{name}"));
            }
        } else if exact.len() < 4096 {
            exact.insert(import.clone());
        }
        if exact.len() >= 4096 {
            break;
        }
    }
    for name in &header.names {
        if exact.len() >= 4096 {
            break;
        }
        exact.insert(if header.package.is_empty() {
            name.clone()
        } else {
            format!("{}.{}", header.package, name)
        });
    }
    let mut work = 0usize;
    for name in exact {
        let mut pieces: Vec<_> = name.split('.').collect();
        for _ in 0..8 {
            let Some(last) = pieces.last() else {
                break;
            };
            let filename = format!("{last}.java");
            let suffix = format!("{}.java", pieces.join("/"));
            let mut found = Vec::new();
            if let Some(candidates) = by_file.get(filename.as_str()) {
                for candidate in candidates {
                    work += 1;
                    if work > 32_768 {
                        return result.into_iter().collect();
                    }
                    if candidate.as_str() == suffix || candidate.ends_with(&format!("/{suffix}")) {
                        found.push((*candidate).clone());
                    }
                }
            }
            if let Some(found) = choose(found) {
                if found != path {
                    result.insert(found);
                }
                break;
            }
            pieces.pop();
        }
        if result.len() >= 128 {
            break;
        }
    }
    result.into_iter().collect()
}
