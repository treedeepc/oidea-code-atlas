use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_batch, analyze_demand_batch},
    model::{AnalysisConfig, InputFile, ProjectInput},
};

fn file(path: &str, text: impl Into<String>) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/batch-sources".into(),
        project_id: "batch-sources".into(),
        files,
        config: AnalysisConfig {
            max_nodes: 6000,
            max_edges: 24000,
            max_edge_bytes: 128 * 1024,
            max_node_bytes: 6 * 1024 * 1024,
            max_graph_bytes: 12 * 1024 * 1024,
            ..Default::default()
        },
        ..Default::default()
    }
}
#[test]
fn context_relations_do_not_consume_target_budget_but_imports_still_resolve() {
    let mut context = "export function helper() { return 1; }\n".to_owned();
    for i in 0..160 {
        context.push_str(&format!(
            "export function noise_{i}() {{ helper(); helper(); helper(); helper(); }}\n"
        ));
    }
    let input = input(vec![
        file(
            "src/main.ts",
            "import { helper } from './barrel'; export function main() { return helper(); }",
        ),
        file("src/barrel.ts", "export { helper } from './context';"),
        file("src/context.ts", context),
    ]);
    let old = analyze(&input).unwrap();
    assert!(
        old.coverage
            .budget_exceeded
            .iter()
            .any(|item| item.code == "maxEdgeBytes")
    );
    for graph in [
        analyze_batch(&input, &["src/main.ts".into()]).unwrap(),
        analyze_demand_batch(&input, &["src/main.ts".into()]).unwrap(),
    ] {
        assert!(
            graph.coverage.budget_exceeded.is_empty(),
            "{:?}",
            graph.coverage.budget_exceeded
        );
        assert!(graph.edges.iter().any(|edge| {
            edge.kind == "calls"
                && graph
                    .nodes
                    .iter()
                    .any(|node| node.id == edge.to && node.name == "helper")
        }));
        assert!(
            graph
                .edges
                .iter()
                .filter(|edge| edge.kind != "contains")
                .all(|edge| edge
                    .source
                    .as_ref()
                    .is_none_or(|source| source.path == "src/main.ts"))
        );
        assert!(!graph.nodes.iter().any(|node| node.name == "noise_159"));
        let files: Vec<_> = graph
            .nodes
            .iter()
            .filter(|node| node.kind == "file")
            .collect();
        assert!(files.iter().any(|node| node.analysis_context_only));
        assert!(files.iter().all(|node| node.analysis_context_only
            == (node.source.as_ref().unwrap().path != "src/main.ts")));
        assert_eq!(graph.coverage.files_analyzed, 1);
    }
}
#[test]
fn later_targets_emit_their_own_internal_and_recursive_relations() {
    let input = input(vec![
        file(
            "main.js",
            "import { recurse } from './helper.js'; export const boot = () => recurse();",
        ),
        file(
            "helper.js",
            "export function recurse() { return recurse(); }",
        ),
    ]);
    let graph = analyze_batch(&input, &["helper.js".into()]).unwrap();
    let helper = graph
        .nodes
        .iter()
        .find(|node| node.kind == "file" && node.name == "helper.js")
        .unwrap();
    assert!(!helper.analysis_context_only);
    assert!(
        graph
            .edges
            .iter()
            .any(|edge| edge.kind == "calls" && edge.from == edge.to)
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind != "contains")
            .all(|edge| edge
                .source
                .as_ref()
                .is_none_or(|source| source.path == "helper.js"))
    );
}
#[test]
fn html_batch_keeps_asset_links_without_expanding_neighbor_markup() {
    let input = input(vec![
        file(
            "index.html",
            "<html><script src='./app.js'></script><link rel='stylesheet' href='./base.css'></html>",
        ),
        file("app.js", "export function boot() {}"),
        file("base.css", ".neighbor { color: red; }"),
    ]);
    let graph = analyze_batch(&input, &["index.html".into()]).unwrap();
    assert!(graph.coverage.budget_exceeded.is_empty());
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "imports"
                && edge
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == "index.html"))
            .count(),
        2
    );
    assert!(!graph.nodes.iter().any(|node| node.kind == "selector"));
}
#[test]
fn batch_rejects_absent_and_outside_targets() {
    let input = input(vec![file("main.js", "export const value = 1;")]);
    for targets in [vec![], vec!["absent.js".into()], vec!["../main.js".into()]] {
        assert!(analyze_batch(&input, &targets).is_err());
    }
}

#[test]
fn manifests_and_module_configs_do_not_count_as_completed_batch_targets() {
    for files in [
        vec![
            file(
                "Cargo.toml",
                "[package]\nname = 'batch'\nversion = '0.1.0'\n",
            ),
            file("src/lib.rs", "pub fn entry() {}"),
        ],
        vec![
            file("package.json", "{\"name\":\"batch\",\"version\":\"1.0.0\"}"),
            file("tsconfig.json", "{\"compilerOptions\":{}}"),
            file("src/main.ts", "export const value = 1;"),
        ],
    ] {
        let target = files.last().unwrap().path.clone();
        let graph = analyze_batch(&input(files), &[target]).unwrap();
        assert_eq!(graph.coverage.files_analyzed, 1);
    }
}
