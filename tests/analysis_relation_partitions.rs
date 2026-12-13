use openidea_plugin_treedeep_atlas::{
    analysis::{RelationPartition, analyze_batch, analyze_batch_partition},
    model::{AnalysisConfig, Graph, InputFile, ProjectInput},
};
use std::collections::BTreeSet;

fn input(path: &str, text: String) -> ProjectInput {
    let mut files = vec![InputFile {
        path: path.into(),
        text,
        unsaved: false,
    }];
    if path.ends_with(".rs") {
        files.push(InputFile {
            path: "Cargo.toml".into(),
            text: "[package]\nname='partition-fixture'\nversion='0.1.0'\nedition='2024'\n".into(),
            unsaved: false,
        });
    }
    ProjectInput {
        root: "/relation-partitions".into(),
        project_id: "partition-project".into(),
        files,
        config: AnalysisConfig {
            max_nodes: 6000,
            max_edges: 24000,
            max_node_bytes: 6 * 1024 * 1024,
            max_edge_bytes: 4 * 1024 * 1024,
            max_graph_bytes: 12 * 1024 * 1024,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn limited(graph: &Graph) -> bool {
    !graph.coverage.budget_exceeded.is_empty()
        || graph.coverage.limitations.iter().any(|s| {
            s.starts_with("pending-relation-byte-limit:") || s.starts_with("script-pending-limit:")
        })
}

fn collect(input: &ProjectInput, path: &str) -> (BTreeSet<String>, usize) {
    let mut pending = vec![RelationPartition::default()];
    let mut ids = BTreeSet::new();
    let mut semantic = BTreeSet::new();
    let mut pages = 0;
    while let Some(partition) = pending.pop() {
        let graph = analyze_batch_partition(input, &[path.into()], partition).unwrap();
        if limited(&graph) {
            let children = partition.split().expect("bounded fixture must partition");
            assert!(children[0].bits < 9, "partition does not converge");
            pending.extend(children);
            continue;
        }
        pages += 1;
        assert!(serde_json::to_vec(&graph.edges).unwrap().len() <= input.config.max_edge_bytes);
        assert!(serde_json::to_vec(&graph).unwrap().len() <= input.config.max_graph_bytes);
        let nodes: BTreeSet<_> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        for node in &graph.nodes {
            assert!(
                node.parent_id
                    .as_deref()
                    .is_none_or(|id| nodes.contains(id))
            );
        }
        for edge in graph.edges {
            assert!(nodes.contains(edge.from.as_str()) && nodes.contains(edge.to.as_str()));
            if edge.kind != "contains" {
                assert!(
                    semantic.insert(edge.id.clone()),
                    "relation duplicated across leaves"
                );
            }
            ids.insert(edge.id);
        }
    }
    (ids, pages)
}

#[test]
fn dense_rust_file_preserves_all_relations_across_four_mib_pages() {
    let mut text = "fn helper() {}\npub fn dense() {\n".to_owned();
    for _ in 0..6500 {
        text.push_str("helper();\n");
    }
    text.push_str("}\n");
    let input = input("src/lib.rs", text);
    let ordinary = analyze_batch(&input, &["src/lib.rs".into()]).unwrap();
    assert!(
        limited(&ordinary),
        "fixture must exceed the actual four MiB limit"
    );
    let mut reference = input.clone();
    reference.config.max_edge_bytes = 32 * 1024 * 1024;
    reference.config.max_graph_bytes = 40 * 1024 * 1024;
    let reference = analyze_batch(&reference, &["src/lib.rs".into()]).unwrap();
    assert!(!limited(&reference));
    let (ids, pages) = collect(&input, "src/lib.rs");
    assert!(pages > 1);
    assert_eq!(ids, reference.edges.into_iter().map(|e| e.id).collect());
}

#[test]
fn script_candidates_partition_before_pending_limits_and_keep_exact_union() {
    let mut text = "export function helper() {}\nexport function dense() {\n".to_owned();
    for _ in 0..200 {
        text.push_str("helper();\n");
    }
    text.push_str("}\n");
    let mut input = input("src/main.ts", text);
    input.config.max_edge_bytes = 16 * 1024;
    input.config.max_edges = 80;
    let mut reference = input.clone();
    reference.config.max_edges = 1000;
    reference.config.max_edge_bytes = 2 * 1024 * 1024;
    let reference = analyze_batch(&reference, &["src/main.ts".into()]).unwrap();
    assert!(!limited(&reference));
    let (ids, pages) = collect(&input, "src/main.ts");
    assert!(pages > 2);
    assert_eq!(ids, reference.edges.into_iter().map(|e| e.id).collect());
}

#[test]
fn invalid_or_exhausted_partition_cannot_retry_forever() {
    assert!(
        !RelationPartition {
            bits: 17,
            prefix: 0
        }
        .valid()
    );
    assert!(!RelationPartition { bits: 0, prefix: 1 }.valid());
    assert!(
        RelationPartition {
            bits: 16,
            prefix: 1
        }
        .split()
        .is_none()
    );
    assert!(
        analyze_batch_partition(
            &input("src/lib.rs", "fn a() {}".into()),
            &["src/lib.rs".into()],
            RelationPartition {
                bits: 30,
                prefix: 0
            }
        )
        .is_err()
    );
}
