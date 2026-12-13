use openidea_plugin_treedeep_atlas::{
    analysis::analyze,
    model::{AnalysisConfig, Graph, GraphNode, InputFile, ProjectInput, SourceAnchor},
};

fn project(files: &[(&str, &str)]) -> ProjectInput {
    let mut inputs = vec![InputFile {
        path: "package.json".into(),
        text: r#"{"name":"style-fixture","version":"1.0.0"}"#.into(),
        unsaved: false,
    }];
    inputs.extend(files.iter().map(|(path, text)| InputFile {
        path: (*path).into(),
        text: (*text).into(),
        unsaved: false,
    }));
    ProjectInput {
        root: "/workspace/style-fixture".into(),
        project_id: "style-project".into(),
        files: inputs,
        config: AnalysisConfig::default(),
        ..Default::default()
    }
}
fn node<'a>(graph: &'a Graph, kind: &str, name: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|node| node.kind == kind && node.name == name)
        .unwrap_or_else(|| {
            panic!(
                "missing {kind} {name}: {:?}",
                graph
                    .nodes
                    .iter()
                    .map(|n| (&n.kind, &n.name))
                    .collect::<Vec<_>>()
            )
        })
}
fn imports(graph: &Graph) -> Vec<(String, String)> {
    graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "imports")
        .filter_map(|edge| {
            let from = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.from)?
                .source
                .as_ref()?
                .path
                .clone();
            let to = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.to)?
                .source
                .as_ref()?
                .path
                .clone();
            Some((from, to))
        })
        .collect()
}
fn byte_offset(text: &str, line: u32, character: u32) -> usize {
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n').nth(line as usize - 1).unwrap().0 + 1
    };
    let mut units = 0;
    for (offset, ch) in text[start..].char_indices() {
        if units == character {
            return start + offset;
        }
        units += ch.len_utf16() as u32;
    }
    assert_eq!(units, character);
    text.len()
}
fn exact_anchor(anchor: &SourceAnchor, text: &str) {
    let start = byte_offset(text, anchor.range.start.line, anchor.range.start.character);
    let end = byte_offset(text, anchor.range.end.line, anchor.range.end.character);
    assert_eq!(anchor.excerpt, text[start..end]);
}

#[test]
fn css_selectors_variables_imports_use_tokens_and_original_sources() {
    let text = "/* .fake { --fake: 0; } @import './missing.css'; */\n@import url(\"./base.css\");\n.按钮:hover, :is(.a, .b) { --accent: red; content: \".fake{} @import 'bad.css';\"; }";
    let graph = analyze(&project(&[
        ("src/main.css", text),
        ("src/base.css", ":root { --base: 1 }"),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let selector = node(&graph, "selector", ".按钮:hover, :is(.a, .b)");
    let variable = node(&graph, "style-variable", "--accent");
    assert_eq!(variable.parent_id.as_deref(), Some(selector.id.as_str()));
    assert!(imports(&graph).contains(&("src/main.css".into(), "src/base.css".into())));
    assert!(
        !graph
            .nodes
            .iter()
            .any(|node| node.name.contains("fake") || node.name.contains("missing"))
    );
    for anchor in graph
        .nodes
        .iter()
        .filter_map(|node| node.source.as_ref())
        .chain(graph.edges.iter().filter_map(|edge| edge.source.as_ref()))
        .filter(|source| source.path == "src/main.css")
    {
        exact_anchor(anchor, text);
    }
}

#[test]
fn nested_css_keeps_hierarchy_without_parsing_custom_property_values_as_rules() {
    let graph = analyze(&project(&[(
        "main.css",
        "@media (width > 10px) { .card { --theme: { fake: x }; &:hover { --color: blue; } } }",
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let card = node(&graph, "selector", ".card");
    let hover = node(&graph, "selector", "&:hover");
    assert_eq!(hover.parent_id.as_deref(), Some(card.id.as_str()));
    assert_eq!(
        node(&graph, "style-variable", "--color")
            .parent_id
            .as_deref(),
        Some(hover.id.as_str())
    );
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|node| node.kind == "selector")
            .count(),
        2
    );
}

#[test]
fn preprocessors_resolve_literal_imports_and_partials_without_claiming_css_structure() {
    let source = "// @use 'missing'\n@use 'tokens' as *\n@forward './theme'\n@import (reference) './vendor.less';\n$x: red;\n.card { color: $x; }";
    let graph = analyze(&project(&[
        ("styles/main.scss", source),
        ("styles/_tokens.scss", "$space: 4px"),
        ("styles/_theme.scss", "$accent: green"),
        ("styles/vendor.less", "@accent: blue"),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let links = imports(&graph);
    for target in [
        "styles/_tokens.scss",
        "styles/_theme.scss",
        "styles/vendor.less",
    ] {
        assert!(
            links.contains(&("styles/main.scss".into(), target.into())),
            "{links:?}"
        );
    }
    assert!(
        !graph
            .nodes
            .iter()
            .any(|node| matches!(node.kind.as_str(), "selector" | "style-variable"))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|value| value.contains("style-preprocessor-dependencies-only"))
    );
}

#[test]
fn sass_and_stylus_imports_work_without_semicolons_and_comments_do_not_create_edges() {
    for (path, target, directive) in [
        ("styles/main.sass", "styles/_theme.sass", "@use 'theme'"),
        ("styles/main.styl", "styles/_theme.styl", "@require 'theme'"),
        (
            "styles/main.stylus",
            "styles/_theme.stylus",
            "@import 'theme'",
        ),
    ] {
        let source = format!("// @import 'fake'\n{directive}\n.button\n  color red\n");
        let graph = analyze(&project(&[
            (path, &source),
            (target, "// source"),
            ("styles/_fake.sass", "// fake"),
        ]))
        .unwrap();
        assert!(
            graph.coverage.errors.is_empty(),
            "{path}: {:?}",
            graph.coverage.errors
        );
        assert!(
            imports(&graph).contains(&(path.into(), target.into())),
            "{path}: {:?}",
            imports(&graph)
        );
        assert!(
            !imports(&graph)
                .iter()
                .any(|(_, target)| target.contains("fake"))
        );
    }
}

#[test]
fn vue_embedded_css_ranges_point_to_the_original_unicode_sfc() {
    let source = "<template><div>你好 💡</div></template>\n<style>\n@import './base.css';\n.卡片 { --色: #fff; }\n</style>";
    let graph = analyze(&project(&[
        ("src/App.vue", source),
        ("src/base.css", "body { color: black }"),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let selector = node(&graph, "selector", ".卡片");
    let variable = node(&graph, "style-variable", "--色");
    assert_eq!(selector.source.as_ref().unwrap().path, "src/App.vue");
    assert_eq!(variable.parent_id.as_deref(), Some(selector.id.as_str()));
    assert!(imports(&graph).contains(&("src/App.vue".into(), "src/base.css".into())));
    for anchor in graph
        .nodes
        .iter()
        .filter_map(|node| node.source.as_ref())
        .chain(graph.edges.iter().filter_map(|edge| edge.source.as_ref()))
        .filter(|anchor| anchor.path == "src/App.vue")
    {
        exact_anchor(anchor, source);
    }
}

#[test]
fn malformed_css_is_reported_while_valid_prefix_and_dependency_evidence_remain() {
    let graph = analyze(&project(&[("style.css", ".valid { --color: red; }\n}")])).unwrap();
    node(&graph, "selector", ".valid");
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|value| value.contains("style-parse"))
    );
}

#[test]
fn stylesheet_budget_stops_with_valid_parent_references() {
    let source = (0..100)
        .map(|i| format!(".s{i} {{ --x: {i}; }}"))
        .collect::<String>();
    let mut input = project(&[("style.css", &source)]);
    input.config.max_nodes = 10;
    let graph = analyze(&input).unwrap();
    assert!(graph.coverage.truncated);
    assert!(graph.nodes.len() <= 10);
    for value in &graph.nodes {
        if let Some(parent) = &value.parent_id {
            assert!(
                graph.nodes.iter().any(|node| &node.id == parent),
                "dangling parent {parent}"
            );
        }
    }
}
