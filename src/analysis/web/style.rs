//! Bounded stylesheet structure. Token boundaries come from cssparser; source offsets stay original.
use cssparser::{ParseError, Parser, Token};
use std::ops::Range;

const MAX_DEPTH: usize = 32;
const MAX_ERRORS: usize = 16;

#[derive(Default)]
pub(super) struct StyleData {
    pub(super) symbols: Vec<StyleSymbol>,
    pub(super) dependencies: Vec<StyleDependency>,
    pub(super) errors: Vec<String>,
    pub(super) limited: bool,
}
pub(super) struct StyleSymbol {
    pub(super) name: String,
    pub(super) kind: &'static str,
    pub(super) range: Range<usize>,
    pub(super) parent: Option<usize>,
    pub(super) summary: String,
}
pub(super) struct StyleDependency {
    pub(super) specifier: String,
    pub(super) range: Range<usize>,
}

#[derive(Default)]
struct Segment {
    start: Option<usize>,
    at_rule: Option<String>,
    custom: Option<String>,
    colon: bool,
    significant: usize,
    import_pending: bool,
}
struct Reader<'a> {
    text: &'a str,
    offset: usize,
    max_items: usize,
    token_limit: usize,
    tokens: usize,
    data: StyleData,
}

pub(super) fn parse(path: &str, text: &str, offset: usize, max_items: usize) -> StyleData {
    let preprocess = !path
        .rsplit('.')
        .next()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("css"));
    // The mask keeps byte length and newlines intact; ranges always refer to the unmodified source.
    let masked = preprocess.then(|| mask_line_comments(text));
    let mut parser = Parser::new(masked.as_deref().unwrap_or(text));
    parser.set_nested_block_limit((MAX_DEPTH + 2) as u8);
    let mut reader = Reader {
        text,
        offset,
        max_items,
        token_limit: max_items.saturating_mul(64).clamp(4096, 1_000_000),
        tokens: 0,
        data: StyleData::default(),
    };
    if preprocess {
        reader.imports(&mut parser, 0);
    } else {
        reader.css(&mut parser, None, 0);
    }
    reader.data
}

fn short(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}
impl Reader<'_> {
    fn next<'i>(&mut self, parser: &mut Parser<'i>) -> Option<(usize, Token<'i>, usize)> {
        if self.data.limited {
            return None;
        }
        if self.tokens >= self.token_limit {
            self.data.limited = true;
            return None;
        }
        let start = parser.position().byte_index();
        let token = parser
            .next_including_whitespace_and_comments()
            .ok()?
            .clone();
        self.tokens += 1;
        Some((start, token, parser.position().byte_index()))
    }
    fn capacity(&mut self) -> bool {
        if self
            .data
            .symbols
            .len()
            .saturating_add(self.data.dependencies.len())
            >= self.max_items
        {
            self.data.limited = true;
            return false;
        }
        true
    }
    fn error(&mut self, position: usize, message: &str) {
        if self.data.errors.len() < MAX_ERRORS {
            self.data.errors.push(format!(
                "css-syntax at byte {}: {message}",
                self.offset.saturating_add(position)
            ));
        }
    }
    fn range(&self, start: usize, end: usize) -> Range<usize> {
        self.offset.saturating_add(start.min(self.text.len()))
            ..self.offset.saturating_add(end.min(self.text.len()))
    }
    fn symbol(
        &mut self,
        name: String,
        kind: &'static str,
        start: usize,
        end: usize,
        parent: Option<usize>,
    ) -> Option<usize> {
        if !self.capacity() {
            return None;
        }
        let index = self.data.symbols.len();
        self.data.symbols.push(StyleSymbol {
            name: short(&name, 512),
            kind,
            range: self.range(start, end),
            parent: parent.filter(|parent| *parent < index),
            summary: short(self.text.get(start..end).unwrap_or("").trim(), 1024),
        });
        Some(index)
    }
    fn dependency(&mut self, value: String, start: usize, end: usize) {
        // Preprocessor interpolation has no static source path. Retain no invented target.
        if value.trim().is_empty()
            || value.contains("#{")
            || value.contains("@{")
            || value.contains("${")
        {
            return;
        }
        if value.len() > 4096 {
            self.data.limited = true;
            return;
        }
        if !self.capacity() {
            return;
        }
        self.data.dependencies.push(StyleDependency {
            specifier: value,
            range: self.range(start, end),
        });
    }
    fn skip_block<'i>(&mut self, parser: &mut Parser<'i>, depth: usize) {
        if depth >= MAX_DEPTH {
            self.data.limited = true;
            return;
        }
        let result = parser.parse_nested_block(|inner| {
            while let Some((_, token, _)) = self.next(inner) {
                if matches!(
                    token,
                    Token::Function(_)
                        | Token::ParenthesisBlock
                        | Token::SquareBracketBlock
                        | Token::CurlyBracketBlock
                ) {
                    self.skip_block(inner, depth + 1);
                }
            }
            Ok::<(), ParseError<()>>(())
        });
        if result.is_err() && !self.data.limited {
            self.error(parser.position().byte_index(), "invalid nested block");
        }
    }
    fn url<'i>(&mut self, parser: &mut Parser<'i>, depth: usize) -> Option<String> {
        if depth >= MAX_DEPTH {
            self.data.limited = true;
            return None;
        }
        let result = parser.parse_nested_block(|inner| {
            let mut value = None;
            let mut valid = true;
            while let Some((_, token, _)) = self.next(inner) {
                match token {
                    Token::WhiteSpace(_) | Token::Comment(_) => {}
                    Token::QuotedString(text) if value.is_none() => value = Some(text.to_string()),
                    Token::Function(_)
                    | Token::ParenthesisBlock
                    | Token::SquareBracketBlock
                    | Token::CurlyBracketBlock => {
                        valid = false;
                        self.skip_block(inner, depth + 1);
                    }
                    _ => valid = false,
                }
            }
            Ok::<Option<String>, ParseError<()>>(if valid { value } else { None })
        });
        result.ok().flatten()
    }
    fn declaration(&mut self, segment: &Segment, end: usize, parent: Option<usize>, depth: usize) {
        if depth == 0 || !segment.colon {
            return;
        }
        if let (Some(start), Some(name)) = (segment.start, segment.custom.as_ref()) {
            self.symbol(name.clone(), "style-variable", start, end, parent);
        }
    }
    fn css<'i>(&mut self, parser: &mut Parser<'i>, parent: Option<usize>, depth: usize) {
        if depth >= MAX_DEPTH {
            self.data.limited = true;
            return;
        }
        let mut segment = Segment::default();
        while let Some((start, token, end)) = self.next(parser) {
            if matches!(token, Token::WhiteSpace(_) | Token::Comment(_)) {
                continue;
            }
            if token.is_parse_error() {
                self.error(start, "invalid token");
            }
            if matches!(token, Token::Semicolon) {
                self.declaration(&segment, end, parent, depth);
                segment = Segment::default();
                continue;
            }
            segment.start.get_or_insert(start);
            if segment.significant == 0 {
                match &token {
                    Token::AtKeyword(name) => {
                        segment.at_rule = Some(name.to_ascii_lowercase());
                        segment.import_pending = name.eq_ignore_ascii_case("import");
                    }
                    Token::Ident(name) if name.starts_with("--") => {
                        segment.custom = Some(name.to_string())
                    }
                    _ => {}
                }
            }
            if matches!(token, Token::Colon) && segment.significant == 1 && segment.custom.is_some()
            {
                segment.colon = true;
            }
            segment.significant += 1;
            match token {
                Token::QuotedString(value) | Token::UnquotedUrl(value)
                    if segment.import_pending =>
                {
                    self.dependency(value.to_string(), start, end);
                    segment.import_pending = false;
                }
                Token::Function(name)
                    if name.eq_ignore_ascii_case("url") && segment.import_pending =>
                {
                    if let Some(value) = self.url(parser, depth) {
                        self.dependency(value, start, parser.position().byte_index());
                    }
                    segment.import_pending = false;
                }
                Token::CurlyBracketBlock if segment.custom.is_some() && segment.colon => {
                    self.skip_block(parser, depth)
                }
                Token::CurlyBracketBlock => {
                    let beginning = segment.start.unwrap_or(start);
                    let current = if segment.at_rule.is_none() {
                        let name = self
                            .text
                            .get(beginning..start)
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        if name.is_empty() {
                            None
                        } else {
                            self.symbol(name, "selector", beginning, end, parent)
                        }
                    } else {
                        None
                    };
                    let result = parser.parse_nested_block(|inner| {
                        self.css(inner, current.or(parent), depth + 1);
                        Ok::<(), ParseError<()>>(())
                    });
                    let finish = parser.position().byte_index();
                    if let Some(index) = current {
                        self.data.symbols[index].range = self.range(beginning, finish);
                        self.data.symbols[index].summary =
                            short(self.text.get(beginning..finish).unwrap_or("").trim(), 1024);
                    }
                    if !self.data.limited
                        && (result.is_err()
                            || self.text.get(finish.saturating_sub(1)..finish) != Some("}"))
                    {
                        self.error(start, "unterminated or invalid style block");
                    }
                    segment = Segment::default();
                }
                Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock => {
                    self.skip_block(parser, depth)
                }
                _ => {}
            }
        }
        if !self.data.limited {
            self.declaration(&segment, parser.position().byte_index(), parent, depth);
        }
    }
    fn imports<'i>(&mut self, parser: &mut Parser<'i>, depth: usize) {
        if depth >= MAX_DEPTH {
            self.data.limited = true;
            return;
        }
        let mut active = false;
        let mut wanted = false;
        let mut multiple = false;
        while let Some((start, token, end)) = self.next(parser) {
            match token {
                Token::Comment(_) => {}
                Token::WhiteSpace(value) => {
                    if value.contains(['\r', '\n']) && !wanted {
                        active = false;
                    }
                }
                Token::AtKeyword(name) => {
                    active = ["import", "use", "forward", "require"]
                        .iter()
                        .any(|keyword| name.eq_ignore_ascii_case(keyword));
                    wanted = active;
                    multiple = name.eq_ignore_ascii_case("import");
                }
                Token::QuotedString(value) | Token::UnquotedUrl(value) if active && wanted => {
                    self.dependency(value.to_string(), start, end);
                    wanted = false;
                }
                Token::Function(name) if active && wanted && name.eq_ignore_ascii_case("url") => {
                    if let Some(value) = self.url(parser, depth) {
                        self.dependency(value, start, parser.position().byte_index());
                    }
                    wanted = false;
                }
                Token::Comma if active && multiple => wanted = true,
                // Less may place (reference) or (optional) between @import and the literal.
                Token::ParenthesisBlock if active && wanted => self.skip_block(parser, depth),
                Token::CurlyBracketBlock => {
                    let _ = parser.parse_nested_block(|inner| {
                        self.imports(inner, depth + 1);
                        Ok::<(), ParseError<()>>(())
                    });
                    active = false;
                    wanted = false;
                }
                Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock => {
                    self.skip_block(parser, depth);
                    active = false;
                    wanted = false;
                }
                Token::Semicolon => {
                    active = false;
                    wanted = false;
                }
                _ => {
                    if wanted {
                        active = false;
                        wanted = false;
                    }
                }
            }
        }
        // A preprocessor is deliberately not validated as CSS. Its constructs remain readable text.
        self.data.errors.clear();
    }
}

/// Remove only // comments outside quoted strings, block comments and url(...), preserving every byte offset.
fn mask_line_comments(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                let quote = bytes[at];
                at += 1;
                while at < bytes.len() {
                    if bytes[at] == b'\\' {
                        at = (at + 2).min(bytes.len());
                    } else if bytes[at] == quote {
                        at += 1;
                        break;
                    } else {
                        at += 1;
                    }
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at += 2;
                while at < bytes.len() {
                    if bytes[at] == b'*' && bytes.get(at + 1) == Some(&b'/') {
                        at += 2;
                        break;
                    }
                    at += 1;
                }
            }
            b'u' | b'U'
                if text
                    .get(at..at + 4)
                    .is_some_and(|value| value.eq_ignore_ascii_case("url(")) =>
            {
                at += 4;
                let mut quote = None;
                while at < bytes.len() {
                    if bytes[at] == b'\\' {
                        at = (at + 2).min(bytes.len());
                        continue;
                    }
                    if let Some(value) = quote {
                        if bytes[at] == value {
                            quote = None;
                        }
                    } else if matches!(bytes[at], b'\'' | b'"') {
                        quote = Some(bytes[at]);
                    } else if bytes[at] == b')' {
                        at += 1;
                        break;
                    }
                    at += 1;
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while at < bytes.len() && !matches!(bytes[at], b'\r' | b'\n') {
                    bytes[at] = b' ';
                    at += 1;
                }
            }
            b'\\' => at = (at + 2).min(bytes.len()),
            _ => at += 1,
        }
    }
    String::from_utf8(bytes).expect("comment mask preserves UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_ignore_comments_and_strings_and_keep_original_ranges() {
        let text = "/* @import 'fake.css'; .fake{} */\n@import url(\"./base.css\");\n.按钮:hover, :is(.a, .b) { --accent: red; content: \"@import 'no.css'; .no{}\"; }";
        let data = parse("style.css", text, 17, 100);
        assert!(data.errors.is_empty(), "{:?}", data.errors);
        assert_eq!(data.dependencies.len(), 1);
        assert_eq!(data.dependencies[0].specifier, "./base.css");
        assert_eq!(
            &text[data.dependencies[0].range.start - 17..data.dependencies[0].range.end - 17],
            "url(\"./base.css\")"
        );
        assert_eq!(data.symbols.len(), 2);
        assert_eq!(data.symbols[0].name, ".按钮:hover, :is(.a, .b)");
        assert_eq!(data.symbols[1].name, "--accent");
        assert_eq!(data.symbols[1].parent, Some(0));
        for symbol in data.symbols {
            assert!(symbol.range.start >= 17 && symbol.range.end <= 17 + text.len());
            assert!(
                text.get(symbol.range.start - 17..symbol.range.end - 17)
                    .is_some()
            );
        }
    }

    #[test]
    fn nesting_and_custom_property_blocks_do_not_create_fake_selectors() {
        let data = parse(
            "style.css",
            "@media (width > 1px) { .a { --theme: { fake: x }; &:hover { --color: blue } } }",
            0,
            100,
        );
        assert!(data.errors.is_empty(), "{:?}", data.errors);
        assert_eq!(
            data.symbols
                .iter()
                .filter(|symbol| symbol.kind == "selector")
                .map(|symbol| symbol.name.as_str())
                .collect::<Vec<_>>(),
            [".a", "&:hover"]
        );
        assert_eq!(
            data.symbols
                .iter()
                .find(|symbol| symbol.name == "&:hover")
                .unwrap()
                .parent,
            Some(0)
        );
    }

    #[test]
    fn preprocessors_only_collect_literal_dependencies_without_css_errors() {
        let text = "// @import 'fake';\n@use 'tokens' as *\n@forward \"theme\"\n@import (reference) \"https://cdn.test/theme.less\";\n@import \"one\", \"two\"\n@require 'mixins'\n$x: \"// @import 'no'\"\n.foo\n  color $x";
        for path in ["a.scss", "a.sass", "a.less", "a.styl", "a.stylus"] {
            let data = parse(path, text, 0, 100);
            assert!(data.errors.is_empty(), "{path}: {:?}", data.errors);
            assert!(data.symbols.is_empty());
            assert_eq!(
                data.dependencies
                    .iter()
                    .map(|item| item.specifier.as_str())
                    .collect::<Vec<_>>(),
                [
                    "tokens",
                    "theme",
                    "https://cdn.test/theme.less",
                    "one",
                    "two",
                    "mixins"
                ]
            );
        }
    }

    #[test]
    fn item_and_depth_limits_preserve_a_valid_prefix() {
        let data = parse("style.css", ".a{--x:1}.b{--y:2}", 0, 2);
        assert!(data.limited);
        assert_eq!(data.symbols.len(), 2);
        assert_eq!(data.symbols[1].parent, Some(0));
        let deep = format!("{}{}", "@media all {".repeat(64), "}".repeat(64));
        assert!(parse("style.css", &deep, 0, 100).limited);
    }
}
