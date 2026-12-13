//! 循环依赖与递归源码只形成有限图；遍历保护不能抹掉真实自环/互相引用。
use openidea_plugin::{
    Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, analysis, model::*};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn project(files: &[(&str, &str)]) -> ProjectInput {
    ProjectInput {
        root: "/analysis-cycles".into(),
        project_id: "analysis-cycles".into(),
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
fn checked(input: &ProjectInput) -> Graph {
    let graph = analysis::analyze(input).unwrap();
    let nodes: BTreeSet<_> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(nodes.len(), graph.nodes.len());
    let edges: BTreeSet<_> = graph.edges.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(edges.len(), graph.edges.len());
    assert!(
        graph
            .edges
            .iter()
            .all(|e| nodes.contains(e.from.as_str()) && nodes.contains(e.to.as_str()))
    );
    graph
}
fn symbol<'a>(graph: &'a Graph, name: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|n| n.name == name && n.kind == "function")
        .unwrap_or_else(|| panic!("missing function {name}"))
}
fn calls(graph: &Graph, from: &str, to: &str) -> bool {
    let from = &symbol(graph, from).id;
    let to = &symbol(graph, to).id;
    graph
        .edges
        .iter()
        .any(|e| &e.from == from && &e.to == to && e.kind == "calls")
}
fn relation_paths(graph: &Graph, from: &str, to: &str, kind: &str) -> bool {
    let path = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.source.as_ref())
            .map(|s| s.path.as_str())
    };
    graph
        .edges
        .iter()
        .any(|e| e.kind == kind && path(&e.from) == Some(from) && path(&e.to) == Some(to))
}

#[test]
fn rust_recursive_functions_keep_self_and_mutual_calls_without_expansion() {
    let graph = checked(&project(&[
        (
            "Cargo.toml",
            "[package]\nname=\"cycles\"\nversion=\"0.1.0\"\n",
        ),
        (
            "src/lib.rs",
            "pub fn left(){left();right();} pub fn right(){left();}",
        ),
    ]));
    assert!(calls(&graph, "left", "left"));
    assert!(calls(&graph, "left", "right"));
    assert!(calls(&graph, "right", "left"));
    assert_eq!(
        graph.nodes.iter().filter(|n| n.kind == "function").count(),
        2
    );
}

#[test]
fn rust_path_module_cycle_stops_at_the_repeated_file_and_keeps_normal_code() {
    let graph = checked(&project(&[
        (
            "Cargo.toml",
            "[package]\nname=\"cycles\"\nversion=\"0.1.0\"\n",
        ),
        (
            "src/lib.rs",
            "#[path=\"loop.rs\"] mod start; pub fn normal() {}",
        ),
        ("src/loop.rs", "#[path=\"lib.rs\"] mod back;"),
    ]));
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.contains("module-cycle: src/lib.rs")),
        "{:?}",
        graph.coverage
    );
    symbol(&graph, "normal");
    assert!(graph.nodes.len() < 20);
}

#[test]
fn rust_deep_inline_modules_are_rejected_before_recursive_ast_parsing() {
    let source = "mod nested {".repeat(130) + "fn deepest(){}" + &"}".repeat(130);
    let graph = checked(&project(&[
        (
            "Cargo.toml",
            "[package]\nname=\"cycles\"\nversion=\"0.1.0\"\n",
        ),
        ("src/lib.rs", &source),
    ]));
    assert!(graph.coverage.truncated);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|e| e.starts_with("syntax-depth-limit:")),
        "{:?}",
        graph.coverage
    );
    assert!(!graph.nodes.iter().any(|n| n.name == "deepest"));
}

#[test]
fn rust_depth_preflight_ignores_literal_and_comment_delimiters_and_accepts_shebang() {
    let brackets = "([{".repeat(200);
    let source = format!(
        "\u{feff}#!/usr/bin/env rustx\n// {brackets}\n/* {brackets} */\npub fn literal() {{ let raw = r###\"{brackets}\"###; let string = \"{brackets}\"; let character = '('; }}\n"
    );
    let graph = checked(&project(&[
        (
            "Cargo.toml",
            "[package]\nname=\"cycles\"\nversion=\"0.1.0\"\n",
        ),
        ("src/lib.rs", &source),
    ]));
    symbol(&graph, "literal");
    assert!(
        !graph
            .coverage
            .limitations
            .iter()
            .any(|item| item.starts_with("syntax-depth-limit:")),
        "{:?}",
        graph.coverage
    );
    assert!(graph.coverage.errors.is_empty(), "{:?}", graph.coverage);
}

#[test]
fn javascript_and_typescript_import_cycles_preserve_both_directions() {
    for extension in ["js", "ts", "jsx", "tsx", "mjs", "cjs", "mts", "cts"] {
        let a = format!("a.{extension}");
        let b = format!("b.{extension}");
        let first = format!(
            "import {{ second }} from './{b}'; export function first() {{ first(); second(); }}"
        );
        let second =
            format!("import {{ first }} from './{a}'; export function second() {{ first(); }}");
        let graph = checked(&project(&[(&a, &first), (&b, &second)]));
        assert!(relation_paths(&graph, &a, &b, "imports"), "{extension}");
        assert!(relation_paths(&graph, &b, &a, "imports"), "{extension}");
        assert!(calls(&graph, "first", "first"), "{extension}");
        assert!(calls(&graph, "first", "second"), "{extension}");
        assert!(calls(&graph, "second", "first"), "{extension}");
    }
}

#[test]
fn cyclic_reexports_keep_resolvable_bindings_and_do_not_invent_missing_ones() {
    let graph = checked(&project(&[
        (
            "a.js",
            "export * from './b.js'; export function actual() {}",
        ),
        ("b.js", "export * from './a.js';"),
        (
            "entry.js",
            "import {actual, missing} from './b.js'; export function use(){actual(); missing();}",
        ),
    ]));
    assert!(relation_paths(&graph, "a.js", "b.js", "imports"));
    assert!(relation_paths(&graph, "b.js", "a.js", "imports"));
    assert!(calls(&graph, "use", "actual"));
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|e| e.from == symbol(&graph, "use").id && e.kind == "calls")
            .count(),
        1
    );
    assert!(
        !graph
            .coverage
            .limitations
            .iter()
            .any(|e| e.starts_with("script-export-resolution-limit:"))
    );
}

#[test]
fn reexport_diamonds_have_a_shared_work_bound_and_never_guess_an_unexplored_target() {
    let mut input = project(&[
        ("leaf.js", "export function hit(){}"),
        (
            "root.js",
            "export * from './leaf.js'; export * from './a0.js';",
        ),
        (
            "entry.js",
            "import {hit} from './root.js'; export function use(){hit();}",
        ),
    ]);
    for depth in 0..18 {
        for branch in ["a", "b"] {
            input.files.push(InputFile {
                path: format!("{branch}{depth}.js"),
                text: if depth == 17 {
                    "export const other = 1;".into()
                } else {
                    format!(
                        "export * from './a{}.js'; export * from './b{}.js';",
                        depth + 1,
                        depth + 1
                    )
                },
                unsaved: false,
            });
        }
    }
    let graph = checked(&input);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|e| e.starts_with("script-export-resolution-limit:"))
    );
    assert!(
        !calls(&graph, "use", "hit"),
        "a partially searched export fan-out cannot prove a unique target"
    );
    assert!(relation_paths(&graph, "root.js", "leaf.js", "imports"));
    assert!(graph.nodes.len() < 200);
}

#[test]
fn vue_component_cycles_preserve_both_render_relations() {
    let graph = checked(&project(&[
        (
            "A.vue",
            "<template><B /></template><script setup>import B from './B.vue';</script>",
        ),
        (
            "B.vue",
            "<template><A /></template><script setup>import A from './A.vue';</script>",
        ),
    ]));
    assert!(relation_paths(&graph, "A.vue", "B.vue", "renders"));
    assert!(relation_paths(&graph, "B.vue", "A.vue", "renders"));
    assert!(relation_paths(&graph, "A.vue", "B.vue", "imports"));
    assert!(relation_paths(&graph, "B.vue", "A.vue", "imports"));
}

#[test]
fn html_and_script_dependency_cycle_preserves_both_file_edges() {
    let graph = checked(&project(&[
        (
            "index.html",
            "<script type=\"module\" src=\"./entry.js\"></script>",
        ),
        (
            "entry.js",
            "import './index.html'; export function entry(){}",
        ),
    ]));
    assert!(relation_paths(&graph, "index.html", "entry.js", "imports"));
    assert!(relation_paths(&graph, "entry.js", "index.html", "imports"));
}

fn style_cases() -> Vec<(&'static str, String, String)> {
    ["css", "scss", "sass", "less", "styl", "stylus"]
        .into_iter()
        .map(|extension| {
            let keyword = if matches!(extension, "scss" | "sass") {
                "use"
            } else {
                "import"
            };
            (
                extension,
                format!("@{keyword} \"./b.{extension}\";\n.a {{ color: red; }}\n"),
                format!("@{keyword} \"./a.{extension}\";\n.b {{ color: blue; }}\n"),
            )
        })
        .collect()
}

#[test]
fn all_stylesheet_import_cycles_preserve_both_file_edges() {
    for (extension, first, second) in style_cases() {
        let a = format!("a.{extension}");
        let b = format!("b.{extension}");
        let graph = checked(&project(&[(&a, &first), (&b, &second)]));
        assert!(relation_paths(&graph, &a, &b, "imports"), "{extension}");
        assert!(relation_paths(&graph, &b, &a, "imports"), "{extension}");
    }
}

#[test]
fn markup_and_stylesheet_nesting_limits_return_a_finite_graph() {
    let html = "<div>".repeat(140) + "leaf" + &"</div>".repeat(140);
    let css = ".a {".repeat(40) + "color: red;" + &"}".repeat(40);
    for (path, source) in [("index.html", html), ("a.css", css)] {
        let graph = checked(&project(&[(path, &source)]));
        assert!(graph.coverage.truncated, "{path}: {:?}", graph.coverage);
        assert!(graph.nodes.len() < 200, "{path}");
    }
}

fn bridge_request(
    plugin: &mut Main,
    host: &MockHost,
    kind: &str,
    mut payload: Value,
    id: usize,
) -> Value {
    if kind != "ready" {
        payload["projectId"] = json!(stable_id("project", "/analysis-cycles"));
        payload["projectRoot"] = json!("/analysis-cycles");
    }
    let request_id = format!("cycle-{id}");
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(
                json!({"requestId":request_id,"type":kind,"payload":payload}).to_string(),
            ),
            &host.invocation(),
        )
        .unwrap();
    let reply: Value = host
        .view_messages()
        .into_iter()
        .skip(before)
        .filter_map(|(_, raw)| serde_json::from_str::<Value>(&raw).ok())
        .find(|message| message["requestId"] == request_id)
        .unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    reply["data"].clone()
}

#[test]
fn demand_dependency_discovery_terminates_on_cycles_without_duplicate_inputs() {
    let mut fixtures = vec![
        (
            "a.js".to_string(),
            "import './b.js';".to_string(),
            "b.js".to_string(),
            "import './a.js';".to_string(),
        ),
        (
            "a.ts".to_string(),
            "import './b.ts';".to_string(),
            "b.ts".to_string(),
            "import './a.ts';".to_string(),
        ),
        (
            "A.vue".to_string(),
            "<script setup>import B from './B.vue';</script>".to_string(),
            "B.vue".to_string(),
            "<script setup>import A from './A.vue';</script>".to_string(),
        ),
        (
            "index.html".to_string(),
            "<script src='./entry.js'></script>".to_string(),
            "entry.js".to_string(),
            "import './index.html';".to_string(),
        ),
    ];
    fixtures.extend(
        style_cases()
            .into_iter()
            .map(|(ext, a, b)| (format!("a.{ext}"), a, format!("b.{ext}"), b)),
    );
    for (a, first, b, second) in fixtures {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
        ]);
        host.set_project_root(Some("/analysis-cycles"));
        host.add_file(&a, &first);
        host.add_file(&b, &second);
        let mut plugin = Main::default();
        plugin.activate(&host.context("treedeep.atlas")).unwrap();
        let ready = bridge_request(&mut plugin, &host, "ready", json!({}), 1);
        let node = ready["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["pendingSource"]["path"] == a)
            .unwrap();
        let state = bridge_request(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":node["id"],"expectedSnapshotId":ready["graph"]["snapshotId"]}),
            2,
        );
        let paths: Vec<_> = state["demandScope"]["inputFiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(paths.len(), 2, "{a}: {paths:?}");
        assert_eq!(
            paths.iter().copied().collect::<BTreeSet<_>>(),
            BTreeSet::from([a.as_str(), b.as_str()])
        );
    }
}
