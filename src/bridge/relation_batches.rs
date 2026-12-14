//! A single dense file uses bounded relation pages. Unpublished pages do not
//! advance the committed file cursor and can be replayed after interruption.
use super::*;
use crate::store::archive::{
    ArchiveBatch, ArchiveFileTransaction, ArchiveInput, ArchiveLimits, ArchiveProgress,
};

const MAX_PAGES: usize = 256;

#[derive(Clone, Debug)]
pub(super) struct RelationRun {
    input_hash: String,
    pending: Vec<analysis::RelationPartition>,
    transaction: Option<ArchiveFileTransaction>,
    pub saved_pages: usize,
}

fn identity(input: &ProjectInput, targets: &[String]) -> String {
    let inputs: BTreeMap<_, _> = input
        .files
        .iter()
        .map(|file| {
            (
                &file.path,
                (content_hash(&file.text), file.text.len(), file.unsaved),
            )
        })
        .collect();
    stable_id(
        "relation-page-inputs",
        &serde_json::to_string(&(
            &input.root,
            &input.project_id,
            &input.config,
            targets,
            inputs,
        ))
        .expect("serializable source credentials"),
    )
}

impl RelationRun {
    pub fn new(input: &ProjectInput, targets: &[String]) -> Self {
        Self {
            input_hash: identity(input, targets),
            pending: vec![analysis::RelationPartition::default()],
            transaction: None,
            saved_pages: 0,
        }
    }
    pub fn validate(&self, input: &ProjectInput, targets: &[String]) -> Result<()> {
        if targets.len() != 1 || self.input_hash != identity(input, targets) {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "关系分片期间源码、配置或上下文已变化；已提交文件保留，请重新分析",
            ));
        }
        Ok(())
    }
    pub fn partition(&self) -> analysis::RelationPartition {
        *self.pending.last().expect("active relation partition")
    }
    pub fn pending_pages(&self) -> usize {
        self.pending.len()
    }
    pub fn split(&mut self) -> Result<()> {
        if self.pending.len().saturating_add(self.saved_pages) >= MAX_PAGES {
            return Err(BridgeError::new(
                "WORKING_SET_LIMIT",
                "单文件关系分片达到 256 片运行边界；本文件尚未提交，此前文件保留",
            ));
        }
        let children = self.partition().split().ok_or_else(|| {
            BridgeError::new(
                "WORKING_SET_LIMIT",
                "单个关系来源仍超过最小分片窗口；本文件尚未提交，此前文件保留",
            )
        })?;
        self.pending.pop();
        self.pending.push(children[1]);
        self.pending.push(children[0]);
        Ok(())
    }
}

pub(super) fn pending_limited(graph: &Graph) -> bool {
    graph.coverage.limitations.iter().any(|line| {
        line.starts_with("pending-relation-byte-limit:")
            || line.starts_with("script-pending-limit:")
            || line.starts_with("java-pending-limit:")
            || line.starts_with("kotlin-pending-limit:")
            || line.starts_with("groovy-pending-limit:")
            || line.starts_with("polyglot-pending-limit:")
            || line.starts_with("python-pending-limit:")
            || line.starts_with("go-pending-limit:")
            || line.starts_with("php-pending-limit:")
            || line.starts_with("csharp-pending-limit:")
            || line.starts_with("native-pending-limit:")
            || line.starts_with("dart-pending-limit:")
            || line.starts_with("swift-pending-limit:")
            || line.starts_with("elixir-pending-limit:")
            || line.starts_with("haskell-pending-limit:")
            || line.starts_with("scala-pending-limit:")
            || line.starts_with("ruby-pending-limit:")
            || line.starts_with("odin-pending-limit:")
            || line.starts_with("zig-pending-limit:")
            || line.starts_with("objc-pending-limit:")
            || line.starts_with("procedural-pending-limit:")
            || line.starts_with("jvm-pending-limit:")
    })
}

pub(super) fn can_split(graph: &Graph) -> bool {
    let structural_edges = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "contains")
        .count();
    // Every relation page retains all containment edges. Once they occupy the entire
    // edge budget, refining the semantic partition cannot admit even one omitted edge.
    // Preserve saved-budget evidence instead of exhausting the partition depth and
    // turning a quota stop into a generic failed task.
    if graph.coverage.budget_exceeded.iter().any(|entry| {
        entry.code == "maxEdges" && entry.observed > entry.limit && structural_edges >= entry.limit
    }) {
        return false;
    }
    let has_relation_limit = pending_limited(graph)
        || graph.coverage.budget_exceeded.iter().any(|e| {
            matches!(
                e.code.as_str(),
                "maxEdges" | "maxEdgeBytes" | "maxGraphBytes"
            )
        });
    has_relation_limit
        && graph.coverage.budget_exceeded.iter().all(|e| {
            matches!(
                e.code.as_str(),
                "maxEdges" | "maxEdgeBytes" | "maxGraphBytes"
            )
        })
}

pub(super) fn analyze(
    run: Option<&RelationRun>,
    input: &ProjectInput,
    targets: &[String],
    demand: bool,
) -> std::result::Result<Graph, String> {
    match (run, demand) {
        (Some(run), true) => {
            analysis::analyze_demand_batch_partition(input, targets, run.partition())
        }
        (Some(run), false) => analysis::analyze_batch_partition(input, targets, run.partition()),
        (None, true) => analysis::analyze_demand_batch(input, targets),
        (None, false) => analysis::analyze_batch(input, targets),
    }
}

/// Returns None while pages are only staged, and Some only after the one file's
/// complete partition tree has been durably published in the archive head.
pub(super) fn stage(
    session: &Session,
    project: &Project,
    input: &ProjectInput,
    graph: &Graph,
    targets: &[String],
    progress: ArchiveProgress,
    run: &mut RelationRun,
) -> Result<Option<archive::State>> {
    run.validate(input, targets)?;
    let task = session
        .analysis_task
        .as_ref()
        .ok_or_else(|| BridgeError::new("ANALYSIS_TASK_NOT_FOUND", "关系分片缺少分析任务"))?;
    let previous = session.archive.as_ref().filter(|a| a.task_id == task.id);
    let run_id = previous.map_or(task.id.as_str(), |a| a.summary.run_id.as_str());
    let inputs: Vec<_> = input
        .files
        .iter()
        .map(|file| ArchiveInput {
            path: file.path.clone(),
            hash: content_hash(&file.text),
            unsaved: file.unsaved,
            bytes: file.text.len() as u64,
        })
        .collect();
    let limits = ArchiveLimits::from(&session.workspace.config.analysis);
    let files = HostFiles { project };
    let store = AtlasStore::new(&files, &session.root);
    let batch = ArchiveBatch {
        expected_generation: previous.map_or(0, |a| a.summary.generation),
        config_hash: incremental::config_hash(&session.workspace.config.analysis),
        graph,
        inputs: &inputs,
        completed_files: Some(targets),
        progress,
        limits: limits.clone(),
    };
    let token = match &run.transaction {
        Some(token) => store.stage_archive_file_transaction(token, &batch),
        None => store.begin_archive_file_transaction(run_id, &batch),
    }
    .map_err(archive::error)?;
    if run.pending.len() > 1 {
        run.transaction = Some(token);
        run.pending.pop();
        run.saved_pages += 1;
        return Ok(None);
    }
    archive::verify_inputs(
        project,
        &session.root,
        &session.workspace.config.analysis,
        &inputs,
    )?;
    let summary = store
        .commit_archive_file_transaction(&token)
        .map_err(archive::error)?;
    // Advance the last page only after publication. A failed verification or
    // commit leaves the previous token and active partition available to retry.
    run.transaction = Some(token);
    run.pending.pop();
    run.saved_pages += 1;
    Ok(Some(archive::State {
        summary,
        limits,
        task_id: task.id.clone(),
        loaded_for_reading: false,
        validating: false,
        validation_cursor: None,
        file_page: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge_limited_graph(kinds: &[&str]) -> Graph {
        let mut graph = Graph {
            edges: kinds
                .iter()
                .enumerate()
                .map(|(index, kind)| GraphEdge {
                    id: format!("edge-{index}"),
                    from: "parent".into(),
                    to: format!("child-{index}"),
                    kind: (*kind).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        graph.config.max_edges = 2;
        graph.coverage.record_budget("maxEdges", 2, 3, "edges");
        graph
    }

    #[test]
    fn containment_at_the_edge_limit_cannot_be_reduced_by_relation_pages() {
        let graph = edge_limited_graph(&["contains", "contains"]);
        let original = graph.coverage.budget_exceeded.clone();
        assert!(!can_split(&graph));
        assert_eq!(
            serde_json::to_value(&graph.coverage.budget_exceeded).unwrap(),
            serde_json::to_value(&original).unwrap(),
        );
        assert_eq!(original[0].code, "maxEdges");
        assert_eq!(original[0].limit, 2);
        assert_eq!(original[0].observed, 3);
    }

    #[test]
    fn semantic_edges_can_still_be_partitioned_with_structural_headroom() {
        let graph = edge_limited_graph(&["contains", "calls"]);
        assert!(can_split(&graph));
    }
}
