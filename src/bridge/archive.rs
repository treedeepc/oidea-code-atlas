//! Disk archive orchestration; the displayed Graph remains a bounded working set.
use super::*;
use crate::store::archive::{
    ArchiveBatch, ArchiveInput, ArchiveLimits, ArchiveProgress, ArchiveSummary,
};

const CURRENT_ARCHIVE: &str = ".atlas/cache/archive-current.json";
const POINTER_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Checkpoint {
    pub run_id: String,
    pub generation: u64,
    pub snapshot_id: String,
}

impl From<&ArchiveSummary> for Checkpoint {
    fn from(summary: &ArchiveSummary) -> Self {
        Self {
            run_id: summary.run_id.clone(),
            generation: summary.generation,
            snapshot_id: summary.snapshot_id.clone(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FilePageState {
    pub path: String,
    pub page: usize,
    pub total_pages: usize,
    pub next_cursor: Option<String>,
}

#[derive(Clone)]
pub(super) struct State {
    pub summary: ArchiveSummary,
    pub limits: ArchiveLimits,
    pub task_id: String,
    pub loaded_for_reading: bool,
    pub validating: bool,
    pub validation_cursor: Option<String>,
    pub file_page: Option<FilePageState>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Current {
    version: u32,
    project_id: String,
    root: String,
    config_hash: String,
    run_id: String,
    task_id: String,
}

pub(super) fn error(message: String) -> BridgeError {
    if let Some(raw) = message.strip_prefix("ARCHIVE_BUDGET:") {
        return BridgeError {
            code: "ARCHIVE_BUDGET".into(),
            message: "归档累计预算已达到上限，本批未提交；此前结果仍可读取。".into(),
            budget_exceeded: serde_json::from_str(raw.trim()).unwrap_or_default(),
            settings_update: None,
            global_ai_update: None,
        };
    }
    if message.starts_with("WORKING_SET:") {
        return BridgeError::new("WORKING_SET_LIMIT", message);
    }
    if message.starts_with("STATE_CHANGED:") || message.starts_with("INTEGRITY:") {
        return BridgeError::new("ANALYSIS_CHECKPOINT", message);
    }
    BridgeError::from(message)
}

pub(super) fn payload(session: &Session) -> Option<Value> {
    let archive = session.archive.as_ref()?;
    let summary = &archive.summary;
    if summary.project_id != session.workspace.config.project_id
        || summary.root != session.root
        || summary.config_hash != incremental::config_hash(&session.workspace.config.analysis)
    {
        return None;
    }
    Some(json!({
        "projectId":summary.project_id, "projectRoot":summary.root,
        "runId":summary.run_id, "taskId":archive.task_id,
        "configHash":summary.config_hash, "generation":summary.generation,
        "snapshotId":summary.snapshot_id,
        "workingSnapshotId":session.graph.as_ref().map(|graph| &graph.snapshot_id),
        "loadedForReading":archive.loaded_for_reading,
        "status":session.analysis_task.as_ref().filter(|task| task.id == archive.task_id)
            .map(|task| task.status.as_str()).unwrap_or("stored"),
        "completed":summary.progress.completed, "total":summary.progress.total,
        "retainedFiles":summary.progress.retained, "hasErrors":summary.error_count > 0,
        "errorCount":summary.error_count, "errors":summary.errors,
        "discoveryLimited":summary.progress.discovery_limited,
        "shardCount":summary.shard_count, "physicalBytes":summary.physical_bytes,
        "usage":{
            "maxFiles":summary.input_files, "maxFileBytes":summary.max_file_bytes,
            "maxTotalBytes":summary.input_bytes, "maxNodes":summary.node_count,
            "maxEdges":summary.edge_count, "maxNodeBytes":summary.node_bytes,
            "maxEdgeBytes":summary.edge_bytes, "maxGraphBytes":summary.graph_bytes
        },
        "filePage":archive.file_page.as_ref().filter(|_| archive.loaded_for_reading && session.analysis_mode == "on-demand"),
        "limits":archive.limits
    }))
}

pub(super) fn append(
    session: &Session,
    project: &Project,
    input: &ProjectInput,
    graph: &Graph,
    completed_files: &[String],
    progress: ArchiveProgress,
) -> Result<State> {
    let task = session
        .analysis_task
        .as_ref()
        .ok_or_else(|| BridgeError::new("ANALYSIS_TASK_NOT_FOUND", "归档提交缺少分析任务"))?;
    let previous = session
        .archive
        .as_ref()
        .filter(|archive| archive.task_id == task.id);
    let run_id = previous.map_or(task.id.as_str(), |archive| archive.summary.run_id.as_str());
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
    let summary = AtlasStore::new(&files, &session.root)
        .append_archive_batch(
            run_id,
            &ArchiveBatch {
                expected_generation: previous.map_or(0, |archive| archive.summary.generation),
                config_hash: incremental::config_hash(&session.workspace.config.analysis),
                graph,
                inputs: &inputs,
                completed_files: Some(completed_files),
                progress,
                limits: limits.clone(),
            },
        )
        .map_err(error)?;
    Ok(State {
        summary,
        limits,
        task_id: task.id.clone(),
        loaded_for_reading: false,
        validating: false,
        validation_cursor: None,
        file_page: None,
    })
}

fn valid_current(pointer: &Current) -> bool {
    pointer.version == 1
        && !pointer.project_id.is_empty()
        && !pointer.root.is_empty()
        && !pointer.config_hash.is_empty()
        && !pointer.run_id.is_empty()
        && pointer.run_id.len() <= 128
        && !pointer.task_id.is_empty()
        && pointer.task_id.len() <= 128
}

pub(super) fn save_current(project: &Project, state: &State) -> Result<()> {
    let summary = &state.summary;
    let pointer = Current {
        version: 1,
        project_id: summary.project_id.clone(),
        root: summary.root.clone(),
        config_hash: summary.config_hash.clone(),
        run_id: summary.run_id.clone(),
        task_id: state.task_id.clone(),
    };
    small_record::write(
        &HostFiles { project },
        CURRENT_ARCHIVE,
        Some(&pointer),
        POINTER_BYTES,
        valid_current,
    )
}

pub(super) fn load_current(
    project: &Project,
    root: &str,
    config: &AtlasConfig,
) -> Result<Option<State>> {
    let files = HostFiles { project };
    let expected_config = incremental::config_hash(&config.analysis);
    // A run starts with a generation-zero checkpoint. The manifest can be ahead of this
    // record after a crash or failed post-commit pointer write, including the final batch.
    let progress = incremental::load_progress(&files);
    if let Ok(Some(progress)) = &progress
        && progress.project_id == config.project_id
        && progress.config_hash == expected_config
        && let Some(checkpoint) = &progress.archive
        && let Some(summary) = AtlasStore::new(&files, root)
            .archive_summary(&checkpoint.run_id)
            .map_err(error)?
    {
        if summary.project_id != config.project_id
            || summary.root != root
            || summary.config_hash != expected_config
            || summary.generation < checkpoint.generation
            || summary.progress.completed < progress.cursor
        {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "归档提交与任务恢复记录不一致",
            ));
        }
        return Ok(Some(State {
            summary,
            limits: (&config.analysis).into(),
            task_id: progress
                .task
                .as_ref()
                .map_or_else(|| checkpoint.run_id.clone(), |task| task.id.clone()),
            loaded_for_reading: false,
            validating: false,
            validation_cursor: None,
            file_page: None,
        }));
    }
    let pointer: Option<Current> =
        small_record::read(&files, CURRENT_ARCHIVE, POINTER_BYTES, valid_current)?;
    let Some(pointer) = pointer else {
        return progress.map(|_| None);
    };
    if pointer.project_id != config.project_id
        || pointer.root != root
        || pointer.config_hash != expected_config
    {
        return Ok(None);
    }
    let Some(summary) = AtlasStore::new(&files, root)
        .archive_summary(&pointer.run_id)
        .map_err(error)?
    else {
        return Ok(None);
    };
    if summary.project_id != config.project_id
        || summary.root != root
        || summary.config_hash != expected_config
    {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "归档来源与当前项目或配置不匹配",
        ));
    }
    Ok(Some(State {
        summary,
        limits: (&config.analysis).into(),
        task_id: pointer.task_id,
        loaded_for_reading: false,
        validating: false,
        validation_cursor: None,
        file_page: None,
    }))
}

pub(super) fn verify_inputs(
    project: &Project,
    root: &str,
    config: &AnalysisConfig,
    inputs: &[ArchiveInput],
) -> Result<()> {
    let open: BTreeSet<_> = host::open_editors()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|editor| relative_path(root, &editor.path))
        .collect();
    for input in inputs {
        if !source_file(&input.path)
            || excluded(&input.path, config)
            || relative_path(root, &input.path).as_deref() != Some(input.path.as_str())
        {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "归档输入路径已无效或不在当前项目中",
            ));
        }
        let stat = project.stat(&input.path)?;
        if stat.kind != FileKind::File || stat.size > config.max_file_bytes as u64 {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "归档来源已变化或超过当前单文件上限",
            ));
        }
        let text = project.read_file(&input.path)?;
        let unsaved = open.contains(&input.path)
            && project.read_bytes(&input.path).map_or(true, |bytes| {
                String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}') != text
            });
        if text.len() as u64 != input.bytes
            || content_hash(&text) != input.hash
            || unsaved != input.unsaved
        {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "归档来源内容或未保存状态已变化，需要重新分析",
            ));
        }
    }
    Ok(())
}

pub(super) fn read_file(
    project: &Project,
    root: &str,
    config: &AtlasConfig,
    path: &str,
    current_inputs: &[InputFile],
) -> Result<Option<(Graph, State)>> {
    read_file_page(project, root, config, path, current_inputs, None)
}

pub(super) fn read_file_page(
    project: &Project,
    root: &str,
    config: &AtlasConfig,
    path: &str,
    current_inputs: &[InputFile],
    cursor: Option<&str>,
) -> Result<Option<(Graph, State)>> {
    let Some(mut archive) = load_current(project, root, config)? else {
        return Ok(None);
    };
    let files = HostFiles { project };
    let Some(mut page) = AtlasStore::new(&files, root)
        .archive_file_page(
            &archive.summary.run_id,
            path,
            cursor,
            &demand::effective_config(&config.analysis),
        )
        .map_err(error)?
    else {
        return Ok(None);
    };
    if page.generation != archive.summary.generation {
        return Ok(None);
    }
    verify_inputs(project, root, &config.analysis, &page.inputs)?;
    // Newly introduced configs, lockfiles or resolvable dependencies are also changes,
    // even when every previously committed input is byte-for-byte unchanged.
    if current_inputs.iter().any(|input| {
        !page.inputs.iter().any(|saved| {
            saved.path == input.path
                && saved.hash == content_hash(&input.text)
                && saved.unsaved == input.unsaved
                && saved.bytes == input.text.len() as u64
        })
    }) {
        return Ok(None);
    }
    if !page.graph.nodes.iter().any(|node| {
        node.kind == "file"
            && !node.external
            && node
                .source
                .as_ref()
                .is_some_and(|source| source.path == path)
    }) {
        return Ok(None);
    }
    archive.loaded_for_reading = true;
    if page.page_count > 1 {
        let snapshot = stable_id(
            "snapshot",
            &format!("{}\0{}\0{}", page.graph.snapshot_id, path, page.page_index),
        );
        page.graph.snapshot_id.clone_from(&snapshot);
        for source in page
            .graph
            .nodes
            .iter_mut()
            .filter_map(|node| node.source.as_mut())
            .chain(
                page.graph
                    .edges
                    .iter_mut()
                    .filter_map(|edge| edge.source.as_mut()),
            )
        {
            source.snapshot_id.clone_from(&snapshot);
        }
        archive.file_page = Some(FilePageState {
            path: path.into(),
            page: page.page_index,
            total_pages: page.page_count,
            next_cursor: page.next_cursor,
        });
    }
    Ok(Some((page.graph, archive)))
}
