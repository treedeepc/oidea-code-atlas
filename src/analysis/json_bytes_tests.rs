use super::{JsonByteCounter, graph_excess, json_bytes};
use crate::model::{Graph, GraphEdge, GraphNode, SourceAnchor};
use serde::{Serialize, Serializer};
use std::{collections::BTreeMap, io::Write};

fn sample_graph() -> Graph {
    let source = SourceAnchor {
        project_id: "project-中文".into(),
        snapshot_id: "snapshot-🙂".into(),
        path: "src/quote\"/main.ts".into(),
        symbol: "line\nsymbol".into(),
        excerpt: "/* 中文🙂 */\r\nconst value = \"quoted\\\\text\\t\";\0".into(),
        ..Default::default()
    };
    Graph {
        nodes: vec![
            GraphNode {
                id: "one".into(),
                name: "中文🙂".into(),
                kind: "function".into(),
                documentation: "quote: \" slash: \\ tab:\t newline:\n".into(),
                source: Some(source.clone()),
                ..Default::default()
            },
            GraphNode {
                id: "two".into(),
                kind: "function".into(),
                source: Some(source.clone()),
                ..Default::default()
            },
        ],
        edges: vec![GraphEdge {
            id: "edge".into(),
            from: "one".into(),
            to: "two".into(),
            kind: "calls".into(),
            evidence: "quoted \"evidence\"\n中文".into(),
            source: Some(source),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn json_byte_count_matches_compact_encoding_for_escapes_and_utf8() {
    let cases = [
        serde_json::Value::Null,
        serde_json::json!([]),
        serde_json::json!([null, true, false, -42, 1.25]),
        serde_json::json!({"": "", "quote\"": "\\/\r\n\t\u{0008}\u{000c}\u{0000}\u{001f}"}),
        serde_json::json!({"中文🙂": ["é", "e\u{0301}", {"nested": ["x", "y"]}]}),
    ];
    for value in cases {
        assert_eq!(
            json_bytes(&value).unwrap(),
            serde_json::to_vec(&value).unwrap().len(),
            "{value:?}"
        );
    }
    assert_eq!(
        json_bytes("unsized 中文🙂\n\"\\").unwrap(),
        serde_json::to_vec("unsized 中文🙂\n\"\\").unwrap().len()
    );
}

#[test]
fn json_byte_count_matches_graph_and_exact_budget_boundaries() {
    let mut graph = sample_graph();
    let nodes = serde_json::to_vec(&graph.nodes).unwrap().len();
    let edges = serde_json::to_vec(&graph.edges).unwrap().len();
    assert_eq!(
        json_bytes(&graph).unwrap(),
        serde_json::to_vec(&graph).unwrap().len()
    );
    graph.config.max_nodes = graph.nodes.len();
    graph.config.max_edges = graph.edges.len();
    graph.config.max_node_bytes = nodes;
    graph.config.max_edge_bytes = edges;
    graph.config.max_graph_bytes = usize::MAX;
    assert!(graph_excess(&graph).unwrap().is_empty());

    graph.config.max_nodes -= 1;
    graph.config.max_edges -= 1;
    graph.config.max_node_bytes -= 1;
    graph.config.max_edge_bytes -= 1;
    graph.config.max_graph_bytes = 0;
    let actual: BTreeMap<_, _> = graph_excess(&graph)
        .unwrap()
        .into_iter()
        .map(|item| (item.code, item.observed))
        .collect();
    assert_eq!(actual["maxNodes"], graph.nodes.len());
    assert_eq!(actual["maxEdges"], graph.edges.len());
    assert_eq!(actual["maxNodeBytes"], nodes);
    assert_eq!(actual["maxEdgeBytes"], edges);
    assert_eq!(
        actual["maxGraphBytes"],
        serde_json::to_vec(&graph).unwrap().len()
    );
}

#[test]
fn json_byte_count_preserves_serializer_error_details() {
    struct RefusesSerialization;
    impl Serialize for RefusesSerialization {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("intentional serializer failure"))
        }
    }
    let allocated = serde_json::to_vec(&RefusesSerialization).unwrap_err();
    let counted = json_bytes(&RefusesSerialization).unwrap_err();
    assert_eq!(counted.to_string(), allocated.to_string());
    assert_eq!(counted.classify(), allocated.classify());

    let invalid_keys = BTreeMap::from([(vec![1_u8, 2], "value")]);
    assert_eq!(
        json_bytes(&invalid_keys).unwrap_err().to_string(),
        serde_json::to_vec(&invalid_keys).unwrap_err().to_string()
    );
}

#[test]
fn json_byte_counter_reports_overflow_without_allocating_output() {
    let mut counter = JsonByteCounter(usize::MAX - 1);
    counter.write_all(b"x").unwrap();
    let error = counter.write_all(b"y").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Other);
    assert_eq!(counter.0, usize::MAX);
    counter.flush().unwrap();
}
