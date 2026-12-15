//! Pure, deterministic symbol queries over an already authorized graph.
//! This module has no host access and never mutates the supplied graph.
use super::errors::{McpError, Result};
use crate::{
    ai, language,
    model::{Graph, GraphNode},
};
use serde_json::{Value, json};

pub(super) fn text<'a>(payload: &'a Value, field: &str, max: usize) -> Result<Option<&'a str>> {
    let Some(value) = payload.get(field) else {
        return Ok(None);
    };
    let value = value
        .as_str()
        .ok_or_else(|| McpError::new("INVALID_REQUEST", format!("{field} must be a string")))?;
    if value.chars().count() > max {
        return Err(McpError::new(
            "INVALID_REQUEST",
            format!("{field} is too long"),
        ));
    }
    Ok(Some(value))
}

/// The scope is a directory boundary, never a prefix such as src matching src-old.
fn scope(payload: &Value) -> Result<String> {
    let scope = text(payload, "scope", 4096)?
        .unwrap_or("")
        .replace('\\', "/");
    if !scope.is_empty()
        && (scope.starts_with('/')
            || scope.contains(':')
            || scope.chars().any(char::is_control)
            || scope
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | "..")))
    {
        return Err(McpError::new(
            "INVALID_PATH",
            "scope must be a project-relative directory",
        ));
    }
    Ok(scope)
}

pub(super) fn pagination(payload: &Value) -> Result<(usize, usize)> {
    fn number(payload: &Value, field: &str, default: u64, min: u64, max: u64) -> Result<usize> {
        let value = match payload.get(field) {
            None => default,
            Some(value) => value.as_u64().ok_or_else(|| {
                McpError::new("INVALID_REQUEST", format!("{field} must be an integer"))
            })?,
        };
        if value < min || value > max {
            return Err(McpError::new(
                "INVALID_REQUEST",
                format!("{field} must be between {min} and {max}"),
            ));
        }
        Ok(value as usize)
    }
    Ok((
        number(payload, "limit", 40, 1, 100)?,
        number(payload, "offset", 0, 0, 100_000)?,
    ))
}

pub(super) fn node_json(node: &GraphNode) -> Value {
    json!({
        "id":node.id,
        "name":node.name,
        "qualifiedName":node.qualified_name,
        "kind":node.kind,
        "signature":node.signature,
        "packageId":node.package_id,
        "external":node.external,
        "source":node.source,
        "citation":node.source.as_ref().map(ai::anchor_key),
        "language":node.source.as_ref().and_then(|source| language::language_id(&source.path)),
        "sourceEvidenceOnly":node.source_evidence_only,
        "analysisContextOnly":node.analysis_context_only,
    })
}

pub(super) fn run(graph: &Graph, payload: &Value) -> Result<Value> {
    if !payload.is_object() {
        return Err(McpError::new(
            "INVALID_REQUEST",
            "arguments must be an object",
        ));
    }
    let query = text(payload, "query", 500)?.unwrap_or("").to_lowercase();
    let kind = text(payload, "kind", 100)?.map(str::to_lowercase);
    let language = text(payload, "language", 40)?.map(str::to_lowercase);
    if kind.as_deref() == Some("") || language.as_deref() == Some("") {
        return Err(McpError::new(
            "INVALID_REQUEST",
            "kind and language cannot be empty",
        ));
    }
    let exact = match payload.get("exact") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| McpError::new("INVALID_REQUEST", "exact must be a boolean"))?,
    };
    let scope = scope(payload)?;
    let scope_prefix = format!("{scope}/");
    let (limit, offset) = pagination(payload)?;
    let mut matches: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            let name_matches = query.is_empty()
                || if exact {
                    node.name.to_lowercase() == query || node.qualified_name.to_lowercase() == query
                } else {
                    node.name.to_lowercase().contains(&query)
                        || node.qualified_name.to_lowercase().contains(&query)
                };
            let kind_matches = kind
                .as_ref()
                .is_none_or(|kind| node.kind.eq_ignore_ascii_case(kind));
            let path = node
                .source
                .as_ref()
                .map(|source| source.path.as_str())
                .or_else(|| {
                    node.pending_source
                        .as_ref()
                        .map(|source| source.path.as_str())
                });
            let scope_matches = scope.is_empty()
                || path.is_some_and(|path| path == scope || path.starts_with(&scope_prefix));
            let language_matches = language.as_ref().is_none_or(|selected| {
                path.and_then(language::language_id)
                    .is_some_and(|id| id.eq_ignore_ascii_case(selected))
            });
            name_matches && kind_matches && scope_matches && language_matches
        })
        .collect();
    // Graph insertion order changes with discovery order. Pagination must not.
    matches.sort_by(|left, right| {
        left.qualified_name
            .cmp(&right.qualified_name)
            .then_with(|| left.name.cmp(&right.name))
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
    let total = matches.len();
    let nodes: Vec<_> = matches
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(node_json)
        .collect();
    let end = offset.saturating_add(nodes.len());
    let truncated = end < total;
    Ok(json!({
        "nodes":nodes,
        "total":total,
        "offset":offset,
        "limit":limit,
        "nextOffset":truncated.then_some(end),
        "truncated":truncated,
        "matching":"case-insensitive",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GraphNode, SourceAnchor};

    fn graph() -> Graph {
        let nodes = [
            ("b", "User", "type", "src/core/user.rs"),
            ("a", "User", "class", "src/core/user.ts"),
            ("d", "UserFactory", "function", "src-old/user.rs"),
            ("c", "create_user", "function", "src/core/user.rs"),
        ]
        .into_iter()
        .map(|(id, name, kind, path)| GraphNode {
            id: id.into(),
            name: name.into(),
            qualified_name: format!("core::{name}"),
            kind: kind.into(),
            source: Some(SourceAnchor {
                path: path.into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect();
        Graph {
            nodes,
            ..Default::default()
        }
    }

    #[test]
    fn filters_intersect_and_directory_boundaries_are_exact() {
        let graph = graph();
        let found = run(
            &graph,
            &json!({"query":"USER","exact":true,"language":"rust","scope":"src\\core"}),
        )
        .unwrap();
        assert_eq!(found["total"], 1);
        assert_eq!(found["nodes"][0]["id"], "b");
        assert!(
            found["nodes"][0]["citation"]
                .as_str()
                .unwrap()
                .starts_with("source-")
        );
        let functions = run(&graph, &json!({"kind":"function","scope":"src"})).unwrap();
        assert_eq!(functions["total"], 1);
        assert_eq!(functions["nodes"][0]["id"], "c");
        let exact_qualified =
            run(&graph, &json!({"query":"CORE::USERFACTORY","exact":true})).unwrap();
        assert_eq!(exact_qualified["nodes"][0]["id"], "d");
    }

    #[test]
    fn pages_are_stable_across_graph_order_and_do_not_repeat_nodes() {
        let mut graph = graph();
        let first = run(&graph, &json!({"limit":2})).unwrap();
        assert_eq!(first["total"], 4);
        assert_eq!(first["nextOffset"], 2);
        graph.nodes.reverse();
        assert_eq!(first, run(&graph, &json!({"limit":2})).unwrap());
        let last = run(&graph, &json!({"limit":2,"offset":2})).unwrap();
        assert_eq!(last["truncated"], false);
        assert_eq!(last["nextOffset"], Value::Null);
        let first_ids: Vec<_> = first["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["id"].clone())
            .collect();
        assert!(
            last["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|node| !first_ids.contains(&node["id"]))
        );
        assert_eq!(
            run(&graph, &json!({"offset":100})).unwrap()["nodes"],
            json!([])
        );
    }

    #[test]
    fn invalid_filters_and_non_integer_pages_are_rejected() {
        let graph = graph();
        for input in [
            json!({"scope":"../src"}),
            json!({"scope":"src/../safe"}),
            json!({"scope":"C:\\src"}),
            json!({"scope":"/src"}),
            json!({"scope":"src/"}),
            json!({"scope":"src//x"}),
            json!({"limit":0}),
            json!({"limit":101}),
            json!({"offset":-1}),
            json!({"offset":1.5}),
            json!({"offset":100001}),
            json!({"limit":"2"}),
            json!({"exact":"true"}),
            json!({"kind":""}),
            json!({"language":null}),
            json!({"query":123}),
            json!([]),
        ] {
            assert!(run(&graph, &input).is_err(), "accepted {input}");
        }
    }
}
