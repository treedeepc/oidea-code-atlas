//! Static HTML / Vue structure and stylesheet dependencies. No template or stylesheet execution.
mod markup;
mod style;

use super::{
    Engine, Focus,
    script::ScriptAnalysis,
    source::{SourceFile, directory, relative_path},
};
use crate::{language, model::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

const MAX_MARKUP_ITEMS: usize = 20_000;

fn parse_markup(path: &str, text: &str, max_items: usize) -> markup::Markup {
    if language::is_script_container_path(path) {
        markup::parse_vue(text, max_items)
    } else {
        markup::parse(text, max_items)
    }
}

/// Keep every AST byte offset tied to the original .vue file, including non-ASCII text before script.
pub(super) fn script_source(path: &str, text: &str) -> Option<(String, String)> {
    if !language::is_script_container_path(path) {
        return None;
    }
    let parsed = parse_markup(path, text, MAX_MARKUP_ITEMS);
    let mut output: Vec<u8> = text
        .bytes()
        .map(|byte| {
            if matches!(byte, b'\r' | b'\n') {
                byte
            } else {
                b' '
            }
        })
        .collect();
    let mut found = false;
    let mut typescript = false;
    let mut jsx = false;
    for element in parsed
        .elements
        .iter()
        .filter(|element| element.parent.is_none() && element.name == "script")
    {
        if element.attributes.contains_key("src") {
            continue;
        }
        let lang = element
            .attributes
            .get("lang")
            .map(String::as_str)
            .unwrap_or("js");
        if !matches!(
            lang,
            "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx"
        ) {
            continue;
        }
        let Some(range) = &element.body else {
            continue;
        };
        typescript |= matches!(lang, "ts" | "typescript" | "tsx");
        jsx |= matches!(lang, "tsx" | "jsx");
        output[range.clone()].copy_from_slice(&text.as_bytes()[range.clone()]);
        found = true;
    }
    if !found {
        return None;
    }
    let extension = match (typescript, jsx) {
        (true, true) => "tsx",
        (true, false) => "ts",
        (false, true) => "jsx",
        (false, false) => "js",
    };
    Some((
        format!("{path}.{extension}"),
        String::from_utf8(output).expect("masked source is UTF-8"),
    ))
}

/// Static tag candidates; binding resolution is delegated to the script AST's module resolver.
pub(super) fn component_references(path: &str, text: &str) -> Vec<(String, Range<usize>)> {
    if !language::is_script_container_path(path) {
        return Vec::new();
    }
    let parsed = parse_markup(path, text, MAX_MARKUP_ITEMS);
    let templates: Vec<_> = parsed
        .elements
        .iter()
        .filter(|element| element.parent.is_none() && element.name == "template")
        .filter_map(|element| element.body.clone())
        .collect();
    parsed
        .elements
        .iter()
        .filter(|element| {
            templates.iter().any(|body| {
                body.start <= element.open_range.start && element.open_range.end <= body.end
            }) && (!markup::is_builtin(&element.name)
                || element.raw_name.chars().any(char::is_uppercase))
        })
        .take(4096)
        .map(|element| (element.raw_name.clone(), element.open_range.clone()))
        .collect()
}

fn element_dependencies(element: &markup::Element) -> Vec<(String, Range<usize>)> {
    let key = match element.name.as_str() {
        "script" | "style" | "template" => Some("src"),
        "link"
            if element.attributes.get("rel").is_some_and(|value| {
                value
                    .split_whitespace()
                    .any(|part| matches!(part, "stylesheet" | "modulepreload"))
            }) =>
        {
            Some("href")
        }
        _ => None,
    };
    key.and_then(|key| element.attributes.get(key))
        .filter(|value| !value.trim().is_empty())
        .map(|value| vec![(value.clone(), element.open_range.clone())])
        .unwrap_or_default()
}

fn style_path(path: &str, element: &markup::Element) -> Option<String> {
    let lang = element
        .attributes
        .get("lang")
        .map(String::as_str)
        .unwrap_or("css");
    let extension = match lang {
        "css" | "scss" | "sass" | "less" => lang,
        "styl" | "stylus" => "styl",
        _ => return None,
    };
    Some(format!("{path}.{extension}"))
}

fn element_resolution_path(path: &str, element: &markup::Element) -> String {
    match element.name.as_str() {
        "style" => style_path(path, element).unwrap_or_else(|| path.into()),
        "script" if language::is_script_container_path(path) => {
            let lang = element
                .attributes
                .get("lang")
                .map(String::as_str)
                .unwrap_or("js");
            let extension = match lang {
                "ts" | "typescript" => "ts",
                "tsx" => "tsx",
                "jsx" => "jsx",
                _ => "js",
            };
            format!("{path}.{extension}")
        }
        "template" if language::is_script_container_path(path) => format!("{path}.html"),
        _ => path.into(),
    }
}

pub(super) fn dependencies(path: &str, text: &str) -> Vec<super::SourceDependency> {
    if language::is_style_path(path) {
        return style::parse(path, text, 0, 1024)
            .dependencies
            .into_iter()
            .take(128)
            .map(|item| super::SourceDependency {
                specifier: item.specifier,
                resolution_path: path.into(),
            })
            .collect();
    }
    if !language::is_markup_path(path) {
        return Vec::new();
    }
    let parsed = parse_markup(path, text, MAX_MARKUP_ITEMS);
    let mut dependencies = Vec::new();
    for element in parsed.elements {
        let resolution_path = element_resolution_path(path, &element);
        dependencies.extend(element_dependencies(&element).into_iter().map(|item| {
            super::SourceDependency {
                specifier: item.0,
                resolution_path: resolution_path.clone(),
            }
        }));
        if element.name == "style"
            && !element.attributes.contains_key("src")
            && let (Some(body), Some(style_path)) = (&element.body, style_path(path, &element))
        {
            dependencies.extend(
                style::parse(&style_path, &text[body.clone()], body.start, 1024)
                    .dependencies
                    .into_iter()
                    .map(|item| super::SourceDependency {
                        specifier: item.specifier,
                        resolution_path: style_path.clone(),
                    }),
            );
        }
        if dependencies.len() >= 128 {
            break;
        }
    }
    dependencies.truncate(128);
    dependencies
}

pub(super) fn resolve_asset_path(
    importer: &str,
    specifier: &str,
    known: &BTreeSet<String>,
) -> Option<String> {
    if specifier.contains(['\0', '\\', ':']) || specifier.starts_with("//") {
        return None;
    }
    let value = specifier.split(['?', '#']).next()?.trim();
    if value.is_empty() {
        return None;
    }
    // Bare ECMAScript specifiers stay package imports. HTML and stylesheet URLs are relative.
    if !language::is_markup_path(importer)
        && !language::is_style_path(importer)
        && !value.starts_with('.')
        && !value.starts_with('/')
    {
        return None;
    }
    let candidate = if let Some(rooted) = value.strip_prefix('/') {
        relative_path(rooted)?
    } else {
        let dir = directory(importer);
        relative_path(&if dir.is_empty() {
            value.into()
        } else {
            format!("{dir}/{value}")
        })?
    };
    if known.contains(&candidate) {
        return Some(candidate);
    }
    if !language::is_style_path(importer) {
        return None;
    }
    super::script::style_path_candidates(&candidate, importer)
        .into_iter()
        .find(|candidate| known.contains(candidate))
}

struct WebContext<'a> {
    file: &'a SourceFile,
    package: &'a PackageIdentity,
    known: &'a BTreeSet<String>,
    configs: &'a [(String, String)],
    files: &'a BTreeMap<String, String>,
}

impl WebContext<'_> {
    fn dependency(
        &self,
        engine: &mut Engine<'_>,
        owner: &str,
        resolution_path: &str,
        specifier: &str,
        range: Range<usize>,
    ) {
        let target =
            super::resolve_source_path(resolution_path, specifier, self.known, self.configs)
                .and_then(|path| self.files.get(&path).cloned());
        if let Some(to) = target {
            engine.add_edge(GraphEdge {
                from: owner.into(),
                to,
                kind: "imports".into(),
                confidence: "candidate".into(),
                evidence: format!(
                    "static source dependency {specifier:?}; no bundler or stylesheet execution"
                ),
                source: Some(engine.relation_anchor(
                    self.file,
                    self.package,
                    owner,
                    "imports",
                    range,
                )),
                ..Default::default()
            });
        } else if !specifier.contains(':')
            && !specifier.starts_with("//")
            && !specifier.starts_with('#')
        {
            engine.limitation("web-dependency-unresolved: some local script/style references are outside the supplied files or require dynamic/preprocessor/bundler resolution");
        }
    }

    fn styles(&self, engine: &mut Engine<'_>, owner: &str, path: &str, text: &str, offset: usize) {
        let remaining = engine
            .input
            .config
            .max_nodes
            .saturating_sub(engine.graph.nodes.len())
            .min(MAX_MARKUP_ITEMS);
        let parsed = style::parse(path, text, offset, remaining);
        let mut ids: Vec<Option<String>> = Vec::new();
        for symbol in parsed.symbols {
            let parent = symbol
                .parent
                .and_then(|index| ids.get(index).and_then(Clone::clone))
                .unwrap_or_else(|| owner.into());
            let id = stable_id(
                "style-symbol",
                &format!(
                    "{}\0{}\0{}\0{}\0{}",
                    self.package.id, self.file.path, symbol.kind, symbol.name, symbol.range.start
                ),
            );
            let node = GraphNode {
                id,
                name: symbol.name.clone(),
                qualified_name: format!("{}::{}", self.file.path, symbol.name),
                kind: symbol.kind.into(),
                parent_id: Some(parent),
                package_id: self.package.id.clone(),
                source: Some(engine.anchor(
                    self.file,
                    self.package,
                    &symbol.name,
                    symbol.kind,
                    symbol.range,
                )),
                summary: symbol.summary,
                ..Default::default()
            };
            ids.push(engine.add_node(node));
        }
        for dependency in parsed.dependencies {
            self.dependency(engine, owner, path, &dependency.specifier, dependency.range);
        }
        for error in parsed.errors.into_iter().take(8) {
            engine
                .graph
                .coverage
                .errors
                .push(format!("style-parse: {}: {error}", self.file.path));
        }
        if parsed.limited {
            engine.graph.coverage.truncated = true;
            engine.limitation("web-syntax-limit: stylesheet structure/dependency extraction reached its bounded item or nesting limit");
        }
        if !path.ends_with(".css") {
            engine.limitation("style-preprocessor-dependencies-only: Sass/SCSS/Less/Stylus provide literal import/use/forward/require dependencies and source reading; variables, mixins, interpolation and compiled CSS are not evaluated");
        }
    }
}

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut result = ScriptAnalysis::default();
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| language::is_markup_path(path) || language::is_style_path(path))
        .cloned()
        .collect();
    paths.sort_by_key(|path| {
        (
            !focus.is_some_and(|selected| selected.contains(path)),
            path.clone(),
        )
    });
    let known = engine.files.keys().cloned().collect::<BTreeSet<_>>();
    let files: BTreeMap<String, String> = engine
        .graph
        .nodes
        .iter()
        .filter(|node| node.kind == "file")
        .filter_map(|node| {
            node.source
                .as_ref()
                .map(|source| (source.path.clone(), node.id.clone()))
        })
        .collect();
    let configs: Vec<_> = engine
        .files
        .values()
        .filter(|file| {
            matches!(
                file.path.rsplit('/').next(),
                Some("tsconfig.json" | "jsconfig.json")
            )
        })
        .map(|file| (file.path.clone(), file.text.clone()))
        .collect();
    for path in paths {
        if engine.is_batch_context(&path) {
            continue;
        }
        let file = engine.files[&path].clone();
        let Some(owner) = files.get(&path) else {
            continue;
        };
        let Some(package) = engine
            .graph
            .nodes
            .iter()
            .find(|node| &node.id == owner)
            .and_then(|node| node.source.as_ref())
            .map(|source| source.package.clone())
        else {
            continue;
        };
        let context = WebContext {
            file: &file,
            package: &package,
            known: &known,
            configs: &configs,
            files: &files,
        };
        if language::is_style_path(&path) {
            context.styles(engine, owner, &path, &file.text, 0);
        } else {
            let remaining = engine
                .input
                .config
                .max_nodes
                .saturating_sub(engine.graph.nodes.len())
                .min(MAX_MARKUP_ITEMS);
            let parsed = parse_markup(&path, &file.text, remaining);
            let mut ids: Vec<Option<String>> = Vec::new();
            for element in parsed.elements {
                let parent = element
                    .parent
                    .and_then(|index| ids.get(index).and_then(Clone::clone))
                    .unwrap_or_else(|| owner.clone());
                let id = stable_id(
                    "markup-element",
                    &format!(
                        "{}\0{}\0{}\0{}",
                        package.id, path, element.raw_name, element.open_range.start
                    ),
                );
                let label = element
                    .attributes
                    .get("id")
                    .map(|id| format!("{}#{id}", element.raw_name))
                    .unwrap_or_else(|| element.raw_name.clone());
                let node = GraphNode {
                    id, name: label.clone(), qualified_name: format!("{path}::{label}"),
                    kind: "element".into(), parent_id: Some(parent), package_id: package.id.clone(),
                    source: Some(engine.anchor(&file, &package, &label, "element", element.open_range.clone())),
                    signature: super::clip_text(&file.text[element.open_range.clone()], 2048),
                    summary: "Source markup element; no browser DOM repair or template-expression evaluation".into(),
                    ..Default::default()
                };
                let element_id = engine.add_node(node);
                let resolution_path = element_resolution_path(&path, &element);
                for (specifier, range) in element_dependencies(&element) {
                    context.dependency(engine, owner, &resolution_path, &specifier, range);
                }
                if element.name == "style" && !element.attributes.contains_key("src") {
                    if let (Some(body), Some(style_path)) =
                        (&element.body, style_path(&path, &element))
                    {
                        context.styles(
                            engine,
                            element_id.as_deref().unwrap_or(owner),
                            &style_path,
                            &file.text[body.clone()],
                            body.start,
                        );
                    } else if element.attributes.contains_key("lang") {
                        engine.limitation("style-language-unsupported: an inline style block uses a language outside CSS/Sass/SCSS/Less/Stylus");
                    }
                }
                if element.name == "script"
                    && language::is_script_container_path(&path)
                    && element.attributes.get("lang").is_some_and(|lang| {
                        !matches!(
                            lang.as_str(),
                            "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx"
                        )
                    })
                {
                    engine.limitation("vue-script-language-unsupported: only JavaScript and TypeScript script blocks are parsed");
                }
                ids.push(element_id);
            }
            for error in parsed.errors {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("markup-parse: {path}: {error}"));
            }
            if parsed.limited {
                engine.graph.coverage.truncated = true;
                engine.limitation(
                    "web-syntax-limit: markup extraction reached its bounded item or nesting limit",
                );
            }
            engine.limitation("markup-syntax-only: source element structure and literal script/style references; browser DOM normalization, Vue directives/expressions, dynamic components and template preprocessors are not evaluated");
        }
        engine.analyzed.insert(path);
    }
    if let Some(selected) = focus {
        result.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|node| {
                    node.source.as_ref().is_some_and(|source| {
                        selected.contains(&source.path)
                            && (language::is_markup_path(&source.path)
                                || language::is_style_path(&source.path))
                    })
                })
                .map(|node| node.id.clone()),
        );
        loop {
            let before = result.protected_nodes.len();
            for node in &engine.graph.nodes {
                if result.protected_nodes.contains(&node.id)
                    && let Some(parent) = &node.parent_id
                {
                    result.protected_nodes.insert(parent.clone());
                }
            }
            if before == result.protected_nodes.len() {
                break;
            }
        }
        result.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|edge| edge.kind == "contains" && result.protected_nodes.contains(&edge.to))
                .map(|edge| edge.id.clone()),
        );
    }
    Ok(result)
}
