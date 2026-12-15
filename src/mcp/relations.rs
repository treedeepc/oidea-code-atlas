//! Direct call edges only. Candidate syntax evidence remains a candidate.
use super::{
    errors::{McpError, Result},
    query,
};
use crate::{
    ai,
    model::{Graph, GraphEdge},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn edge_json(edge: &GraphEdge) -> Value {
    json!({
        "id":edge.id,
        "from":edge.from,
        "to":edge.to,
        "kind":edge.kind,
        "confidence":edge.confidence,
        "evidence":edge.evidence,
        "source":edge.source,
        "citation":edge.source.as_ref().map(ai::anchor_key),
        "conditions":edge.conditions,
    })
}

pub(super) fn run(graph: &Graph, payload: &Value, direction: &str) -> Result<Value> {
    if !payload.is_object() {
        return Err(McpError::new(
            "INVALID_REQUEST",
            "arguments must be an object",
        ));
    }
    let callers = match direction {
        "callers" => true,
        "callees" => false,
        _ => return Err(McpError::new("INVALID_REQUEST", "unknown call direction")),
    };
    let node_id = query::text(payload, "nodeId", 200)?
        .filter(|id| !id.is_empty() && !id.chars().any(char::is_control))
        .ok_or_else(|| McpError::new("INVALID_REQUEST", "nodeId is required"))?;
    let node = graph
        .nodes
        .iter()
        .find(|node| node.id == node_id)
        .ok_or_else(|| {
            McpError::new(
                "NODE_NOT_FOUND",
                "nodeId is not present in this analysis snapshot",
            )
        })?;
    let (limit, offset) = query::pagination(payload)?;
    let mut edges: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| {
            edge.kind == "calls"
                && if callers {
                    edge.to == node_id
                } else {
                    edge.from == node_id
                }
        })
        .collect();
    edges.sort_by(|left, right| {
        left.from
            .cmp(&right.from)
            .then_with(|| left.to.cmp(&right.to))
            .then_with(|| {
                left.source
                    .as_ref()
                    .map(|source| source.path.as_str())
                    .cmp(&right.source.as_ref().map(|source| source.path.as_str()))
            })
            .then_with(|| {
                left.source
                    .as_ref()
                    .map(|source| (source.range.start.line, source.range.start.character))
                    .cmp(
                        &right
                            .source
                            .as_ref()
                            .map(|source| (source.range.start.line, source.range.start.character)),
                    )
            })
            .then_with(|| left.id.cmp(&right.id))
    });
    let total = edges.len();
    let page: Vec<_> = edges.into_iter().skip(offset).take(limit).collect();
    let end = offset.saturating_add(page.len());
    let truncated = end < total;
    let neighbor_ids: BTreeSet<_> = page
        .iter()
        .map(|edge| {
            if callers {
                edge.from.as_str()
            } else {
                edge.to.as_str()
            }
        })
        .collect();
    let indexed: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    // Keep edges even when a bounded graph lacks an endpoint. A missing node is
    // explicitly reported, never silently presented as an absent relationship.
    let unavailable: Vec<_> = neighbor_ids
        .iter()
        .filter(|id| !indexed.contains_key(**id))
        .copied()
        .collect();
    let nodes: Vec<_> = neighbor_ids
        .iter()
        .filter_map(|id| indexed.get(*id))
        .map(|node| query::node_json(node))
        .collect();
    Ok(json!({
        "node":query::node_json(node),
        "direction":direction,
        "edgeDirection":"caller-to-callee",
        "nodes":nodes,
        "edges":page.into_iter().map(edge_json).collect::<Vec<_>>(),
        "unavailableNodeIds":unavailable,
        "total":total,
        "offset":offset,
        "limit":limit,
        "nextOffset":truncated.then_some(end),
        "truncated":truncated,
        "relationSemantics":"Static analysis evidence only; candidate calls are not proven runtime dispatch.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GraphNode, SourceAnchor};

    fn graph() -> Graph {
        Graph {
            nodes: ["a", "b", "c"]
                .into_iter()
                .map(|id| GraphNode {
                    id: id.into(),
                    name: id.into(),
                    ..Default::default()
                })
                .collect(),
            edges: [
                ("ab", "a", "b", "calls"),
                ("bc", "b", "c", "calls"),
                ("ac", "a", "c", "references"),
                ("bb", "b", "b", "calls"),
            ]
            .into_iter()
            .map(|(id, from, to, kind)| GraphEdge {
                id: id.into(),
                from: from.into(),
                to: to.into(),
                kind: kind.into(),
                confidence: "candidate".into(),
                evidence: "callee()".into(),
                source: Some(SourceAnchor {
                    path: "src/lib.rs".into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn callers_and_callees_keep_direction_self_calls_and_candidate_evidence() {
        let graph = graph();
        let callers = run(&graph, &json!({"nodeId":"b"}), "callers").unwrap();
        assert_eq!(callers["total"], 2);
        assert!(
            callers["edges"]
                .as_array()
                .unwrap()
                .iter()
                .all(|edge| edge["to"] == "b")
        );
        assert_eq!(callers["edges"][0]["confidence"], "candidate");
        assert_eq!(callers["edges"][0]["evidence"], "callee()");
        assert!(
            callers["edges"][0]["citation"]
                .as_str()
                .unwrap()
                .starts_with("source-")
        );
        let callees = run(&graph, &json!({"nodeId":"b"}), "callees").unwrap();
        assert_eq!(callees["total"], 2);
        assert!(
            callees["edges"]
                .as_array()
                .unwrap()
                .iter()
                .all(|edge| edge["from"] == "b")
        );
        assert_eq!(
            run(&graph, &json!({"nodeId":"a"}), "callees").unwrap()["total"],
            1
        );
    }

    #[test]
    fn relation_pages_are_deterministic_and_neighbors_are_deduplicated() {
        let mut graph = graph();
        let duplicate_target = GraphEdge {
            id: "ab-2".into(),
            ..graph.edges[0].clone()
        };
        graph.edges.push(duplicate_target);
        let all = run(&graph, &json!({"nodeId":"a"}), "callees").unwrap();
        assert_eq!(all["edges"].as_array().unwrap().len(), 2);
        assert_eq!(all["nodes"].as_array().unwrap().len(), 1);
        let first = run(&graph, &json!({"nodeId":"a","limit":1}), "callees").unwrap();
        graph.edges.reverse();
        assert_eq!(
            first,
            run(&graph, &json!({"nodeId":"a","limit":1}), "callees").unwrap()
        );
        assert_eq!(first["nextOffset"], 1);
        let last = run(
            &graph,
            &json!({"nodeId":"a","limit":1,"offset":1}),
            "callees",
        )
        .unwrap();
        assert_eq!(last["nextOffset"], Value::Null);
        assert_ne!(first["edges"][0]["id"], last["edges"][0]["id"]);
    }

    #[test]
    fn missing_nodes_and_empty_relations_are_distinct() {
        let graph = graph();
        assert!(run(&graph, &json!({"nodeId":"unknown"}), "callees").is_err());
        assert!(run(&graph, &json!({"nodeId":""}), "callers").is_err());
        assert!(run(&graph, &json!({}), "callers").is_err());
        assert!(run(&graph, &json!({"nodeId":"a","limit":0}), "callees").is_err());
        let result = run(&graph, &json!({"nodeId":"c"}), "callees").unwrap();
        assert_eq!(result["total"], 0);
        assert_eq!(result["edges"], json!([]));
    }

    #[test]
    fn missing_endpoint_is_reported_without_dropping_evidence() {
        let mut graph = graph();
        graph.nodes.retain(|node| node.id != "b");
        let result = run(&graph, &json!({"nodeId":"a"}), "callees").unwrap();
        assert_eq!(result["edges"].as_array().unwrap().len(), 1);
        assert_eq!(result["unavailableNodeIds"], json!(["b"]));
    }
}
