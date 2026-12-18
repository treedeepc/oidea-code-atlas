//! Atlas 与公开宿主 SDK 的边界：所有读写以调用窗口的项目为根。
use crate::{
    ai, analysis,
    language::{self, is_analysis_input, is_manifest_path, is_source_path},
    model::*,
    notes,
    store::{AtlasStore, Files},
};
use openidea_plugin::{Context, Error, Event, EventKind, FileKind, Invocation, Project, host};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const VIEW_ID: &str = "atlas";
// 宿主未分组插件视图的工具窗口 ID；网页不能提供其它窗口或宿主命令。
const TOOL_WINDOW_ID: &str = "plugin.treedeep.atlas.atlas";
fn analysis_timer(task_id: &str) -> String {
    stable_id("atlas-batch", task_id)
}
fn refresh_timer(project_id: &str) -> String {
    stable_id("atlas-refresh", project_id)
}
const MAX_INPUT_BYTES: usize = 1024 * 1024;
const MAX_EXTERNAL_LINK_BYTES: usize = 8192;
// OpenIDEA 0.1.59 bounds every project.find_files query independently of its requested limit.
const HOST_FIND_FILES_LIMIT: usize = 10_000;

fn discovery_query_saturated(found: usize, configured_limit: usize) -> bool {
    found
        >= configured_limit
            .saturating_add(1)
            .min(HOST_FIND_FILES_LIMIT)
}

mod agent_results;
mod ai_scope;
mod analysis_notes;
mod api_authorization;
mod archive;
mod batch_schedule;
mod demand;
mod document;
mod global_ai;
mod incremental;
mod mcp_workspace;
mod novel;
mod overview;
mod relation_batches;
mod runtime_view;
mod scope;
mod search;
mod settings;
mod small_record;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub budget_exceeded: Vec<BudgetExceeded>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings_update: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_ai_update: Option<Value>,
}
type Result<T> = std::result::Result<T, BridgeError>;

impl BridgeError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        let message = message.into();
        let budget_exceeded = budget_evidence(std::slice::from_ref(&message));
        Self {
            code: code.into(),
            message,
            budget_exceeded,
            settings_update: None,
            global_ai_update: None,
        }
    }
}
impl From<String> for BridgeError {
    fn from(message: String) -> Self {
        if let Some((code, text)) = message.split_once(": ")
            && !code.is_empty()
            && code.chars().all(|c| c.is_ascii_uppercase() || c == '_')
        {
            return Self::new(code, text);
        }
        let code = if message.contains("permission denied") {
            "PERMISSION_DENIED"
        } else if message.to_ascii_lowercase().contains("revision")
            || message.to_ascii_lowercase().contains("stale")
            || message.contains("保存冲突")
        {
            "STALE_REVISION"
        } else {
            "STORAGE_ERROR"
        };
        Self::new(code, message)
    }
}
impl From<Error> for BridgeError {
    fn from(error: Error) -> Self {
        if let Error::Failed(message) | Error::Invalid(message) = &error
            && let Some((code, text)) = message.split_once(": ")
            && !code.is_empty()
            && code.chars().all(|c| c.is_ascii_uppercase() || c == '_')
        {
            return Self::new(code, text);
        }
        let code = match error {
            Error::Denied(_) => "PERMISSION_DENIED",
            Error::Stale => "STALE_SOURCE",
            Error::NotFound(_) => "NOT_FOUND",
            Error::Invalid(_) => "INVALID_REQUEST",
            Error::Cancelled => "CANCELLED",
            Error::Failed(_) => "HOST_ERROR",
        };
        Self::new(code, error.to_string())
    }
}
impl From<BridgeError> for Error {
    fn from(error: BridgeError) -> Self {
        Error::Failed(format!("{}: {}", error.code, error.message))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    request_id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    payload: Value,
}

// SDK 已执行 canonical path 与权限校验；这里再将成果写入限制为 .atlas，防止 UI 改写源码。
pub struct HostFiles<'a> {
    pub project: &'a Project,
}
impl Files for HostFiles<'_> {
    fn read(&self, path: &str) -> std::result::Result<Option<String>, String> {
        atlas_path(path)?;
        match self.project.read_file(path) {
            Ok(text) => Ok(Some(text)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
    fn write(&self, path: &str, text: &str) -> std::result::Result<(), String> {
        atlas_path(path)?;
        self.project
            .write_file(path, text)
            .map_err(|error| error.to_string())
    }
}

fn atlas_path(path: &str) -> std::result::Result<(), String> {
    let normalized = path.replace('\\', "/");
    if !normalized.starts_with(".atlas/")
        || normalized.split('/').any(|s| s == ".." || s.is_empty())
    {
        return Err("INVALID_PATH: Atlas 成果只能写入当前项目 .atlas/".into());
    }
    Ok(())
}

struct Session {
    root: String,
    workspace: WorkspaceData,
    graph: Option<Graph>,
    warnings: Vec<String>,
    status: String,
    dirty: bool,
    // 设置已提交但目录尚未按新分析参数刷新；与普通源码变动的 dirty 分开。
    settings_refresh_pending: bool,
    // Latest in-memory document state; distinct from the manually saved workspace view.
    runtime_view: runtime_view::Cache,
    progress: Option<incremental::AnalysisProgress>,
    // 后台新图与当前展示的完整地图隔离：未完成前不破坏现有上下游关系。
    staging_graph: Option<Graph>,
    analysis_task: Option<incremental::AnalysisTask>,
    analysis_mode: String,
    demand: demand::DemandState,
    scope_analysis: Option<scope::ScopeRun>,
    archive: Option<archive::State>,
}

// 范围是阅读意图，源码节点仍使用原有包、目标和模块身份，不能伪造目录节点。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnalysisSelection {
    kind: String,
    path: String,
    label: String,
}
impl AnalysisSelection {
    fn file(path: String) -> Self {
        let label = path.rsplit('/').next().unwrap_or(&path).to_string();
        Self {
            kind: "file".into(),
            path,
            label,
        }
    }
    fn is_file(&self) -> bool {
        self.kind == "file"
    }
    fn focus_mode(&self) -> &'static str {
        if self.is_file() {
            "file-relations"
        } else {
            "path-relations"
        }
    }
    fn contains_path(&self, path: &str) -> bool {
        if self.is_file() {
            return path == self.path;
        }
        if self.kind == "layer" {
            // “解析当前”只分析当前目录的直接源码文件（Rust 包括 mod.rs）。
            // 兄弟形式的 src/foo.rs 作为当前目录的声明入口，不递归到 foo/bar.rs。
            return path
                .rsplit_once('/')
                .map_or(self.path.is_empty(), |(dir, _)| dir == self.path)
                || !self.path.is_empty() && path == format!("{}.rs", self.path);
        }
        self.path.is_empty() || path.starts_with(&format!("{}/", self.path))
    }
}

// 仅在本次宿主会话暂存；页面确认后删除，不写入项目成果或覆盖持久化视图。
struct PendingFileFocus {
    command_id: String,
    project_id: String,
    selection: AnalysisSelection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IncomingChunk {
    project_id: String,
    transfer_id: String,
    index: usize,
    total: usize,
    chunk: String,
}

struct IncomingTransfer {
    root: String,
    project_id: String,
    request_id: String,
    parts: Vec<Option<String>>,
    bytes: usize,
    created: Instant,
}

#[derive(Default)]
pub struct AtlasBridge {
    mcp: crate::mcp::Service,
    sessions: BTreeMap<String, Session>,
    streams: ai::Streams,
    novel_job: Option<novel::Job>,
    reading_documents: BTreeMap<String, document::Pending>,
    grants: Vec<String>,
    cancelled_requests: BTreeSet<(String, String)>,
    incoming: BTreeMap<String, IncomingTransfer>,
    host_receivers: BTreeMap<(String, String), agent_results::HostReceiver>,
    pending_file_focus: BTreeMap<String, PendingFileFocus>,
    // 当前阅读文件参与后续刷新调度；不是成果配置，也不改写保存的视图。
    file_analysis_roots: BTreeMap<String, AnalysisSelection>,
    // 首次打开可能错过即时通知，ready 必须仍能显示文件命令失败原因。
    file_analysis_errors: BTreeMap<String, BridgeError>,
    // 独立于目录刷新警告；配置迁移提示绑定项目身份与成果修订，保存成功后旧错误自然失效。
    config_upgrade_notices: BTreeMap<String, (String, u64, String)>,
    file_focus_sequence: u64,
}

impl AtlasBridge {
    pub fn activate(&mut self, context: &Context) -> std::result::Result<(), Error> {
        self.grants = context.capabilities.clone();
        let granted = |capability: &str| self.grants.iter().any(|grant| grant == capability);
        // Global settings work without an open project or project/editor/event grants.
        if !granted("events") {
            return Ok(());
        }
        host::subscribe(EventKind::ProjectClosed)?;
        if granted("project.read") {
            // SDK path subscriptions accept at most 64 filters. The event handler
            // applies language::is_analysis_input and excludes .atlas/build outputs.
            host::subscribe_paths_with_options(
                "files-changed",
                &openidea_plugin::SubscriptionOptions {
                    globs: vec!["**/*".into()],
                    debounce_ms: Some(500),
                },
            )?;
            host::subscribe(EventKind::FileSaved)?;
            if granted("editor.read") {
                host::subscribe_paths("document-changed", &["**/*"])?;
            }
        }
        Ok(())
    }

    pub fn deactivate(&mut self) {
        self.mcp.clear();
        self.novel_job = None;
        self.reading_documents.clear();
        host::cancel_schedule("atlas-reading-expire");
        self.streams = ai::Streams::default();
        self.incoming.clear();
        self.host_receivers.clear();
        self.pending_file_focus.clear();
        self.file_analysis_roots.clear();
        self.file_analysis_errors.clear();
        self.config_upgrade_notices.clear();
        for session in self.sessions.values() {
            host::cancel_schedule(&ai::stream_timer(&session.workspace.config.project_id));
            host::cancel_schedule(&refresh_timer(&session.workspace.config.project_id));
            if let Some(task) = &session.analysis_task {
                host::cancel_schedule(&analysis_timer(&task.id));
            }
            host::cancel_schedule(&ai::host_result_timer(&session.workspace.config.project_id));
        }
        // 停用后同一实例再次激活也必须重新绑定，不能留下无定时器的运行态。
        self.sessions.clear();
    }

    fn bind(&mut self, project: &Project) -> Result<String> {
        self.bind_with_global_repair(project, false)
    }

    fn bind_with_global_repair(
        &mut self,
        project: &Project,
        allow_global_repair: bool,
    ) -> Result<String> {
        let root = normalize_root(&project.root()?);
        if self.sessions.contains_key(&root) {
            return Ok(root);
        }
        let files = HostFiles { project };
        let store = AtlasStore::new(&files, &root);
        let mut workspace = self.load_workspace(project, &root)?;
        let mut warnings = Vec::new();
        // 旧项目设置只在全局配置首次建立时迁移；已经存在的全局值始终优先。
        if self.grants.iter().any(|grant| grant == "storage") {
            match global_ai::get() {
                Ok(Some(config)) => workspace.config.ai = config,
                // A full save writes its validated model after the project checks.
                Ok(None)
                    if !allow_global_repair
                        && global_ai::is_legacy_config(&workspace.config.ai) =>
                {
                    global_ai::set(&workspace.config.ai)?;
                }
                Ok(None) => {}
                Err(error) if allow_global_repair && error.code == "GLOBAL_MODEL_CONFIG" => {}
                Err(error) => return Err(error),
            }
        }
        // 默认按需阅读：握手不装载可能几十 MiB 的旧全图/阶段图。
        // 旧缓存留在磁盘，用户显式选择全项目分析时才处理该工作流。
        let graph: Option<Graph> = None;
        // Wasm 实例可能被回收。流连接不能恢复，不能将磁盘上的 streaming 伪装成仍在运行。
        let mut interrupted = false;
        for request in &mut workspace.requests {
            if request.status == "streaming"
                || (request.status == "pending" && request.api_authorization.is_none())
            {
                request.status = "failed".into();
                request.error = Some("Atlas 实例已重新加载，原流连接已结束；请重新请求。".into());
                interrupted = true;
            }
        }
        if interrupted {
            let revision = workspace.revision;
            if let Err(error) = store.save_current(&mut workspace, revision) {
                warnings.push(format!("中断状态尚未保存：{error}"));
            }
        }
        let mut analysis_task = incremental::load_task(&files, &workspace.config.project_id)
            .unwrap_or_else(|error| {
                warnings.push(format!("上次任务记录暂不可用：{}", error.message));
                None
            });
        if let Some(task) = &mut analysis_task
            && task.status == "running"
        {
            task.status = "cancelled".into();
            task.reason = Some("interrupted".into());
            warnings.push(
                "上次分析已暂停；可明确选择“继续分析”从已保存进度开始，不会自动扫描。".into(),
            );
        }
        // 只读小检查点，不读取阶段图。休眠/崩溃后的宿主 ready 仍然是按需目录清单。
        let checkpoint = incremental::resumable_checkpoint(
            &files,
            &workspace.config.project_id,
            &workspace.config.analysis,
        );
        if let Err(error) = &checkpoint {
            warnings.push(error.message.clone());
        }
        if let Ok(Some(progress)) = checkpoint {
            if analysis_task
                .as_ref()
                .is_some_and(|task| task.mode.as_deref() == Some("full") || task.mode.is_none())
            {
                let task = analysis_task.as_mut().expect("checked task");
                task.mode = Some("full".into());
                // Checkpoint counts describe committed work; the matching terminal task keeps
                // the stop reason and attempted/budget evidence across a plugin reload.
                let previous = progress
                    .task
                    .as_ref()
                    .filter(|record| record.id == task.id)
                    .and(task.result.as_ref());
                task.result = Some(incremental::ScopeResult {
                    completed: progress.cursor,
                    attempted: previous.map_or(progress.cursor, |result| {
                        result.attempted.max(progress.cursor).min(progress.total)
                    }),
                    total: progress.total,
                    retained_files: previous
                        .map_or(0, |result| result.retained_files.min(progress.cursor)),
                    unread: progress.total - progress.cursor,
                    budget_exceeded: previous
                        .map(|result| result.budget_exceeded.clone())
                        .unwrap_or_default(),
                });
            }
        } else if let Some(task) = &mut analysis_task {
            // 失效或删除的进度不能再显示“可续扫”。
            if task.mode.as_deref() == Some("full") && task.status != "completed" {
                task.result = None;
            }
        }
        let archived =
            archive::load_current(project, &root, &workspace.config).unwrap_or_else(|error| {
                warnings.push(format!("归档索引暂不可用：{}", error.message));
                None
            });
        let dirty = true;
        let status = "empty".into();
        self.sessions.insert(
            root.clone(),
            Session {
                root: root.clone(),
                workspace,
                graph,
                warnings,
                status,
                // 首次 ready 只列出目录；旧大图留在磁盘，避免握手读取及重复序列化。
                dirty,
                settings_refresh_pending: false,
                runtime_view: crate::bridge::runtime_view::Cache::default(),
                progress: None,
                staging_graph: None,
                analysis_task,
                analysis_mode: "on-demand".into(),
                demand: demand::DemandState::default(),
                scope_analysis: None,
                archive: archived,
            },
        );
        Ok(root)
    }

    fn load_workspace(&mut self, project: &Project, root: &str) -> Result<WorkspaceData> {
        let files = HostFiles { project };
        let store = AtlasStore::new(&files, root);
        let (mut workspace, upgrade) = store.load_with_config_upgrade()?;
        if upgrade.needs_save {
            let revision = workspace.revision;
            let notice = match store.save_current(&mut workspace, revision) {
                Ok(()) if upgrade.budget_defaults_upgraded => Some(
                    "已自动升级并保存旧版默认分析预算；自定义功能、排除路径和阅读记录已保留。"
                        .into(),
                ),
                Ok(()) => None,
                Err(error) => Some(format!(
                    "新版配置已在本次会话应用，但自动保存未完成：{error}。解决上述问题后刷新 Atlas 可重试。"
                )),
            };
            if let Some(message) = notice {
                self.config_upgrade_notices.insert(
                    root.into(),
                    (
                        workspace.config.project_id.clone(),
                        workspace.revision,
                        message,
                    ),
                );
            } else {
                self.config_upgrade_notices.remove(root);
            }
        }
        Ok(workspace)
    }

    fn state(&self, session: &Session) -> Value {
        // MCP 上下文查询保持只读；握手事实仅作为会话展示信息，不增加成果修订。
        let mut workspace = session.workspace.clone();
        for request in &mut workspace.requests {
            if self
                .host_receivers
                .get(&(session.root.clone(), request.id.clone()))
                .is_some_and(|receiver| receiver.context_received)
            {
                let delivery = request
                    .host_agent
                    .get_or_insert_with(HostAgentDelivery::default);
                delivery.mcp_available = true;
                delivery.context_received = true;
            }
        }
        // 使用量只属于当前已提交的解析结果；目录刷新、全图任务或旧快照不能借用上次读数。
        let scope_state = incremental::scope_state(session);
        let progress_result = session
            .analysis_task
            .as_ref()
            .and_then(|task| task.result.as_ref());
        let analysis_usage = session.demand.analysis_usage.as_ref().filter(|usage| {
            matches!(session.analysis_mode.as_str(), "on-demand" | "scope")
                && usage.get("projectId").and_then(Value::as_str)
                    == Some(session.workspace.config.project_id.as_str())
                && session.graph.as_ref().is_some_and(|graph| {
                    usage.get("snapshotId").and_then(Value::as_str)
                        == Some(graph.snapshot_id.as_str())
                })
        });
        json!({
            "graph":session.graph,"workspace":workspace,"projectRoot":session.root,
            "analysisTask":session.analysis_task,"analysisMode":session.analysis_mode,
            "analysisResume":incremental::resume_notice(session.analysis_task.as_ref()),
            "analysisUsage":analysis_usage,
            "analysisArchive":archive::payload(session),
            "demandScope":scope_state,
            "activeAnalysisConfig":(session.analysis_mode == "on-demand")
                .then(|| demand::effective_config(&session.workspace.config.analysis)),
            "analysisProgress":session.progress.as_ref().map(|p| json!({
                "phase":if p.cursor == 0 {"preparing"} else {"analyzing"},
                "completed":progress_result.map_or(p.cursor, |result| result.completed),
                "attempted":progress_result.map_or(p.cursor, |result| result.attempted),
                "total":p.total,
                "batchSize":p.batch_size(),
                "relationPages":p.relation_pages(),
                "resumable":scope_state.is_none(),
            })),
            "analysisBudgetDefaults":AnalysisConfig::default(),
            "projectId":session.workspace.config.project_id,"status":if session.settings_refresh_pending { "stale" } else { session.status.as_str() },
            "warnings":session.warnings.iter().chain(
                self.config_upgrade_notices.get(&session.root)
                    .filter(|(project_id, revision, _)| project_id == &session.workspace.config.project_id && *revision == session.workspace.revision)
                    .map(|(_, _, message)| message)
            ).collect::<Vec<_>>(),
            "hostReceivers":self.host_result_state(session),
            "overview":self.overview_state(session),
            "fileAnalysisError":self.file_analysis_errors.get(&session.root),
            "pendingFileFocus":self.pending_file_focus.get(&session.root).and_then(|pending| {
                if pending.project_id != session.workspace.config.project_id {
                    return None;
                }
                let node = selection_file_node(session, &pending.selection)?;
                Some(json!({"commandId":pending.command_id,"nodeId":node.id,"focusMode":pending.selection.focus_mode(),
                    "analysisScope":pending.selection,
                    "projectId":session.workspace.config.project_id,
                    "snapshotId":session.graph.as_ref().map(|graph| &graph.snapshot_id)}))
            }),
            "capabilities":{
                "hostAgentPrefill":true,"hostAgentExecution":false,"hostAgentLifecycle":false,
                "hostAgentResultFile":true,"hostAgentResultImport":true,"compatibleApi":true,
                "semantic":true,"externalSources":true,"cargoMetadata":true,"streaming":true,"cancel":true,
                "runtimeViewCheckpoint":true,
                "apiSecretSet":self.grants.iter().any(|grant| grant == "secrets")
                    .then(|| host::secret_is_set(ai::SECRET_NAME)),
                "windowModeRequests":true,"windowModes":["window","float","dockPinned"],
                "windowModeStatus":"host-command-required",
                "backend":session.workspace.config.ai.mode,"granted":self.grants
            }
        })
    }

    fn post(
        &self,
        request_id: Option<&str>,
        kind: &str,
        data: Value,
    ) -> std::result::Result<(), Error> {
        let project_id = data
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let message =
            json!({"requestId":request_id,"type":kind,"ok":true,"data":data,"error":null})
                .to_string();
        if message.len() <= MAX_INPUT_BYTES {
            return host::post_view_message(VIEW_ID, &message);
        }
        // SDK 单条上限 8 MiB。大状态通过透明分片传输，业务层仍收到完整原始 envelope。
        if message.len() > 96 * 1024 * 1024 {
            return Err(Error::Invalid(
                "MESSAGE_LIMIT: 完整视图数据超过 96 MiB，请缩小分析范围或导出归档部分成果".into(),
            ));
        }
        let mut chunks = Vec::new();
        let mut start = 0;
        while start < message.len() {
            let mut end = (start + 256 * 1024).min(message.len());
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            chunks.push(&message[start..end]);
            start = end;
        }
        if chunks.len() > 385 {
            return Err(Error::Invalid(
                "MESSAGE_LIMIT: 视图传输超过 385 个片段".into(),
            ));
        }
        let transfer_id = stable_id("transfer", &message);
        for (index, chunk) in chunks.iter().enumerate() {
            let envelope = json!({"requestId":request_id,"type":"transport-chunk","ok":true,"error":null,
                "data":{"projectId":project_id,"transferId":transfer_id,"index":index,"total":chunks.len(),"chunk":chunk}});
            host::post_view_message(VIEW_ID, &envelope.to_string())?;
        }
        Ok(())
    }

    fn post_error(
        &self,
        request_id: Option<&str>,
        kind: &str,
        error: &BridgeError,
    ) -> std::result::Result<(), Error> {
        host::post_view_message(
            VIEW_ID,
            &json!({
                "requestId":request_id,"type":kind,"ok":false,"data":null,"error":error
            })
            .to_string(),
        )
    }

    pub fn handle_message(
        &mut self,
        raw: &str,
        ctx: &Invocation,
    ) -> std::result::Result<(), Error> {
        if raw.len() > MAX_INPUT_BYTES {
            return self.post_error(
                None,
                "error",
                &BridgeError::new("MESSAGE_LIMIT", "消息超过 1 MiB"),
            );
        }
        let mut message: Message = match serde_json::from_str(raw) {
            Ok(message) => message,
            Err(_) => {
                return self.post_error(
                    None,
                    "error",
                    &BridgeError::new("INVALID_MESSAGE", "消息必须包含 requestId、type、payload"),
                );
            }
        };
        if message.request_id.is_empty()
            || message.request_id.len() > 200
            || message.kind.len() > 80
        {
            return self.post_error(
                None,
                "error",
                &BridgeError::new("INVALID_MESSAGE", "消息关联 ID 或操作名无效"),
            );
        }
        if message.kind == "transport-chunk" {
            let request_id = message.request_id.clone();
            match self.assemble_message(message, ctx) {
                Ok(Some(complete)) => message = complete,
                Ok(None) => return Ok(()),
                Err(error) => return self.post_error(Some(&request_id), "error", &error),
            }
        }
        if message.kind.starts_with("novel-") {
            let response = if message.kind == "novel-document" {
                self.read_document(ctx, &message.payload)
            } else {
                self.novel_message(&message.kind, &message.payload)
            };
            return match response {
                Ok(data) => self.post(Some(&message.request_id), &message.kind, data),
                Err(error) => self.post_error(Some(&message.request_id), &message.kind, &error),
            };
        }
        // Model connections belong to plugin storage, independently of any project or graph.
        if matches!(message.kind.as_str(), "get-ai-config" | "save-ai-config") {
            let result = if message.kind == "get-ai-config" {
                self.global_model_settings()
            } else {
                self.save_global_model_settings(&message.payload)
            };
            return match result {
                Ok(data) => self.post(Some(&message.request_id), &message.kind, data),
                Err(error) => self.post_error(Some(&message.request_id), &message.kind, &error),
            };
        }
        let allow_global_repair = message.kind == "save-config"
            && matches!(
                message.payload.get("analysisOnly"),
                None | Some(Value::Bool(false))
            );
        let action = |this: &mut Self, session: &mut Session, project: &Project| {
            if let Err(error) = validate_ui_context(session, &message) {
                if error.code == "NO_GRAPH" && session.graph.is_none() {
                    if session.progress.is_some() {
                        return Err(BridgeError::new(
                            "ANALYSIS_BUSY",
                            "当前分析任务尚未产生可读取的结果；可以先停止，再按需阅读",
                        ));
                    }
                    // 宿主可回收 Wasm 实例而保留页面。只在项目/目录身份已通过校验后
                    // 恢复轻量清单；旧快照操作仍失败，由页面重新绑定真实目录节点。
                    this.refresh_demand(session, project, false)?;
                    let _ = this.post(None, "state", this.state(session));
                }
                return Err(error);
            }
            let previous_snapshot = session
                .graph
                .as_ref()
                .map(|graph| graph.snapshot_id.clone());
            let result = this.dispatch(
                session,
                project,
                &message.kind,
                &message.payload,
                &message.request_id,
            );
            if result.is_err()
                && session.graph.as_ref().map(|graph| &graph.snapshot_id)
                    != previous_snapshot.as_ref()
            {
                // 按需准备可能已产生新图；后续AI/保存失败仍需同步真实快照，避免页面持有旧版本。
                // 这只是状态同步，不能代替该请求的错误回执。
                let _ = this.post(None, "state", this.state(session));
            }
            result
        };
        let result = self.with_session_policy(ctx, allow_global_repair, action);
        match result {
            Ok(data) => self.post(Some(&message.request_id), &message.kind, data),
            Err(error) => self.post_error(Some(&message.request_id), &message.kind, &error),
        }?;
        if message.kind == "ready" {
            self.notify_document(ctx)?;
        }
        Ok(())
    }

    fn assemble_message(&mut self, message: Message, ctx: &Invocation) -> Result<Option<Message>> {
        let chunk: IncomingChunk = decode(message.payload)?;
        let project = ctx
            .project()
            .ok_or_else(|| BridgeError::new("NO_PROJECT", "导入需要打开项目"))?;
        let root = self.bind(&project)?;
        let project_id = self
            .sessions
            .get(&root)
            .expect("bound session")
            .workspace
            .config
            .project_id
            .clone();
        if project_id != chunk.project_id {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "分片不属于当前调用项目",
            ));
        }
        let key = format!("{root}\n{}", chunk.transfer_id);
        let expired = self
            .incoming
            .get(&key)
            .is_some_and(|transfer| transfer.created.elapsed() > Duration::from_secs(30));
        self.incoming
            .retain(|_, transfer| transfer.created.elapsed() <= Duration::from_secs(30));
        if expired {
            return Err(BridgeError::new(
                "TRANSFER_EXPIRED",
                "分片传输超过 30 秒，请重试",
            ));
        }
        if chunk.transfer_id.is_empty()
            || chunk.transfer_id.len() > 100
            || chunk.total == 0
            || chunk.total > 80
            || chunk.index >= chunk.total
            || chunk.chunk.len() > 256 * 1024
        {
            self.incoming.remove(&key);
            return Err(BridgeError::new(
                "TRANSFER_INVALID",
                "分片标识、序号或大小不合法",
            ));
        }
        if let Some(transfer) = self.incoming.get(&key) {
            if transfer.request_id != message.request_id
                || transfer.project_id != chunk.project_id
                || transfer.parts.len() != chunk.total
            {
                self.incoming.remove(&key);
                return Err(BridgeError::new(
                    "TRANSFER_CONFLICT",
                    "同一传输的请求或项目属性不一致",
                ));
            }
            if let Some(previous) = &transfer.parts[chunk.index] {
                if previous == &chunk.chunk {
                    return Ok(None);
                }
                self.incoming.remove(&key);
                return Err(BridgeError::new(
                    "TRANSFER_CONFLICT",
                    "重复分片内容不同，整条传输已丢弃",
                ));
            }
        } else {
            if self.incoming.len() >= 4 {
                return Err(BridgeError::new(
                    "TRANSFER_LIMIT",
                    "同时最多接收四条分片消息",
                ));
            }
            self.incoming.insert(
                key.clone(),
                IncomingTransfer {
                    root,
                    project_id: chunk.project_id,
                    request_id: message.request_id,
                    parts: vec![None; chunk.total],
                    bytes: 0,
                    created: Instant::now(),
                },
            );
        }
        let used: usize = self.incoming.values().map(|transfer| transfer.bytes).sum();
        if used.saturating_add(chunk.chunk.len()) > 20 * 1024 * 1024 {
            self.incoming.remove(&key);
            return Err(BridgeError::new("TRANSFER_LIMIT", "分片总量超过 20 MiB"));
        }
        let transfer = self.incoming.get_mut(&key).expect("known transfer");
        transfer.bytes += chunk.chunk.len();
        transfer.parts[chunk.index] = Some(chunk.chunk);
        if transfer.parts.iter().any(Option::is_none) {
            return Ok(None);
        }
        let transfer = self.incoming.remove(&key).expect("complete transfer");
        let mut raw = String::with_capacity(transfer.bytes);
        for part in transfer.parts.into_iter().flatten() {
            raw.push_str(&part);
        }
        // 完整重组和项目检查前绝不执行导入或保存；分片不能用来嵌套消息或更换 requestId。
        let complete: Message = serde_json::from_str(&raw)
            .map_err(|_| BridgeError::new("INVALID_MESSAGE", "重组后的消息不是有效 JSON"))?;
        if complete.request_id != transfer.request_id
            || complete.kind == "transport-chunk"
            || complete.kind.len() > 80
            || complete
                .payload
                .get("projectId")
                .and_then(Value::as_str)
                .is_some_and(|id| id != transfer.project_id)
        {
            return Err(BridgeError::new(
                "TRANSFER_CONFLICT",
                "重组消息改变了请求或项目归属",
            ));
        }
        Ok(Some(complete))
    }

    fn with_session<T>(
        &mut self,
        ctx: &Invocation,
        action: impl FnOnce(&mut Self, &mut Session, &Project) -> Result<T>,
    ) -> Result<T> {
        self.with_session_policy(ctx, false, action)
    }

    fn with_session_policy<T>(
        &mut self,
        ctx: &Invocation,
        allow_global_repair: bool,
        action: impl FnOnce(&mut Self, &mut Session, &Project) -> Result<T>,
    ) -> Result<T> {
        // 永远从本次 invocation 取得项目；不使用“最近项目”或源码外部库目录替换成果根。
        let project = ctx
            .project()
            .ok_or_else(|| BridgeError::new("NO_PROJECT", "请先在 OpenIDEA 打开项目"))?;
        let root = self.bind_with_global_repair(&project, allow_global_repair)?;
        let mut session = self.sessions.remove(&root).expect("bound session");
        let result = (|| {
            // 每次调用都以插件级存储为准，避免切换已打开的项目时使用旧模型。
            let global = if self.grants.iter().any(|grant| grant == "storage") {
                match global_ai::get() {
                    Ok(config) => config,
                    Err(error) if allow_global_repair && error.code == "GLOBAL_MODEL_CONFIG" => {
                        None
                    }
                    Err(error) => return Err(error),
                }
            } else {
                None
            };
            if let Some(config) = global
                && serde_json::to_value(&config).ok()
                    != serde_json::to_value(&session.workspace.config.ai).ok()
            {
                let active = session.workspace.requests.iter().any(|request| {
                    matches!(
                        request.status.as_str(),
                        "pending" | "handed-off" | "streaming"
                    )
                });
                if active {
                    let mut next = session.workspace.clone();
                    for request in &mut next.requests {
                        if matches!(
                            request.status.as_str(),
                            "pending" | "handed-off" | "streaming"
                        ) {
                            request.status = "cancelled".into();
                            request.api_authorization = None;
                            request.error = Some("AI 配置已更改，旧请求停止接收。".into());
                        }
                    }
                    next.config.ai = config;
                    let revision = session.workspace.revision;
                    // 先保存终态及新修订，再关闭处理器；写入失败不得留下无处理器的活动请求。
                    self.commit(&mut session, &project, next, revision)?;
                    let posted = self.post(None, "state", self.state(&session));
                    self.streams.cancel_project(&session.root);
                    self.host_receivers
                        .retain(|(root, _), _| root != &session.root);
                    host::cancel_schedule(&ai::stream_timer(&session.workspace.config.project_id));
                    host::cancel_schedule(&ai::host_result_timer(
                        &session.workspace.config.project_id,
                    ));
                    posted?;
                } else {
                    // 没有旧请求需要保存时，纯读取只同步生效配置，不额外创建成果修订。
                    session.workspace.config.ai = config;
                }
            }
            action(self, &mut session, &project)
        })();
        self.sessions.insert(root, session);
        result
    }

    fn commit(
        &self,
        session: &mut Session,
        project: &Project,
        mut next: WorkspaceData,
        revision: u64,
    ) -> Result<()> {
        if session.workspace.revision != revision {
            return Err(BridgeError::new(
                "STALE_REVISION",
                "成果已被其它操作更新；请重新加载后重试，编辑内容仍保留在界面",
            ));
        }
        // 先写不可变记录，再由存储层更新 manifest；失败不把内存状态冒充为已保存。
        AtlasStore::new(&HostFiles { project }, &session.root).save_current(&mut next, revision)?;
        if session
            .workspace
            .requests
            .iter()
            .any(|r| r.api_authorization.is_some())
            || next.requests.iter().any(|r| r.api_authorization.is_some())
        {
            Self::sync_api_status(&next);
        }
        session.workspace = next;
        Ok(())
    }

    fn refresh(&mut self, session: &mut Session, project: &Project) -> Result<()> {
        if let Some(task_id) = session
            .analysis_task
            .as_ref()
            .filter(|task| task.status == "running")
            .map(|task| task.id.clone())
        {
            self.cancel_bounded_refresh(session, project, &task_id)?;
        }
        session.scope_analysis = None;
        self.refresh_demand(session, project, true)?;
        session.settings_refresh_pending = false;
        Ok(())
    }

    fn current_graph<'a>(&self, session: &'a Session) -> Result<&'a Graph> {
        if session.dirty || session.settings_refresh_pending {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "源码已变化，请等待重新分析或点击刷新",
            ));
        }
        session.graph.as_ref().ok_or_else(|| {
            BridgeError::new(
                "NO_GRAPH",
                "工作区已重新载入，当前源码图尚未恢复；请更新目录后按需读取",
            )
        })
    }

    fn node(&self, session: &Session, id: &str) -> Result<GraphNode> {
        session
            .graph
            .as_ref()
            .and_then(|graph| graph.nodes.iter().find(|node| node.id == id))
            .cloned()
            .ok_or_else(|| BridgeError::new("NODE_NOT_FOUND", "节点已不存在，请刷新选择"))
    }

    // 仅供用户明确触发的编辑器跳转；当前图可以是正在续分析的缓存图，
    // 但该节点身份、项目归属与文件当前完整内容指纹必须全部吻合。
    fn verify_navigation_anchor(
        &self,
        session: &Session,
        project: &Project,
        anchor: &SourceAnchor,
    ) -> Result<String> {
        if anchor.project_id != session.workspace.config.project_id
            || !session.graph.as_ref().is_some_and(|graph| {
                graph
                    .nodes
                    .iter()
                    .any(|node| node.source.as_ref() == Some(anchor))
            })
        {
            return Err(BridgeError::new(
                "SOURCE_MISMATCH",
                "源码位置已不属于当前项目地图",
            ));
        }
        let source = read_source(
            project,
            &session.root,
            anchor,
            &session.workspace.config.analysis,
        )?;
        if content_hash(&source) != anchor.content_hash {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "文件已变化，请刷新地图后再跳转",
            ));
        }
        Ok(source)
    }

    fn verify_anchor(
        &self,
        session: &Session,
        project: &Project,
        anchor: &SourceAnchor,
    ) -> Result<String> {
        let graph = self.current_graph(session)?;
        if anchor.project_id != session.workspace.config.project_id
            || !graph
                .nodes
                .iter()
                .any(|node| node.source.as_ref() == Some(anchor))
        {
            return Err(BridgeError::new(
                "SOURCE_MISMATCH",
                "源码锚点不属于当前图快照",
            ));
        }
        let text = read_source(
            project,
            &session.root,
            anchor,
            &session.workspace.config.analysis,
        )?;
        if content_hash(&text) != anchor.content_hash {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "源码内容已变化；旧快照仅供历史阅读，请重新分析",
            ));
        }
        Ok(text)
    }

    fn select_node(&self, session: &Session, project: &Project, id: &str) -> Result<Value> {
        let node = self.node(session, id)?;
        let source = match &node.source {
            Some(anchor) => match self.verify_anchor(session, project, anchor) {
                Ok(text) => {
                    json!({"text":text,"path":anchor.path,"range":anchor.range,"available":true,"historical":false})
                }
                Err(error) => json!({"text":anchor.excerpt,"path":anchor.path,"range":anchor.range,
                    "available":false,"historical":true,"error":error.message}),
            },
            None => json!({"text":"","path":"","range":null,"available":false,"historical":false}),
        };
        let bound_notes = node
            .source
            .as_ref()
            .map(|a| notes::notes_for_anchor(&session.workspace, a, true))
            .unwrap_or_default();
        // 分析结果不能因同名符号混入别的项目或注册源；历史只在同一精确包身份内展示。
        let analyses: Vec<_> = session
            .workspace
            .analyses
            .iter()
            .filter_map(|record| {
                if record.scope_binding.as_ref().is_some_and(|binding| {
                    ai::scope::descriptor(&node)
                        .is_some_and(|scope| binding.scopes.contains(&scope))
                }) {
                    let mut displayed = record.clone();
                    if session
                        .graph
                        .as_ref()
                        .is_none_or(|graph| graph.snapshot_id != record.graph_snapshot_id)
                        || record
                            .anchors
                            .iter()
                            .any(|anchor| self.verify_anchor(session, project, anchor).is_err())
                    {
                        displayed.status = "historical".into();
                    }
                    return Some(displayed);
                }
                let anchor = node.source.as_ref()?;
                if !record
                    .anchors
                    .iter()
                    .any(|old| analysis_family(anchor, old))
                {
                    return None;
                }
                let mut displayed = record.clone();
                if source["historical"] == true
                    || !record
                        .anchors
                        .iter()
                        .any(|old| notes::same_source(anchor, old))
                    || session
                        .graph
                        .as_ref()
                        .is_none_or(|graph| graph.snapshot_id != record.graph_snapshot_id)
                {
                    displayed.status = "historical".into();
                }
                Some(displayed)
            })
            .collect();
        Ok(
            json!({"node":node,"source":source,"notes":bound_notes,"analyses":analyses,
            "projectId":session.workspace.config.project_id,"snapshotId":session.graph.as_ref().map(|g| &g.snapshot_id)}),
        )
    }

    fn dispatch(
        &mut self,
        session: &mut Session,
        project: &Project,
        kind: &str,
        payload: &Value,
        request_id: &str,
    ) -> Result<Value> {
        match kind {
            "ready" | "refresh" => {
                // 显式重新加载成果修订，才能从其它窗口/进程造成的保存冲突中恢复。
                let mut latest = self.load_workspace(project, &session.root)?;
                if self.grants.iter().any(|grant| grant == "storage")
                    && let Some(config) = global_ai::get()?
                {
                    latest.config.ai = config;
                }
                if latest.revision != session.workspace.revision
                    || serde_json::to_value(&latest.config).ok()
                        != serde_json::to_value(&session.workspace.config).ok()
                {
                    if latest.config.project_id != session.workspace.config.project_id {
                        let previous_project = &session.workspace.config.project_id;
                        host::cancel_schedule(&ai::stream_timer(previous_project));
                        host::cancel_schedule(&ai::host_result_timer(previous_project));
                        host::cancel_schedule(&refresh_timer(previous_project));
                        if let Some(task) = &session.analysis_task {
                            host::cancel_schedule(&analysis_timer(&task.id));
                        }
                        self.streams.cancel_project(&session.root);
                        self.host_receivers
                            .retain(|(root, _), _| root != &session.root);
                        self.pending_file_focus.remove(&session.root);
                        self.file_analysis_roots.remove(&session.root);
                        self.file_analysis_errors.remove(&session.root);
                        session.graph = None;
                        session.progress = None;
                        session.staging_graph = None;
                        session.analysis_task = None;
                        session.analysis_mode = "on-demand".into();
                        session.demand = demand::DemandState::default();
                        session.scope_analysis = None;
                        session.settings_refresh_pending = false;
                        session.runtime_view = runtime_view::Cache::default();
                    }
                    session.workspace = latest;
                    session.dirty = true;
                }
                if kind == "refresh" {
                    self.refresh(session, project)?;
                } else if session.progress.is_none() && (session.dirty || session.graph.is_none()) {
                    // 打开工作区仅构建真实文件清单，不自动恢复或启动全项目解析。
                    self.refresh_demand(session, project, false)?;
                }
                if let Err(error) = self.ensure_host_receivers(session) {
                    session.warnings.push(format!(
                        "自动结果接收暂不可用，可手动检查：{}",
                        error.message
                    ));
                }
                if kind == "ready" {
                    session.runtime_view.activate(payload)?;
                }
                Self::sync_api_status(&session.workspace);
                let mut state = self.state(session);
                if kind == "ready" {
                    // Only a new document needs the transient handoff. Progress,
                    // save and graph updates must not echo a potentially large
                    // checkpoint or overwrite the user's newer local view.
                    state["runtimeView"] =
                        serde_json::to_value(session.runtime_view.payload(session))
                            .map_err(|_| BridgeError::new("INVALID_VIEW", "临时视图无法编码"))?;
                }
                Ok(state)
            }
            "analyze-project" => {
                // 兼容旧版显式全量命令；新界面必须明确选择“重新分析”。
                self.file_analysis_roots.remove(&session.root);
                self.begin_bounded_refresh(session, project, request_id)
            }
            "analysis-resume" => {
                self.file_analysis_roots.remove(&session.root);
                self.resume_bounded_refresh(session, project, request_id)
            }
            "analysis-cancel" => {
                self.cancel_bounded_refresh(session, project, required(payload, "taskId")?)
            }
            "analysis-status" => {
                // 256 MiB Wasm 被宿主强制回收后，前端只需极小回执核验运行状态。
                // 不载入阶段图、不刷新目录、不自动重启任务，不改变已保存游标。
                Ok(self.analysis_ack(session))
            }
            "analyze-current" => {
                // 右键明确发起：只向宿主提交受 nodeId 约束的目标，不接受任意路径字符串。
                // 文件/函数仅分析其来源文件；目录仅分析自己和直接子级，不递归。
                if session
                    .analysis_task
                    .as_ref()
                    .is_some_and(|task| task.status == "running")
                {
                    return Err(BridgeError::new(
                        "ANALYSIS_BUSY",
                        "已有分析任务运行，请停止或完成后解析当前",
                    ));
                }
                let node = self.node(session, required(payload, "nodeId")?)?;
                if node.external {
                    return Err(BridgeError::new(
                        "INVALID_SCOPE",
                        "外部包不属于当前项目按需解析范围",
                    ));
                }
                if node.kind == "directory" || node.kind == "project" {
                    let path = node
                        .pending_source
                        .as_ref()
                        .filter(|pending| pending.kind == "directory")
                        .map(|pending| pending.path.clone())
                        .unwrap_or_else(|| {
                            if node.kind == "project" {
                                String::new()
                            } else {
                                node.qualified_name.clone()
                            }
                        });
                    return self.begin_bounded_scope(
                        session,
                        project,
                        request_id,
                        AnalysisSelection {
                            kind: "layer".into(),
                            path,
                            label: node.name,
                        },
                    );
                }
                let path = node
                    .pending_source
                    .as_ref()
                    .filter(|p| p.kind == "file")
                    .map(|p| p.path.clone())
                    .or_else(|| node.source.as_ref().map(|s| s.path.clone()))
                    .ok_or_else(|| {
                        BridgeError::new("INVALID_SCOPE", "此节点不包含可解析的项目文件或目录")
                    })?;
                self.analyze_demand_current_file(session, project, &AnalysisSelection::file(path))
            }
            "analyze-scope" => {
                let node_id = required(payload, "nodeId")?;
                let node = self.node(session, node_id)?;
                let directory = node
                    .pending_source
                    .as_ref()
                    .filter(|pending| pending.kind == "directory");
                if let Some(directory) = directory {
                    // 老页面会在普通目录点击时发送此请求；只有新页面的明确按钮能启动递归任务。
                    if payload.get("directoryAnalysis").and_then(Value::as_bool) != Some(true) {
                        let mut state = self.state(session);
                        state["selectedNodeId"] = json!(node.id);
                        state["message"] =
                            json!("目录结构已可浏览；需要源码关系时请选择“分析此目录”。");
                        return Ok(state);
                    }
                    return self.begin_bounded_scope(
                        session,
                        project,
                        request_id,
                        AnalysisSelection {
                            kind: "directory".into(),
                            path: directory.path.clone(),
                            label: node.name.clone(),
                        },
                    );
                }
                if payload.get("directoryAnalysis").and_then(Value::as_bool) == Some(true) {
                    return Err(BridgeError::new(
                        "INVALID_SCOPE",
                        "请选择真实目录启动范围分析",
                    ));
                }
                if session
                    .analysis_task
                    .as_ref()
                    .is_some_and(|task| task.status == "running")
                {
                    return Err(BridgeError::new(
                        "ANALYSIS_BUSY",
                        "已有分析任务运行，可先停止后读取新的范围",
                    ));
                }
                session.scope_analysis = None;
                self.analyze_demand_scope(session, project, node_id)
            }
            "archive-file-page" => self.read_archive_file_page(session, project, payload),
            "file-focus-applied" => {
                let command_id = required(payload, "commandId")?;
                // 旧页面的迟到确认不能清除后来发起的文件分析。
                let acknowledged =
                    self.pending_file_focus
                        .get(&session.root)
                        .is_some_and(|pending| {
                            pending.command_id == command_id
                                && pending.project_id == session.workspace.config.project_id
                        });
                if acknowledged {
                    self.pending_file_focus.remove(&session.root);
                }
                Ok(json!({"acknowledged":acknowledged,"commandId":command_id,
                    "projectId":session.workspace.config.project_id}))
            }
            "set-window-mode" => self.set_window_mode(session, payload),
            "runtime-view-checkpoint" => {
                session.runtime_view = session.runtime_view.stage(session, payload)?;
                Ok(json!({"projectId":session.workspace.config.project_id,
                    "runtimeClientId":payload["runtimeClientId"],"viewSequence":payload["viewSequence"],
                    "status":"cached"}))
            }
            "open-external-link" => {
                let url = external_link_url(payload)?;
                // Markdown 预览只在用户点击时发送此消息；公开宿主负责在浏览器打开，
                // 不放宽 iframe 沙箱，也不把相对路径或自定义协议交给系统。
                host::open_url(url)?;
                Ok(json!({"status":"requested","projectId":session.workspace.config.project_id}))
            }
            "search-source" => search::source_page(session, project, payload),
            "select-node" => self.select_node(session, project, required(payload, "nodeId")?),
            "open-source" => {
                let node = self.node(session, required(payload, "nodeId")?)?;
                let anchor = node
                    .source
                    .as_ref()
                    .ok_or_else(|| BridgeError::new("SOURCE_UNAVAILABLE", "此节点没有源码"))?;
                if node.external || relative_path(&session.root, &anchor.path).is_none() {
                    return Err(BridgeError::new(
                        "PREVIEW_ONLY",
                        "外部库源码已在 Atlas 右栏预览；宿主原生跳转不支持该外部路径",
                    ));
                }
                // 源码分析可能在后台分批进行。跳转只需当前文件通过版本指纹校验，
                // 不能因为整个项目暂时 dirty/loading 就把右键跳转一并禁用。
                let text = self.verify_navigation_anchor(session, project, anchor)?;
                let path = absolute_path(&session.root, &anchor.path)?;
                // 声明范围包含文档和属性；实际跳转使用当前文本的声明标识符，避免落在注释或同名属性上。
                let position = semantic_position(&text, &node);
                host::open_location(&path, position.line, position.character)?;
                Ok(
                    json!({"opened":true,"projectId":session.workspace.config.project_id,
                    "location":{"path":path,"line":position.line,"character":position.character}}),
                )
            }
            "semantic" => self.semantic(session, project, payload),
            "expand-dependency" => {
                self.expand_dependency(session, project, required(payload, "packageId")?)
            }
            "save-analysis-note" => self.save_analysis_note(session, project, payload),
            "save-note" => {
                let expected = revision(payload)?;
                let node = self.node(session, required(payload, "nodeId")?)?;
                let anchor = node
                    .source
                    .ok_or_else(|| BridgeError::new("SOURCE_UNAVAILABLE", "此节点没有源码"))?;
                self.verify_anchor(session, project, &anchor)?;
                let mut next = session.workspace.clone();
                notes::save_note(
                    &mut next,
                    anchor,
                    notes::NoteInput {
                        note_id: payload
                            .get("noteId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                        title: text(payload, "title"),
                        body: text(payload, "body"),
                        status: text_or(payload, "status", "draft"),
                        tags: strings(payload, "tags")?,
                        scope: text_or(payload, "scope", "project-usage"),
                        author: text_or(payload, "author", "user"),
                        created_at: time_text(payload),
                    },
                )?;
                self.commit(session, project, next, expected)?;
                self.post(None, "state", self.state(session))?;
                Ok(self.state(session))
            }
            "migrate-note" => {
                let node = self.node(session, required(payload, "nodeId")?)?;
                let anchor = node
                    .source
                    .ok_or_else(|| BridgeError::new("SOURCE_UNAVAILABLE", "此节点没有源码"))?;
                self.verify_anchor(session, project, &anchor)?;
                let mut next = session.workspace.clone();
                notes::migrate_note(
                    &mut next,
                    required(payload, "noteId")?,
                    anchor,
                    &time_text(payload),
                )?;
                self.commit(session, project, next, revision(payload)?)?;
                self.post(None, "state", self.state(session))?;
                Ok(self.state(session))
            }
            "save-reading" => {
                let mut record: ReadingRecord =
                    decode(payload.get("record").cloned().unwrap_or(Value::Null))?;
                if record.title.trim().is_empty() || record.title.len() > 300 {
                    return Err(BridgeError::new(
                        "INVALID_RECORD",
                        "阅读记录标题不能为空或超过 300 字节",
                    ));
                }
                // 历史阅读摘要允许继续编辑；旧锚点原样保留，仅新增来源必须通过当前快照验证。
                let original = session
                    .workspace
                    .readings
                    .iter()
                    .find(|old| old.id == record.id)
                    .cloned();
                let mut anchors = original
                    .as_ref()
                    .map(|old| old.anchors.clone())
                    .unwrap_or_default();
                for anchor in &record.anchors {
                    if !anchors.contains(anchor) {
                        self.verify_anchor(session, project, anchor)?;
                        anchors.push(anchor.clone());
                    }
                }
                record.anchors = anchors;
                let mut next = session.workspace.clone();
                if record.id.is_empty() {
                    record.id = stable_id(
                        "reading",
                        &format!(
                            "{}:{}:{}",
                            session.workspace.config.project_id,
                            record.created_at,
                            next.readings.len()
                        ),
                    );
                }
                if let Some(index) = next.readings.iter().position(|old| old.id == record.id) {
                    record.created_at = next.readings[index].created_at.clone();
                    next.readings[index] = record;
                } else {
                    next.readings.push(record);
                }
                self.commit(session, project, next, revision(payload)?)?;
                self.post(None, "state", self.state(session))?;
                Ok(self.state(session))
            }
            "save-view" => {
                let mut next = session.workspace.clone();
                next.view = decode(payload.get("view").cloned().unwrap_or(Value::Null))?;
                if !next.view.zoom.is_finite()
                    || !next.view.pan_x.is_finite()
                    || !next.view.pan_y.is_finite()
                    || next.view.path.len() > 1000
                    || next.view.expanded.len() > 6000
                {
                    return Err(BridgeError::new(
                        "INVALID_VIEW",
                        "阅读视图数值或大小超出范围",
                    ));
                }
                self.commit(session, project, next, revision(payload)?)?;
                self.post(None, "state", self.state(session))?;
                Ok(self.state(session))
            }
            "save-config" => self.save_settings(session, project, payload),
            "export" => self.export(session, project),
            "import" => {
                let mut next = session.workspace.clone();
                let report = AtlasStore::import(&mut next, required(payload, "bundle")?)?;
                self.commit(session, project, next, revision(payload)?)?;
                self.post(None, "state", self.state(session))?;
                let mut state = self.state(session);
                state["importReport"] = serde_json::to_value(report).unwrap_or(Value::Null);
                Ok(state)
            }
            "open-plugin-permissions" => {
                host::open_permissions()?;
                Ok(json!({"status":"requested","projectId":session.workspace.config.project_id}))
            }
            "show-api-authorization-notice" => self.show_api_authorization_notice(
                session,
                project,
                required(payload, "requestId")?,
            ),
            "open-authorization-actions" => {
                self.open_authorization_actions(session, project, required(payload, "requestId")?)
            }
            "open-notification-center" => self.open_notification_center(session),
            "overview-request" | "ai-request"
                if kind == "overview-request" || payload["kind"] == ai::overview::KIND =>
            {
                if session
                    .analysis_task
                    .as_ref()
                    .is_some_and(|task| task.status == "running")
                {
                    return Err(BridgeError::new(
                        "ANALYSIS_BUSY",
                        "当前分析任务仍在进行，可以停止后按需生成架构图",
                    ));
                }
                // 配置和密钥先验证，未配置模型时不为失败请求读取入口源码。
                ai::overview::api_config(&session.workspace.config.ai)?;
                if !host::secret_is_set(ai::SECRET_NAME) {
                    return Err(BridgeError::new(
                        "AI_SECRET_MISSING",
                        "请先在 Atlas 设置中保存工具自己的 API 密钥。",
                    ));
                }
                // 目录任务结束后仍为 scope，图中可能只有一个目录。按项目清单重新取样，
                // 与按需阅读共用证据预算；完整项目图继续直接复用。
                if matches!(session.analysis_mode.as_str(), "on-demand" | "scope") {
                    self.prepare_demand_overview(session, project)?;
                }
                self.overview_request(session, project, payload)
            }
            "ai-request" => self.ai_request(session, project, payload),
            "ai-cancel" => self.ai_cancel(session, project, required(payload, "requestId")?),
            "ai-import-result" => self.ai_import_result(session, project, payload),
            "ai-check-result" => self.ai_check_result(session, project, payload),
            "set-secret" => {
                let value = required(payload, "value")?;
                if value.is_empty() || value.len() > 16 * 1024 {
                    return Err(BridgeError::new("INVALID_SECRET", "密钥为空或超过限制"));
                }
                host::secret_set(ai::SECRET_NAME, value)?;
                Ok(
                    json!({"configured":true,"projectId":session.workspace.config.project_id,
                    "overview":self.overview_state(session)}),
                )
            }
            _ => Err(BridgeError::new(
                "UNKNOWN_OPERATION",
                format!("未知 Atlas 操作：{kind}"),
            )),
        }
    }

    fn export(&self, session: &Session, project: &Project) -> Result<Value> {
        let content = AtlasStore::export(&session.workspace)?;
        let filename = format!(
            "atlas-{}-{}.json",
            session.workspace.revision,
            &content_hash(&content)[..12]
        );
        let path = format!(".atlas/exports/{filename}");
        HostFiles { project }.write(&path, &content)?;
        Ok(
            json!({"filename":filename,"content":content,"projectPath":path,"projectId":session.workspace.config.project_id}),
        )
    }

    fn semantic(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        let node = self.node(session, required(payload, "nodeId")?)?;
        let anchor = node
            .source
            .as_ref()
            .ok_or_else(|| BridgeError::new("SOURCE_UNAVAILABLE", "节点没有源码位置"))?;
        let source = self.verify_anchor(session, project, anchor)?;
        if node.external {
            return Err(BridgeError::new(
                "SEMANTIC_UNAVAILABLE",
                "宿主公开语义接口仅支持其项目范围；外部库继续使用静态源码证据",
            ));
        }
        let path = absolute_path(&session.root, &anchor.path)?;
        let at = semantic_position(&source, &node);
        let kind = required(payload, "kind")?;
        let locations = match kind {
            "definition" | "definitions" => project.lsp_definition(&path, at)?,
            "references" => project.lsp_references(&path, at, 200)?,
            "implementation" | "implementations" => project.lsp_implementations(&path, at)?,
            _ => {
                return Err(BridgeError::new(
                    "INVALID_REQUEST",
                    "语义操作仅支持 definition、references、implementations",
                ));
            }
        };
        let truncated = locations.len() >= 200;
        let mut merged = session.graph.as_ref().expect("verified graph").clone();
        let graph = &mut merged;
        let original_edges: BTreeSet<_> = graph.edges.iter().map(|edge| edge.id.clone()).collect();
        let mut added = 0;
        let mut unresolved = 0;
        for location in locations.iter().take(200) {
            let Some(relative) = relative_path(&session.root, &location.path) else {
                unresolved += 1;
                continue;
            };
            let point = Position {
                line: location.range.start.line,
                character: location.range.start.character,
            };
            let target = graph
                .nodes
                .iter()
                .filter(|candidate| {
                    candidate.source.as_ref().is_some_and(|a| {
                        relative_path(&session.root, &a.path).as_deref() == Some(relative.as_str())
                            && contains_position(&a.range, &point)
                    })
                })
                .min_by_key(|candidate| {
                    candidate
                        .source
                        .as_ref()
                        .map(|a| {
                            ((a.range.end.line - a.range.start.line) as u64 * 1_000_000)
                                + a.range.end.character as u64
                        })
                        .unwrap_or(u64::MAX)
                });
            let Some(target) = target else {
                unresolved += 1;
                continue;
            };
            if target.id == node.id {
                continue;
            }
            let implementation = kind.starts_with("implementation");
            let (from, to) = if kind == "references" || implementation {
                (target.id.clone(), node.id.clone())
            } else {
                (node.id.clone(), target.id.clone())
            };
            let edge_kind = if implementation {
                "implements"
            } else {
                "references"
            };
            let evidence = format!(
                "LSP {kind}: {}:{}:{} → {}:{}:{}",
                path,
                at.line,
                at.character,
                location.path,
                location.range.start.line,
                location.range.start.character
            );
            let id = stable_id("edge", &format!("{from}:{to}:{edge_kind}:{evidence}"));
            if !graph.edges.iter().any(|edge| edge.id == id) {
                let mut evidence_anchor = target.source.clone();
                if let Some(evidence_anchor) = &mut evidence_anchor {
                    evidence_anchor.range = SourceRange {
                        start: Position {
                            line: location.range.start.line,
                            character: location.range.start.character,
                        },
                        end: Position {
                            line: location.range.end.line,
                            character: location.range.end.character,
                        },
                    };
                }
                graph.edges.push(GraphEdge {
                    id,
                    from,
                    to,
                    kind: edge_kind.into(),
                    confidence: "confirmed".into(),
                    evidence,
                    source: evidence_anchor,
                    conditions: vec![],
                });
                added += 1;
            }
        }
        if added > 0 {
            graph.snapshot_id = stable_id(
                "snapshot",
                &format!(
                    "{}:{}",
                    graph.snapshot_id,
                    graph
                        .edges
                        .iter()
                        .map(|edge| edge.id.as_str())
                        .collect::<Vec<_>>()
                        .join("|")
                ),
            );
        }
        let before_budget = graph.edges.len();
        analysis::enforce_graph_budget(graph)
            .map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        let budget_clipped = graph.edges.len() < before_budget;
        added = graph
            .edges
            .iter()
            .filter(|edge| !original_edges.contains(&edge.id))
            .count();
        if truncated {
            session
                .warnings
                .push("语义结果达到 200 条上限，未声称完整引用集合。".into());
        }
        if unresolved > 0 {
            session.warnings.push(format!(
                "{unresolved} 个语义位置不在当前有界图中，未伪造目标节点。"
            ));
        }
        if let Err(error) =
            AtlasStore::new(&HostFiles { project }, &session.root).cache_graph(graph)
        {
            session.warnings.push(format!("语义图缓存未保存：{error}"));
        }
        session.graph = Some(merged);
        self.post(None, "state", self.state(session))?;
        Ok(
            json!({"added":added,"unresolved":unresolved,"truncated":truncated || budget_clipped,
            "projectId":session.workspace.config.project_id,"snapshotId":session.graph.as_ref().map(|g| &g.snapshot_id)}),
        )
    }

    fn expand_dependency(
        &mut self,
        session: &mut Session,
        project: &Project,
        package_id: &str,
    ) -> Result<Value> {
        let graph = self.current_graph(session)?;
        let package = graph
            .packages
            .iter()
            .find(|package| package.id == package_id)
            .cloned()
            .ok_or_else(|| BridgeError::new("PACKAGE_NOT_FOUND", "依赖包不存在"))?;
        if package.workspace {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "工作区包已包含在项目分析中",
            ));
        }
        let root = external_root(&package)?;
        // 用户点击只选择目标；真正的外部访问仍由 SDK 的精确 fs.read grant 决定，拒绝后不绕行。
        let task = host::begin_task("Atlas：读取已授权的外部库源码", true);
        let (input, warnings) =
            collect_external(&root, &package, &session.workspace.config, &task)?;
        let analyzed = analysis::analyze_external(&input, &package);
        proc_macro2::extra::invalidate_current_thread_spans();
        let fragment = analyzed.map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        let mut merged = session.graph.as_ref().expect("verified graph").clone();
        let graph = &mut merged;
        let previous_ids: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.clone()).collect();
        for node in fragment.nodes {
            if let Some(index) = graph.nodes.iter().position(|old| old.id == node.id) {
                graph.nodes[index] = node;
            } else {
                graph.nodes.push(node);
            }
        }
        let node_ids: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.as_str()).collect();
        for edge in fragment.edges {
            if node_ids.contains(edge.from.as_str())
                && node_ids.contains(edge.to.as_str())
                && !graph.edges.iter().any(|old| old.id == edge.id)
            {
                graph.edges.push(edge);
            }
        }
        graph.coverage.files_discovered += fragment.coverage.files_discovered;
        graph.coverage.files_analyzed += fragment.coverage.files_analyzed;
        graph.coverage.truncated |= fragment.coverage.truncated
            || warnings.iter().any(|warning| truncation_warning(warning));
        for item in fragment.coverage.budget_exceeded {
            graph
                .coverage
                .record_budget(&item.code, item.limit, item.observed, &item.unit);
        }
        apply_budget_evidence(&mut graph.coverage, &warnings);
        graph.coverage.errors.extend(fragment.coverage.errors);
        graph
            .coverage
            .limitations
            .extend(fragment.coverage.limitations);
        graph.coverage.limitations.extend(warnings.clone());
        graph.snapshot_id = stable_id(
            "snapshot",
            &format!("{}:{}", graph.snapshot_id, fragment.snapshot_id),
        );
        analysis::enforce_graph_budget(graph)
            .map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        let count = graph
            .nodes
            .iter()
            .filter(|node| !previous_ids.contains(&node.id))
            .count();
        session.warnings.extend(warnings);
        session
            .warnings
            .push("外部源码使用 Atlas 自有预览；不会将其缓存目录设为项目数据根。".into());
        if let Err(error) =
            AtlasStore::new(&HostFiles { project }, &session.root).cache_graph(graph)
        {
            session
                .warnings
                .push(format!("外部源码图缓存未保存：{error}"));
        }
        session.graph = Some(merged);
        self.post(None, "state", self.state(session))?;
        Ok(
            json!({"added":count,"packageId":package_id,"projectId":session.workspace.config.project_id,
            "previewOnly":true,"snapshotId":session.graph.as_ref().map(|g| &g.snapshot_id)}),
        )
    }

    fn ai_request(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        let kind = required(payload, "kind")?;
        // 各类解读都可能等待模型响应头，统一使用宿主公开后台预算；函数退出即结束任务。
        let request_task = host::begin_task(
            if kind == ai::overview::KIND {
                "Atlas：准备项目架构图"
            } else {
                "Atlas：准备 AI 解读"
            },
            true,
        );
        let ai_config = ai::request_config(&session.workspace.config.ai, kind)?;
        if !matches!(
            kind,
            "explain" | "architecture" | "pattern" | "learn" | "summary" | "flow"
        ) && kind != ai::overview::KIND
        {
            return Err(BridgeError::new("INVALID_REQUEST", "不支持的 AI 解读类型"));
        }
        if text(payload, "question").len() > 8000 {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "问题不能超过 8000 字节",
            ));
        }
        if ai_config.mode == "compatible-api" && !host::secret_is_set(ai::SECRET_NAME) {
            return Err(BridgeError::new(
                "AI_SECRET_MISSING",
                "请先在宿主秘密服务中配置兼容 API 密钥",
            ));
        }
        let node_ids = if kind == ai::overview::KIND {
            Vec::new()
        } else {
            strings(payload, "nodeIds")?
        };
        let (scope_discovered, scope_limitations) = if kind == ai::overview::KIND {
            (None, Vec::new())
        } else {
            self.prepare_ai_scope(session, project, &node_ids)?
        };
        let graph = self.current_graph(session)?;
        let mut request = if kind == ai::overview::KIND {
            self.prepare_overview_request(session, &ai_config, &time_text(payload))?
        } else {
            ai::scope::make_request(
                graph,
                &node_ids,
                kind,
                &text(payload, "question"),
                &time_text(payload),
                session.workspace.requests.len(),
                (scope_discovered, &scope_limitations),
            )?
        };
        for anchor in &request.anchors {
            self.verify_anchor(session, project, anchor)?;
        }
        let context = ai::request_context(graph, &request)?;
        if request_task.is_cancelled() {
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "AI 解读已取消，尚未发送模型请求",
            ));
        }
        let mode = ai_config.mode.clone();
        if mode == "compatible-api" && !host::secret_is_set(ai::SECRET_NAME) {
            return Err(BridgeError::new(
                "AI_SECRET_MISSING",
                "请先在宿主秘密服务中配置兼容 API 密钥",
            ));
        }
        let mut next = session.workspace.clone();
        next.requests.push(request.clone());
        self.commit(session, project, next, session.workspace.revision)?;
        if request_task.is_cancelled() {
            self.ai_cancel(session, project, &request.id)?;
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "AI 解读已取消，尚未发送模型请求",
            ));
        }
        request_task.report(
            0,
            Some(1),
            Some(if mode == "host-agent" {
                "正在准备 IDE Agent 解读"
            } else {
                "正在连接模型服务"
            }),
        );
        let mcp_available = mode == "host-agent" && host::mcp_stdio_command().is_some();
        let launch: Result<Option<String>> = if mode == "host-agent" {
            // 提前创建空的专用派生文件；不截断已有回执，也不改任何项目源码。
            let path = format!(
                "{}/{}",
                session.root.trim_end_matches('/'),
                ai::host_result_path(&request.id)
            );
            let prepare = project.exists(&path).and_then(|exists| {
                if exists {
                    Ok(())
                } else {
                    project.write_file(&path, "")
                }
            });
            prepare
                .and_then(|()| ai::hand_off(&ai_config, &context, &session.root, mcp_available))
                .map(Some)
                .map_err(BridgeError::from)
        } else {
            ai::StreamJob::open(&session.root, &ai_config, &context)
                .map_err(BridgeError::from)
                .and_then(|job| {
                    self.streams
                        .start(&request.id, job)
                        .map(|_| None)
                        .map_err(BridgeError::from)
                })
        };
        if request_task.is_cancelled() {
            self.streams.cancel(&request.id);
            self.ai_cancel(session, project, &request.id)?;
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "AI 解读已取消，已停止接收模型响应",
            ));
        }
        let task_id = match launch {
            Ok(task_id) => task_id,
            Err(error) if mode == "compatible-api" && error.code == "AI_NETWORK_PERMISSION" => {
                return self.await_api_permission(session, project, &request, &error.message, true);
            }
            Err(error) => {
                self.fail_request(session, project, &request.id, &error.message);
                return Err(error);
            }
        };
        if mode == "host-agent" {
            request.host_agent = Some(HostAgentDelivery {
                task_id: task_id.clone().unwrap_or_default(),
                mcp_available,
                context_received: false,
            });
        }
        request.status = if mode == "host-agent" {
            "handed-off"
        } else {
            "streaming"
        }
        .into();
        let mut next = session.workspace.clone();
        if let Some(item) = next.requests.iter_mut().find(|item| item.id == request.id) {
            *item = request.clone();
        }
        if let Err(error) = self.commit(session, project, next, session.workspace.revision) {
            self.streams.cancel(&request.id);
            return Err(BridgeError::new(
                "REQUEST_STATUS_UNSAVED",
                format!(
                    "请求已启动但状态未保存：{}。宿主任务仅已预填；重新加载并检查后再发送。",
                    error.message
                ),
            ));
        }
        if mode == "compatible-api"
            && let Err(error) =
                host::schedule(&ai::stream_timer(&session.workspace.config.project_id), 250)
        {
            self.streams.cancel(&request.id);
            self.fail_request(session, project, &request.id, &error.to_string());
            return Err(error.into());
        }
        if mode == "host-agent"
            && let Err(error) = self.ensure_host_receivers(session)
        {
            session.warnings.push(format!(
                "自动结果接收暂不可用，可手动检查：{}",
                error.message
            ));
        }
        self.post(None, "state", self.state(session))?;
        Ok(
            json!({"request":request,"projectId":session.workspace.config.project_id,
            "snapshotId":request.graph_snapshot_id,"delivery":if mode == "host-agent" { "host-prefill" } else { "streaming" },
            "hostTaskId":task_id}),
        )
    }

    fn ai_cancel(&mut self, session: &mut Session, project: &Project, id: &str) -> Result<Value> {
        let request = session
            .workspace
            .requests
            .iter()
            .find(|request| request.id == id)
            .cloned()
            .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "AI 请求不存在"))?;
        if request.project_id != session.workspace.config.project_id {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "AI 请求属于另一个项目",
            ));
        }
        if request.status == "completed" {
            return Ok(
                json!({"request":request,"projectId":session.workspace.config.project_id,"alreadyCompleted":true}),
            );
        }
        // 先关闭本地流，随后持久化拒收状态；宿主 Agent 的任务由用户控制，Atlas 不伪称已停止它。
        self.streams.cancel(id);
        self.cancelled_requests
            .insert((session.root.clone(), id.into()));
        self.host_receivers
            .remove(&(session.root.clone(), id.into()));
        let _ = self.schedule_host_results(session);
        let mut next = session.workspace.clone();
        let request = next
            .requests
            .iter_mut()
            .find(|request| request.id == id)
            .expect("known request");
        let waiting_for_permission =
            request.api_authorization.is_some() && request.status == "pending";
        request.status = "cancelled".into();
        request.api_authorization = None;
        request.error = Some(if waiting_for_permission {
            "已取消尚未发送的 API 解读。".into()
        } else {
            "Atlas 已停止接收；宿主 Agent 任务需要在宿主中另行停止。".into()
        });
        let response = request.clone();
        self.commit(session, project, next, session.workspace.revision)?;
        if !self.streams.pending_for(&session.root) {
            host::cancel_schedule(&ai::stream_timer(&session.workspace.config.project_id));
        }
        self.post(None, "state", self.state(session))?;
        Ok(json!({"request":response,"projectId":session.workspace.config.project_id}))
    }

    fn fail_request(&self, session: &mut Session, project: &Project, id: &str, message: &str) {
        let mut next = session.workspace.clone();
        if let Some(request) = next.requests.iter_mut().find(|request| request.id == id) {
            request.status = "failed".into();
            request.api_authorization = None;
            request.error = Some(message.into());
            let failed = request.clone();
            let (saved, detail) =
                match self.commit(session, project, next, session.workspace.revision) {
                    Ok(()) => (true, message.to_string()),
                    Err(error) => {
                        let detail = format!("{message}；请求失败状态尚未保存：{}", error.message);
                        session.warnings.push(detail.clone());
                        (false, detail)
                    }
                };
            let _ = self.post(None, "progress", json!({
                "projectId":session.workspace.config.project_id,"snapshotId":failed.graph_snapshot_id,
                "request":failed,"message":detail,"saved":saved
            }));
            // failed 也是一次真实成果提交；同步新 revision，避免下一次用户保存必然冲突。
            if saved {
                let _ = self.post(None, "state", self.state(session));
            }
        }
    }

    fn accept_result(
        &mut self,
        session: &mut Session,
        project: &Project,
        submission: &ai::Submission,
        origin: &str,
    ) -> Result<AnalysisRecord> {
        if submission.project_id != session.workspace.config.project_id {
            return Err(BridgeError::new("PROJECT_MISMATCH", "结果不属于当前项目"));
        }
        let request = session
            .workspace
            .requests
            .iter()
            .find(|request| request.id == submission.request_id)
            .cloned()
            .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "结果没有匹配的 Atlas 请求"))?;
        let overview_task = (request.kind == ai::overview::KIND)
            .then(|| host::begin_task("Atlas：校验并保存项目架构图", true));
        if request.project_id != submission.project_id
            || request.graph_snapshot_id != submission.graph_snapshot_id
        {
            return Err(BridgeError::new(
                "REQUEST_MISMATCH",
                "结果的项目或快照与原请求不一致",
            ));
        }
        ai::validate_result(&submission.result, &request)?;
        let citations: BTreeSet<_> = submission.result.citations.iter().collect();
        // 重复提交只返回原记录；不同内容不得覆写已完成请求，防止重试造成重复成果。
        if request.status == "completed" {
            if let Some(record) = session
                .workspace
                .analyses
                .iter()
                .find(|record| record.request_id == request.id)
            {
                let existing: BTreeSet<_> = record.anchors.iter().map(ai::anchor_key).collect();
                if record.title == submission.result.title
                    && record.markdown == submission.result.markdown
                    && existing == submission.result.citations.iter().cloned().collect()
                    && record.overview.as_ref().map(|cache| &cache.diagram)
                        == submission.result.architecture.as_ref()
                {
                    return Ok(record.clone());
                }
            }
            return Err(BridgeError::new(
                "REQUEST_ALREADY_COMPLETED",
                "该请求已有不同结果，不能覆写",
            ));
        }
        if request.status == "cancelled"
            || self
                .cancelled_requests
                .contains(&(session.root.clone(), request.id.clone()))
        {
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "用户已取消，拒绝晚到结果",
            ));
        }
        let expected_status = if origin == "host-agent" {
            "handed-off"
        } else {
            "streaming"
        };
        if request.status != expected_status {
            return Err(BridgeError::new(
                "REQUEST_NOT_ACTIVE",
                "此请求不再接收该后端的结果",
            ));
        }
        let graph = self.current_graph(session)?;
        if graph.snapshot_id != request.graph_snapshot_id {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "图快照已更新，旧 AI 结果不能覆盖当前版本",
            ));
        }
        for anchor in &request.anchors {
            self.verify_anchor(session, project, anchor)?;
        }
        let anchors: Vec<_> = request
            .anchors
            .iter()
            .filter(|anchor| citations.contains(&ai::anchor_key(anchor)))
            .cloned()
            .collect();
        ai::scope::validate_graph(graph, &request)?;
        let overview =
            self.overview_cache(session, &request, &submission.result, &anchors, origin)?;
        if overview_task
            .as_ref()
            .is_some_and(|task| task.is_cancelled())
        {
            self.ai_cancel(session, project, &request.id)?;
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "项目架构图保存已取消，已有架构图保持原样",
            ));
        }
        let record = AnalysisRecord {
            id: stable_id("analysis", &request.id),
            request_id: request.id.clone(),
            kind: request.kind.clone(),
            title: submission.result.title.clone(),
            markdown: submission.result.markdown.clone(),
            anchors,
            graph_snapshot_id: request.graph_snapshot_id.clone(),
            origin: origin.into(),
            status: "saved".into(),
            created_at: request.created_at.clone(),
            overview,
            scope_binding: request.scope_binding.clone(),
        };
        let mut next = session.workspace.clone();
        next.analyses.push(record.clone());
        let item = next
            .requests
            .iter_mut()
            .find(|item| item.id == request.id)
            .expect("known request");
        item.status = "completed".into();
        item.api_authorization = None;
        item.result_id = Some(record.id.clone());
        item.error = None;
        if let Err(error) = self.commit(session, project, next, session.workspace.revision) {
            let mut draft = record.clone();
            draft.status = "draft".into();
            let _ = self.post(
                None,
                "progress",
                json!({"projectId":session.workspace.config.project_id,
                "snapshotId":request.graph_snapshot_id,"request":request,"analysis":draft,
                "message":format!("AI 结果尚未保存：{}", error.message)}),
            );
            return Err(error);
        }
        self.host_receivers
            .remove(&(session.root.clone(), request.id.clone()));
        let _ = self.schedule_host_results(session);
        self.post(None, "progress", json!({"projectId":session.workspace.config.project_id,
            "snapshotId":request.graph_snapshot_id,
            "request":session.workspace.requests.iter().find(|item| item.id == request.id),"analysis":record,
            "overview":self.overview_state(session)}))?;
        self.post(None, "state", self.state(session))?;
        Ok(record)
    }

    fn tick_streams(&mut self, session: &mut Session, project: &Project) -> Result<()> {
        for (id, update) in self.streams.poll(&session.root) {
            match update {
                Err(error) => self.fail_request(session, project, &id, &error),
                Ok(update) => {
                    let request = session
                        .workspace
                        .requests
                        .iter()
                        .find(|request| request.id == id)
                        .cloned();
                    let Some(request) = request else {
                        self.streams.cancel(&id);
                        continue;
                    };
                    if session.dirty
                        || session
                            .graph
                            .as_ref()
                            .is_none_or(|graph| graph.snapshot_id != request.graph_snapshot_id)
                    {
                        self.streams.cancel(&id);
                        self.fail_request(
                            session,
                            project,
                            &id,
                            "STALE_SOURCE: 源码已更新，旧模型结果停止接收",
                        );
                        continue;
                    }
                    if !update.delta.is_empty() {
                        self.post(None, "progress", json!({"projectId":request.project_id,"snapshotId":request.graph_snapshot_id,
                            "request":request,"delta":update.delta}))?;
                    }
                    if let Some(result) = update.result {
                        let submission = ai::Submission {
                            project_id: request.project_id,
                            request_id: id.clone(),
                            graph_snapshot_id: request.graph_snapshot_id,
                            result,
                        };
                        if let Err(error) =
                            self.accept_result(session, project, &submission, "compatible-api")
                        {
                            // 保存阶段的任务取消已持久化 cancelled，不能被流式收尾改成 failed。
                            if error.code != "REQUEST_CANCELLED" {
                                self.fail_request(session, project, &id, &error.message);
                            }
                        }
                    }
                }
            }
        }
        if self.streams.pending_for(&session.root) {
            host::schedule(&ai::stream_timer(&session.workspace.config.project_id), 250)?;
        }
        Ok(())
    }

    pub fn mcp(
        &mut self,
        tool: &str,
        arguments: &str,
        ctx: &Invocation,
    ) -> std::result::Result<String, Error> {
        // Even legacy context/submit paths can refresh a session from disk.
        // Only the runtime activation context can assert this guarantee.
        if !self
            .grants
            .iter()
            .any(|grant| grant == "mcp.project-root-isolation.v1")
        {
            if tool == "atlas_status" {
                return Ok(serde_json::json!({
                    "projectRootIsolation": false,
                    "available": false,
                    "reason": "MCP_PROJECT_ROOT_ISOLATION_REQUIRED"
                })
                .to_string());
            }
            return Err(Error::Denied("MCP_PROJECT_ROOT_ISOLATION_REQUIRED: 当前宿主未声明 MCP 单项目根隔离，请升级 OpenIDEA".into()));
        }
        if arguments.len() > MAX_INPUT_BYTES {
            return Err(Error::Invalid("MCP 参数超过 1 MiB".into()));
        }
        let payload: Value =
            serde_json::from_str(arguments).map_err(|error| Error::Invalid(error.to_string()))?;
        if let Some(schema) = mcp_workspace::schema(tool) {
            return self
                .workspace_tool(tool, schema, payload, ctx)
                .map_err(Error::from);
        }
        if crate::mcp::handles(tool) {
            let project = ctx.project().ok_or_else(|| {
                Error::Invalid("NO_PROJECT: Open a project in OpenIDEA first".into())
            })?;
            let root = normalize_root(&project.root()?);
            let ui_graph = self
                .sessions
                .get(&root)
                .and_then(|session| session.graph.as_ref());
            return self.mcp.call(tool, &payload, &project, ui_graph);
        }
        self.with_session(ctx, |this, session, project| {
            if required(&payload, "projectId")? != session.workspace.config.project_id {
                return Err(BridgeError::new("PROJECT_MISMATCH", "MCP 参数与当前调用项目不一致"));
            }
            if session.dirty || session.graph.is_none() { this.refresh(session, project)?; }
            match tool {
                "atlas_context" => {
                    let request = session.workspace.requests.iter().find(|request| Some(request.id.as_str()) == payload.get("requestId").and_then(Value::as_str))
                        .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "没有匹配的 AI 请求"))?;
                    if !matches!(request.status.as_str(), "handed-off" | "streaming") {
                        return Err(BridgeError::new("REQUEST_NOT_ACTIVE", "请求已完成、取消或失败"));
                    }
                    for anchor in &request.anchors { this.verify_anchor(session, project, anchor)?; }
                    let context = ai::request_context(this.current_graph(session)?, request)?;
                    let request_id = request.id.clone();
                    if request.status == "handed-off" {
                        let receiver = this.host_receivers.entry((session.root.clone(), request_id)).or_default();
                        if !receiver.context_received {
                            receiver.context_received = true;
                            // 查询仅改变运行时接收信息；调度失败会明确标记 paused，不影响只读上下文。
                            let _ = this.schedule_host_results(session);
                            this.post(None, "state", this.state(session))?;
                        }
                    }
                    Ok(context)
                }
                "atlas_submit" => {
                    let submission: ai::Submission = decode(payload.clone())?;
                    let record = this.accept_result(session, project, &submission, "host-agent")?;
                    Ok(json!({"accepted":true,"analysis":record,"projectId":session.workspace.config.project_id,
                        "revision":session.workspace.revision}))
                }
                _ => Err(BridgeError::new("UNKNOWN_TOOL", format!("未知 Atlas 工具：{tool}"))),
            }
        }).map(|result| result.to_string()).map_err(Error::from)
    }

    fn set_window_mode(&self, session: &mut Session, payload: &Value) -> Result<Value> {
        if ["command", "commandId", "windowId", "viewId", "target"]
            .iter()
            .any(|field| payload.get(field).is_some())
        {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "窗口操作仅接受 Atlas 自身的模式，不接受命令或目标窗口字段",
            ));
        }
        let mode = required(payload, "mode")?;
        let (command, message) = match mode {
            "window" => (
                "toolwindow.viewMode.window",
                "已请求宿主将 Atlas 切换为独立窗口；实际创建结果由宿主提示。",
            ),
            "float" => (
                "toolwindow.viewMode.float",
                "已请求宿主将 Atlas 切换为浮动窗口。",
            ),
            "dockPinned" => (
                "toolwindow.viewMode.dockPinned",
                "已请求宿主将 Atlas 恢复为停靠窗口。",
            ),
            _ => {
                return Err(BridgeError::new(
                    "INVALID_REQUEST",
                    "窗口模式仅支持 window、float 或 dockPinned",
                ));
            }
        };
        // 使用锁定 SDK 已有的公开命令接口；固定动作和原始字符串参数，不能变成任意命令执行桥。
        // 老宿主可能尚未注册 window；绝不偷偷改成 undock/放大，也不把接受请求当作原生窗口已创建。
        let previous_view = session.runtime_view.clone();
        if payload.get("view").is_some() {
            session.runtime_view = session.runtime_view.stage(session, payload)?;
        }
        let requested =
            host::execute_command(command, Some(TOOL_WINDOW_ID)).map_err(|error| match error {
                Error::NotFound(_) => BridgeError::new(
                    "WINDOW_MODE_UNAVAILABLE",
                    "当前 OpenIDEA 不支持此工具窗口模式；独立窗口需要包含该功能的宿主构建。",
                ),
                Error::Denied(_) => BridgeError::new(
                    "PERMISSION_DENIED",
                    "窗口模式需要 Atlas 的可选 ide.commands 权限，请在插件权限中授权后重试。",
                ),
                other => BridgeError::from(other),
            });
        if let Err(error) = requested {
            session.runtime_view = previous_view;
            return Err(error);
        }
        Ok(json!({
            "projectId":session.workspace.config.project_id,"mode":mode,
            "status":"requested","message":message
        }))
    }

    pub fn command(
        &mut self,
        id: &str,
        ctx: &Invocation,
    ) -> std::result::Result<Option<String>, Error> {
        if id == "read-document" || id.starts_with("read-document-") {
            return self.open_document(ctx).map_err(Error::from);
        }
        if !matches!(
            id,
            "open"
                | "refresh"
                | "focus-current"
                | "analyze-file"
                | "analyze-jvm-file"
                | "analyze-current"
                | "analyze-editor-file"
                | "export"
                | "open-window"
                | "dock-window"
        ) {
            return Err(Error::NotFound(format!("command {id}")));
        }
        host::reveal_view(VIEW_ID)?;
        let result = self.with_session(ctx, |this, session, project| {
            if id == "open" {
                return Ok(None);
            }
            if matches!(id, "open-window" | "dock-window") {
                let mode = if id == "open-window" {
                    "window"
                } else {
                    "dockPinned"
                };
                let result = this.set_window_mode(session, &json!({"mode":mode}))?;
                return Ok(Some(
                    result["message"].as_str().unwrap_or_default().to_string(),
                ));
            }
            if id == "export" {
                let exported = this.export(session, project)?;
                this.post(None, "export", exported.clone())?;
                return Ok(Some(format!(
                    "Atlas 导出副本已保存：{}",
                    exported["projectPath"].as_str().unwrap_or_default()
                )));
            }
            if matches!(
                id,
                "analyze-file" | "analyze-jvm-file" | "analyze-current" | "analyze-editor-file"
            ) {
                return this.analyze_file_command(
                    ctx,
                    session,
                    project,
                    id == "analyze-editor-file",
                    id == "analyze-current",
                );
            }
            if id == "focus-current"
                && session
                    .analysis_task
                    .as_ref()
                    .is_some_and(|task| task.status == "running")
            {
                return Err(BridgeError::new(
                    "ANALYSIS_BUSY",
                    "当前分析任务仍在进行，请先停止后再按需阅读当前源码",
                ));
            }
            if id == "refresh" || session.dirty || session.graph.is_none() {
                this.refresh(session, project)?;
            }
            if id == "focus-current" {
                this.pending_file_focus.remove(&session.root);
                let editor = ctx
                    .editor()
                    .ok_or_else(|| BridgeError::new("NO_EDITOR", "当前没有源码编辑器"))?;
                let relative = relative_path(&session.root, &editor.path()).ok_or_else(|| {
                    BridgeError::new("PROJECT_MISMATCH", "当前编辑器不在该项目中")
                })?;
                this.analyze_demand_selection(
                    session,
                    project,
                    &AnalysisSelection::file(relative.clone()),
                )?;
                let at = editor
                    .selections()?
                    .first()
                    .map(|range| Position {
                        line: range.start.line,
                        character: range.start.character,
                    })
                    .unwrap_or_default();
                let selected = this
                    .current_graph(session)?
                    .nodes
                    .iter()
                    .filter(|node| {
                        node.source.as_ref().is_some_and(|anchor| {
                            relative_path(&session.root, &anchor.path).as_deref()
                                == Some(relative.as_str())
                                && contains_position(&anchor.range, &at)
                        })
                    })
                    .min_by_key(|node| {
                        node.source
                            .as_ref()
                            .map(|a| a.range.end.line - a.range.start.line)
                            .unwrap_or(u32::MAX)
                    })
                    .map(|node| node.id.clone())
                    .ok_or_else(|| {
                        BridgeError::new("NODE_NOT_FOUND", "当前位置尚未包含在有界结构图中")
                    })?;
                session.workspace.view.selected_node = Some(selected.clone());
                this.post(
                    None,
                    "select-node",
                    this.select_node(session, project, &selected)?,
                )?;
            }
            this.post(None, "state", this.state(session))?;
            Ok(None)
        });
        if matches!(
            id,
            "analyze-file"
                | "analyze-jvm-file"
                | "analyze-current"
                | "analyze-editor-file"
                | "focus-current"
        ) && let Err(error) = &result
        {
            // 宿主命令失败默认只进通知中心。这里同时回放到 Atlas，避免全图被误认为成功结果。
            if let Some(project) = ctx.project()
                && let Ok(root) = project.root()
            {
                let root = normalize_root(&root);
                if let Some(session) = self.sessions.get(&root) {
                    self.file_analysis_errors.insert(root, error.clone());
                    let _ = self.post(None, "state", self.state(session));
                }
            }
            let _ = self.post_error(None, id, error);
        }
        result.map_err(Error::from)
    }

    fn analyze_file_command(
        &mut self,
        ctx: &Invocation,
        session: &mut Session,
        project: &Project,
        from_editor: bool,
        allow_scope: bool,
    ) -> Result<Option<String>> {
        self.pending_file_focus.remove(&session.root);
        self.file_analysis_errors.remove(&session.root);
        let selection = if from_editor {
            // 正文菜单不提供 selected_paths，使用本次 invocation 的编辑器，不能借用其它菜单目标。
            let editor = ctx
                .editor()
                .ok_or_else(|| BridgeError::new("NO_EDITOR", "请在支持的源码编辑区中分析当前"))?;
            AnalysisSelection::file(validate_source_file_path(&editor.path(), session, project)?)
        } else if allow_scope {
            selected_analysis_scope(ctx, session, project)?
        } else {
            AnalysisSelection::file(selected_source_file(ctx, session, project)?)
        };
        if session
            .analysis_task
            .as_ref()
            .is_some_and(|task| task.status == "running")
        {
            return Err(BridgeError::new(
                "ANALYSIS_BUSY",
                "当前分析任务仍在进行，请先停止后再按需阅读",
            ));
        }
        self.file_focus_sequence = self.file_focus_sequence.wrapping_add(1);
        let command_id = format!(
            "file-focus-{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            self.file_focus_sequence
        );
        self.file_analysis_roots
            .insert(session.root.clone(), selection.clone());
        if !selection.is_file() {
            // 原生“分析当前”本身就是明确目录意图，任务由宿主定时器推进，无需网页续批。
            // 核对最新路径清单，保证刚创建的目录也有稳定焦点；此处仍不读取源码。
            self.refresh_demand(session, project, true)?;
            let ack = self.begin_bounded_scope(session, project, &command_id, selection.clone())?;
            self.pending_file_focus.insert(
                session.root.clone(),
                PendingFileFocus {
                    command_id,
                    project_id: session.workspace.config.project_id.clone(),
                    selection,
                },
            );
            self.post(None, "state", self.state(session))?;
            self.post(None, "analysis-progress", ack)?;
            return Ok(None);
        }
        session.scope_analysis = None;
        self.analyze_demand_selection(session, project, &selection)?;
        let mut selected = self.selection_focus_payload(session, project, &selection)?;
        if selected["source"]["available"] != true || selected["source"]["historical"] == true {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "所选文件在分析期间发生变化或暂不可读，请重新分析此文件",
            ));
        }
        selected["focusMode"] = json!(selection.focus_mode());
        selected["analysisScope"] = json!(selection);
        selected["commandId"] = json!(command_id);
        self.pending_file_focus.insert(
            session.root.clone(),
            PendingFileFocus {
                command_id,
                project_id: session.workspace.config.project_id.clone(),
                selection,
            },
        );
        // 已打开页面用通知，首次 ready 用同一待办；确认只消耗该次命令，不修改保存视图。
        self.post(None, "select-node", selected)?;
        self.post(None, "state", self.state(session))?;
        Ok(None)
    }

    fn selection_focus_payload(
        &self,
        session: &Session,
        project: &Project,
        selection: &AnalysisSelection,
    ) -> Result<Value> {
        let node = selection_file_node(session, selection).ok_or_else(|| {
            BridgeError::new(
                "NODE_NOT_FOUND",
                "所选范围没有可展示的源码，请检查文件排除规则和分析上限",
            )
        })?;
        self.select_node(session, project, &node.id)
    }

    pub fn events(&mut self, events: &[Event], ctx: &Invocation) {
        for event in events {
            if matches!(event, Event::Timer(id) if id == "atlas-reading-expire") {
                self.expire_reading();
                continue;
            }
            if let Event::ProjectClosed(root) = event {
                let root = normalize_root(root);
                self.streams.cancel_project(&root);
                self.pending_file_focus.remove(&root);
                self.file_analysis_roots.remove(&root);
                self.file_analysis_errors.remove(&root);
                self.host_receivers
                    .retain(|(receiver_root, _), _| receiver_root != &root);
                if let Some(session) = self.sessions.remove(&root) {
                    host::cancel_schedule(&ai::stream_timer(&session.workspace.config.project_id));
                    host::cancel_schedule(&refresh_timer(&session.workspace.config.project_id));
                    if let Some(task) = &session.analysis_task {
                        host::cancel_schedule(&analysis_timer(&task.id));
                    }
                    host::cancel_schedule(&ai::host_result_timer(
                        &session.workspace.config.project_id,
                    ));
                }
                self.incoming.retain(|_, transfer| transfer.root != root);
                continue;
            }
            let Some(project) = ctx.project() else {
                continue;
            };
            let Ok(root) = project.root().map(|root| normalize_root(&root)) else {
                continue;
            };
            if !self.sessions.contains_key(&root) {
                // timer 可跨宿主空闲回收保留；恢复绑定后再按项目专属 ID 判断归属。
                if !matches!(event, Event::Timer(_)) || self.bind(&project).is_err() {
                    continue;
                }
            }
            let project_id = self.sessions[&root].workspace.config.project_id.clone();
            // 宿主定时器名在插件所有窗口共享，必须按项目派生，且只推进所属项目的流。
            if matches!(event, Event::Timer(id) if id == &ai::stream_timer(&project_id)) {
                let _ = self.with_session(ctx, |this, session, project| {
                    this.tick_streams(session, project)
                });
                continue;
            }
            if matches!(event, Event::Timer(id) if id == &ai::host_result_timer(&project_id)) {
                let _ = self.with_session(ctx, |this, session, project| {
                    this.tick_host_results(session, project)
                });
                continue;
            }
            let active_analysis = self
                .sessions
                .get(&root)
                .and_then(|session| session.analysis_task.as_ref())
                .filter(|task| task.status == "running")
                .map(|task| analysis_timer(&task.id));
            if matches!(event, Event::Timer(id) if active_analysis.as_ref() == Some(id)) {
                let _ = self.with_session(ctx, |this, session, project| {
                    if let Err(error) = this.advance_bounded_refresh(session, project) {
                        this.mark_task_failed(session, project, &error.message)?;
                    }
                    Ok(())
                });
                continue;
            }
            if matches!(event, Event::Timer(id) if id == &refresh_timer(&project_id)) {
                let _ = self.with_session(ctx, |this, session, project| {
                    // 开始全量前已排队的目录更新不能在每批进度期间重传旧全图。
                    if session.progress.is_some() {
                        return Ok(());
                    }
                    if session.dirty {
                        // 文件变化只更新按需目录清单，不从文件事件重新启动全仓解析。
                        this.refresh_demand(session, project, true)?;
                    }
                    this.post(None, "state", this.state(session))?;
                    Ok(())
                });
                continue;
            }
            let changed = match event {
                Event::DocumentChanged(change)
                    if change
                        .project
                        .as_ref()
                        .is_none_or(|p| normalize_root(p) == root) =>
                {
                    vec![change.path.clone()]
                }
                Event::FilesChanged(change) | Event::WatchedFilesChanged(change)
                    if change
                        .project
                        .as_ref()
                        .is_none_or(|p| normalize_root(p) == root) =>
                {
                    change
                        .created
                        .iter()
                        .chain(&change.modified)
                        .chain(&change.removed)
                        .cloned()
                        .collect()
                }
                Event::FileSaved(path) => vec![path.clone()],
                _ => vec![],
            };
            if changed
                .iter()
                .filter_map(|path| relative_path(&root, path))
                .any(|path| {
                    source_file(&path)
                        && !path.split('/').any(|part| {
                            matches!(part, ".atlas" | ".git" | "target" | "node_modules")
                        })
                })
            {
                let _ = self.with_session(ctx, |this, session, project| {
                    if session
                        .analysis_task
                        .as_ref()
                        .and_then(|task| task.mode.as_deref())
                        == Some("scope")
                        && session.progress.is_some()
                        && let Some(run) = session.scope_analysis.as_mut()
                    {
                        let mut affected = false;
                        for path in &changed {
                            affected |= run.invalidate_path(path);
                        }
                        if !affected {
                            return Ok(());
                        }
                    }
                    if session.progress.is_some() {
                        this.mark_task_failed(
                            session,
                            project,
                            "分析期间源码变化，分析已暂停；已完成的结果已保留。",
                        )?;
                        // 目录任务已发送包含累计前缀的终态；此处不重复传输整图。
                        if session
                            .analysis_task
                            .as_ref()
                            .and_then(|task| task.mode.as_deref())
                            == Some("scope")
                        {
                            return Ok(());
                        }
                    } else {
                        session.dirty = true;
                        session.status = "stale".into();
                        // 合并短时间内的源码事件；自己的 .atlas 保存不会触发源码重建循环。
                        host::schedule(&refresh_timer(&session.workspace.config.project_id), 500)?;
                    }
                    this.post(None, "state", this.state(session))?;
                    Ok(())
                });
            }
        }
    }
}

// UI 意图必须携带用户当时看见的项目和图版本；稳定 nodeId 与成果 revision 不能替代源码快照。
fn validate_ui_context(session: &Session, message: &Message) -> Result<()> {
    if message.kind == "ready" {
        return Ok(());
    }
    let project_id = message
        .payload
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            BridgeError::new(
                "PROJECT_CONTEXT_REQUIRED",
                "请先载入当前项目；此操作必须携带 projectId",
            )
        })?;
    if project_id != session.workspace.config.project_id {
        return Err(BridgeError::new(
            "PROJECT_MISMATCH",
            "操作属于另一个项目，未修改当前项目",
        ));
    }
    if let Some(root) = message.payload.get("projectRoot").and_then(Value::as_str)
        && normalize_root(root) != session.root
    {
        return Err(BridgeError::new(
            "PROJECT_MISMATCH",
            "操作属于另一个项目目录，未修改当前项目",
        ));
    }
    let sensitive = matches!(
        message.kind.as_str(),
        "select-node"
            | "search-source"
            | "archive-file-page"
            | "analyze-scope"
            | "open-source"
            | "semantic"
            | "expand-dependency"
            | "save-note"
            | "migrate-note"
            | "save-reading"
            | "save-view"
            | "ai-request"
            | "overview-request"
    );
    if !sensitive {
        return Ok(());
    }
    // 编辑历史阅读正文不重新选源：只能保留已有 anchors，无法借此新增或替换绑定。
    if message.kind == "save-reading" && historical_reading_edit(session, &message.payload) {
        return Ok(());
    }
    let expected = message
        .payload
        .get("expectedSnapshotId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            BridgeError::new(
                "SNAPSHOT_REQUIRED",
                "请先载入源码图；此操作必须携带 expectedSnapshotId",
            )
        })?;
    let graph = session.graph.as_ref().ok_or_else(|| {
        BridgeError::new(
            "NO_GRAPH",
            "工作区已重新载入，当前源码图尚未恢复；请更新目录后按需读取",
        )
    })?;
    // 跳转只读取用户当时所选的精确源码。无关文件解析可推进整图快照，
    // 但不能把稳定 nodeId 的旧意图悄悄绑定到新源码；其它源码操作仍用整图门禁。
    if message.kind == "open-source"
        && let Some(value) = message.payload.get("expectedSource")
    {
        let mut source: SourceAnchor = decode(value.clone())?;
        if source.snapshot_id != expected {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "所选源码与请求的地图快照不一致，请重新选择源码后再跳转",
            ));
        }
        let node_id = required(&message.payload, "nodeId")?;
        let node = graph
            .nodes
            .iter()
            .find(|node| node.id == node_id)
            .ok_or_else(|| BridgeError::new("NODE_NOT_FOUND", "节点已不存在，请刷新选择"))?;
        let current = node
            .source
            .as_ref()
            .ok_or_else(|| BridgeError::new("SOURCE_UNAVAILABLE", "此节点没有源码"))?;
        source.snapshot_id.clone_from(&current.snapshot_id);
        if &source != current {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "所选源码位置或来源已更新，请重新选择当前源码后再跳转",
            ));
        }
        // dispatch 仍通过 verify_navigation_anchor 读取当前文本并校验完整内容哈希。
        return Ok(());
    }
    if expected != graph.snapshot_id {
        return Err(BridgeError::new(
            "STALE_SOURCE",
            "源码图已更新；此操作仍引用旧快照，请检查当前源码后重试",
        ));
    }
    Ok(())
}

fn historical_reading_edit(session: &Session, payload: &Value) -> bool {
    let Some(record) = payload.get("record") else {
        return false;
    };
    let Some(id) = record.get("id").and_then(Value::as_str) else {
        return false;
    };
    let Some(old) = session.workspace.readings.iter().find(|old| old.id == id) else {
        return false;
    };
    let Some(anchors) = record.get("anchors") else {
        return false;
    };
    let Ok(anchors) = serde_json::from_value::<Vec<SourceAnchor>>(anchors.clone()) else {
        return false;
    };
    anchors.iter().all(|anchor| old.anchors.contains(anchor))
}

fn normalize_root(root: &str) -> String {
    root.replace('\\', "/").trim_end_matches('/').to_string()
}

fn relative_path(root: &str, path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let root = normalize_root(root);
    let relative = if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        path.strip_prefix(&format!("{root}/"))?.to_string()
    } else {
        path
    };
    if relative.is_empty()
        || relative
            .split('/')
            .any(|part| part == ".." || part == "." || part.is_empty())
        || relative.contains('\0')
    {
        return None;
    }
    Some(relative)
}

fn absolute_path(root: &str, path: &str) -> Result<String> {
    relative_path(root, path)
        .map(|relative| format!("{}/{relative}", normalize_root(root)))
        .ok_or_else(|| BridgeError::new("INVALID_PATH", "路径不在当前项目中"))
}

fn selected_analysis_scope(
    ctx: &Invocation,
    session: &Session,
    project: &Project,
) -> Result<AnalysisSelection> {
    let selected = ctx.selected_paths();
    if selected.len() != 1 {
        return Err(BridgeError::new(
            "FILE_SELECTION_REQUIRED",
            "请选择一个支持的源码文件、目录或包清单后分析当前",
        ));
    }
    let path = &selected[0];
    if !(path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')) {
        return Err(BridgeError::new(
            "INVALID_FILE_SELECTION",
            "所选范围必须是宿主提供的绝对路径",
        ));
    }
    let normalized = normalize_root(path);
    let relative = if normalized == session.root {
        String::new()
    } else {
        relative_path(&session.root, &normalized)
            .ok_or_else(|| BridgeError::new("PROJECT_MISMATCH", "所选范围不在当前项目中"))?
    };
    if !relative.is_empty() && excluded(&relative, &session.workspace.config.analysis) {
        return Err(BridgeError::new(
            "FILE_EXCLUDED",
            format!("所选范围已被项目分析规则排除：{relative}"),
        ));
    }
    let stat = project.stat(&normalized)?;
    if stat.kind == FileKind::File && is_source_path(&relative) {
        return Ok(AnalysisSelection::file(validate_source_file_path(
            path, session, project,
        )?));
    }
    let (directory, kind) = if stat.kind == FileKind::Directory {
        let package = language::PACKAGE_MANIFEST_NAMES.iter().any(|name| {
            let manifest = if relative.is_empty() {
                (*name).to_string()
            } else {
                format!("{relative}/{name}")
            };
            project
                .stat(&manifest)
                .is_ok_and(|s| s.kind == FileKind::File)
        });
        (relative, if package { "package" } else { "directory" })
    } else if stat.kind == FileKind::File && language::is_package_manifest(&relative) {
        (
            relative
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent)
                .to_string(),
            "package",
        )
    } else {
        return Err(BridgeError::new(
            "INVALID_FILE_SELECTION",
            "请选择支持的源码、真实目录或项目构建清单；不支持符号链接",
        ));
    };
    let label = if directory.is_empty() {
        session
            .root
            .rsplit('/')
            .next()
            .unwrap_or("当前项目")
            .to_string()
    } else {
        directory
            .rsplit('/')
            .next()
            .unwrap_or(&directory)
            .to_string()
    };
    Ok(AnalysisSelection {
        kind: kind.into(),
        path: directory,
        label,
    })
}

fn selected_source_file(ctx: &Invocation, session: &Session, project: &Project) -> Result<String> {
    // selected_paths 是菜单触发时的真实目标集合；当前编辑器和命令字符串都不能替代它。
    let selected = ctx.selected_paths();
    if selected.len() != 1 {
        return Err(BridgeError::new(
            "FILE_SELECTION_REQUIRED",
            "请在项目树或文件标签页中选择一个支持的源码文件后分析",
        ));
    }
    validate_source_file_path(&selected[0], session, project)
}

fn validate_source_file_path(path: &str, session: &Session, project: &Project) -> Result<String> {
    if !(path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')) {
        return Err(BridgeError::new(
            "INVALID_FILE_SELECTION",
            "所选文件必须是宿主提供的绝对路径",
        ));
    }
    let relative = relative_path(&session.root, path)
        .ok_or_else(|| BridgeError::new("PROJECT_MISMATCH", "所选文件不在当前项目中"))?;
    if !is_source_path(&relative) {
        return Err(BridgeError::new(
            "INVALID_FILE_SELECTION",
            "支持 Rust、JavaScript、TypeScript、React、Vue、HTML 与样式源码文件",
        ));
    }
    if excluded(&relative, &session.workspace.config.analysis) {
        return Err(BridgeError::new(
            "FILE_EXCLUDED",
            format!("所选文件已被项目分析规则排除：{relative}"),
        ));
    }
    let stat = project.stat(&absolute_path(&session.root, &relative)?)?;
    if stat.kind != FileKind::File {
        return Err(BridgeError::new(
            "INVALID_FILE_SELECTION",
            "请选择真实的源码文件，不能选择目录或符号链接",
        ));
    }
    Ok(relative)
}

fn selection_file_node<'a>(
    session: &'a Session,
    selection: &AnalysisSelection,
) -> Option<&'a GraphNode> {
    if !selection.is_file()
        && let Some(directory) = session.graph.as_ref()?.nodes.iter().find(|node| {
            node.pending_source.as_ref().is_some_and(|pending| {
                pending.kind == "directory" && pending.path == selection.path
            })
        })
    {
        return Some(directory);
    }
    session
        .graph
        .as_ref()?
        .nodes
        .iter()
        .filter(|node| {
            node.kind == "file"
                && !node.external
                && node.source.as_ref().is_some_and(|anchor| {
                    relative_path(&session.root, &anchor.path)
                        .is_some_and(|path| selection.contains_path(&path))
                })
        })
        .min_by(|left, right| {
            // 同一物理文件可属于多个构建目标；只确定稳定的主节点，不合并或伪造身份。
            left.qualified_name
                .cmp(&right.qualified_name)
                .then_with(|| left.parent_id.cmp(&right.parent_id))
                .then_with(|| left.id.cmp(&right.id))
        })
}

fn source_file(path: &str) -> bool {
    is_analysis_input(path)
}

fn cargo_source_file(path: &str) -> bool {
    path.ends_with(".rs") || matches!(path.rsplit('/').next(), Some("Cargo.toml" | "Cargo.lock"))
}

fn excluded(path: &str, config: &AnalysisConfig) -> bool {
    path.split('/')
        .any(|part| matches!(part, ".atlas" | ".git" | "target" | "node_modules"))
        || config.exclude.iter().any(|pattern| {
            let prefix = pattern.trim_matches('/').trim_end_matches("/**");
            !prefix.is_empty()
                && (path == prefix
                    || path.starts_with(&format!("{prefix}/"))
                    || (!pattern.ends_with("/**")
                        && !prefix.contains('/')
                        && path.split('/').any(|part| part == prefix)))
        })
}

fn truncation_warning(line: &str) -> bool {
    [
        "LIMIT:",
        "external-directory-limit:",
        "discovery-branch-limit:",
        "discovery-page-limit:",
        "context-incomplete:",
    ]
    .iter()
    .any(|prefix| line.starts_with(prefix))
}

fn collection_coverage(warnings: &[String], discovered: usize) -> Coverage {
    let mut coverage = Coverage {
        files_discovered: discovered,
        truncated: warnings.iter().any(|line| truncation_warning(line)),
        limitations: warnings.to_vec(),
        ..Default::default()
    };
    apply_budget_evidence(&mut coverage, warnings);
    coverage
}

fn budget_warning(code: &str, limit: usize, observed: usize, detail: &str) -> String {
    let prefix = if code == "maxFileBytes" {
        "file-size-limit"
    } else {
        "input-limit"
    };
    format!("LIMIT: {prefix}: {code}={limit}; observed>={observed}; {detail}")
}

// 仅解析我们生成的明确预算字段/数字；普通 partial、解析失败或目录不存在不构成预算证据。
fn budget_evidence(messages: &[String]) -> Vec<BudgetExceeded> {
    let mut evidence = BTreeMap::<String, BudgetExceeded>::new();
    for (code, unit) in [
        ("maxFiles", "files"),
        ("maxNodes", "nodes"),
        ("maxEdges", "edges"),
        ("maxFileBytes", "bytes"),
        ("maxTotalBytes", "bytes"),
        ("maxNodeBytes", "bytes"),
        ("maxEdgeBytes", "bytes"),
        ("maxGraphBytes", "bytes"),
    ] {
        let marker = format!("{code}=");
        for tail in messages
            .iter()
            .flat_map(|message| message.split(&marker).skip(1))
        {
            let Some((limit, rest)) = tail.split_once(';') else {
                continue;
            };
            let Some(observed) = rest
                .trim_start()
                .strip_prefix("observed>=")
                .or_else(|| rest.trim_start().strip_prefix("observed="))
            else {
                continue;
            };
            let observed = observed
                .split(|character: char| !character.is_ascii_digit())
                .next()
                .unwrap_or_default();
            let (Ok(limit), Ok(observed)) = (limit.parse::<usize>(), observed.parse::<usize>())
            else {
                continue;
            };
            if observed <= limit {
                continue;
            }
            let item = evidence
                .entry(code.into())
                .or_insert_with(|| BudgetExceeded {
                    code: code.into(),
                    limit,
                    observed,
                    unit: unit.into(),
                });
            item.observed = item.observed.max(observed);
        }
    }
    evidence.into_values().collect()
}

fn apply_budget_evidence(coverage: &mut Coverage, messages: &[String]) {
    for item in budget_evidence(messages) {
        coverage.record_budget(&item.code, item.limit, item.observed, &item.unit);
    }
}

fn validate_analysis_config(config: &AnalysisConfig) -> Result<()> {
    config
        .validate_budgets()
        .map_err(|error| BridgeError::new("INVALID_CONFIG", error))?;
    if config.features.len() > 128
        || config
            .features
            .iter()
            .any(|f| f.len() > 200 || f.chars().any(char::is_control))
        || config.target.len() > 200
        || config.target.chars().any(char::is_control)
        || config.exclude.len() > 100
    {
        return Err(BridgeError::new(
            "INVALID_CONFIG",
            "分析文件数、文件大小、节点或配置字段超过支持范围",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug)]
struct FilePage {
    total: usize,
    signature: String,
    next_cursor: usize,
    targets: Vec<String>,
}

fn collect_project(
    project: &Project,
    root: &str,
    config: &AtlasConfig,
    task: &host::Task,
    focused_file: Option<&AnalysisSelection>,
    slice: Option<(usize, usize)>,
) -> Result<(ProjectInput, Vec<String>, usize, FilePage)> {
    validate_analysis_config(&config.analysis)?;
    let working = demand::effective_config(&config.analysis);
    let limit = config.analysis.max_files;
    let mut paths = BTreeSet::new();
    let mut warnings = Vec::new();
    // Entry queries have their own page so a large early directory cannot hide a later module root.
    let discovery_globs: BTreeSet<String> = language::ANALYSIS_GLOBS
        .iter()
        .map(|glob| (*glob).into())
        .chain(
            language::CONTEXT_NAMES
                .iter()
                .filter(|name| is_source_path(name))
                .map(|name| format!("**/{name}")),
        )
        .collect();
    for glob in &discovery_globs {
        let found = project.find_files(glob, (limit + 1) as u32)?;
        if discovery_query_saturated(found.len(), limit) {
            warnings.push(format!(
                "discovery-page-limit: {glob} 原始查询达到配置或宿主枚举上限；排除规则过滤后的文件总量未知"
            ));
        }
        for path in found {
            if let Some(relative) = relative_path(root, &path)
                && !excluded(&relative, &config.analysis)
            {
                paths.insert(relative);
            }
        }
    }
    for name in language::MANIFEST_NAMES.iter().copied() {
        if project.exists(name)? {
            paths.insert(name.into());
        }
    }
    let mut open_paths = BTreeSet::new();
    for editor in host::open_editors().unwrap_or_default() {
        if let Some(relative) = relative_path(root, &editor.path)
            && source_file(&relative)
            && !excluded(&relative, &config.analysis)
        {
            open_paths.insert(relative.clone());
            paths.insert(relative);
        }
    }
    // 明确右键的文件不能依赖 find_files 的分页碰巧命中；其清单和模块入口也优先保留。
    let mut context_paths = BTreeSet::new();
    let mut focus_paths = BTreeSet::new();
    if let Some(focus) = focused_file {
        if focus.is_file() {
            paths.insert(focus.path.clone());
            focus_paths.insert(focus.path.clone());
        } else {
            // 目录发现独立于全项目第一页；结果再次按路径段校验，不能把同名前缀目录混入。
            let prefix = if focus.path.is_empty() {
                String::new()
            } else {
                format!("{}/", focus.path)
            };
            for suffix in &discovery_globs {
                let found = project.find_files(&format!("{prefix}{suffix}"), (limit + 1) as u32)?;
                if discovery_query_saturated(found.len(), limit) {
                    warnings.push(format!("discovery-page-limit: 当前范围 {} 的原始查询达到配置或宿主枚举上限；排除规则过滤后的文件总量未知", focus.label));
                }
                for path in found {
                    if let Some(relative) = relative_path(root, &path)
                        && focus.contains_path(&relative)
                        && !excluded(&relative, &config.analysis)
                    {
                        focus_paths.insert(relative.clone());
                        paths.insert(relative);
                    }
                }
            }
        }
        if !focus.is_file() {
            // 从独立发现的模块入口得知兄弟分支，再给各分支一个有界发现配额。
            // 大分支的字典序首页不能挡住稍后分支的源码。
            let prefix = if focus.path.is_empty() {
                String::new()
            } else {
                format!("{}/", focus.path)
            };
            let branches: BTreeSet<_> = focus_paths
                .iter()
                .filter_map(|path| path.strip_prefix(&prefix))
                .filter_map(|tail| tail.split_once('/').map(|(branch, _)| branch.to_owned()))
                .collect();
            let quota = (limit / branches.len().max(1)).max(1) + 1;
            for branch in branches.iter().take(256) {
                for glob in language::SOURCE_GLOBS {
                    for found in
                        project.find_files(&format!("{prefix}{branch}/{glob}"), quota as u32)?
                    {
                        if let Some(relative) = relative_path(root, &found)
                            && focus.contains_path(&relative)
                            && !excluded(&relative, &config.analysis)
                        {
                            focus_paths.insert(relative.clone());
                            paths.insert(relative);
                        }
                    }
                }
            }
            if branches.len() > 256 {
                warnings.push(
                    "discovery-branch-limit: 额外分支发现最多覆盖 256 个同层目录；其余入口仍保留"
                        .into(),
                );
            }
        }
        let mut directory = if focus.is_file() {
            focus
                .path
                .rsplit_once('/')
                .map_or("", |(dir, _)| dir)
                .to_string()
        } else {
            focus.path.clone()
        };
        loop {
            let named_manifests: Vec<_> = paths
                .iter()
                .filter(|path| {
                    language::is_named_manifest(path)
                        && path.rsplit_once('/').map_or("", |(parent, _)| parent) == directory
                })
                .cloned()
                .collect();
            context_paths.extend(named_manifests);
            for name in language::CONTEXT_NAMES {
                let candidate = if directory.is_empty() {
                    name.to_string()
                } else {
                    format!("{directory}/{name}")
                };
                if !excluded(&candidate, &config.analysis) && project.exists(&candidate)? {
                    context_paths.insert(candidate.clone());
                    paths.insert(candidate);
                }
            }
            if directory.is_empty() {
                break;
            }
            let sibling_module = format!("{directory}.rs");
            if !excluded(&sibling_module, &config.analysis) && project.exists(&sibling_module)? {
                context_paths.insert(sibling_module.clone());
                paths.insert(sibling_module);
            }
            directory = directory
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent)
                .to_string();
        }
    }
    let discovered = paths.len();
    let mut ordered = analysis::schedule::ordered_paths(paths, |path| {
        if focused_file.is_some_and(|f| f.is_file() && f.path == path) {
            0
        } else if context_paths.contains(path) && is_manifest_path(path) {
            1
        } else if context_paths.contains(path) && is_source_path(path) {
            2
        } else if focus_paths.contains(path) && is_manifest_path(path) {
            3
        } else if focus_paths.contains(path) && analysis::schedule::is_entry(path) {
            4
        } else if focus_paths.contains(path) && is_source_path(path) {
            5
        } else if is_manifest_path(path) {
            6
        } else if analysis::schedule::is_entry(path) {
            7
        } else if path.ends_with("Cargo.lock") {
            8
        } else {
            9
        }
    });
    if ordered.len() > limit {
        warnings.push(budget_warning(
            "maxFiles",
            limit,
            ordered.len(),
            "其余文件尚未准入；可在分析设置中增加文件预算",
        ));
        if let Some(selection) = focused_file
            && !ordered[..limit]
                .iter()
                .any(|path| is_source_path(path) && selection.contains_path(path))
            && ordered[limit..]
                .iter()
                .any(|path| is_source_path(path) && selection.contains_path(path))
        {
            warnings.push(budget_warning(
                "maxFiles",
                limit,
                ordered.len(),
                &format!("selectedScope={}; 所选范围未能准入", selection.path),
            ));
        }
        ordered.truncate(limit);
    }
    // 一次只读取少量实际源码；每批包含固定包清单与语言配置以保留来源身份，
    // 避免恢复分析时重新读入此前批次的源码。签名用完整准入路径集识别目录变更。
    let source_listing: Vec<_> = ordered
        .iter()
        .filter(|path| is_source_path(path))
        .cloned()
        .collect();
    let mut page = FilePage {
        total: source_listing.len(),
        signature: stable_id("analysis-listing", &ordered.join("\0")),
        next_cursor: source_listing.len(),
        targets: source_listing.clone(),
    };
    let mut required_manifests = BTreeSet::new();
    let mut context_requirements = BTreeMap::new();
    if let Some((cursor, count)) = slice {
        let candidates: Vec<_> = source_listing
            .into_iter()
            .skip(cursor)
            .take(count)
            .collect();
        let known = ordered.iter().cloned().collect();
        let plan = scope::planned_inputs(project, &working, &candidates, &known)?;
        page.next_cursor = (cursor + plan.targets.len()).min(page.total);
        page.targets = plan.targets;
        ordered = plan.paths;
        warnings.extend(plan.limitations);
        required_manifests = plan.required_manifests;
        context_requirements = plan.context_requirements;
    }
    let mut files = Vec::new();
    let mut total = 0;
    for (index, path) in ordered.iter().enumerate() {
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let optional =
            slice.is_some() && !page.targets.contains(path) && !required_manifests.contains(path);
        if optional && !demand::context_is_available(path, &context_requirements, &files) {
            warnings.push(demand::context_warning(
                &page.targets,
                "configuration-unavailable",
                path,
                0,
                1,
            ));
            continue;
        }
        task.report(index as u32, Some(ordered.len() as u32), Some(path));
        if let Ok(stat) = project.stat(path) {
            if required_manifests.contains(path) && stat.kind != FileKind::File {
                return Err(BridgeError::new(
                    "SOURCE_CONTEXT_UNAVAILABLE",
                    format!("目标的必要包/配置 {path:?} 不是普通文件；未回退到其它配置"),
                ));
            }
            if stat.kind == FileKind::Symlink {
                if optional {
                    warnings.push(demand::context_warning(
                        &page.targets,
                        "source-not-file",
                        path,
                        0,
                        1,
                    ));
                } else {
                    warnings.push(format!("跳过符号链接：{path}"));
                }
                continue;
            }
            if stat.size > config.analysis.max_file_bytes as u64 {
                if optional {
                    warnings.push(demand::context_warning(
                        &page.targets,
                        "source-bytes",
                        path,
                        config.analysis.max_file_bytes as u64,
                        stat.size,
                    ));
                    continue;
                }
                warnings.push(budget_warning(
                    "maxFileBytes",
                    config.analysis.max_file_bytes,
                    stat.size as usize,
                    &format!("跳过大文件：{path}"),
                ));
                continue;
            }
        }
        let text = match project.read_file(path) {
            Ok(text) => text,
            Err(error) if required_manifests.contains(path) => {
                return Err(demand::required_context_error(path, error));
            }
            Err(error) => {
                if optional {
                    warnings.push(demand::context_warning(
                        &page.targets,
                        "source-unavailable",
                        path,
                        0,
                        1,
                    ));
                } else {
                    warnings.push(format!("无法读取 {path}：{error}"));
                }
                continue;
            }
        };
        if text.len() > config.analysis.max_file_bytes {
            if optional {
                warnings.push(demand::context_warning(
                    &page.targets,
                    "source-bytes",
                    path,
                    config.analysis.max_file_bytes as u64,
                    text.len() as u64,
                ));
                continue;
            }
            warnings.push(budget_warning(
                "maxFileBytes",
                config.analysis.max_file_bytes,
                text.len(),
                &format!("编辑器内容超过大小上限：{path}"),
            ));
            continue;
        }
        if total + text.len() > working.max_total_bytes {
            if optional {
                warnings.push(demand::context_warning(
                    &page.targets,
                    "input-bytes",
                    path,
                    working.max_total_bytes as u64,
                    (total + text.len()) as u64,
                ));
                continue;
            }
            warnings.push(budget_warning(
                if working.max_total_bytes == config.analysis.max_total_bytes {
                    "maxTotalBytes"
                } else {
                    "batchMaxTotalBytes"
                },
                working.max_total_bytes,
                total + text.len(),
                &format!("源码总量达到上限，跳过 {path}"),
            ));
            continue;
        }
        total += text.len();
        // read_file 优先未保存编辑，read_bytes 返回磁盘；二者不同就保留 unsaved 标记。
        let unsaved = open_paths.contains(path)
            && project.read_bytes(path).map_or(true, |bytes| {
                let disk = String::from_utf8_lossy(&bytes);
                disk.trim_start_matches('\u{feff}') != text
            });
        files.push(InputFile {
            path: path.clone(),
            text,
            unsaved,
        });
    }
    if files.iter().any(|file| file.path.ends_with(".rs"))
        && !files.iter().any(|file| file.path.ends_with("Cargo.toml"))
    {
        warnings.push("未发现 Cargo.toml；当前仅能显示已发现 Rust 文件的部分结构。".into());
    }
    let cargo_metadata = if config.analysis.use_cargo_metadata
        && files.iter().any(|file| file.path.ends_with("Cargo.toml"))
    {
        match cargo_metadata(project, &config.analysis, task) {
            Ok(metadata) => Some(metadata),
            Err(error) => {
                if error.code == "CANCELLED" {
                    return Err(error);
                }
                warnings.push(format!(
                    "Cargo metadata 不可用，保留清单模式：{}",
                    error.message
                ));
                None
            }
        }
    } else {
        None
    };
    let git_commit = project
        .vcs_status()
        .ok()
        .flatten()
        .and_then(|status| status.commit);
    Ok((
        ProjectInput {
            root: root.into(),
            project_id: config.project_id.clone(),
            files,
            cargo_metadata,
            git_commit,
            config: working,
            initial_coverage: collection_coverage(&warnings, discovered),
        },
        warnings,
        discovered,
        page,
    ))
}

fn metadata_command(config: &AnalysisConfig) -> host::Command {
    let mut command = host::Command::new("cargo").args([
        "metadata",
        "--offline",
        "--locked",
        "--format-version",
        "1",
    ]);
    if !config.features.is_empty() {
        command = command.arg("--features").arg(&config.features.join(","));
    }
    if !config.target.is_empty() {
        command = command.arg("--filter-platform").arg(&config.target);
    }
    command
}
fn cargo_metadata(project: &Project, config: &AnalysisConfig, task: &host::Task) -> Result<String> {
    // 用户明确启用后才调用正式 process:cargo；offline/locked 不下载、不构建、不改锁文件。
    let command = metadata_command(config);
    let child = host::start_stream(
        &command,
        Some(project),
        Some(host::ProcessOptions {
            max_output_bytes: Some(4 * 1024 * 1024),
            buffer_bytes: Some(1024 * 1024),
        }),
    )?;
    child.close_stdin()?;
    let first = child.wait(2500)?;
    let mut stdout = first.stdout;
    let mut stderr = first.stderr;
    let mut status = first.status;
    for _ in 0..4 {
        if status.is_some() {
            break;
        }
        let chunk = child.poll(1024 * 1024)?;
        stdout.push_str(&chunk.stdout);
        stderr.push_str(&chunk.stderr);
        status = chunk.status;
        if stdout.len() > 4 * 1024 * 1024 {
            break;
        }
    }
    if task.is_cancelled() {
        let _ = child.kill();
        return Err(Error::Cancelled.into());
    }
    if status.is_none() || stdout.len() > 4 * 1024 * 1024 {
        let _ = child.kill();
        return Err(BridgeError::new(
            "METADATA_TIMEOUT",
            "metadata 未在有界调用内完成，已停止；可稍后重试",
        ));
    }
    if status != Some(0) {
        return Err(BridgeError::new(
            "METADATA_FAILED",
            format!(
                "Cargo 退出状态 {:?}：{}",
                status,
                ai::truncate_chars(&stderr, 1200)
            ),
        ));
    }
    serde_json::from_str::<Value>(&stdout)
        .map_err(|_| BridgeError::new("METADATA_INVALID", "Cargo 没有返回有效 JSON"))?;
    Ok(stdout)
}

fn external_root(package: &PackageIdentity) -> Result<String> {
    let manifest = package.manifest_path.replace('\\', "/");
    if !package.resolved
        || package.workspace
        || !(package.source.starts_with("registry+") || package.source.starts_with("git+"))
        || !manifest.ends_with("/Cargo.toml")
        || !(manifest.starts_with('/') || manifest.as_bytes().get(1) == Some(&b':'))
        || manifest.split('/').any(|part| part == "..")
    {
        return Err(BridgeError::new(
            "DEPENDENCY_UNRESOLVED",
            "此依赖没有已解析的 Cargo 缓存源码路径；请明确启用 Cargo metadata 后刷新",
        ));
    }
    let root = manifest.trim_end_matches("/Cargo.toml").to_string();
    // 限定源码缓存子目录，避免较宽 .cargo 权限触及 credentials.toml 等非源码文件。
    if !root.contains("/registry/src/") && !root.contains("/git/checkouts/") {
        return Err(BridgeError::new(
            "EXTERNAL_PATH_UNSUPPORTED",
            "此版本仅展开已授权的 Cargo registry/src 或 git/checkouts 源码缓存",
        ));
    }
    Ok(root)
}

fn read_source(
    project: &Project,
    root: &str,
    anchor: &SourceAnchor,
    config: &AnalysisConfig,
) -> Result<String> {
    if let Some(relative) = relative_path(root, &anchor.path) {
        if !source_file(&relative) || excluded(&relative, config) {
            return Err(BridgeError::new("INVALID_PATH", "此源码路径被排除"));
        }
        if project
            .stat(&relative)
            .is_ok_and(|s| s.size > config.max_file_bytes as u64)
        {
            return Err(BridgeError::new("SOURCE_LIMIT", "源码文件超过读取上限"));
        }
        let text = project.read_file(&relative)?;
        if text.len() > config.max_file_bytes {
            return Err(BridgeError::new("SOURCE_LIMIT", "源码文件超过读取上限"));
        }
        return Ok(text);
    }
    let package_root = external_root(&anchor.package)?;
    let relative = relative_path(&package_root, &anchor.path)
        .ok_or_else(|| BridgeError::new("INVALID_PATH", "源码不在所选依赖的已解析目录中"))?;
    if !cargo_source_file(&relative) || excluded(&relative, config) {
        return Err(BridgeError::new(
            "INVALID_PATH",
            "外部预览仅支持 Cargo 清单和 Rust 源码",
        ));
    }
    let stat = host::fs::stat(&anchor.path)?;
    if stat.kind != FileKind::File || stat.size > config.max_file_bytes as u64 {
        return Err(BridgeError::new(
            "SOURCE_LIMIT",
            "外部文件不是普通文件或超过读取上限",
        ));
    }
    let text = host::fs::read_file(&anchor.path)?;
    if text.len() > config.max_file_bytes {
        return Err(BridgeError::new("SOURCE_LIMIT", "外部源码超过读取上限"));
    }
    Ok(text)
}

fn collect_external(
    root: &str,
    package: &PackageIdentity,
    config: &AtlasConfig,
    task: &host::Task,
) -> Result<(ProjectInput, Vec<String>)> {
    let config = AtlasConfig {
        analysis: demand::effective_config(&config.analysis),
        ..config.clone()
    };
    let mut pending = std::collections::VecDeque::from([(root.to_string(), 0usize)]);
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    let mut visited = 0usize;
    let mut bytes = 0usize;
    while let Some((directory, depth)) = pending.pop_front() {
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        visited += 1;
        if visited
            > config
                .analysis
                .max_files
                .saturating_mul(4)
                .clamp(512, 20000)
        {
            warnings.push("external-directory-limit: 外部库目录发现达到有界遍历上限".into());
            break;
        }
        let mut entries = host::fs::read_dir(&directory)?;
        entries.sort_by_key(|entry| {
            (
                !matches!(
                    entry.name.as_str(),
                    "Cargo.toml" | "lib.rs" | "main.rs" | "mod.rs"
                ),
                entry.name.clone(),
            )
        });
        if entries.len() >= 4096 {
            warnings.push(format!("LIMIT: 目录列表可能截断：{directory}"));
        }
        for entry in entries {
            if entry.name.is_empty()
                || entry.name.contains(['/', '\\'])
                || matches!(entry.name.as_str(), "." | "..")
            {
                continue;
            }
            let path = format!("{directory}/{}", entry.name);
            let Some(relative) = relative_path(root, &path) else {
                continue;
            };
            if excluded(&relative, &config.analysis) {
                continue;
            }
            match entry.kind {
                FileKind::Directory if depth < 12 => pending.push_back((path, depth + 1)),
                FileKind::Directory => warnings.push(format!("LIMIT: 跳过过深目录：{relative}")),
                FileKind::File if cargo_source_file(&relative) => {
                    if files.len() >= config.analysis.max_files {
                        warnings.push(budget_warning(
                            "maxFiles",
                            config.analysis.max_files,
                            files.len() + 1,
                            "外部源码文件数量达到上限",
                        ));
                        pending.clear();
                        break;
                    }
                    let anchor = SourceAnchor {
                        path: path.clone(),
                        package: package.clone(),
                        ..Default::default()
                    };
                    let stat = host::fs::stat(&path)?;
                    if stat.size > config.analysis.max_file_bytes as u64 {
                        warnings.push(budget_warning(
                            "maxFileBytes",
                            config.analysis.max_file_bytes,
                            stat.size as usize,
                            &format!("跳过外部大文件：{relative}"),
                        ));
                        continue;
                    }
                    let text = host::fs::read_file(&anchor.path)?;
                    if text.len() > config.analysis.max_file_bytes {
                        warnings.push(budget_warning(
                            "maxFileBytes",
                            config.analysis.max_file_bytes,
                            text.len(),
                            &format!("跳过外部大文件：{relative}"),
                        ));
                        continue;
                    }
                    if bytes + text.len() > config.analysis.max_total_bytes {
                        warnings.push(budget_warning(
                            "maxTotalBytes",
                            config.analysis.max_total_bytes,
                            bytes + text.len(),
                            &format!("外部源码总量达到上限：{relative}"),
                        ));
                        continue;
                    }
                    bytes += text.len();
                    files.push(InputFile {
                        path: relative,
                        text,
                        unsaved: false,
                    });
                }
                _ => {}
            }
        }
    }
    let discovered = files.len();
    Ok((
        ProjectInput {
            root: root.into(),
            project_id: config.project_id.clone(),
            files,
            config: config.analysis.clone(),
            initial_coverage: collection_coverage(&warnings, discovered),
            ..Default::default()
        },
        warnings,
    ))
}

// 宿主 open_url 仅保证 HTTP(S)；不借其它命令、进程或权限绕开这一边界。
// 前端已用 URL 解析，桥仍独立约束协议、长度和浏览器会归一化的字符。
fn external_link_url(payload: &Value) -> Result<&str> {
    let url = required(payload, "url")?;
    let authority = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .filter(|authority| !authority.is_empty());
    if url.len() > MAX_EXTERNAL_LINK_BYTES
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
        || url.contains('\\')
        || authority.is_none()
    {
        return Err(BridgeError::new(
            "INVALID_REQUEST",
            "只能打开完整的 HTTP(S) 链接；地址不能包含空白、控制字符或超过 8192 字节",
        ));
    }
    Ok(url)
}

fn required<'a>(payload: &'a Value, name: &str) -> Result<&'a str> {
    payload
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::new("INVALID_REQUEST", format!("缺少字符串字段 {name}")))
}
fn text(payload: &Value, name: &str) -> String {
    payload
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .into()
}
fn text_or(payload: &Value, name: &str, default: &str) -> String {
    payload
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .into()
}
fn strings(payload: &Value, name: &str) -> Result<Vec<String>> {
    decode(payload.get(name).cloned().unwrap_or_else(|| json!([])))
}
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|error| BridgeError::new("INVALID_REQUEST", error.to_string()))
}
fn revision(payload: &Value) -> Result<u64> {
    payload
        .get("expectedRevision")
        .and_then(Value::as_u64)
        .ok_or_else(|| BridgeError::new("INVALID_REQUEST", "缺少 expectedRevision"))
}
fn time_text(payload: &Value) -> String {
    payload
        .get("createdAt")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 100)
        .map(str::to_string)
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis().to_string())
                .unwrap_or_else(|_| "unknown".into())
        })
}
fn analysis_family(a: &SourceAnchor, b: &SourceAnchor) -> bool {
    a.project_id == b.project_id
        && a.package.id == b.package.id
        && a.package.source == b.package.source
        && a.package.version == b.package.version
        && a.package.checksum == b.package.checksum
        && a.path == b.path
        && a.symbol == b.symbol
        && a.kind == b.kind
}
fn contains_position(range: &SourceRange, position: &Position) -> bool {
    let start = (range.start.line, range.start.character);
    let end = (range.end.line, range.end.character);
    let at = (position.line, position.character);
    start <= at && (at < end || (start == end && at == start))
}
fn semantic_position(source: &str, node: &GraphNode) -> openidea_plugin::Position {
    let position = semantic_position_inner(source, node);
    // visitor/AST 已全部离开内部作用域，返回的是普通 UTF-16 坐标，不再引用任何 Span。
    proc_macro2::extra::invalidate_current_thread_spans();
    position
}
fn semantic_position_inner(source: &str, node: &GraphNode) -> openidea_plugin::Position {
    let fallback = node
        .source
        .as_ref()
        .map(|a| &a.range.start)
        .cloned()
        .unwrap_or_default();
    struct DeclarationSearch<'a> {
        source: &'a str,
        name: &'a str,
        kind: &'a str,
        range: &'a SourceRange,
        found: Option<openidea_plugin::Position>,
    }
    impl DeclarationSearch<'_> {
        fn consider(&mut self, kind: &str, ident: &syn::Ident) {
            if self.found.is_some()
                || kind != self.kind
                || ident.to_string().trim_start_matches("r#") != self.name.trim_start_matches("r#")
            {
                return;
            }
            let start = ident.span().start();
            let line = start.line.saturating_sub(1) as u32;
            let text = self.source.lines().nth(line as usize).unwrap_or_default();
            let character = text
                .chars()
                .take(start.column)
                .map(|c| c.len_utf16() as u32)
                .sum();
            let position = Position { line, character };
            if contains_position(self.range, &position) {
                self.found = Some(openidea_plugin::Position { line, character });
            }
        }
    }
    impl<'ast> syn::visit::Visit<'ast> for DeclarationSearch<'_> {
        fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}
        fn visit_item(&mut self, item: &'ast syn::Item) {
            // 只接受对应声明的 ident，不能把同名属性、可见性路径或函数体引用误当作声明位置。
            match item {
                syn::Item::Fn(item) => self.consider("function", &item.sig.ident),
                syn::Item::Mod(item) => self.consider("module", &item.ident),
                syn::Item::Struct(item) => self.consider("struct", &item.ident),
                syn::Item::Enum(item) => self.consider("enum", &item.ident),
                syn::Item::Union(item) => self.consider("union", &item.ident),
                syn::Item::Trait(item) => self.consider("trait", &item.ident),
                syn::Item::Type(item) => self.consider("type", &item.ident),
                syn::Item::Const(item) => self.consider("constant", &item.ident),
                syn::Item::Static(item) => self.consider("constant", &item.ident),
                syn::Item::Macro(item) => {
                    if let Some(ident) = &item.ident {
                        self.consider("macro", ident);
                    }
                }
                _ => {}
            }
            if self.found.is_none() {
                syn::visit::visit_item(self, item);
            }
        }
        fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
            match item {
                syn::ImplItem::Fn(item) => self.consider("method", &item.sig.ident),
                syn::ImplItem::Type(item) => self.consider("type", &item.ident),
                syn::ImplItem::Const(item) => self.consider("constant", &item.ident),
                _ => {}
            }
            if self.found.is_none() {
                syn::visit::visit_impl_item(self, item);
            }
        }
        fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
            match item {
                syn::TraitItem::Fn(item) => self.consider("method", &item.sig.ident),
                syn::TraitItem::Type(item) => self.consider("type", &item.ident),
                syn::TraitItem::Const(item) => self.consider("constant", &item.ident),
                _ => {}
            }
            if self.found.is_none() {
                syn::visit::visit_trait_item(self, item);
            }
        }
    }
    if let (Ok(file), Some(anchor)) = (analysis::parse_rust_file(source), &node.source) {
        let mut search = DeclarationSearch {
            source,
            name: &node.name,
            kind: &node.kind,
            range: &anchor.range,
            found: None,
        };
        syn::visit::Visit::visit_file(&mut search, &file);
        if let Some(found) = search.found {
            return found;
        }
    }
    // 文件/目标/控制流等没有命名声明；保留其经过版本校验的源码范围起点。
    openidea_plugin::Position {
        line: fallback.line,
        character: fallback.character,
    }
}

#[cfg(test)]
mod host_boundary_tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn reply(bridge: &mut AtlasBridge, host: &MockHost, kind: &str, mut payload: Value) -> Value {
        if kind != "ready"
            && let Some(session) = bridge.sessions.get("/project")
        {
            payload["projectId"] = json!(session.workspace.config.project_id);
            payload["expectedSnapshotId"] = json!(session.graph.as_ref().map(|g| &g.snapshot_id));
        }
        bridge
            .handle_message(
                &json!({"requestId":"boundary","type":kind,"payload":payload}).to_string(),
                &host.invocation(),
            )
            .unwrap();
        serde_json::from_str(&host.view_messages().last().unwrap().1).unwrap()
    }

    #[test]
    fn official_metadata_command_cannot_build_download_or_unlock() {
        let config = AnalysisConfig {
            features: vec!["serde".into(), "std".into()],
            target: "x86_64-unknown-linux-gnu".into(),
            ..Default::default()
        };
        let command = metadata_command(&config);
        assert_eq!(command.program, "cargo");
        assert_eq!(
            &command.args[..5],
            &["metadata", "--offline", "--locked", "--format-version", "1"]
        );
        assert!(command.env.is_empty());
        assert_eq!(
            &command.args[5..],
            &[
                "--features",
                "serde,std",
                "--filter-platform",
                "x86_64-unknown-linux-gnu"
            ]
        );
    }

    #[test]
    fn external_authorization_uses_real_mock_fs_and_keeps_project_data_root() {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
        ]);
        let project = host.invocation().project().unwrap();
        let workspace = AtlasStore::new(&HostFiles { project: &project }, "/project")
            .load()
            .unwrap();
        let package = PackageIdentity {
            id: "registry-dep".into(),
            name: "dep".into(),
            version: "1.2.3".into(),
            source: "registry+https://github.com/rust-lang/crates.io-index".into(),
            manifest_path: "/cargo/registry/src/index/dep-1.2.3/Cargo.toml".into(),
            resolved: true,
            ..Default::default()
        };
        let graph = Graph {
            schema_version: SCHEMA_VERSION,
            snapshot_id: "initial".into(),
            project: ProjectInfo {
                id: workspace.config.project_id.clone(),
                root: "/project".into(),
                name: "app".into(),
                language: "rust".into(),
            },
            packages: vec![package],
            config: workspace.config.analysis.clone(),
            ..Default::default()
        };
        let mut bridge = AtlasBridge::default();
        // MockHost 的 start_stream 只模拟进程句柄，不产生 metadata；此处注入已解析图作为前置证据。
        // 权限、遍历、真实解析、消息返回、源码预览和成果写入仍走完整宿主边界。
        bridge.sessions.insert(
            "/project".into(),
            Session {
                root: "/project".into(),
                workspace,
                graph: Some(graph),
                warnings: vec![],
                status: "ready".into(),
                dirty: false,
                settings_refresh_pending: false,
                runtime_view: crate::bridge::runtime_view::Cache::default(),
                progress: None,
                staging_graph: None,
                analysis_task: None,
                analysis_mode: "on-demand".into(),
                demand: demand::DemandState::default(),
                scope_analysis: None,
                archive: None,
            },
        );
        let denied = reply(
            &mut bridge,
            &host,
            "expand-dependency",
            json!({"packageId":"registry-dep"}),
        );
        assert_eq!(denied["error"]["code"], "PERMISSION_DENIED");
        let host = host.with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
            "fs.read:/cargo/registry/src",
        ]);
        host.add_external_file(
            "/cargo/registry/src/index/dep-1.2.3/Cargo.toml",
            "[package]\nname=\"dep\"\nversion=\"1.2.3\"\n",
        );
        host.add_external_file(
            "/cargo/registry/src/index/dep-1.2.3/src/lib.rs",
            "pub fn dep_function() {}\n",
        );
        let expanded = reply(
            &mut bridge,
            &host,
            "expand-dependency",
            json!({"packageId":"registry-dep"}),
        );
        assert_eq!(expanded["ok"], true, "{expanded}");
        let session = bridge.sessions.get("/project").unwrap();
        assert_eq!(session.root, "/project");
        let node = session
            .graph
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|node| node.name == "dep_function")
            .unwrap()
            .clone();
        assert!(node.external);
        let preview = reply(&mut bridge, &host, "select-node", json!({"nodeId":node.id}));
        assert_eq!(preview["data"]["source"]["available"], true, "{preview}");
        assert_eq!(
            preview["data"]["source"]["text"],
            "pub fn dep_function() {}\n"
        );
        let opened = reply(&mut bridge, &host, "open-source", json!({"nodeId":node.id}));
        assert_eq!(opened["error"]["code"], "PREVIEW_ONLY");
        assert!(host.opened_locations().is_empty());
        // 即使节点的 external 标记损坏，项目根边界也独立阻止把外包路径交给原生跳转。
        bridge
            .sessions
            .get_mut("/project")
            .unwrap()
            .graph
            .as_mut()
            .unwrap()
            .nodes
            .iter_mut()
            .find(|item| item.id == node.id)
            .unwrap()
            .external = false;
        let outside = reply(&mut bridge, &host, "open-source", json!({"nodeId":node.id}));
        assert_eq!(outside["error"]["code"], "PREVIEW_ONLY");
        assert!(host.opened_locations().is_empty());
        let note = reply(
            &mut bridge,
            &host,
            "save-note",
            json!({"nodeId":node.id,"title":"依赖阅读","body":"已确认静态来源",
            "scope":"library-source","status":"draft","author":"user","tags":[],"expectedRevision":0,"createdAt":"2026-12-11T00:00:00Z"}),
        );
        assert_eq!(note["ok"], true, "{note}");
        assert!(project.read_file(".atlas/manifest.json").is_ok());
        assert_eq!(
            bridge.sessions.get("/project").unwrap().workspace.notes[0].bindings[0]
                .anchor
                .package
                .id,
            "registry-dep"
        );
    }
    #[test]
    fn budget_external_collection_merge_and_failure_are_bounded() {
        let mock = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
            "fs.read:/cargo/registry/src",
        ]);
        let root = "/cargo/registry/src/index/dep-1.2.3";
        mock.add_external_file(
            &format!("{root}/Cargo.toml"),
            "[package]\nname=\"dep\"\nversion=\"1.2.3\"\n",
        );
        let padding = " ".repeat(600_000);
        mock.add_external_file(
            &format!("{root}/src/lib.rs"),
            &format!("//{padding}\npub fn dependency_entry() {{}}"),
        );
        mock.add_external_file(
            &format!("{root}/src/aaa.rs"),
            &format!("//{padding}\npub fn another() {{}}"),
        );
        let project = mock.invocation().project().unwrap();
        let mut workspace = AtlasStore::new(&HostFiles { project: &project }, "/project")
            .load()
            .unwrap();
        workspace.config.analysis.max_total_bytes = 1024 * 1024;
        let package = PackageIdentity {
            id: "registry-dep".into(),
            name: "dep".into(),
            version: "1.2.3".into(),
            source: "registry+https://github.com/rust-lang/crates.io-index".into(),
            manifest_path: format!("{root}/Cargo.toml"),
            resolved: true,
            ..Default::default()
        };
        let graph = Graph {
            schema_version: SCHEMA_VERSION,
            snapshot_id: "before-merge".into(),
            project: ProjectInfo {
                id: workspace.config.project_id.clone(),
                root: "/project".into(),
                name: "h".repeat(2 * 1024 * 1024),
                language: "rust".into(),
            },
            packages: vec![package],
            config: AnalysisConfig {
                max_node_bytes: 512 * 1024,
                max_edge_bytes: 256 * 1024,
                max_graph_bytes: 1024 * 1024,
                ..Default::default()
            },
            ..Default::default()
        };
        let before = serde_json::to_vec(&graph).unwrap();
        let mut bridge = AtlasBridge::default();
        bridge.sessions.insert(
            "/project".into(),
            Session {
                root: "/project".into(),
                workspace,
                graph: Some(graph),
                warnings: vec![],
                status: "ready".into(),
                dirty: false,
                settings_refresh_pending: false,
                runtime_view: crate::bridge::runtime_view::Cache::default(),
                progress: None,
                staging_graph: None,
                analysis_task: None,
                analysis_mode: "on-demand".into(),
                demand: demand::DemandState::default(),
                scope_analysis: None,
                archive: None,
            },
        );
        let failed = reply(
            &mut bridge,
            &mock,
            "expand-dependency",
            json!({"packageId":"registry-dep"}),
        );
        assert_eq!(failed["ok"], false);
        assert!(
            failed["error"]["budgetExceeded"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["code"] == "maxGraphBytes")
        );
        assert_eq!(
            serde_json::to_vec(bridge.sessions["/project"].graph.as_ref().unwrap()).unwrap(),
            before,
            "failed merge must not mutate prior snapshot"
        );
        let session = bridge.sessions.get_mut("/project").unwrap();
        session.graph.as_mut().unwrap().project.name = "app".into();
        session.graph.as_mut().unwrap().config = session.workspace.config.analysis.clone();
        let expanded = reply(
            &mut bridge,
            &mock,
            "expand-dependency",
            json!({"packageId":"registry-dep"}),
        );
        assert_eq!(expanded["ok"], true, "{expanded}");
        let graph = bridge.sessions["/project"].graph.as_ref().unwrap();
        assert!(
            graph
                .nodes
                .iter()
                .any(|node| node.name == "dependency_entry")
        );
        assert!(
            graph
                .coverage
                .budget_exceeded
                .iter()
                .any(|item| item.code == "maxTotalBytes"
                    && item.limit == 1024 * 1024
                    && item.observed > item.limit)
        );
        assert!(serde_json::to_vec(graph).unwrap().len() <= graph.config.max_graph_bytes);
    }

    #[test]
    fn budget_independent_discovery_limits_mark_partial_without_budget_popup() {
        for code in ["external-directory-limit:", "discovery-branch-limit:"] {
            let coverage = collection_coverage(&[format!("{code} test")], 1);
            assert!(coverage.truncated);
            assert!(coverage.budget_exceeded.is_empty());
        }
    }

    #[test]
    fn inbound_chunks_reject_conflicts_expiry_limits_and_project_changes() {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
        ]);
        let mut bridge = AtlasBridge::default();
        let project = host.invocation().project().unwrap();
        bridge.bind(&project).unwrap();
        let project_id = bridge.sessions["/project"]
            .workspace
            .config
            .project_id
            .clone();
        let message = |index: usize, total: usize, text: &str, id: &str| Message {
            request_id: "chunk-request".into(),
            kind: "transport-chunk".into(),
            payload: json!({
                "projectId":id,"transferId":"boundary-transfer","index":index,"total":total,"chunk":text
            }),
        };
        assert!(
            bridge
                .assemble_message(message(0, 2, "first", &project_id), &host.invocation())
                .unwrap()
                .is_none()
        );
        assert!(
            bridge
                .assemble_message(message(0, 2, "first", &project_id), &host.invocation())
                .unwrap()
                .is_none()
        );
        assert_eq!(bridge.incoming.values().next().unwrap().bytes, 5);
        assert_eq!(
            bridge
                .assemble_message(message(0, 2, "conflict", &project_id), &host.invocation())
                .err()
                .unwrap()
                .code,
            "TRANSFER_CONFLICT"
        );
        assert!(bridge.incoming.is_empty());
        bridge
            .assemble_message(message(0, 2, "first", &project_id), &host.invocation())
            .unwrap();
        bridge.incoming.values_mut().next().unwrap().created =
            Instant::now() - Duration::from_secs(31);
        assert_eq!(
            bridge
                .assemble_message(message(1, 2, "last", &project_id), &host.invocation())
                .err()
                .unwrap()
                .code,
            "TRANSFER_EXPIRED"
        );
        assert!(bridge.incoming.is_empty());
        assert_eq!(
            bridge
                .assemble_message(message(0, 81, "x", &project_id), &host.invocation())
                .err()
                .unwrap()
                .code,
            "TRANSFER_INVALID"
        );
        assert_eq!(
            bridge
                .assemble_message(message(0, 2, "x", "wrong-project"), &host.invocation())
                .err()
                .unwrap()
                .code,
            "PROJECT_MISMATCH"
        );
        let nested =
            json!({"requestId":"chunk-request","type":"transport-chunk","payload":{}}).to_string();
        assert_eq!(
            bridge
                .assemble_message(message(0, 1, &nested, &project_id), &host.invocation())
                .err()
                .unwrap()
                .code,
            "TRANSFER_CONFLICT"
        );
        host.set_project_root(Some("/other"));
        assert_eq!(
            bridge
                .assemble_message(message(0, 2, "first", &project_id), &host.invocation())
                .err()
                .unwrap()
                .code,
            "PROJECT_MISMATCH"
        );
    }

    #[test]
    fn unicode_before_declaration_uses_utf16_and_span_storage_is_released() {
        let source = "/* 中文🙂 */ pub fn target() {}\n";
        let node = GraphNode {
            name: "target".into(),
            kind: "function".into(),
            source: Some(SourceAnchor {
                range: SourceRange {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: 0,
                        character: 100,
                    },
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        for _ in 0..10 {
            let at = semantic_position(source, &node);
            assert_eq!(
                at,
                openidea_plugin::Position::new(
                    0,
                    "/* 中文🙂 */ pub fn ".encode_utf16().count() as u32
                )
            );
        }
    }
    #[test]
    fn project_scoped_timers_keep_two_windows_streaming_and_refreshing_independently() {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
            "net:model.example",
            "secrets",
        ]);
        host.declare_secret(ai::SECRET_NAME);
        host.set_secret(ai::SECRET_NAME, "mock-only-secret");
        host.on_fetch(|_| {
            Ok(openidea_plugin::HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: ": keepalive\n".repeat(12_000).into_bytes(),
            })
        });
        let mut bridge = AtlasBridge::default();
        let config = AiConfig {
            mode: "compatible-api".into(),
            endpoint: "https://model.example/v1/chat/completions".into(),
            model: "mock".into(),
            secret_name: ai::SECRET_NAME.into(),
            ..Default::default()
        };
        for (root, id, snapshot, request_id) in [
            ("/window-a", "project-a", "snapshot-a", "request-a"),
            ("/window-b", "project-b", "snapshot-b", "request-b"),
        ] {
            let workspace = WorkspaceData {
                schema_version: SCHEMA_VERSION,
                config: AtlasConfig {
                    project_id: id.into(),
                    ai: config.clone(),
                    ..Default::default()
                },
                requests: vec![AiRequest {
                    id: request_id.into(),
                    project_id: id.into(),
                    graph_snapshot_id: snapshot.into(),
                    status: "streaming".into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let graph = Graph {
                schema_version: SCHEMA_VERSION,
                snapshot_id: snapshot.into(),
                project: ProjectInfo {
                    id: id.into(),
                    root: root.into(),
                    name: id.into(),
                    language: "rust".into(),
                },
                config: AnalysisConfig::default(),
                ..Default::default()
            };
            bridge.sessions.insert(
                root.into(),
                Session {
                    root: root.into(),
                    workspace,
                    graph: Some(graph),
                    warnings: vec![],
                    status: "ready".into(),
                    dirty: false,
                    settings_refresh_pending: false,
                    runtime_view: crate::bridge::runtime_view::Cache::default(),
                    progress: None,
                    staging_graph: None,
                    analysis_task: None,
                    analysis_mode: "on-demand".into(),
                    demand: demand::DemandState::default(),
                    scope_analysis: None,
                    archive: None,
                },
            );
            bridge
                .streams
                .start(
                    request_id,
                    ai::StreamJob::open(root, &config, &json!({})).unwrap(),
                )
                .unwrap();
            host::schedule(&ai::stream_timer(id), 250).unwrap();
        }
        let timer_a = ai::stream_timer("project-a");
        let timer_b = ai::stream_timer("project-b");
        assert_ne!(timer_a, timer_b);
        assert!(timer_a.len() <= 128 && timer_b.len() <= 128);
        host.set_project_root(Some("/window-a"));
        bridge.events(&[host.fire_timer(&timer_a).unwrap()], &host.invocation());
        assert!(bridge.streams.pending_for("/window-a") && bridge.streams.pending_for("/window-b"));
        assert!(host.timers().contains_key(&timer_a) && host.timers().contains_key(&timer_b));
        host.set_project_root(Some("/window-b"));
        bridge.events(&[host.fire_timer(&timer_b).unwrap()], &host.invocation());
        assert!(host.timers().contains_key(&timer_a) && host.timers().contains_key(&timer_b));
        for (root, id) in [("/window-a", "project-a"), ("/window-b", "project-b")] {
            host.set_project_root(Some(root));
            bridge.events(
                &[Event::FilesChanged(openidea_plugin::FilesChanged {
                    project: Some(root.into()),
                    modified: vec![format!("{root}/src/lib.rs")],
                    ..Default::default()
                })],
                &host.invocation(),
            );
            assert!(host.timers().contains_key(&refresh_timer(id)));
        }
        bridge.events(
            &[Event::ProjectClosed("/window-a".into())],
            &host.invocation(),
        );
        assert!(!host.timers().contains_key(&timer_a));
        assert!(!host.timers().contains_key(&refresh_timer("project-a")));
        assert!(host.timers().contains_key(&timer_b));
        assert!(host.timers().contains_key(&refresh_timer("project-b")));
        assert!(!bridge.streams.pending_for("/window-a"));
        assert!(bridge.streams.pending_for("/window-b"));
    }
}
