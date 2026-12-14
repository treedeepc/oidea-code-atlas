//! Static literal declarations from additional ecosystem manifests.
//! Scripts are parsed as syntax only. No interpreter, build command or package resolver runs.
use super::{Manifest, parse_tree};
use std::{collections::BTreeMap, ops::Range};
use tree_sitter::{Language, Node};

const MAX_TOKENS: usize = 50_000;
#[derive(Clone)]
struct Token {
    value: String,
    literal: bool,
    static_value: bool,
    range: Range<usize>,
    line: usize,
    depth: usize,
    mate: Option<usize>,
}
fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
fn simple_string(raw: &str) -> Option<String> {
    if raw.len() < 2 || raw.contains(['\n', '\r']) {
        return None;
    }
    let quote = *raw.as_bytes().first()?;
    if !matches!(quote, b'\'' | b'"') || *raw.as_bytes().last()? != quote {
        return None;
    }
    let body = &raw[1..raw.len() - 1];
    if body.contains("#{") || body.contains("\\(") || body.contains('$') || body.contains('\\') {
        return None;
    }
    if quote == b'\'' {
        Some(body.replace("''", "'"))
    } else {
        Some(body.into())
    }
}
fn opaque_kind(kind: &str) -> bool {
    kind.contains("comment")
        || kind.contains("string")
        || kind.contains("heredoc")
        || matches!(
            kind,
            "charlist"
                | "sigil"
                | "character"
                | "character_literal"
                | "char"
                | "regex"
                | "regex_literal"
                | "regexp"
        )
        || kind.starts_with("xml")
}
/// Use CST opaque spans so heredocs, regular expressions and interpolated strings cannot forge DSL statements.
fn tokens(text: &str, grammar: Option<Language>, label: &str) -> Result<Vec<Token>, String> {
    let tree = grammar
        .map(|grammar| parse_tree(text, grammar, label))
        .transpose()?;
    let mut opaque = BTreeMap::new();
    if let Some(tree) = &tree {
        let mut pending = vec![tree.root_node()];
        while let Some(node) = pending.pop() {
            if opaque_kind(node.kind()) {
                let raw = &text[node.byte_range()];
                let literal = !node.kind().contains("comment");
                let value = literal.then(|| simple_string(raw)).flatten();
                opaque.insert(node.start_byte(), (node.end_byte(), literal, value));
            } else {
                pending.extend(children(node));
            }
        }
    }
    let bytes = text.as_bytes();
    let (mut at, mut line) = (0usize, 0usize);
    let mut out = Vec::new();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    while at < bytes.len() {
        if out.len() >= MAX_TOKENS {
            return Err("manifest-token-limit: more than 50000 tokens".into());
        }
        let start = at;
        let start_line = line;
        if let Some((end, literal, value)) = opaque.get(&at) {
            line += bytes[at..*end].iter().filter(|b| **b == b'\n').count();
            at = *end;
            if *literal {
                out.push(Token {
                    value: value.clone().unwrap_or_default(),
                    literal: true,
                    static_value: value.is_some(),
                    range: start..at,
                    line: start_line,
                    depth: stack.len(),
                    mate: None,
                });
            }
            continue;
        }
        // Heredoc bodies can begin with a newline, so opaque CST spans precede whitespace.
        if bytes[at].is_ascii_whitespace() {
            if bytes[at] == b'\n' {
                line += 1;
            }
            at += 1;
            continue;
        }
        // Used for OpenStep/ZON configuration, which is not a source compilation unit.
        if grammar_is_absent(&tree) && bytes.get(at..at + 2) == Some(b"//") {
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
            continue;
        }
        if grammar_is_absent(&tree) && bytes.get(at..at + 2) == Some(b"/*") {
            let end = text[at + 2..]
                .find("*/")
                .map(|i| at + 2 + i + 2)
                .ok_or("unterminated manifest comment")?;
            line += bytes[at..end].iter().filter(|b| **b == b'\n').count();
            at = end;
            continue;
        }
        if matches!(bytes[at], b'"' | b'\'') {
            let quote = bytes[at];
            at += 1;
            let mut escaped = false;
            while at < bytes.len() {
                if bytes[at] == quote && !escaped {
                    break;
                }
                if bytes[at] == b'\n' {
                    line += 1;
                }
                escaped = bytes[at] == b'\\' && !escaped;
                if bytes[at] != b'\\' {
                    escaped = false;
                }
                at += 1;
            }
            if at == bytes.len() {
                return Err("unterminated manifest string".into());
            }
            at += 1;
            let value = simple_string(&text[start..at]);
            out.push(Token {
                value: value.clone().unwrap_or_default(),
                literal: true,
                static_value: value.is_some(),
                range: start..at,
                line: start_line,
                depth: stack.len(),
                mate: None,
            });
            continue;
        }
        if bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_' || bytes[at] >= 128 {
            at += 1;
            while at < bytes.len()
                && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_' || bytes[at] >= 128)
            {
                at += 1;
            }
        } else {
            let mut length = 1;
            for operator in [
                "++=", ":=", "+=", "%%", "=>", "::", "==", ">=", "<=", "&&", "||",
            ] {
                if text[start..].starts_with(operator) {
                    length = operator.len();
                    break;
                }
            }
            at += length;
        }
        let depth = stack.len();
        let index = out.len();
        out.push(Token {
            value: text[start..at].into(),
            literal: false,
            static_value: true,
            range: start..at,
            line: start_line,
            depth,
            mate: None,
        });
        if at - start == 1 {
            match bytes[start] {
                b'(' | b'[' | b'{' => {
                    if stack.len() >= 160 {
                        return Err("manifest nesting depth exceeds 160".into());
                    }
                    stack.push((bytes[start], index));
                }
                close @ (b')' | b']' | b'}') => {
                    let Some((open, opening)) = stack.pop() else {
                        return Err("unmatched manifest closing delimiter".into());
                    };
                    if !matches!((open, close), (b'(', b')') | (b'[', b']') | (b'{', b'}')) {
                        return Err("mismatched manifest delimiters".into());
                    }
                    out[opening].mate = Some(index);
                    out[index].mate = Some(opening);
                }
                _ => {}
            }
        }
    }
    if !stack.is_empty() {
        return Err("unterminated manifest delimiter".into());
    }
    Ok(out)
}
fn grammar_is_absent(tree: &Option<tree_sitter::Tree>) -> bool {
    tree.is_none()
}
fn word(tokens: &[Token], i: usize, value: &str) -> bool {
    tokens
        .get(i)
        .is_some_and(|t| !t.literal && t.value == value)
}
fn string(tokens: &[Token], i: usize) -> Option<&str> {
    tokens
        .get(i)
        .filter(|t| t.literal && t.static_value)
        .map(|t| t.value.as_str())
}
fn standalone_string(tokens: &[Token], i: usize) -> Option<&str> {
    let value = string(tokens, i)?;
    let token = &tokens[i];
    let complete = tokens.get(i + 1).is_none_or(|next| {
        (!next.literal
            && matches!(
                next.value.as_str(),
                "," | ";" | ")" | "]" | "}" | "do" | "end"
            ))
            || (next.line > token.line
                && !matches!(
                    next.value.as_str(),
                    "+" | "-"
                        | "."
                        | "%"
                        | "%%"
                        | "*"
                        | "/"
                        | "<"
                        | ">"
                        | "&"
                        | "|"
                        | "?"
                        | ":"
                        | "("
                        | "["
                ))
    });
    complete.then_some(value)
}

fn field<'a>(
    tokens: &'a [Token],
    range: Range<usize>,
    key: &str,
    operator: &str,
) -> Option<&'a Token> {
    let depth = tokens.get(range.start).map_or(0, |t| t.depth);
    (range.start..range.end).find_map(|i| {
        (tokens[i].depth == depth && word(tokens, i, key) && word(tokens, i + 1, operator))
            .then(|| tokens.get(i + 2))
            .flatten()
            .filter(|token| !token.literal || standalone_string(tokens, i + 2).is_some())
    })
}
fn token_string(token: Option<&Token>) -> Option<&str> {
    token
        .filter(|t| t.literal && t.static_value)
        .map(|t| t.value.as_str())
}
fn call_range(tokens: &[Token], i: usize) -> Option<Range<usize>> {
    if !word(tokens, i + 1, "(") {
        return None;
    }
    Some(i + 2..tokens.get(i + 1)?.mate?)
}
fn range_bytes(tokens: &[Token], range: Range<usize>) -> Range<usize> {
    if range.is_empty() {
        return 0..0;
    }
    tokens[range.start].range.start..tokens[range.end - 1].range.end
}
fn unique_identity(slot: &mut String, value: &str, ambiguous: &mut bool) {
    if value.is_empty() {
        return;
    }
    if slot.is_empty() && !*ambiguous {
        *slot = value.into();
    } else if slot != value {
        slot.clear();
        *ambiguous = true;
    }
}
fn url_name(url: &str) -> String {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(url)
        .trim_end_matches(".git")
        .into()
}
pub(super) fn parse(path: &str, text: &str) -> Result<Manifest, String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "pubspec.yaml" | "pubspec.lock" | "stack.yaml" | "stack.yaml.lock" => {
            yaml_manifest(name, text)
        }
        "Package.swift" => swift(text),
        "Package.resolved" => swift_resolved(text),
        "mix.exs" | "mix.lock" => elixir_manifest(name, text),
        "build.sbt" => scala(text),
        "Gemfile" | "Podfile" => ruby_manifest(name, text),
        "Gemfile.lock" | "Podfile.lock" => ruby_lock(name, text),
        "build.zig.zon" => zig_zon(text),
        "build.zig" => zig_build(text),
        "ols.json" => odin(text),
        "project.pbxproj" => pbx(path, text),
        "cabal.project" | "cabal.project.freeze" => cabal_project(text),
        name if name.ends_with(".cabal") => cabal(text),
        name if name.ends_with(".podspec") => ruby_manifest("podspec", text),
        // Additional formats stay visible as evidence and explicitly carry an interpretation boundary.
        "Cartfile" => cartfile(text),
        _ => Ok(Manifest {
            dynamic: true,
            ..Default::default()
        }),
    }
}

#[derive(Clone)]
struct YamlValue {
    path: Vec<String>,
    value: Option<String>,
    sequence: bool,
    range: Range<usize>,
}
fn yaml_values(text: &str) -> Result<(Vec<YamlValue>, bool), String> {
    let mut values = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let (mut offset, mut dynamic) = (0, false);
    let mut scalar_block: Option<usize> = None;
    for raw in text.split_inclusive('\n') {
        let range = offset..offset + raw.len();
        offset += raw.len();
        if values.len() >= MAX_TOKENS {
            return Err("manifest-field-limit: YAML field window exceeded".into());
        }
        let indent = raw.bytes().take_while(|b| *b == b' ').count();
        let mut line = raw.trim_end_matches(['\n', '\r']).trim_start_matches(' ');
        if line.starts_with('\t') {
            return Err("YAML indentation uses a tab".into());
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if scalar_block.is_some_and(|block| indent > block) {
            continue;
        }
        scalar_block = None;
        let mut quote = None;
        let mut escaped = false;
        let mut end = line.len();
        for (i, ch) in line.char_indices() {
            if let Some(q) = quote {
                if ch == q && !escaped {
                    quote = None;
                }
                escaped = ch == '\\' && !escaped;
                if ch != '\\' {
                    escaped = false;
                }
            } else if matches!(ch, '\'' | '"') {
                quote = Some(ch);
            } else if ch == '#' && (i == 0 || line.as_bytes()[i - 1].is_ascii_whitespace()) {
                end = i;
                break;
            }
        }
        line = line[..end].trim_end();
        if line.is_empty() {
            continue;
        }
        if quote.is_some() {
            return Err("unterminated YAML quoted scalar".into());
        }
        if matches!(line, "---" | "...") {
            dynamic = true;
            continue;
        }
        let sequence = line.starts_with("- ");
        while stack
            .last()
            .is_some_and(|(level, _)| *level > indent || (!sequence && *level == indent))
        {
            stack.pop();
        }
        let (key, raw_value) = if sequence {
            ("", line[2..].trim())
        } else {
            line.split_once(':')
                .ok_or("expected YAML mapping key or sequence item")?
        };
        let key = key.trim().trim_matches(['\'', '"']);
        if !sequence && key.is_empty() {
            return Err("empty YAML mapping key".into());
        }
        let raw_value = raw_value.trim();
        let mut path: Vec<_> = stack.iter().map(|(_, name)| name.clone()).collect();
        if !sequence {
            path.push(key.into());
        }
        let value = if raw_value.is_empty() {
            None
        } else if raw_value.starts_with(['|', '>']) {
            scalar_block = Some(indent);
            dynamic = true;
            None
        } else if raw_value.starts_with(['[', '{']) {
            tokens(raw_value, None, "YAML flow scalar")?;
            dynamic = true;
            None
        } else if raw_value.starts_with(['&', '*', '!']) {
            dynamic = true;
            None
        } else if raw_value.starts_with(['\'', '"']) {
            let value = simple_string(raw_value);
            dynamic |= value.is_none();
            value
        } else {
            if raw_value.contains(": ") {
                dynamic = true;
                None
            } else {
                Some(raw_value.into())
            }
        };
        if !sequence && raw_value.is_empty() {
            stack.push((indent, key.into()));
        }
        values.push(YamlValue {
            path,
            value,
            sequence,
            range,
        });
    }
    Ok((values, dynamic))
}
fn yaml_manifest(kind: &str, text: &str) -> Result<Manifest, String> {
    let (values, dynamic) = yaml_values(text)?;
    let mut out = Manifest {
        dynamic,
        ..Default::default()
    };
    let mut dependencies = BTreeMap::<(String, String), (String, Range<usize>)>::new();
    for entry in values {
        let path = &entry.path;
        if kind == "pubspec.yaml" {
            if path.len() == 1 {
                match (path[0].as_str(), entry.value.as_deref()) {
                    ("name", Some(name)) => out.name = name.into(),
                    ("version", Some(version)) => out.version = version.into(),
                    _ => {}
                }
            }
            if path.len() >= 2
                && matches!(
                    path[0].as_str(),
                    "dependencies" | "dev_dependencies" | "dependency_overrides"
                )
            {
                let item = dependencies
                    .entry((path[0].clone(), path[1].clone()))
                    .or_insert((String::new(), entry.range.clone()));
                if path.len() == 2 {
                    if let Some(value) = entry.value {
                        item.0 = value;
                    }
                } else if path.len() == 3 && path[2] == "version" {
                    if let Some(value) = entry.value {
                        item.0 = value;
                    }
                } else {
                    out.dynamic = true;
                }
            }
        } else if kind == "pubspec.lock" {
            if path.len() == 3 && path[0] == "packages" && path[2] == "version" {
                out.dependency(
                    &path[1],
                    entry.value.as_deref().unwrap_or(""),
                    "locked",
                    entry.range,
                    false,
                )?;
            }
        } else if kind == "stack.yaml" {
            if entry.sequence && path.first().is_some_and(|p| p == "extra-deps") {
                if let Some(value) = entry.value {
                    let split = value
                        .char_indices()
                        .find(|(i, ch)| {
                            *ch == '-'
                                && value.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit)
                        })
                        .map(|(i, _)| i);
                    if let Some(index) = split {
                        out.dependency(
                            &value[..index],
                            &value[index + 1..],
                            "extra-deps",
                            entry.range,
                            false,
                        )?;
                    } else {
                        out.dynamic = true;
                    }
                }
            } else if entry.sequence && path.first().is_some_and(|p| p == "packages") {
                if let Some(value) = entry.value {
                    out.dependency(&value, "", "packages", entry.range, true)?;
                }
            } else if path
                .first()
                .is_some_and(|p| matches!(p.as_str(), "flags" | "ghc-options" | "resolver"))
            {
                out.dynamic = true;
            }
        } else {
            out.dynamic = true;
        }
    }
    for ((scope, name), (version, range)) in dependencies {
        out.dependency(&name, &version, &scope, range, false)?;
    }
    Ok(out)
}
fn swift(text: &str) -> Result<Manifest, String> {
    let tokens = tokens(
        text,
        Some(tree_sitter_swift::LANGUAGE.into()),
        "Swift package manifest",
    )?;
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    let mut ambiguous = false;
    for i in 0..tokens.len() {
        if word(&tokens, i, "Package") {
            if let Some(range) = call_range(&tokens, i) {
                if let Some(name) = token_string(field(&tokens, range, "name", ":")) {
                    unique_identity(&mut out.name, name, &mut ambiguous);
                }
            }
        } else if word(&tokens, i, "package") && i > 0 && word(&tokens, i - 1, ".") {
            if let Some(range) = call_range(&tokens, i) {
                let bytes = range_bytes(&tokens, i..range.end + 1);
                if let Some(path) = token_string(field(&tokens, range.clone(), "path", ":")) {
                    let target = format!("{}/Package.swift", path.trim_end_matches('/'));
                    out.dependency(&target, "", "path", bytes, true)?;
                    continue;
                }
                let name = token_string(field(&tokens, range.clone(), "name", ":"));
                let url = token_string(field(&tokens, range.clone(), "url", ":"));
                let Some(package) = name.map(str::to_owned).or_else(|| url.map(url_name)) else {
                    continue;
                };
                let mut version = String::new();
                for key in ["from", "exact", "branch", "revision"] {
                    if let Some(value) = token_string(field(&tokens, range.clone(), key, ":")) {
                        version = if key == "from" {
                            format!(">={value}")
                        } else if key == "exact" {
                            value.into()
                        } else {
                            format!("{key}:{value}")
                        };
                        break;
                    }
                }
                out.dependency(&package, &version, "package", bytes, false)?;
            }
        }
    }
    Ok(out)
}
fn swift_resolved(text: &str) -> Result<Manifest, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if !value.is_object() {
        return Err("expected Package.resolved object".into());
    }
    let mut out = Manifest::default();
    let pins = value
        .get("pins")
        .or_else(|| value.get("object").and_then(|o| o.get("pins")));
    if let Some(pins) = pins {
        let pins = pins
            .as_array()
            .ok_or("Package.resolved pins must be an array")?;
        for pin in pins {
            let name = pin
                .get("identity")
                .or_else(|| pin.get("package"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    pin.get("location")
                        .or_else(|| pin.get("repositoryURL"))
                        .and_then(serde_json::Value::as_str)
                        .map(url_name)
                });
            if let Some(name) = name {
                let state = pin.get("state");
                let version = state
                    .and_then(|s| s.get("version").or_else(|| s.get("revision")))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                out.dependency(&name, version, "locked", 0..text.len(), false)?;
            }
        }
    }
    Ok(out)
}
fn elixir_manifest(kind: &str, text: &str) -> Result<Manifest, String> {
    let tree = parse_tree(text, tree_sitter_elixir::LANGUAGE.into(), "Elixir manifest")?;
    let tokens = tokens(
        text,
        Some(tree_sitter_elixir::LANGUAGE.into()),
        "Elixir manifest",
    )?;
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    let mut project_ranges = Vec::new();
    let mut deps_ranges = Vec::new();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if node.kind() == "call" {
            let callee = node
                .child_by_field_name("target")
                .map(|n| &text[n.byte_range()])
                .unwrap_or("");
            if matches!(callee, "def" | "defp") {
                if let Some(args) = children(node).into_iter().find(|n| n.kind() == "arguments") {
                    if let Some(head) = args.named_child(0) {
                        let name = head
                            .child_by_field_name("target")
                            .map(|n| &text[n.byte_range()])
                            .unwrap_or_else(|| text.get(head.byte_range()).unwrap_or(""));
                        if name == "project" {
                            project_ranges.push(node.byte_range());
                        }
                        if name == "deps" {
                            deps_ranges.push(node.byte_range());
                        }
                    }
                }
            }
        }
        pending.extend(children(node));
    }
    if kind == "mix.lock" {
        deps_ranges.push(0..text.len());
    }
    for i in 0..tokens.len() {
        if project_ranges
            .iter()
            .any(|r| r.contains(&tokens[i].range.start))
        {
            if word(&tokens, i, "app") && word(&tokens, i + 1, ":") && word(&tokens, i + 2, ":") {
                if let Some(atom) = tokens.get(i + 3).filter(|t| !t.literal) {
                    out.name = atom.value.clone();
                }
            }
            if word(&tokens, i, "version") && word(&tokens, i + 1, ":") {
                if let Some(value) = standalone_string(&tokens, i + 2) {
                    out.version = value.into();
                }
            }
        }
        let dependency = deps_ranges
            .iter()
            .any(|r| r.contains(&tokens[i].range.start));
        if !dependency {
            continue;
        }
        if kind == "mix.lock"
            && tokens[i].literal
            && word(&tokens, i + 1, ":")
            && word(&tokens, i + 2, "{")
        {
            let Some(name) = string(&tokens, i) else {
                continue;
            };
            let end = tokens[i + 2].mate.unwrap_or(i + 2);
            let version = (i + 3..end).find_map(|j| string(&tokens, j)).unwrap_or("");
            out.dependency(
                name,
                version,
                "locked",
                tokens[i].range.start..tokens[end].range.end,
                false,
            )?;
        } else if kind != "mix.lock" && word(&tokens, i, "{") && word(&tokens, i + 1, ":") {
            let Some(name) = tokens.get(i + 2).filter(|t| !t.literal) else {
                continue;
            };
            if !word(&tokens, i + 3, ",") {
                continue;
            }
            let end = tokens[i].mate.unwrap_or(i);
            out.dependency(
                &name.value,
                string(&tokens, i + 4).unwrap_or(""),
                "deps",
                tokens[i].range.start..tokens[end].range.end,
                false,
            )?;
        }
    }
    Ok(out)
}
fn scala(text: &str) -> Result<Manifest, String> {
    let tokens = tokens(
        text,
        Some(tree_sitter_scala::LANGUAGE.into()),
        "sbt manifest",
    )?;
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    let (mut ambiguous_name, mut ambiguous_version) = (false, false);
    for i in 0..tokens.len() {
        if word(&tokens, i, "name") && word(&tokens, i + 1, ":=") {
            if let Some(value) = standalone_string(&tokens, i + 2) {
                unique_identity(&mut out.name, value, &mut ambiguous_name);
            }
        }
        if word(&tokens, i, "version") && word(&tokens, i + 1, ":=") {
            if let Some(value) = standalone_string(&tokens, i + 2) {
                unique_identity(&mut out.version, value, &mut ambiguous_version);
            }
        }
        if !word(&tokens, i, "libraryDependencies") {
            continue;
        }
        let start = i + 2;
        let end = (start..tokens.len())
            .find(|j| {
                tokens[*j].depth <= tokens[i].depth
                    && (tokens[*j].line > tokens[i].line || word(&tokens, *j, ";"))
            })
            .unwrap_or(tokens.len());
        for j in start..end {
            let Some(group) = string(&tokens, j) else {
                continue;
            };
            if !(word(&tokens, j + 1, "%") || word(&tokens, j + 1, "%%")) {
                continue;
            }
            let Some(artifact) = string(&tokens, j + 2) else {
                continue;
            };
            if !word(&tokens, j + 3, "%") {
                continue;
            }
            let Some(version) = string(&tokens, j + 4) else {
                continue;
            };
            out.dependency(
                &format!("{group}:{artifact}"),
                version,
                "libraryDependencies",
                tokens[j].range.start..tokens[j + 4].range.end,
                false,
            )?;
        }
    }
    Ok(out)
}
fn ruby_manifest(kind: &str, text: &str) -> Result<Manifest, String> {
    let tokens = tokens(
        text,
        Some(tree_sitter_ruby::LANGUAGE.into()),
        "Ruby dependency manifest",
    )?;
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    let (mut ambiguous_name, mut ambiguous_version) = (false, false);
    for i in 0..tokens.len() {
        if kind == "podspec" && i > 0 && word(&tokens, i - 1, ".") && word(&tokens, i + 1, "=") {
            if let Some(value) = standalone_string(&tokens, i + 2) {
                if word(&tokens, i, "name") {
                    unique_identity(&mut out.name, value, &mut ambiguous_name);
                }
                if word(&tokens, i, "version") {
                    unique_identity(&mut out.version, value, &mut ambiguous_version);
                }
            }
        }
        let command = if kind == "Gemfile" {
            "gem"
        } else if kind == "Podfile" {
            "pod"
        } else {
            "dependency"
        };
        if word(&tokens, i, command) {
            let first = if word(&tokens, i + 1, "(") {
                i + 2
            } else {
                i + 1
            };
            if let Some(name) = standalone_string(&tokens, first) {
                let version = if word(&tokens, first + 1, ",") {
                    standalone_string(&tokens, first + 2).unwrap_or("")
                } else {
                    ""
                };
                let end = tokens
                    .get(first + 2)
                    .filter(|_| !version.is_empty())
                    .map_or(tokens[first].range.end, |t| t.range.end);
                out.dependency(name, version, command, tokens[i].range.start..end, false)?;
            }
        }
        if kind == "Podfile" && word(&tokens, i, "target") {
            let first = if word(&tokens, i + 1, "(") {
                i + 2
            } else {
                i + 1
            };
            if let Some(name) = standalone_string(&tokens, first) {
                unique_identity(&mut out.name, name, &mut ambiguous_name);
            }
        }
    }
    Ok(out)
}
fn ruby_lock(kind: &str, text: &str) -> Result<Manifest, String> {
    if kind == "Podfile.lock" {
        return yaml_manifest("stack.yaml.lock", text);
    }
    let mut out = Manifest::default();
    let (mut specs, mut offset) = (false, 0);
    for raw in text.split_inclusive('\n') {
        let range = offset..offset + raw.len();
        offset += raw.len();
        let line = raw.trim();
        if line == "specs:" {
            specs = true;
            continue;
        }
        if !raw.starts_with(' ') && !line.is_empty() {
            specs = false;
        }
        if specs && raw.starts_with("    ") && !raw.starts_with("     ") {
            if let Some((name, version)) = line.split_once(" (") {
                if let Some(version) = version.strip_suffix(')') {
                    out.dependency(name, version, "locked", range, false)?;
                } else {
                    return Err("unterminated Gemfile.lock version".into());
                }
            }
        }
    }
    Ok(out)
}
fn zig_zon(text: &str) -> Result<Manifest, String> {
    // ZON is an expression, while the grammar entry point is a compilation unit.
    parse_tree(
        &format!("const atlas_manifest = {text};"),
        tree_sitter_zig::LANGUAGE.into(),
        "Zig package manifest",
    )?;
    let tokens = tokens(text, None, "Zig package manifest")?;
    let mut out = Manifest::default();
    if !word(&tokens, 0, ".") || !word(&tokens, 1, "{") {
        return Err("expected Zig package .{ ... } object".into());
    }
    let end = tokens[1].mate.ok_or("unterminated Zig package object")?;
    let fields = 2..end;
    if let Some(token) = field(&tokens, fields.clone(), "name", "=") {
        if token.literal && token.static_value {
            out.name = token.value.clone();
        } else if token.value == "." {
            if let Some(index) = tokens
                .iter()
                .position(|candidate| candidate.range.start == token.range.start)
            {
                if let Some(name) = tokens.get(index + 1).filter(|t| !t.literal) {
                    out.name = name.value.clone();
                }
            }
        } else {
            out.dynamic = true;
        }
    }
    out.version = token_string(field(&tokens, fields.clone(), "version", "="))
        .unwrap_or("")
        .into();
    for i in fields {
        if word(&tokens, i, "dependencies")
            && word(&tokens, i + 1, "=")
            && word(&tokens, i + 2, ".")
            && word(&tokens, i + 3, "{")
        {
            let close = tokens[i + 3].mate.unwrap_or(i + 3);
            let depth = tokens[i + 3].depth + 1;
            for j in i + 4..close {
                if tokens[j].depth != depth || !word(&tokens, j, ".") {
                    continue;
                }
                let Some(name) = tokens.get(j + 1).filter(|t| !t.literal) else {
                    continue;
                };
                if !word(&tokens, j + 2, "=")
                    || !word(&tokens, j + 3, ".")
                    || !word(&tokens, j + 4, "{")
                {
                    continue;
                }
                let last = tokens[j + 4].mate.unwrap_or(j + 4);
                let inner = j + 5..last;
                // A download URL/hash is not a declared semantic version.
                let path = token_string(field(&tokens, inner, "path", "="));
                if let Some(path) = path {
                    out.dependency(
                        &format!("{}/build.zig.zon", path.trim_end_matches('/')),
                        "",
                        "path",
                        tokens[j].range.start..tokens[last].range.end,
                        true,
                    )?;
                } else {
                    out.dependency(
                        &name.value,
                        "",
                        "dependencies",
                        tokens[j].range.start..tokens[last].range.end,
                        false,
                    )?;
                }
            }
        }
    }
    Ok(out)
}
fn zig_build(text: &str) -> Result<Manifest, String> {
    let tokens = tokens(
        text,
        Some(tree_sitter_zig::LANGUAGE.into()),
        "Zig build manifest",
    )?;
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    for i in 1..tokens.len() {
        if word(&tokens, i - 1, ".")
            && (word(&tokens, i, "dependency") || word(&tokens, i, "lazyDependency"))
            && word(&tokens, i + 1, "(")
        {
            if let Some(name) = string(&tokens, i + 2) {
                out.dependency(
                    name,
                    "",
                    "build-dependency",
                    tokens[i].range.start..tokens[i + 2].range.end,
                    false,
                )?;
            }
        }
    }
    Ok(out)
}
fn odin(text: &str) -> Result<Manifest, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if !value.is_object() {
        return Err("expected OLS configuration object".into());
    }
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    if let Some(collections) = value.get("collections") {
        for collection in collections
            .as_array()
            .ok_or("OLS collections must be an array")?
        {
            if let Some(name) = collection.get("name").and_then(serde_json::Value::as_str) {
                out.dependency(name, "", "ols-collection", 0..text.len(), false)?;
            }
        }
    }
    Ok(out)
}
fn cabal(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest::default();
    let mut dependencies: Option<(usize, String, Range<usize>)> = None;
    let mut offset = 0;
    for raw in text.split_inclusive('\n').chain(std::iter::once("")) {
        let range = offset..offset + raw.len();
        offset += raw.len();
        let line = raw.split("--").next().unwrap_or(raw).trim();
        let indent = raw.len() - raw.trim_start().len();
        let field = line.split_once(':');
        if dependencies.as_ref().is_some_and(|(level, _, _)| {
            raw.is_empty() || (!line.is_empty() && (indent <= *level || field.is_some()))
        }) {
            let (_, value, range) = dependencies.take().unwrap();
            cabal_dependencies(&mut out, &value, range)?;
        }
        if line.is_empty() {
            continue;
        }
        if let Some((key, value)) = field {
            let value = value.trim();
            match key.trim() {
                "name" if indent == 0 => {
                    if value.is_empty() {
                        return Err("Cabal name is empty".into());
                    }
                    out.name = value.into();
                }
                "version" if indent == 0 => out.version = value.into(),
                "build-depends" | "setup-depends" | "build-tool-depends" => {
                    dependencies = Some((indent, value.into(), range))
                }
                _ => {}
            }
        } else if let Some((_, value, span)) = &mut dependencies {
            value.push(' ');
            value.push_str(line);
            span.end = range.end;
        } else if line.starts_with("if ") || line == "else" || line.starts_with("common ") {
            out.dynamic = true;
        }
    }
    if out.name.is_empty() || out.version.is_empty() {
        return Err("Cabal package requires literal name and version fields".into());
    }
    if !out
        .version
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Cabal version must contain numeric components".into());
    }
    Ok(out)
}
fn cabal_dependencies(out: &mut Manifest, value: &str, range: Range<usize>) -> Result<(), String> {
    for item in value.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let end = item
            .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '-' | '_' | ':' | '.'))
            .unwrap_or(item.len());
        if end == 0 {
            out.dynamic = true;
            continue;
        }
        out.dependency(
            &item[..end],
            item[end..].trim(),
            "build-depends",
            range.clone(),
            false,
        )?;
    }
    Ok(())
}
fn cabal_project(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let range = offset..offset + raw.len();
        offset += raw.len();
        let line = raw.split("--").next().unwrap_or(raw).trim();
        if let Some(value) = line.strip_prefix("packages:") {
            for path in value.split_whitespace() {
                if !path.contains(['*', '?', '{']) {
                    out.dependency(path, "", "packages", range.clone(), true)?;
                }
            }
        }
        if let Some(value) = line.strip_prefix("constraints:") {
            cabal_dependencies(&mut out, value, range)?;
        }
    }
    Ok(out)
}
fn pbx_version(tokens: &[Token], text: &str, index: usize) -> Option<String> {
    if !word(tokens, index + 1, "=") {
        return None;
    }
    let start = tokens.get(index + 2)?;
    let end = (index + 2..tokens.len())
        .find(|i| tokens[*i].depth == start.depth && word(tokens, *i, ";"))?;
    let raw = text.get(start.range.start..tokens[end].range.start)?.trim();
    simple_string(raw).or_else(|| {
        (!raw.is_empty()
            && raw
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
        .then(|| raw.into())
    })
}

fn pbx(path: &str, text: &str) -> Result<Manifest, String> {
    let tokens = tokens(text, None, "Xcode project")?;
    if !word(&tokens, 0, "{") {
        return Err("expected OpenStep project object".into());
    }
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    out.name = path
        .split('/')
        .find(|piece| piece.ends_with(".xcodeproj"))
        .unwrap_or("")
        .trim_end_matches(".xcodeproj")
        .into();
    let mut version_ambiguous = false;
    for i in 0..tokens.len() {
        if word(&tokens, i, "MARKETING_VERSION") && word(&tokens, i + 1, "=") {
            if let Some(value) = pbx_version(&tokens, text, i) {
                unique_identity(&mut out.version, &value, &mut version_ambiguous);
            }
        }
        if !word(&tokens, i, "{") {
            continue;
        }
        let end = tokens[i].mate.unwrap_or(i);
        let range = i + 1..end;
        let isa = field(&tokens, range.clone(), "isa", "=").map(|t| t.value.as_str());
        if isa == Some("XCRemoteSwiftPackageReference") {
            if let Some(url) =
                field(&tokens, range.clone(), "repositoryURL", "=").filter(|t| t.static_value)
            {
                let version = (range.start..range.end)
                    .find(|j| word(&tokens, *j, "minimumVersion") || word(&tokens, *j, "version"))
                    .and_then(|j| pbx_version(&tokens, text, j))
                    .unwrap_or_default();
                out.dependency(
                    &url_name(&url.value),
                    &version,
                    "swift-package-reference",
                    tokens[i].range.start..tokens[end].range.end,
                    false,
                )?;
            }
        }
    }
    Ok(out)
}
fn cartfile(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let range = offset..offset + raw.len();
        offset += raw.len();
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts = tokens(line, None, "Cartfile")?;
        if parts
            .first()
            .is_some_and(|t| matches!(t.value.as_str(), "github" | "git" | "binary"))
        {
            if let Some(name) = string(&parts, 1) {
                let version = parts
                    .get(2..)
                    .unwrap_or(&[])
                    .iter()
                    .map(|t| t.value.clone())
                    .collect::<Vec<_>>()
                    .join(" ");
                out.dependency(&url_name(name), &version, "carthage", range, false)?;
            }
        }
    }
    Ok(out)
}
