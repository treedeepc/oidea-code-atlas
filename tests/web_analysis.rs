use openidea_plugin_treedeep_atlas::{analysis, language, model::*};

#[test]
fn requested_frontend_scope_reports_rejected_input_instead_of_an_unrelated_graph() {
    let oversized = " ".repeat(2048);
    for path in [
        "src/App.tsx",
        "src/App.vue",
        "src/index.html",
        "src/site.css",
        "src/site.scss",
    ] {
        let mut input = project(&[
            ("other.js", "export function unrelated() {}"),
            (path, &oversized),
        ]);
        input.config.max_file_bytes = 1024;
        let partial = analysis::analyze(&input).unwrap();
        assert!(
            partial
                .coverage
                .budget_exceeded
                .iter()
                .any(|item| item.code == "maxFileBytes")
        );
        let file_error = analysis::analyze_file(&input, path).unwrap_err();
        assert!(file_error.starts_with("file-focus-limit:"), "{file_error}");
        assert!(
            file_error.contains("maxFileBytes=1024; observed>=2048"),
            "{file_error}"
        );
        let scope_error = analysis::analyze_directory(&input, "src").unwrap_err();
        assert!(
            scope_error.starts_with("scope-focus-limit:"),
            "{scope_error}"
        );
        assert!(
            scope_error.contains("maxFileBytes=1024; observed>=2048"),
            "{scope_error}"
        );
    }
}

fn project(files: &[(&str, &str)]) -> ProjectInput {
    ProjectInput {
        root: "/frontend".into(),
        project_id: "frontend".into(),
        files: files
            .iter()
            .map(|(path, text)| InputFile {
                path: (*path).into(),
                text: (*text).into(),
                unsaved: false,
            })
            .collect(),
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
                "missing {kind} {name}; nodes={:?}; errors={:?}",
                graph
                    .nodes
                    .iter()
                    .map(|n| (&n.kind, &n.name))
                    .collect::<Vec<_>>(),
                graph.coverage.errors
            )
        })
}
fn imports(graph: &Graph, from: &str, to: &str) -> bool {
    graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "imports")
        .any(|edge| {
            let a = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.from)
                .and_then(|node| node.source.as_ref());
            let b = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.to)
                .and_then(|node| node.source.as_ref());
            a.is_some_and(|source| source.path == from) && b.is_some_and(|source| source.path == to)
        })
}

#[test]
fn vue_setup_typescript_templates_and_styles_keep_original_anchors() {
    let vue = "<template><main>你好🌍<user-card /></main></template>\r\n<script setup lang=\"ts\">\r\nimport UserCard from './UserCard.vue';\r\ninterface Props { title: string }\r\nfunction greet(value: Props) { return value.title; }\r\n</script>\r\n<style scoped>\r\n.page { --accent: blue; color: var(--accent); }\r\n</style>";
    let graph = analysis::analyze(&project(&[
        (
            "package.json",
            r#"{"name":"vue-app","dependencies":{"vue":"^3"}}"#,
        ),
        ("src/App.vue", vue),
        (
            "src/UserCard.vue",
            "<template><article>Card</article></template>",
        ),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let app = node(&graph, "component", "App");
    let card = node(&graph, "component", "UserCard");
    assert!(graph.edges.iter().any(|edge| edge.from == app.id
        && edge.to == card.id
        && edge.kind == "renders"
        && edge.confidence == "candidate"));
    let greet = node(&graph, "function", "greet");
    let source = greet.source.as_ref().unwrap();
    assert_eq!(source.path, "src/App.vue");
    assert_eq!(source.range.start.line, 4);
    assert!(
        source.excerpt.contains("function greet"),
        "{}",
        source.excerpt
    );
    assert_eq!(source.content_hash, content_hash(vue));
    node(&graph, "interface", "Props");
    node(&graph, "selector", ".page");
    node(&graph, "style-variable", "--accent");
}

#[test]
fn html_links_and_raw_script_text_do_not_invent_markup() {
    let html = r#"<!doctype html><html><head><link rel="stylesheet" href="/styles/site.css?v=1"></head><body><div id="app"></div><script type="module" src="./src/main.js?raw"></script><script>const fake = "<Ghost />";</script></body></html>"#;
    let graph = analysis::analyze(&project(&[
        ("index.html", html),
        ("src/main.js", "export function main() { return 1; }"),
        (
            "styles/site.css",
            r#"@import "./base.css"; .page:hover { color: blue; }"#,
        ),
        ("styles/base.css", ":root { --accent: blue; }"),
    ]))
    .unwrap();
    assert!(imports(&graph, "index.html", "src/main.js"));
    assert!(imports(&graph, "index.html", "styles/site.css"));
    assert!(imports(&graph, "styles/site.css", "styles/base.css"));
    assert!(
        !graph
            .nodes
            .iter()
            .any(|node| node.kind == "element" && node.name.to_lowercase().contains("ghost"))
    );
    node(&graph, "element", "div#app");
    node(&graph, "selector", ".page:hover");
}

#[test]
fn vue_script_strings_do_not_produce_template_component_edges() {
    let graph=analysis::analyze(&project(&[
        ("App.vue",r#"<template><div>Plain</div></template><script setup>import Hidden from './Hidden.vue'; const text = '<Hidden />';</script>"#),
        ("Hidden.vue","<template><aside /></template>")
    ])).unwrap();
    let hidden = node(&graph, "component", "Hidden");
    assert!(
        !graph
            .edges
            .iter()
            .any(|edge| edge.kind == "renders" && edge.to == hidden.id)
    );
}

#[test]
fn vue_inline_preprocessor_dependencies_resolve_with_real_source_ranges() {
    let graph = analysis::analyze(&project(&[
        (
            "src/App.vue",
            r#"<template><div /></template><style lang="scss">@use "./theme.scss";</style>"#,
        ),
        ("src/theme.scss", r#"@forward "./colors";"#),
        ("src/_colors.scss", "$accent: blue;"),
    ]))
    .unwrap();
    assert!(imports(&graph, "src/App.vue", "src/theme.scss"));
    assert!(imports(&graph, "src/theme.scss", "src/_colors.scss"));
    let dependency = graph
        .edges
        .iter()
        .find(|edge| {
            edge.kind == "imports"
                && edge
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == "src/App.vue")
        })
        .unwrap();
    let source = dependency.source.as_ref().unwrap();
    assert!(source.range.start.character > 30);
    assert!(source.excerpt.contains("./theme.scss"));
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|item| item.starts_with("style-preprocessor-dependencies-only:"))
    );
}

#[test]
fn focus_and_exclusions_work_for_frontend_source_types() {
    let mut input = project(&[
        ("src/App.vue", "<template><main /></template>"),
        ("styles/site.css", ".main { color: red; }"),
        ("node_modules/ignored/index.js", "export const ignored=1;"),
    ]);
    input.files[0].unsaved = true;
    let graph = analysis::analyze_demand_file(&input, "src/App.vue").unwrap();
    assert!(graph.nodes.iter().any(|node| {
        node.source
            .as_ref()
            .is_some_and(|source| source.path == "src/App.vue" && source.unsaved)
    }));
    assert!(!graph.nodes.iter().any(|node| {
        node.source
            .as_ref()
            .is_some_and(|source| source.path.starts_with("node_modules/"))
    }));
    let style = analysis::analyze_directory(&input, "styles").unwrap();
    node(&style, "selector", ".main");
    assert!(analysis::analyze_file(&input, "../../outside.vue").is_err());
}

#[test]
fn every_frontend_extension_is_admitted_and_classified_consistently() {
    for path in [
        "App.vue",
        "index.html",
        "index.htm",
        "site.css",
        "theme.scss",
        "theme.sass",
        "theme.less",
        "theme.styl",
        "theme.stylus",
        "main.ts",
        "main.tsx",
        "main.js",
        "main.jsx",
        "main.mts",
        "main.cts",
        "main.mjs",
        "main.cjs",
        "lib.rs",
    ] {
        assert!(language::is_source_path(path), "{path}");
        assert!(language::is_analysis_input(path), "{path}");
        assert!(language::language_id(path).is_some(), "{path}");
    }
    assert!(!language::is_source_path("image.png"));
    assert!(!language::is_script_path("App.vue"));
    assert!(language::is_script_container_path("App.vue"));
    assert!(!language::is_script_container_path("index.html"));
}

#[test]
fn markup_limits_are_explicit_and_do_not_create_dangling_edges() {
    let source = format!("<template>{}</template>", "<div><span /></div>".repeat(50));
    let mut input = project(&[("App.vue", &source)]);
    input.config.max_nodes = 20;
    let graph = analysis::analyze(&input).unwrap();
    assert!(graph.nodes.len() <= 20);
    assert!(graph.coverage.truncated);
    let ids: std::collections::BTreeSet<_> = graph.nodes.iter().map(|node| &node.id).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|edge| ids.contains(&edge.from) && ids.contains(&edge.to))
    );
}
