//! Read-only MCP analysis sessions, intentionally separate from the UI bridge.
//! No task scheduling, editor reads, archive writes, AI configuration or view events.
mod analyze;
mod errors;
mod query;
mod relations;
mod source;
mod status;

use crate::model::*;
use analyze::Snapshot;
use errors::{McpError, Result};
use openidea_plugin::Project;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Service {
    snapshots: BTreeMap<String, Snapshot>,
    recency: Vec<String>,
}

pub(crate) fn handles(tool: &str) -> bool {
    matches!(
        tool,
        "atlas_status"
            | "atlas_analyze_file"
            | "atlas_query"
            | "atlas_get_callers"
            | "atlas_get_callees"
    )
}

fn validate(tool: &str, payload: &Value) -> Result<()> {
    let object = payload
        .as_object()
        .ok_or_else(|| McpError::new("INVALID_REQUEST", "arguments must be an object"))?;
    let fields: &[&str] = match tool {
        "atlas_status" => &["projectId"],
        "atlas_analyze_file" => &[
            "projectId",
            "snapshotId",
            "path",
            "limit",
            "offset",
            "resetScope",
        ],
        "atlas_query" => &[
            "projectId",
            "snapshotId",
            "query",
            "kind",
            "scope",
            "language",
            "exact",
            "limit",
            "offset",
        ],
        "atlas_get_callers" | "atlas_get_callees" => {
            &["projectId", "snapshotId", "nodeId", "limit", "offset"]
        }
        _ => {
            return Err(McpError::new(
                "UNKNOWN_TOOL",
                "Unknown read-only Atlas MCP tool.",
            ));
        }
    };
    if object.keys().any(|key| !fields.contains(&key.as_str())) {
        return Err(McpError::new(
            "INVALID_REQUEST",
            "Unexpected tool argument.",
        ));
    }
    for (name, max) in [("projectId", 100), ("snapshotId", 200)] {
        if let Some(text) = query::text(payload, name, max)?
            && text.is_empty()
        {
            return Err(McpError::new(
                "INVALID_REQUEST",
                format!("{name} cannot be empty."),
            ));
        }
    }
    if let Some(reset) = payload.get("resetScope") {
        let reset = reset
            .as_bool()
            .ok_or_else(|| McpError::new("INVALID_REQUEST", "resetScope must be a boolean."))?;
        if reset && payload.get("snapshotId").is_some() {
            return Err(McpError::new(
                "INVALID_REQUEST",
                "resetScope cannot be combined with a pinned snapshotId.",
            ));
        }
    }
    // Validate all pure query arguments before performing source reads.
    let empty = Graph::default();
    match tool {
        "atlas_query" => {
            query::run(&empty, payload)?;
        }
        "atlas_analyze_file" => {
            query::pagination(payload)?;
            source::path(
                query::text(payload, "path", 4096)?
                    .ok_or_else(|| McpError::new("INVALID_REQUEST", "path is required"))?,
            )?;
        }
        "atlas_get_callers" | "atlas_get_callees" => {
            query::pagination(payload)?;
            if query::text(payload, "nodeId", 200)?.is_none_or(str::is_empty) {
                return Err(McpError::new("INVALID_REQUEST", "nodeId is required"));
            }
        }
        _ => {}
    }
    Ok(())
}

impl Service {
    pub(crate) fn clear(&mut self) {
        self.snapshots.clear();
        self.recency.clear();
    }

    fn retain(&mut self, root: &str, snapshot: Snapshot) {
        self.recency.retain(|entry| entry != root);
        self.recency.push(root.into());
        self.snapshots.insert(root.into(), snapshot);
        while self.recency.len() > 2 {
            let evicted = self.recency.remove(0);
            self.snapshots.remove(&evicted);
        }
    }

    pub(crate) fn call(
        &mut self,
        tool: &str,
        payload: &Value,
        project: &Project,
        ui_graph: Option<&Graph>,
    ) -> std::result::Result<String, openidea_plugin::Error> {
        self.run(tool, payload, project, ui_graph)
            .map_err(Into::into)
    }

    fn run(
        &mut self,
        tool: &str,
        payload: &Value,
        project: &Project,
        ui_graph: Option<&Graph>,
    ) -> Result<String> {
        validate(tool, payload)?;
        let reset = payload
            .get("resetScope")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let settings = source::settings(project)?;
        if query::text(payload, "projectId", 100)?.is_some_and(|id| id != settings.project_id) {
            return Err(McpError::new(
                "PROJECT_MISMATCH",
                "projectId does not match the invocation project.",
            ));
        }
        let root = &settings.root;
        let expected = query::text(payload, "snapshotId", 200)?;
        let current = self.snapshots.get(root);
        if expected.is_some_and(|id| current.is_none_or(|s| s.graph.snapshot_id != id)) {
            return Err(McpError::new(
                "STALE_SNAPSHOT",
                "Snapshot is no longer current; query status and repeat the analysis.",
            ));
        }
        let catalog = source::catalog(project, &settings)?;
        let mut targets = if reset {
            Vec::new()
        } else {
            current.map(|s| s.targets.clone()).unwrap_or_default()
        };
        let mut cache_hit = false;
        let mut stale = false;
        let mut stale_reason: Option<String> = None;

        // A reset is transactional: the old private graph remains available until
        // the newly requested scope has been analyzed and verified successfully.
        if !targets.is_empty() {
            let fresh = source::prepare(project, &settings, &catalog, &targets);
            match fresh {
                Ok(prepared) => {
                    let current = self.snapshots.get(root).expect("known snapshot");
                    let changed = current.fingerprint != prepared.fingerprint
                        || current.settings_fingerprint != settings.fingerprint
                        || current.graph.project.id != settings.project_id;
                    if changed && expected.is_some() {
                        return Err(McpError::new(
                            "STALE_SOURCE",
                            "Disk sources, build context or analysis settings changed.",
                        ));
                    }
                    if changed && tool == "atlas_status" {
                        stale = true;
                        stale_reason = Some("Disk sources or analysis settings changed; the reported cache has not been reanalyzed.".into());
                    } else if changed {
                        let snapshot = analyze::build(prepared, &settings, targets.clone())?;
                        self.verify_snapshot(project, &settings, &snapshot)?;
                        self.retain(root, snapshot);
                    } else {
                        cache_hit = true;
                    }
                }
                Err(error) if tool == "atlas_status" => {
                    stale = true;
                    stale_reason = Some(format!("{}: {}", error.code, error.message));
                }
                Err(error)
                    if matches!(
                        error.code,
                        "NOT_FOUND" | "FILE_EXCLUDED" | "SOURCE_LIMIT" | "SENSITIVE_PATH"
                    ) =>
                {
                    return Err(McpError::new(
                        "STALE_SOURCE",
                        "A cached input is missing, excluded or unavailable; use atlas_analyze_file with resetScope:true to select a new scope.",
                    ));
                }
                Err(error) => return Err(error),
            }
        }

        let requested = if tool == "atlas_analyze_file" {
            Some(source::admitted(
                query::text(payload, "path", 4096)?.expect("validated path"),
                &settings.analysis,
                true,
            )?)
        } else {
            None
        };
        let mut rebuild = false;
        if let Some(path) = &requested {
            if !targets.contains(path) {
                targets.push(path.clone());
                targets.sort();
                rebuild = true;
            }
        } else if targets.is_empty() && tool == "atlas_query" {
            // Old query callers can reuse existing UI source selections, while
            // only disk bytes are analyzed in this independent working set.
            if let Some(graph) = ui_graph {
                let candidates: BTreeSet<_> = graph
                    .nodes
                    .iter()
                    .filter(|node| !node.external && node.kind == "file")
                    .filter_map(|node| node.source.as_ref())
                    .filter_map(|anchor| {
                        source::admitted(&anchor.path, &settings.analysis, true).ok()
                    })
                    .collect();
                if candidates.len() > source::MAX_TARGETS {
                    return Err(McpError::new(
                        "ANALYSIS_REQUIRED",
                        "The UI graph exceeds the MCP working set; explicitly analyze the relevant files.",
                    ));
                }
                targets = candidates.into_iter().collect();
                rebuild = !targets.is_empty();
            }
        }
        if rebuild {
            let prepared = source::prepare(project, &settings, &catalog, &targets)?;
            let snapshot = analyze::build(prepared, &settings, targets)?;
            self.verify_snapshot(project, &settings, &snapshot)?;
            self.retain(root, snapshot);
            cache_hit = false;
        }

        let snapshot = self.snapshots.get(root);
        let empty = Graph {
            project: ProjectInfo {
                id: settings.project_id.clone(),
                root: root.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut result = match tool {
            "atlas_status" => status::response(&settings, snapshot),
            "atlas_analyze_file" => analyze::response(
                snapshot
                    .ok_or_else(|| McpError::new("ANALYSIS_REQUIRED", "No analysis snapshot."))?,
                requested.as_deref().expect("analyze path"),
                payload,
            )?,
            "atlas_query" => query::run(snapshot.map_or(&empty, |s| &s.graph), payload)?,
            "atlas_get_callers" | "atlas_get_callees" => {
                let graph = snapshot.ok_or_else(|| {
                    McpError::new("ANALYSIS_REQUIRED", "Analyze a source file first.")
                })?;
                relations::run(
                    &graph.graph,
                    payload,
                    if tool == "atlas_get_callers" {
                        "callers"
                    } else {
                        "callees"
                    },
                )?
            }
            _ => unreachable!("validated tool"),
        };
        let object = result.as_object_mut().expect("object tool result");
        object.insert("projectId".into(), json!(settings.project_id));
        object.insert(
            "snapshotId".into(),
            json!(snapshot.map(|s| &s.graph.snapshot_id)),
        );
        object.insert("sourceKind".into(), json!("disk"));
        object.insert("lineBase".into(), json!(0));
        object.insert("characterEncoding".into(), json!("utf-16"));
        object.insert("cacheHit".into(), json!(cache_hit));
        object.insert("stale".into(), json!(stale));
        object.insert("staleReason".into(), json!(stale_reason));
        object.insert(
            "currentSnapshotValid".into(),
            json!(snapshot.is_some() && !stale),
        );
        object.insert("coverage".into(), status::coverage(&catalog, snapshot));
        object.insert("analysisConfigId".into(), json!(settings.fingerprint));
        object.insert("complete".into(), json!(false));
        let response = serde_json::to_string(&result)
            .map_err(|_| McpError::new("SERIALIZE_ERROR", "Could not encode MCP result."))?;
        if response.len() > MAX_RESPONSE_BYTES {
            return Err(McpError::new(
                "RESPONSE_LIMIT",
                "Result exceeds 2 MiB; reduce limit or narrow the query.",
            ));
        }
        Ok(response)
    }

    fn verify_snapshot(
        &self,
        project: &Project,
        settings: &source::Settings,
        snapshot: &Snapshot,
    ) -> Result<()> {
        let latest = source::settings(project)?;
        if latest.project_id != settings.project_id || latest.fingerprint != settings.fingerprint {
            return Err(McpError::new(
                "STALE_SOURCE",
                "Project configuration changed during analysis.",
            ));
        }
        let catalog = source::catalog(project, &latest)?;
        let after = source::prepare(project, &latest, &catalog, &snapshot.targets)?;
        if after.fingerprint != snapshot.fingerprint {
            return Err(McpError::new(
                "STALE_SOURCE",
                "Source changed while analysis was running; retry.",
            ));
        }
        Ok(())
    }
}
