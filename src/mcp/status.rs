use super::{analyze::Snapshot, source};
use crate::model::Graph;
use serde_json::{Value, json};

pub(super) fn coverage(catalog: &source::Catalog, snapshot: Option<&Snapshot>) -> Value {
    let graph: Option<&Graph> = snapshot.map(|s| &s.graph);
    let total_files = catalog
        .sources
        .iter()
        .map(String::as_str)
        .chain(
            snapshot
                .into_iter()
                .flat_map(|s| s.source_paths.iter().map(String::as_str)),
        )
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let mut limitations = graph
        .map(|g| g.coverage.limitations.clone())
        .unwrap_or_default();
    limitations.push("incomplete-project: Empty results only describe the current bounded snapshot, not absence elsewhere in the project.".into());
    limitations.push("inventory-lower-bound: The host file index may be incomplete or still loading; totalFiles is a discovered lower bound.".into());
    if catalog.saturated {
        limitations.push("inventory-limit: Host discovery reached its 10000-entry limit.".into());
    }
    json!({
        "totalFiles":total_files,
        "totalFilesExact":false,
        "analyzedFiles":graph.map_or(0, |g| g.coverage.source_files_analyzed),
        "inputFiles":snapshot.map_or(0, |s| s.input_files),
        "complete":false,
        "inventoryComplete":false,
        "truncated":true,
        "limitations":limitations,
        "errors":graph.map(|g| &g.coverage.errors).cloned().unwrap_or_default(),
        "budgetExceeded":graph.map(|g| &g.coverage.budget_exceeded).cloned().unwrap_or_default(),
        "engine":graph.map(|g| &g.coverage),
    })
}

pub(super) fn response(settings: &source::Settings, snapshot: Option<&Snapshot>) -> Value {
    json!({
        "project":{"id":settings.project_id,"root":settings.root,
            "name":settings.root.rsplit('/').next().unwrap_or("project")},
        "mode":"on_demand",
        "cache":{"storage":"memory","persistent":false,"snapshotsPerProject":1,
            "maxProjects":2,"retainedFiles":snapshot.map(|s| s.targets.clone()).unwrap_or_default()},
        "limits":{"selectedFiles":source::MAX_TARGETS,"inputFiles":source::MAX_INPUTS.min(settings.analysis.max_files),
            "fileBytes":source::MAX_FILE_BYTES.min(settings.analysis.max_file_bytes),
            "inputBytes":source::MAX_INPUT_BYTES.min(settings.analysis.max_total_bytes),
            "responseBytes":2*1024*1024,"maxPageSize":100},
        "analysisConfigId":settings.fingerprint,
        "readOnly":true,
    })
}
