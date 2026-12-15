//! Reuses the existing pure analysis engine; no UI session or persistent archive.
use super::{
    errors::{McpError, Result},
    query, relations, source,
};
use crate::{analysis, language, model::*};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) struct Snapshot {
    pub targets: Vec<String>,
    pub fingerprint: String,
    pub settings_fingerprint: String,
    pub graph: Graph,
    pub source_paths: Vec<String>,
    pub input_files: usize,
}

pub(super) fn build(
    prepared: source::Prepared,
    settings: &source::Settings,
    targets: Vec<String>,
) -> Result<Snapshot> {
    let input_files = prepared.input.files.len();
    // All explicitly retained files and module context participate in this graph.
    let mut graph = analysis::analyze_demand_directory(&prepared.input, "")
        .map_err(|message| McpError::new("ANALYSIS_FAILED", message))?;
    // Build manifests establish package identity but are not a configuration
    // reading endpoint. Do not return their contents through source excerpts.
    for node in &mut graph.nodes {
        if node
            .source
            .as_ref()
            .is_some_and(|anchor| !language::is_source_path(&anchor.path))
        {
            node.source = None;
            node.signature.clear();
            node.documentation.clear();
        }
    }
    for edge in &mut graph.edges {
        if edge
            .source
            .as_ref()
            .is_some_and(|anchor| !language::is_source_path(&anchor.path))
        {
            edge.source = None;
        }
    }
    Ok(Snapshot {
        targets,
        fingerprint: prepared.fingerprint,
        settings_fingerprint: settings.fingerprint.clone(),
        graph,
        source_paths: prepared.source_paths,
        input_files,
    })
}

pub(super) fn response(snapshot: &Snapshot, path: &str, payload: &Value) -> Result<Value> {
    let (limit, offset) = query::pagination(payload)?;
    let mut nodes: Vec<_> = snapshot
        .graph
        .nodes
        .iter()
        .filter(|node| {
            !node.external
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == path)
        })
        .collect();
    nodes.sort_by(|a, b| {
        a.source
            .as_ref()
            .map(|s| (s.range.start.line, s.range.start.character))
            .cmp(
                &b.source
                    .as_ref()
                    .map(|s| (s.range.start.line, s.range.start.character)),
            )
            .then_with(|| a.id.cmp(&b.id))
    });
    let selected: BTreeSet<_> = nodes.iter().map(|node| node.id.as_str()).collect();
    let mut edges: Vec<_> = snapshot
        .graph
        .edges
        .iter()
        .filter(|edge| {
            edge.kind == "calls"
                && (selected.contains(edge.from.as_str()) || selected.contains(edge.to.as_str()))
        })
        .collect();
    edges.sort_by(|a, b| a.id.cmp(&b.id));
    let node_next = offset.saturating_add(limit).min(nodes.len());
    let edge_next = offset.saturating_add(limit).min(edges.len());
    Ok(json!({
        "scope":path,
        "nodes":nodes.iter().skip(offset).take(limit).map(|node| query::node_json(node)).collect::<Vec<_>>(),
        "edges":edges.iter().skip(offset).take(limit).map(|edge| relations::edge_json(edge)).collect::<Vec<_>>(),
        "total":nodes.len(),
        "totalEdges":edges.len(),
        "nextOffset":(node_next < nodes.len()).then_some(node_next),
        "nextEdgeOffset":(edge_next < edges.len()).then_some(edge_next),
        "truncated":node_next < nodes.len() || edge_next < edges.len(),
        "readSourcePaths":snapshot.source_paths,
        "selectedFiles":snapshot.targets,
        "readOnly":true,
    }))
}
