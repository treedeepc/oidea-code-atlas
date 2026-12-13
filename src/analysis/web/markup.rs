use html5gum::{DefaultEmitter, Token, Tokenizer};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone)]
pub(super) struct Element {
    pub name: String,
    pub raw_name: String,
    pub attributes: BTreeMap<String, String>,
    pub range: Range<usize>,
    pub open_range: Range<usize>,
    pub body: Option<Range<usize>>,
    pub parent: Option<usize>,
}
#[derive(Default)]
pub(super) struct Markup {
    pub elements: Vec<Element>,
    pub errors: Vec<String>,
    pub limited: bool,
}
pub(super) fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}
pub(super) fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "html"
            | "head"
            | "body"
            | "title"
            | "base"
            | "link"
            | "meta"
            | "style"
            | "script"
            | "noscript"
            | "div"
            | "span"
            | "p"
            | "a"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "main"
            | "nav"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "ul"
            | "ol"
            | "li"
            | "dl"
            | "dt"
            | "dd"
            | "figure"
            | "figcaption"
            | "blockquote"
            | "pre"
            | "code"
            | "hr"
            | "br"
            | "img"
            | "picture"
            | "source"
            | "video"
            | "audio"
            | "track"
            | "canvas"
            | "svg"
            | "path"
            | "g"
            | "circle"
            | "rect"
            | "line"
            | "text"
            | "defs"
            | "use"
            | "symbol"
            | "polygon"
            | "polyline"
            | "ellipse"
            | "foreignobject"
            | "lineargradient"
            | "form"
            | "label"
            | "input"
            | "button"
            | "textarea"
            | "select"
            | "option"
            | "optgroup"
            | "fieldset"
            | "legend"
            | "datalist"
            | "output"
            | "progress"
            | "meter"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "caption"
            | "col"
            | "colgroup"
            | "details"
            | "summary"
            | "dialog"
            | "strong"
            | "em"
            | "small"
            | "b"
            | "i"
            | "u"
            | "s"
            | "del"
            | "ins"
            | "mark"
            | "sup"
            | "sub"
            | "time"
            | "address"
            | "abbr"
            | "cite"
            | "q"
            | "kbd"
            | "samp"
            | "var"
            | "ruby"
            | "rt"
            | "rp"
            | "iframe"
            | "embed"
            | "object"
            | "param"
            | "map"
            | "area"
            | "wbr"
            | "bdi"
            | "bdo"
            | "template"
            | "slot"
            | "component"
            | "transition"
            | "transition-group"
            | "keep-alive"
            | "teleport"
            | "suspense"
    )
}

const MAX_TEMPLATE_DEPTH: usize = 128;

struct ExpressionEnd {
    end: usize,
    closed: bool,
    limited: bool,
}

fn quoted_end(bytes: &[u8], mut at: usize, quote: u8) -> Option<usize> {
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at = (at + 2).min(bytes.len()),
            value if value == quote => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

fn template_string_end(bytes: &[u8], mut at: usize, depth: usize) -> ExpressionEnd {
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at = (at + 2).min(bytes.len());
        } else if bytes[at] == b'\x60' {
            return ExpressionEnd {
                end: at + 1,
                closed: true,
                limited: false,
            };
        } else if bytes[at] == b'$' && bytes.get(at + 1) == Some(&b'{') {
            let end = expression_end(bytes, at + 2, true, depth + 1);
            if !end.closed {
                return end;
            }
            at = end.end;
        } else {
            at += 1;
        }
    }
    ExpressionEnd {
        end: at,
        closed: false,
        limited: false,
    }
}

fn regexp_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    let mut class = false;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at = (at + 2).min(bytes.len()),
            b'[' => {
                class = true;
                at += 1;
            }
            b']' => {
                class = false;
                at += 1;
            }
            b'/' if !class => {
                at += 1;
                while bytes.get(at).is_some_and(u8::is_ascii_alphabetic) {
                    at += 1;
                }
                return Some(at);
            }
            b'\r' | b'\n' => return None,
            _ => at += 1,
        }
    }
    None
}

fn closing_tag_at(bytes: &[u8], at: usize, name: &str) -> bool {
    let end = at.saturating_add(2 + name.len());
    bytes.get(at..at.saturating_add(2)) == Some(b"</")
        && bytes
            .get(at + 2..end)
            .is_some_and(|value| value.eq_ignore_ascii_case(name.as_bytes()))
        && bytes
            .get(end)
            .is_some_and(|value| value.is_ascii_whitespace() || matches!(value, b'>' | b'/'))
}

/// Scan only the interpolation boundary, without evaluating its JavaScript expression.
fn expression_end(bytes: &[u8], mut at: usize, substitution: bool, depth: usize) -> ExpressionEnd {
    if depth >= MAX_TEMPLATE_DEPTH {
        return ExpressionEnd {
            end: bytes.len(),
            closed: false,
            limited: true,
        };
    }
    let mut brackets = Vec::new();
    let mut operand = true;
    while at < bytes.len() {
        if brackets.is_empty() && bytes[at] == b'}' {
            if substitution {
                return ExpressionEnd {
                    end: at + 1,
                    closed: true,
                    limited: false,
                };
            }
            if bytes.get(at + 1) == Some(&b'}') {
                return ExpressionEnd {
                    end: at + 2,
                    closed: true,
                    limited: false,
                };
            }
        }
        // Recover an unfinished interpolation at the real SFC boundary, but never inside quotes.
        if !substitution && closing_tag_at(bytes, at, "template") {
            return ExpressionEnd {
                end: at,
                closed: false,
                limited: false,
            };
        }
        match bytes[at] {
            b'\'' | b'"' => {
                let Some(end) = quoted_end(bytes, at + 1, bytes[at]) else {
                    return ExpressionEnd {
                        end: bytes.len(),
                        closed: false,
                        limited: false,
                    };
                };
                at = end;
                operand = false;
            }
            b'\x60' => {
                let end = template_string_end(bytes, at + 1, depth + brackets.len());
                if !end.closed {
                    return end;
                }
                at = end.end;
                operand = false;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at += 2;
                while at < bytes.len() && !matches!(bytes[at], b'\r' | b'\n') {
                    at += 1;
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at += 2;
                while at < bytes.len() && bytes.get(at..at + 2) != Some(b"*/") {
                    at += 1;
                }
                at = (at + 2).min(bytes.len());
            }
            b'/' if operand => {
                if let Some(end) = regexp_end(bytes, at + 1) {
                    at = end;
                    operand = false;
                } else {
                    at += 1;
                }
            }
            b'(' | b'[' | b'{' => {
                if brackets.len() + depth >= MAX_TEMPLATE_DEPTH {
                    return ExpressionEnd {
                        end: bytes.len(),
                        closed: false,
                        limited: true,
                    };
                }
                brackets.push(match bytes[at] {
                    b'(' => b')',
                    b'[' => b']',
                    _ => b'}',
                });
                at += 1;
                operand = true;
            }
            b')' | b']' | b'}' => {
                if brackets.last() == Some(&bytes[at]) {
                    brackets.pop();
                }
                at += 1;
                operand = false;
            }
            value
                if value.is_ascii_alphabetic() || matches!(value, b'_' | b'$') || value >= 0x80 =>
            {
                let start = at;
                at += 1;
                while bytes.get(at).is_some_and(|value| {
                    value.is_ascii_alphanumeric() || matches!(value, b'_' | b'$') || *value >= 0x80
                }) {
                    at += 1;
                }
                operand = matches!(
                    &bytes[start..at],
                    b"return"
                        | b"throw"
                        | b"typeof"
                        | b"void"
                        | b"delete"
                        | b"new"
                        | b"in"
                        | b"instanceof"
                        | b"yield"
                        | b"await"
                );
            }
            value if value.is_ascii_digit() => {
                at += 1;
                while bytes.get(at).is_some_and(|value| {
                    value.is_ascii_alphanumeric() || matches!(value, b'.' | b'_')
                }) {
                    at += 1;
                }
                operand = false;
            }
            value if value.is_ascii_whitespace() => at += 1,
            b'.' => {
                at += 1;
                operand = false;
            }
            _ => {
                at += 1;
                operand = true;
            }
        }
    }
    ExpressionEnd {
        end: at,
        closed: false,
        limited: false,
    }
}

struct MaskedVue {
    text: String,
    errors: Vec<String>,
    limited: bool,
}

fn tag_end(bytes: &[u8], mut at: usize) -> usize {
    let mut quote = None;
    while at < bytes.len() {
        match (quote, bytes[at]) {
            (Some(expected), value) if expected == value => quote = None,
            (None, b'\'' | b'"') => quote = Some(bytes[at]),
            (None, b'>') => return at + 1,
            _ => {}
        }
        at += 1;
    }
    at
}

/// Vue interpolation is opaque text for HTML tokenization. Mask before tokenization: otherwise
/// a quoted script opener or comment could change the tokenizer state and consume real siblings.
fn mask_vue_interpolations(text: &str) -> MaskedVue {
    let bytes = text.as_bytes();
    let mut masked = bytes.to_vec();
    let mut errors = Vec::new();
    let mut limited = false;
    let mut stack: Vec<String> = Vec::new();
    let mut raw: Option<String> = None;
    let mut at = 0;
    while at < bytes.len() {
        let in_template = stack.first().is_some_and(|name| name == "template");
        if let Some(name) = raw.as_deref() {
            if closing_tag_at(bytes, at, name) {
                raw = None;
            } else if !in_template
                || !matches!(name, "textarea" | "title")
                || bytes.get(at..at + 2) != Some(b"{{")
            {
                at += 1;
                continue;
            }
        }
        if in_template && bytes.get(at..at + 2) == Some(b"{{") {
            let end = expression_end(bytes, at + 2, false, 0);
            for byte in &mut masked[at..end.end] {
                if !matches!(byte, b'\r' | b'\n') {
                    *byte = b' ';
                }
            }
            if !end.closed && errors.len() < 8 {
                errors.push(format!("unclosed Vue template interpolation at byte {at}"));
            }
            limited |= end.limited;
            at = end.end;
            if limited {
                break;
            }
            continue;
        }
        if bytes[at] != b'<' {
            at += 1;
            continue;
        }
        if bytes.get(at..at + 4) == Some(b"<!--") {
            at = bytes[at + 4..]
                .windows(3)
                .position(|value| value == b"-->")
                .map_or(bytes.len(), |end| at + 4 + end + 3);
            continue;
        }
        if bytes
            .get(at + 1)
            .is_some_and(|value| matches!(value, b'!' | b'?'))
        {
            at = tag_end(bytes, at + 2);
            continue;
        }
        let closing = bytes.get(at + 1) == Some(&b'/');
        let start = at + 1 + usize::from(closing);
        if !bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
            at += 1;
            continue;
        }
        let mut end_name = start;
        while bytes
            .get(end_name)
            .is_some_and(|value| !value.is_ascii_whitespace() && !matches!(value, b'/' | b'>'))
        {
            end_name += 1;
        }
        let raw_name = &text[start..end_name];
        let name = raw_name.to_ascii_lowercase();
        let end = tag_end(bytes, end_name);
        let self_closing =
            end > 0 && bytes[end - 1] == b'>' && text[end_name..end - 1].trim_end().ends_with('/');
        if closing {
            if let Some(index) = stack.iter().rposition(|value| value == &name) {
                stack.truncate(index);
            }
        } else if !self_closing && (!is_void(&name) || raw_name != name) {
            if stack.len() >= MAX_TEMPLATE_DEPTH {
                limited = true;
                break;
            }
            if (stack.is_empty() || raw_name == name)
                && html5gum::naive_next_state(name.as_bytes()).is_some()
            {
                raw = Some(name.clone());
            }
            stack.push(name);
        }
        at = end;
    }
    MaskedVue {
        text: String::from_utf8(masked).expect("whole expression byte ranges become ASCII"),
        errors,
        limited,
    }
}

pub(super) fn parse_vue(text: &str, max_items: usize) -> Markup {
    let masked = mask_vue_interpolations(text);
    let mut output = parse_tokens(text, &masked.text, max_items, true);
    output.errors.extend(masked.errors);
    output.errors.truncate(8);
    output.limited |= masked.limited;
    output
}

pub(super) fn parse(text: &str, max_items: usize) -> Markup {
    parse_tokens(text, text, max_items, false)
}

fn parse_tokens(text: &str, tokens: &str, max_items: usize, vue: bool) -> Markup {
    let mut output = Markup::default();
    let mut emitter = DefaultEmitter::<usize>::new_with_span();
    // Keep JavaScript/CSS raw text out of the tag stream, including angle brackets in strings.
    emitter.naively_switch_states(!vue);
    let mut stack: Vec<usize> = Vec::new();
    let mut tokenizer = Tokenizer::new_with_emitter(tokens, emitter);
    while let Some(token) = tokenizer.next() {
        let Ok(token) = token;
        match token {
            Token::StartTag(tag) => {
                if output.elements.len() >= max_items || stack.len() >= 128 {
                    output.limited = true;
                    break;
                }
                let range = tag.span.start..tag.span.end;
                if range.end > text.len()
                    || !text.is_char_boundary(range.start)
                    || !text.is_char_boundary(range.end)
                {
                    continue;
                }
                let name = String::from_utf8_lossy(&tag.name).to_string();
                let raw_name = text[range.clone()]
                    .strip_prefix('<')
                    .unwrap_or("")
                    .split(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')
                    .next()
                    .unwrap_or(&name)
                    .to_owned();
                let native_void = is_void(&name) && (!vue || raw_name == name);
                if vue
                    && !tag.self_closing
                    && (stack.is_empty() || raw_name == name)
                    && let Some(state) = html5gum::naive_next_state(name.as_bytes())
                {
                    tokenizer.set_state(state);
                }
                let attributes = tag
                    .attributes
                    .into_iter()
                    .map(|(key, value)| {
                        (
                            String::from_utf8_lossy(&key).to_string(),
                            String::from_utf8_lossy(&value.value).to_string(),
                        )
                    })
                    .collect();
                let index = output.elements.len();
                output.elements.push(Element {
                    name: name.clone(),
                    raw_name,
                    attributes,
                    range: range.clone(),
                    open_range: range,
                    body: None,
                    parent: stack.last().copied(),
                });
                if !tag.self_closing && !native_void {
                    stack.push(index);
                }
            }
            Token::EndTag(tag) => {
                let name = String::from_utf8_lossy(&tag.name);
                if let Some(position) = stack
                    .iter()
                    .rposition(|index| output.elements[*index].name == name)
                {
                    let index = stack[position];
                    let element = &mut output.elements[index];
                    let end = tag.span.start.min(text.len());
                    if end >= element.open_range.end {
                        element.body = Some(element.open_range.end..end);
                        element.range.end = tag.span.end.min(text.len());
                    }
                    stack.truncate(position);
                }
            }
            Token::Error(error) if output.errors.len() < 8 => output
                .errors
                .push(format!("{:?} at byte {}", error.value, error.span.start)),
            _ => {}
        }
    }
    for index in stack {
        let element = &mut output.elements[index];
        if matches!(element.name.as_str(), "script" | "style" | "template") {
            element.body = Some(element.open_range.end..text.len());
            element.range.end = text.len();
            if output.errors.len() < 8 {
                output.errors.push(format!(
                    "unclosed {} block at byte {}",
                    element.name, element.open_range.start
                ));
            }
        }
    }
    output
}
