//! 大项目按有界源码批次运行：一个宿主调用只读取和解析少量文件。
//! 清单/图快照和游标持久化在项目 .atlas 中；只有显式请求启动任务，重载不自动续跑。
//! 每批内可以确认语法调用；跨批关系不冒充已确认边，覆盖标记始终明确。
use super::*;

// 调度目标数与实际源码输入窗口一致；按本批实际图压力调整。
pub(super) const BATCH_FILES: usize = batch_schedule::MAX_TARGETS;
const INITIAL_BATCH_FILES: usize = batch_schedule::INITIAL_TARGETS;
// 全量地图一旦超过这个体积，降级为结构摘要，详细函数在文件点击时按需分析。
// 这不是用户调整的逻辑分析预算，而是 256 MiB Wasm 的物理内存保护阀。
pub(super) const FULL_STAGING_MAX_BYTES: usize = 12 * 1024 * 1024;
const FULL_STAGING_COMPACT_AT: usize = 9 * 1024 * 1024;
const PROGRESS_PATH: &str = ".atlas/cache/analysis-progress.json";
const MAX_PROGRESS_BYTES: usize = 4096;
const TASK_PATH: &str = ".atlas/cache/analysis-task.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AnalysisTask {
    pub id: String,
    pub request_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<AnalysisSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ScopeResult>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ScopeResult {
    pub completed: usize,
    pub attempted: usize,
    pub total: usize,
    pub retained_files: usize,
    pub unread: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub budget_exceeded: Vec<BudgetExceeded>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskRecord {
    project_id: String,
    task: AnalysisTask,
}

fn valid_task(task: &AnalysisTask) -> bool {
    !task.id.is_empty()
        && task.id.len() <= 128
        && !task.request_id.is_empty()
        && task.request_id.len() <= 200
        && matches!(
            task.status.as_str(),
            "running" | "completed" | "cancelled" | "failed"
        )
        && task
            .mode
            .as_deref()
            .is_none_or(|mode| matches!(mode, "full" | "scope"))
        && task.scope.as_ref().is_none_or(|scope| {
            matches!(scope.kind.as_str(), "directory" | "layer") && scope.path.len() <= 2048
        })
        && task
            .reason
            .as_ref()
            .is_none_or(|reason| reason.len() <= 128)
        && task.result.as_ref().is_none_or(|result| {
            result.completed <= result.attempted
                && result.attempted <= result.total
                && result.total <= MAX_ANALYSIS_FILES
        })
}

pub(super) fn load_task(files: &HostFiles<'_>, project_id: &str) -> Result<Option<AnalysisTask>> {
    let record: Option<TaskRecord> = small_record::read(
        files,
        TASK_PATH,
        MAX_PROGRESS_BYTES,
        |record: &TaskRecord| record.project_id == project_id && valid_task(&record.task),
    )?;
    Ok(record.map(|record| record.task))
}

fn save_task(files: &HostFiles<'_>, project_id: &str, task: &AnalysisTask) -> Result<()> {
    let record = TaskRecord {
        project_id: project_id.into(),
        task: task.clone(),
    };
    small_record::write(
        files,
        TASK_PATH,
        Some(&record),
        MAX_PROGRESS_BYTES,
        |record: &TaskRecord| !record.project_id.is_empty() && valid_task(&record.task),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AnalysisProgress {
    pub project_id: String,
    pub config_hash: String,
    pub listing_hash: String,
    pub snapshot_id: String,
    pub cursor: usize,
    pub total: usize,
    pub scope: Option<AnalysisSelection>,
    #[serde(default)]
    pub task: Option<AnalysisTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<archive::Checkpoint>,
    // 仅供当前运行调度；恢复记录继续只描述已经提交的归档前缀。
    #[serde(skip)]
    batch_limit: Option<usize>,
    #[serde(skip)]
    successful_batches: usize,
    #[serde(skip)]
    relation_run: Option<relation_batches::RelationRun>,
}

impl AnalysisProgress {
    pub(super) fn relation_pages(&self) -> Option<Value> {
        self.relation_run
            .as_ref()
            .map(|run| json!({"saved":run.saved_pages,"pending":run.pending_pages()}))
    }

    pub(super) fn batch_size(&self) -> usize {
        if self.relation_run.is_some() {
            return 1;
        }
        let maximum = if self.scope.is_some() {
            scope::SCOPE_BATCH_FILES
        } else {
            BATCH_FILES
        };
        self.batch_limit
            .unwrap_or(INITIAL_BATCH_FILES.min(maximum))
            .clamp(1, maximum)
    }

    fn batch_rejected(&mut self, next_limit: usize) {
        self.batch_limit = Some(next_limit.clamp(1, self.batch_size()));
        self.successful_batches = 0;
    }

    fn batch_committed(
        &mut self,
        processed: usize,
        remaining: usize,
        pressure: batch_schedule::BatchPressure,
    ) {
        let current = self.batch_size();
        self.batch_limit = Some(batch_schedule::next_limit(
            current,
            &mut self.successful_batches,
            processed,
            remaining,
            pressure,
        ));
    }
}

pub(super) fn config_hash(config: &AnalysisConfig) -> String {
    stable_id(
        "atlas-analysis-config",
        &format!(
            "multilanguage-inputs-v3-jvm\0{}",
            serde_json::to_string(config).unwrap_or_default()
        ),
    )
}

fn valid_progress(progress: &AnalysisProgress) -> bool {
    !progress.project_id.is_empty()
        && !progress.config_hash.is_empty()
        && progress.cursor <= progress.total
        && (progress.cursor == 0 || !progress.snapshot_id.is_empty())
        && progress.total <= MAX_ANALYSIS_FILES
        && progress.task.as_ref().is_none_or(valid_task)
        && progress.archive.as_ref().is_none_or(|archive| {
            !archive.run_id.is_empty()
                && archive.run_id.len() <= 128
                && (archive.generation == 0 || !archive.snapshot_id.is_empty())
        })
}

pub(super) fn load_progress(files: &HostFiles<'_>) -> Result<Option<AnalysisProgress>> {
    small_record::read(files, PROGRESS_PATH, MAX_PROGRESS_BYTES, valid_progress)
}

/// 只读取约 4 KiB 的恢复信息，打开目录不会载入庞大的阶段图。
/// 旧任务或其他项目、配置的记录不能被当成可恢复断点。
pub(super) fn resumable_checkpoint(
    files: &HostFiles<'_>,
    project_id: &str,
    config: &AnalysisConfig,
) -> Result<Option<AnalysisProgress>> {
    let Some(mut progress) = load_progress(files)? else {
        return Ok(None);
    };
    // 身份/上下文语义升级后，旧归档保留为历史记录，禁止向旧 run 续写新规则结果。
    let legacy_config = ["multilanguage-inputs-v1", "multilanguage-inputs-v2"]
        .iter()
        .any(|version| {
            progress.config_hash
                == stable_id(
                    "atlas-analysis-config",
                    &format!(
                        "{version}\0{}",
                        serde_json::to_string(config).unwrap_or_default()
                    ),
                )
        });
    if progress.project_id == project_id && legacy_config {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析规则已升级，请重新分析一次；旧分析缓存、配置、笔记与阅读记录已保留。",
        ));
    }
    if progress.project_id != project_id
        || progress.config_hash != config_hash(config)
        || progress.scope.is_some()
    {
        return Ok(None);
    }
    if let Some(checkpoint) = progress.archive.as_ref() {
        let root = normalize_root(&files.project.root()?);
        let Some(summary) = AtlasStore::new(files, &root)
            .archive_summary(&checkpoint.run_id)
            .map_err(archive::error)?
        else {
            return Ok(None);
        };
        if summary.project_id != project_id
            || summary.root != root
            || summary.config_hash != progress.config_hash
            || summary.generation < checkpoint.generation
            || summary.progress.completed < progress.cursor
        {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "归档提交与任务来源不一致",
            ));
        }
        // Immutable manifest is authoritative if a later preview/progress write failed.
        progress.cursor = summary.progress.completed;
        progress.total = summary.progress.total;
        progress.listing_hash = summary.progress.listing_hash.clone();
        progress.snapshot_id = summary.snapshot_id.clone();
        progress.archive = Some((&summary).into());
    } else {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "旧版分析断点缺少完整输入账本，请启动一次新的分析；已有缓存与阅读记录仍保留。",
        ));
    }
    if progress.listing_hash.is_empty() || progress.cursor == 0 || progress.cursor >= progress.total
    {
        return Ok(None);
    }
    Ok(Some(progress))
}

pub(super) fn resume_notice(task: Option<&AnalysisTask>) -> Option<Value> {
    let task = task?;
    if task.mode.as_deref() != Some("full")
        || task.status == "completed"
        || task.status == "running"
    {
        return None;
    }
    let result = task.result.as_ref()?;
    if result.completed == 0 || result.completed >= result.total {
        return None;
    }
    Some(json!({"completed":result.completed,"total":result.total,
        "unread":result.total - result.completed,"reason":task.reason}))
}

fn save_progress(files: &HostFiles<'_>, progress: Option<&AnalysisProgress>) -> Result<()> {
    small_record::write(
        files,
        PROGRESS_PATH,
        progress,
        MAX_PROGRESS_BYTES,
        valid_progress,
    )
}

/// Conservative cross-batch static calls: only fully parsed function bodies and uniquely
/// resolved same-package paths. Never infer dynamic method dispatch or ambiguous aliases.
/// This supplies genuine candidate edges to the Upstream/Downstream UI without a full
/// reparse of the project in one Wasm invocation.
pub(super) fn stitch_cross_batch_calls(graph: &mut Graph, fresh_ids: &BTreeSet<String>) {
    use syn::visit::Visit;
    struct Calls(Vec<Vec<String>>);
    impl<'ast> Visit<'ast> for Calls {
        fn visit_expr_call(&mut self, expr: &'ast syn::ExprCall) {
            if let syn::Expr::Path(path) = &*expr.func
                && path.qself.is_none()
                && self.0.len() < 128
            {
                let segments: Vec<_> = path
                    .path
                    .segments
                    .iter()
                    .map(|seg| seg.ident.to_string())
                    .collect();
                if !segments.is_empty() {
                    self.0.push(segments);
                }
            }
            syn::visit::visit_expr_call(self, expr);
        }
    }
    // Qualified paths are the analyzer's own semantic identities. Only unique matches
    // in the same package can form candidate calls; suffix-only guessing is forbidden.
    let mut by_name = BTreeMap::<(String, String), Vec<usize>>::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        if matches!(node.kind.as_str(), "function" | "method") && !node.external {
            by_name
                .entry((node.package_id.clone(), node.qualified_name.clone()))
                .or_default()
                .push(index);
        }
    }
    let existing: BTreeSet<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls")
        .map(|edge| (edge.from.clone(), edge.to.clone()))
        .collect();
    let mut created = BTreeSet::new();
    let fresh_names: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            fresh_ids.contains(&node.id)
                && node.name.len() >= 5
                && matches!(node.kind.as_str(), "function" | "method")
        })
        .map(|node| node.name.as_str())
        .collect();
    let mut callers = fresh_ids.clone();
    // 新批次才发现被调函数时，补查前面批次的静态调用者；先用标识符
    // 命中做极低成本筛选，最多再解析 128 个旧函数，避免大仓库单次超 fuel。
    let mut backfilled = 0usize;
    for node in &graph.nodes {
        if callers.contains(&node.id) || !matches!(node.kind.as_str(), "function" | "method") {
            continue;
        }
        let Some(anchor) = &node.source else {
            continue;
        };
        if !anchor
            .excerpt
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|token| fresh_names.contains(token))
        {
            continue;
        }
        if backfilled >= 128 {
            graph.coverage.limitations.push(
                "cross-batch-backfill-limit: skipped some older callers; focused analysis may discover more".into());
            break;
        }
        callers.insert(node.id.clone());
        backfilled += 1;
    }
    for caller in graph.nodes.iter().filter(|node| {
        callers.contains(&node.id) && matches!(node.kind.as_str(), "function" | "method")
    }) {
        let Some(anchor) = caller.source.as_ref() else {
            continue;
        };
        if !anchor.path.ends_with(".rs") || anchor.excerpt.len() > 2048 || anchor.excerpt.is_empty()
        {
            continue;
        }
        let mut calls = Calls(Vec::new());
        if caller.kind == "method" {
            let Ok(item) = analysis::parse_rust_item::<syn::ImplItemFn>(&anchor.excerpt) else {
                continue;
            };
            calls.visit_block(&item.block);
        } else {
            let Ok(item) = analysis::parse_rust_item::<syn::ItemFn>(&anchor.excerpt) else {
                continue;
            };
            calls.visit_block(&item.block);
        }
        let prefix = caller
            .qualified_name
            .rsplit_once("::")
            .map_or("", |(prefix, _)| prefix);
        let package_name = &anchor.package.name;
        for segments in calls.0 {
            if segments
                .iter()
                .any(|seg| seg.contains('<') || seg.contains('>'))
            {
                continue;
            }
            let target_name = match segments.first().map(String::as_str) {
                Some("crate") if segments.len() > 1 && !package_name.is_empty() => format!(
                    "{}::{}",
                    package_name.replace('-', "_"),
                    segments[1..].join("::")
                ),
                Some("self") if segments.len() > 1 => {
                    format!("{prefix}::{}", segments[1..].join("::"))
                }
                Some("super") if segments.len() > 1 => {
                    let parent = prefix.rsplit_once("::").map_or("", |(p, _)| p);
                    format!("{parent}::{}", segments[1..].join("::"))
                }
                _ => format!("{prefix}::{}", segments.join("::")),
            };
            let Some(indices) = by_name.get(&(caller.package_id.clone(), target_name)) else {
                continue;
            };
            if indices.len() != 1 {
                continue;
            }
            let target = &graph.nodes[indices[0]];
            if target.id == caller.id
                || target.source.as_ref().is_none_or(|a| a.path == anchor.path)
            {
                continue;
            }
            let pair = (caller.id.clone(), target.id.clone());
            if existing.contains(&pair) || !created.insert(pair.clone()) {
                continue;
            }
            graph.edges.push(GraphEdge {
                id: stable_id(
                    "edge",
                    &format!("incremental-static-call:{}:{}", pair.0, pair.1),
                ),
                from: pair.0,
                to: pair.1,
                kind: "calls".into(),
                confidence: "candidate".into(),
                evidence: "跨批静态调用候选：依据完整函数源码和唯一项目符号路径，不含动态分派"
                    .into(),
                source: Some(anchor.clone()),
                conditions: vec!["cross-batch-static".into()],
            });
        }
    }
}

// 流式统计 compact JSON 字节数，不分配完整 JSON 中间字符串。
fn bounded_json_len<T: Serialize + ?Sized>(value: &T) -> usize {
    scope_json_bytes(value)
}

fn truncate_bytes(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut at = max;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
}

/// 全项目既要扫完所有文件，也不能让巨型函数/关系图直接把 Wasm 顶至 256 MiB。
/// 结构证据（项目/包/目标/模块/文件）始终保留；函数和详细关系在明确点开时按需读取。
fn compact_full_graph(graph: &mut Graph) -> Result<()> {
    if bounded_json_len(graph) <= FULL_STAGING_COMPACT_AT {
        return Ok(());
    }
    // 先去掉关系上重复携带的整份源码锚点，而不是丢掉确定的关系本身。
    for edge in &mut graph.edges {
        edge.source = None;
        truncate_bytes(&mut edge.evidence, 160);
    }
    for node in &mut graph.nodes {
        if let Some(source) = node.source.as_mut() {
            truncate_bytes(&mut source.excerpt, 256);
        }
        truncate_bytes(&mut node.documentation, 256);
        truncate_bytes(&mut node.summary, 192);
    }
    if bounded_json_len(graph) > FULL_STAGING_COMPACT_AT {
        // 保留所有物理文件和模块关系，函数内部细节交给按需解析。
        graph.nodes.retain(|node| {
            matches!(
                node.kind.as_str(),
                "project" | "package" | "target" | "module" | "file" | "configuration"
            )
        });
        let ids: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.as_str()).collect();
        graph
            .edges
            .retain(|edge| ids.contains(edge.from.as_str()) && ids.contains(edge.to.as_str()));
        graph.coverage.limitations.push(
            "full-scan-memory-summary: Wasm 256 MiB 保护，保留项目/包/模块/文件结构；函数与调用细节请按需展开".into(),
        );
    } else {
        graph.coverage.limitations.push(
            "full-scan-memory-compact: Wasm 256 MiB 保护，缩短了已索引函数摘录和关系来源；需要完整源码请按需展开".into(),
        );
    }
    if bounded_json_len(graph) > FULL_STAGING_MAX_BYTES {
        return Err(BridgeError::new(
            "ANALYSIS_MEMORY_BUDGET",
            "全项目结构图已达到 Wasm 安全内存预算；已保留上一批断点。可分目录继续阅读，无需重扫已保存文件。",
        ));
    }
    Ok(())
}

fn source_parse_error(message: &str) -> bool {
    [
        "rust-parse:",
        "cargo-parse:",
        "script-parse:",
        "package-parse:",
        "script-config-parse:",
        "markup-parse:",
        "style-parse:",
        "web-parse:",
        "java-parse:",
        "java-config-parse:",
        "kotlin-parse:",
        "groovy-parse:",
        "python-parse:",
        "go-parse:",
        "php-parse:",
        "csharp-parse:",
        "native-parse:",
        "c-parse:",
        "cpp-parse:",
        "dart-parse:",
        "swift-parse:",
        "elixir-parse:",
        "haskell-parse:",
        "scala-parse:",
        "ruby-parse:",
        "odin-parse:",
        "zig-parse:",
        "objc-parse:",
        "polyglot-config-parse:",
        "python-config-parse:",
        "go-config-parse:",
        "php-config-parse:",
        "csharp-config-parse:",
        "native-config-parse:",
        "dart-config-parse:",
        "swift-config-parse:",
        "elixir-config-parse:",
        "haskell-config-parse:",
        "scala-config-parse:",
        "ruby-config-parse:",
        "odin-config-parse:",
        "zig-config-parse:",
        "objc-config-parse:",
    ]
    .iter()
    .any(|prefix| message.starts_with(prefix))
}

// A smaller saved quota can also be the effective per-batch limit. Keep those
// failures distinct from the independent resident safety window.
fn saved_budget_evidence(
    config: &AnalysisConfig,
    evidence: &[BudgetExceeded],
) -> Vec<BudgetExceeded> {
    evidence
        .iter()
        .filter(|entry| {
            let saved = match entry.code.as_str() {
                "maxFiles" => config.max_files,
                "maxFileBytes" => config.max_file_bytes,
                "maxTotalBytes" => config.max_total_bytes,
                "maxNodes" => config.max_nodes,
                "maxEdges" => config.max_edges,
                "maxNodeBytes" => config.max_node_bytes,
                "maxEdgeBytes" => config.max_edge_bytes,
                "maxGraphBytes" => config.max_graph_bytes,
                _ => return false,
            };
            entry.limit == saved && entry.observed > entry.limit
        })
        .cloned()
        .collect()
}

// Display compaction does not consume the archive's cumulative budget.
// Clear its text diagnostics with the structured evidence so old-cache readers cannot revive them.
fn clear_preview_budget_diagnostics(coverage: &mut Coverage) {
    coverage.budget_exceeded.clear();
    for messages in [&mut coverage.limitations, &mut coverage.errors] {
        messages.retain(|line| {
            ![
                "node-limit:",
                "edge-limit:",
                "graph-byte-limit:",
                "graph-json-limit:",
            ]
            .iter()
            .any(|prefix| line.starts_with(prefix))
        });
    }
}

fn working_preview(previous: Option<Graph>, part: Graph, progress: &AnalysisProgress) -> Graph {
    let historical_errors = previous
        .as_ref()
        .map(|graph| graph.coverage.errors.clone())
        .unwrap_or_default();
    let historical_limits = previous
        .as_ref()
        .map(|graph| graph.coverage.limitations.clone())
        .unwrap_or_default();
    let fallback = part.clone();
    let mut graph = add_fragment(
        previous,
        part,
        progress.cursor,
        progress.total,
        &progress.listing_hash,
    )
    .unwrap_or(fallback);
    graph.coverage.errors.extend(historical_errors);
    graph.coverage.errors.sort();
    graph.coverage.errors.dedup();
    graph.coverage.errors.truncate(256);
    graph.coverage.limitations.extend(historical_limits);
    graph.coverage.limitations.sort();
    graph.coverage.limitations.dedup();
    graph
        .coverage
        .limitations
        .retain(|line| !line.starts_with("incremental-source-batches:"));
    graph.coverage.limitations.push(format!(
        "incremental-source-batches: 已归档 {} / {} 个发现目标；当前地图只保留有界工作集",
        progress.cursor, progress.total
    ));
    graph.coverage.limitations.truncate(256);
    // These limits bound the displayed projection, not the committed archive.
    clear_preview_budget_diagnostics(&mut graph.coverage);
    graph.coverage.files_analyzed = graph
        .nodes
        .iter()
        .filter(|node| node.kind == "file" && !node.external)
        .filter_map(|node| node.source.as_ref().map(|source| source.path.as_str()))
        .collect::<BTreeSet<_>>()
        .len();
    graph.coverage.truncated = true;
    graph
        .coverage
        .limitations
        .retain(|line| !line.starts_with("archive-working-set:"));
    graph.coverage.limitations.push(
        "archive-working-set: 当前地图是有界工作预览；已提交批次完整保存在分片归档中，文件详情按需加载；cross-batch 跨分片关系未声称完整。".into());
    graph
}

fn preserve_archive_diagnostics(
    graph: &mut Graph,
    summary: &crate::store::archive::ArchiveSummary,
) {
    graph.coverage.errors.extend(summary.errors.iter().cloned());
    graph.coverage.errors.sort();
    graph.coverage.errors.dedup();
    graph.coverage.errors.truncate(256);
    if summary.error_count > 0 && graph.coverage.errors.is_empty() {
        graph.coverage.errors.push(format!(
            "archive-errors: {} source diagnostics are retained in the archive",
            summary.error_count
        ));
    }
    let _ = analysis::enforce_graph_budget(graph);
    clear_preview_budget_diagnostics(&mut graph.coverage);
}

fn add_fragment(
    previous: Option<Graph>,
    mut piece: Graph,
    next_cursor: usize,
    total: usize,
    listing: &str,
) -> Result<Graph> {
    // 清单只识别路径变更。把每批真实源码快照滚动纳入标识，防止同路径改内容后复用旧快照。
    let snapshot_id = stable_id(
        "atlas-batch-snapshot",
        &format!(
            "{listing}\0{next_cursor}\0{total}\0{}\0{}",
            previous
                .as_ref()
                .map(|graph| graph.snapshot_id.as_str())
                .unwrap_or_default(),
            piece.snapshot_id,
        ),
    );
    let fresh_ids = if let Some(previous) = previous.as_ref() {
        let old: BTreeSet<_> = previous.nodes.iter().map(|node| node.id.as_str()).collect();
        piece
            .nodes
            .iter()
            .filter(|node| !old.contains(node.id.as_str()))
            .map(|node| node.id.clone())
            .collect()
    } else {
        piece.nodes.iter().map(|node| node.id.clone()).collect()
    };
    if let Some(previous) = previous {
        if previous.project.id != piece.project.id || previous.project.root != piece.project.root {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "批次的项目来源不一致",
            ));
        }
        let mut nodes: BTreeSet<_> = piece.nodes.iter().map(|n| n.id.clone()).collect();
        for item in previous.nodes {
            if nodes.insert(item.id.clone()) {
                piece.nodes.push(item);
            }
        }
        let mut edges: BTreeSet<_> = piece.edges.iter().map(|e| e.id.clone()).collect();
        for item in previous.edges {
            if edges.insert(item.id.clone()) {
                piece.edges.push(item);
            }
        }
        let mut packages: BTreeSet<_> = piece.packages.iter().map(|p| p.id.clone()).collect();
        for item in previous.packages {
            if packages.insert(item.id.clone()) {
                piece.packages.push(item);
            }
        }
        piece.coverage.files_discovered = piece
            .coverage
            .files_discovered
            .max(previous.coverage.files_discovered);
        piece.coverage.truncated |= previous.coverage.truncated;
        piece.coverage.errors.extend(previous.coverage.errors);
        piece
            .coverage
            .limitations
            .extend(previous.coverage.limitations);
        for exceeded in previous.coverage.budget_exceeded {
            piece.coverage.record_budget(
                &exceeded.code,
                exceeded.limit,
                exceeded.observed,
                &exceeded.unit,
            );
        }
    }
    piece.project.language = language::project_language(
        piece
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .map(|source| source.path.as_str()),
    )
    .into();
    // 模块入口会在每批重读，覆盖数只统计唯一物理源码文件。
    let unique_files: BTreeSet<_> = piece
        .nodes
        .iter()
        .filter(|node| node.kind == "file" && !node.external)
        .filter_map(|node| node.source.as_ref().map(|a| a.path.as_str()))
        .collect();
    piece.coverage.files_analyzed = unique_files.len();
    piece.coverage.truncated = true;
    piece
        .coverage
        .limitations
        .retain(|line| !line.starts_with("incremental-source-batches:"));
    piece.coverage.limitations.push(format!(
        "incremental-source-batches: analyzed {next_cursor}/{total} source files; cross-batch calls are conservative static candidates, unresolved calls remain unknown"
    ));
    piece.coverage.errors.sort();
    piece.coverage.errors.dedup();
    piece.coverage.limitations.sort();
    piece.coverage.limitations.dedup();
    piece.nodes.sort_by(|a, b| a.id.cmp(&b.id));
    piece.edges.sort_by(|a, b| a.id.cmp(&b.id));
    piece.packages.sort_by(|a, b| a.id.cmp(&b.id));
    stitch_cross_batch_calls(&mut piece, &fresh_ids);
    compact_full_graph(&mut piece)?;
    piece.snapshot_id = snapshot_id;
    for node in &mut piece.nodes {
        if let Some(source) = &mut node.source {
            source.snapshot_id.clone_from(&piece.snapshot_id);
        }
    }
    for edge in &mut piece.edges {
        if let Some(source) = &mut edge.source {
            source.snapshot_id.clone_from(&piece.snapshot_id);
        }
    }
    analysis::enforce_graph_budget(&mut piece)
        .map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
    Ok(piece)
}

/// 目录任务的终态仍保留实际纳入数；游标或尝试次数不能冒充已完成源码。
pub(super) fn scope_state(session: &Session) -> Option<Value> {
    let task = session.analysis_task.as_ref()?;
    if session.analysis_mode != "scope" || task.mode.as_deref() != Some("scope") {
        return None;
    }
    let scope = task.scope.as_ref()?;
    let result = task.result.as_ref()?;
    Some(json!({
        "path":scope.path,"kind":scope.kind,"taskId":task.id,
        "completed":result.completed,"attempted":result.attempted,"total":result.total,
        "retainedFiles":result.retained_files,"hasMore":result.unread > 0 || task.reason.as_deref() == Some("listing-limit"),
        "reason":task.reason,"budgetExceeded":result.budget_exceeded
    }))
}

#[derive(Default)]
struct ScopeByteCounter(usize);
impl std::io::Write for ScopeByteCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn scope_json_bytes<T: Serialize + ?Sized>(value: &T) -> usize {
    let mut writer = ScopeByteCounter::default();
    if serde_json::to_writer(&mut writer, value).is_err() {
        usize::MAX
    } else {
        writer.0
    }
}
#[derive(Clone, Copy)]
struct ScopeUsage {
    nodes: usize,
    edges: usize,
    node_bytes: usize,
    edge_bytes: usize,
    graph_bytes: usize,
}
impl ScopeUsage {
    fn measure(graph: &Graph) -> Self {
        Self {
            nodes: graph.nodes.len(),
            edges: graph.edges.len(),
            node_bytes: scope_json_bytes(&graph.nodes),
            edge_bytes: scope_json_bytes(&graph.edges),
            graph_bytes: scope_json_bytes(graph),
        }
    }
    fn value(self, input: Value, project_id: &str, snapshot_id: &str) -> Value {
        let mut values = input;
        for (key, value) in [
            ("maxNodes", self.nodes),
            ("maxEdges", self.edges),
            ("maxNodeBytes", self.node_bytes),
            ("maxEdgeBytes", self.edge_bytes),
            ("maxGraphBytes", self.graph_bytes),
        ] {
            values[key] = json!(value);
        }
        json!({"projectId":project_id,"snapshotId":snapshot_id,"values":values})
    }
}

struct ScopeDeltaBase {
    snapshot_id: String,
    nodes: BTreeSet<String>,
    edges: BTreeSet<String>,
}
impl ScopeDeltaBase {
    fn from_graph(graph: Option<&Graph>) -> Self {
        Self {
            snapshot_id: graph.map(|g| g.snapshot_id.clone()).unwrap_or_default(),
            nodes: graph
                .map(|g| g.nodes.iter().map(|n| n.id.clone()).collect())
                .unwrap_or_default(),
            edges: graph
                .map(|g| g.edges.iter().map(|e| e.id.clone()).collect())
                .unwrap_or_default(),
        }
    }
    fn delta(
        &self,
        graph: &Graph,
        touched_nodes: &BTreeSet<String>,
        touched_edges: &BTreeSet<String>,
    ) -> Value {
        let nodes: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.as_str()).collect();
        let edges: BTreeSet<_> = graph.edges.iter().map(|edge| edge.id.as_str()).collect();
        let upsert_nodes: Vec<_> = graph
            .nodes
            .iter()
            .filter(|node| !self.nodes.contains(&node.id) || touched_nodes.contains(&node.id))
            .collect();
        let upsert_edges: Vec<_> = graph
            .edges
            .iter()
            .filter(|edge| !self.edges.contains(&edge.id) || touched_edges.contains(&edge.id))
            .collect();
        let remove_nodes: Vec<_> = self
            .nodes
            .iter()
            .filter(|id| !nodes.contains(id.as_str()))
            .collect();
        let remove_edges: Vec<_> = self
            .edges
            .iter()
            .filter(|id| !edges.contains(id.as_str()))
            .collect();
        json!({
            "baseSnapshotId":self.snapshot_id,"snapshotId":graph.snapshot_id,
            "schemaVersion":graph.schema_version,"project":graph.project,"config":graph.config,
            "packages":graph.packages,"coverage":graph.coverage,
            "upsertNodes":upsert_nodes,"upsertEdges":upsert_edges,
            "removeNodeIds":remove_nodes,"removeEdgeIds":remove_edges
        })
    }
}

impl AtlasBridge {
    /// 小回执与进度补丁不复制工作区或已展示的整张图。
    pub(super) fn analysis_ack(&self, session: &Session) -> Value {
        let counts = session.staging_graph.as_ref().or(session.graph.as_ref());
        let scope_result = session
            .analysis_task
            .as_ref()
            .and_then(|task| task.result.as_ref());
        json!({
            "projectId":session.workspace.config.project_id,
            "projectRoot":session.root,
            "status":session.status,
            "analysisMode":session.analysis_mode,
            "analysisTask":session.analysis_task,
            "analysisResume":resume_notice(session.analysis_task.as_ref()),
            "analysisProgress":session.progress.as_ref().map(|progress| json!({
                "phase":if progress.cursor == 0 {"preparing"} else {"analyzing"},
                "completed":scope_result.map_or(progress.cursor, |result| result.completed),
                "attempted":scope_result.map_or(progress.cursor, |result| result.attempted),
                "total":progress.total,
                "batchSize":progress.batch_size(),
                "relationPages":progress.relation_pages(),
                "resumable":progress.scope.is_none()
            })),
            "analysisUsage":session.demand.analysis_usage.as_ref().filter(|_| session.analysis_mode == "scope"),
            "analysisArchive":archive::payload(session).map(|mut value| {
                if let Some(object) = value.as_object_mut() { object.remove("errors"); }
                value
            }),
            "analysisCounts":counts.map(|graph| json!({
                "nodes":graph.nodes.len(),"edges":graph.edges.len(),
                "filesAnalyzed":graph.coverage.files_analyzed,
                "filesDiscovered":graph.coverage.files_discovered
            }))
        })
    }

    /// 被拒绝的候选不推进归档；缩小下一批后归还本次调用的 CPU 配额。
    fn defer_analysis_batch(
        &self,
        session: &mut Session,
        mut progress: AnalysisProgress,
        batch_limit: usize,
        attempted: usize,
    ) -> Result<()> {
        progress.batch_rejected(batch_limit);
        let task = session.analysis_task.as_mut().ok_or_else(|| {
            BridgeError::new("ANALYSIS_TASK_NOT_FOUND", "缩批重试缺少当前分析任务")
        })?;
        if let Some(result) = task.result.as_mut() {
            result.total = progress.total;
            result.attempted = attempted.max(result.completed).min(result.total);
            result.unread = result.total.saturating_sub(result.completed);
        }
        let timer = analysis_timer(&task.id);
        progress.task = Some(task.clone());
        session.progress = Some(progress);
        let mut update = self.analysis_ack(session);
        update["warnings"] = json!(session.warnings);
        self.post(None, "analysis-progress", update)?;
        host::schedule(&timer, 250)?;
        Ok(())
    }

    fn defer_relation_split(
        &self,
        session: &mut Session,
        mut progress: AnalysisProgress,
        input: &ProjectInput,
        targets: &[String],
        attempted: usize,
    ) -> Result<()> {
        if progress.relation_run.is_none() {
            progress.relation_run = Some(relation_batches::RelationRun::new(input, targets));
            progress.batch_limit = Some(INITIAL_BATCH_FILES);
            progress.successful_batches = 0;
        }
        let run = progress.relation_run.as_mut().expect("relation run");
        run.validate(input, targets)?;
        run.split()?;
        self.defer_relation_page(session, progress, attempted)
    }

    fn defer_relation_page(
        &self,
        session: &mut Session,
        mut progress: AnalysisProgress,
        attempted: usize,
    ) -> Result<()> {
        let run = progress
            .relation_run
            .as_ref()
            .expect("active relation pages");
        let message = format!(
            "正在分片处理单文件关系：已暂存 {} 片，待处理 {} 片；完成全部分片后计入已完成文件。",
            run.saved_pages,
            run.pending_pages()
        );
        let task = session
            .analysis_task
            .as_mut()
            .ok_or_else(|| BridgeError::new("ANALYSIS_TASK_NOT_FOUND", "关系分片缺少当前任务"))?;
        if let Some(result) = task.result.as_mut() {
            result.total = progress.total;
            result.attempted = attempted.max(result.completed).min(result.total);
            result.unread = result.total.saturating_sub(result.completed);
        }
        let timer = analysis_timer(&task.id);
        progress.task = Some(task.clone());
        session.progress = Some(progress);
        let mut update = self.analysis_ack(session);
        update["message"] = json!(message);
        self.post(None, "analysis-progress", update)?;
        host::schedule(&timer, 250)?;
        Ok(())
    }

    /// 显式继续以前的归档任务；按小页核验来源，绝不在 ready 中自动恢复。
    pub(super) fn resume_bounded_refresh(
        &mut self,
        session: &mut Session,
        project: &Project,
        request_id: &str,
    ) -> Result<Value> {
        if request_id.is_empty() || request_id.len() > 200 {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "继续分析缺少有效请求标识",
            ));
        }
        if session
            .analysis_task
            .as_ref()
            .is_some_and(|t| t.status == "running")
        {
            return Err(BridgeError::new(
                "ANALYSIS_BUSY",
                "已有分析任务运行，请先停止",
            ));
        }
        validate_analysis_config(&session.workspace.config.analysis)?;
        let files = HostFiles { project };
        let mut progress = resumable_checkpoint(
            &files,
            &session.workspace.config.project_id,
            &session.workspace.config.analysis,
        )?
        .ok_or_else(|| {
            BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "当前没有可继续的全项目断点，或分析配置已经变化；请选择重新分析",
            )
        })?;
        if let Some(checkpoint) = progress.archive.as_ref() {
            let summary = AtlasStore::new(&files, &session.root)
                .archive_summary(&checkpoint.run_id)
                .map_err(archive::error)?
                .ok_or_else(|| BridgeError::new("ANALYSIS_CHECKPOINT", "归档清单已丢失"))?;
            let task = AnalysisTask {
                id: stable_id(
                    "atlas-analysis-task",
                    &format!("{}:{request_id}", progress.project_id),
                ),
                request_id: request_id.into(),
                status: "running".into(),
                mode: Some("full".into()),
                scope: None,
                reason: None,
                result: Some(ScopeResult {
                    completed: progress.cursor,
                    attempted: progress.cursor,
                    total: progress.total,
                    retained_files: summary.progress.retained,
                    unread: progress.total.saturating_sub(progress.cursor),
                    budget_exceeded: Vec::new(),
                }),
            };
            progress.task = Some(task.clone());
            save_progress(&files, Some(&progress))?;
            save_task(&files, &progress.project_id, &task)?;
            host::schedule(&analysis_timer(&task.id), 250)?;
            session.archive = Some(archive::State {
                summary,
                limits: (&session.workspace.config.analysis).into(),
                task_id: task.id.clone(),
                loaded_for_reading: false,
                validating: true,
                validation_cursor: None,
                file_page: None,
            });
            session.analysis_task = Some(task);
            session.scope_analysis = None;
            session.analysis_mode = "full".into();
            session.progress = Some(progress);
            session.staging_graph = None;
            session.status = "loading".into();
            session.dirty = false;
            return Ok(self.analysis_ack(session));
        }
        Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "旧版分析断点缺少完整输入账本，请启动一次新的分析；已有缓存与阅读记录仍保留。",
        ))
    }

    /// 全量任务只由显式请求开始；所有项目先小回执，再由定时器解析首批。
    pub(super) fn begin_bounded_refresh(
        &mut self,
        session: &mut Session,
        project: &Project,
        request_id: &str,
    ) -> Result<Value> {
        if request_id.is_empty() || request_id.len() > 200 {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "分析任务缺少有效请求标识",
            ));
        }
        if let Some(task) = &session.analysis_task
            && task.status == "running"
            && session.progress.is_some()
        {
            if task.request_id == request_id {
                return Ok(self.analysis_ack(session));
            }
            return Err(BridgeError::new(
                "ANALYSIS_BUSY",
                "已有分析任务运行，请先停止当前任务",
            ));
        }
        validate_analysis_config(&session.workspace.config.analysis)?;
        let task = AnalysisTask {
            id: stable_id(
                "atlas-analysis-task",
                &format!("{}:{request_id}", session.workspace.config.project_id),
            ),
            request_id: request_id.into(),
            status: "running".into(),
            mode: Some("full".into()),
            scope: None,
            reason: None,
            result: Some(ScopeResult::default()),
        };
        let progress = AnalysisProgress {
            project_id: session.workspace.config.project_id.clone(),
            config_hash: config_hash(&session.workspace.config.analysis),
            listing_hash: String::new(),
            snapshot_id: String::new(),
            cursor: 0,
            total: 0,
            scope: None,
            batch_limit: None,
            successful_batches: 0,
            relation_run: None,
            task: Some(task.clone()),
            archive: Some(archive::Checkpoint {
                run_id: task.id.clone(),
                generation: 0,
                snapshot_id: String::new(),
            }),
        };
        let files = HostFiles { project };
        save_progress(&files, Some(&progress))?;
        save_task(&files, &progress.project_id, &task)?;
        // 任务 ID 隔离迟到定时器；旧任务的事件不能推进新任务。
        host::schedule(&analysis_timer(&task.id), 250)?;
        session.archive = None;
        session.analysis_task = Some(task);
        session.scope_analysis = None;
        session.analysis_mode = "full".into();
        session.progress = Some(progress);
        session.staging_graph = None;
        session.status = "loading".into();
        session.dirty = true;
        Ok(self.analysis_ack(session))
    }

    pub(super) fn cancel_bounded_refresh(
        &mut self,
        session: &mut Session,
        project: &Project,
        task_id: &str,
    ) -> Result<Value> {
        let Some(task) = &session.analysis_task else {
            return Err(BridgeError::new(
                "ANALYSIS_TASK_NOT_FOUND",
                "当前没有分析任务",
            ));
        };
        if task.id != task_id {
            return Err(BridgeError::new(
                "STALE_ANALYSIS_TASK",
                "分析任务已变化，未停止新的任务",
            ));
        }
        if task.status == "cancelled" {
            return Ok(self.analysis_ack(session));
        }
        if task.status != "running" {
            return Err(BridgeError::new(
                "ANALYSIS_TASK_FINISHED",
                "该分析任务已经结束",
            ));
        }
        if task.mode.as_deref() == Some("scope") {
            self.finish_bounded_scope(session, project, "cancelled", Some("user-cancelled"), None)?;
            return Ok(self.analysis_ack(session));
        }
        host::cancel_schedule(&analysis_timer(&task.id));
        let resumable = session.progress.as_ref().map(|p| (p.cursor, p.total));
        let task = session.analysis_task.as_mut().expect("checked task");
        task.status = "cancelled".into();
        task.reason = Some("user-cancelled".into());
        if let Some((cursor, total)) = resumable {
            task.result = Some(ScopeResult {
                completed: cursor,
                attempted: cursor,
                total,
                retained_files: session
                    .staging_graph
                    .as_ref()
                    .map_or(0, |g| g.coverage.files_analyzed),
                unread: total.saturating_sub(cursor),
                budget_exceeded: vec![],
            });
        }
        session.progress = None;
        session.staging_graph = None;
        session.analysis_mode = "on-demand".into();
        session.dirty = false;
        session.status = if session.graph.is_some() {
            "paused"
        } else {
            "empty"
        }
        .into();
        // 保留阶段图及游标供未来显式恢复；终态单独保存，重载不能复活任务。
        if let Err(error) = save_task(
            &HostFiles { project },
            &session.workspace.config.project_id,
            session.analysis_task.as_ref().expect("checked task"),
        ) {
            session
                .warnings
                .push(format!("停止分析状态未保存：{}", error.message));
        }
        let ack = self.analysis_ack(session);
        self.post(None, "analysis-progress", ack.clone())?;
        Ok(ack)
    }

    pub(super) fn mark_task_failed(
        &mut self,
        session: &mut Session,
        project: &Project,
        message: &str,
    ) -> Result<()> {
        if session
            .analysis_task
            .as_ref()
            .is_some_and(|task| task.mode.as_deref() == Some("scope") && task.status == "running")
        {
            return self.finish_bounded_scope(
                session,
                project,
                "failed",
                Some("failed"),
                Some(message),
            );
        }
        let Some(task) = session.analysis_task.as_mut() else {
            return Ok(());
        };
        if task.status != "running" {
            return Ok(());
        }
        host::cancel_schedule(&analysis_timer(&task.id));
        task.status = "failed".into();
        task.reason = Some("failed".into());
        if let Some(progress) = &session.progress {
            task.result = Some(ScopeResult {
                completed: progress.cursor,
                attempted: progress.cursor,
                total: progress.total,
                retained_files: session
                    .staging_graph
                    .as_ref()
                    .map_or(0, |g| g.coverage.files_analyzed),
                unread: progress.total.saturating_sub(progress.cursor),
                budget_exceeded: vec![],
            });
        }
        session.progress = None;
        session.staging_graph = None;
        session.analysis_mode = "on-demand".into();
        session.dirty = false;
        session.status = if session.graph.is_some() {
            "paused"
        } else {
            "error"
        }
        .into();
        session
            .warnings
            .push(format!("分析已停止，原图仍可阅读：{message}"));
        if let Err(error) = save_task(
            &HostFiles { project },
            &session.workspace.config.project_id,
            session.analysis_task.as_ref().expect("checked task"),
        ) {
            session
                .warnings
                .push(format!("分析失败状态未保存：{}", error.message));
        }
        let mut update = self.analysis_ack(session);
        update["message"] = Value::String(message.into());
        self.post(None, "analysis-progress", update)?;
        Ok(())
    }

    fn stop_full_limit(
        &mut self,
        session: &mut Session,
        project: &Project,
        reason: &str,
        exceeded: Vec<BudgetExceeded>,
        message: &str,
    ) -> Result<()> {
        if let Some(task) = session.analysis_task.as_mut() {
            host::cancel_schedule(&analysis_timer(&task.id));
            task.status = "cancelled".into();
            task.reason = Some(reason.into());
            if let Some(result) = task.result.as_mut() {
                result.budget_exceeded = exceeded;
            }
            if let Err(error) = save_task(
                &HostFiles { project },
                &session.workspace.config.project_id,
                task,
            ) {
                session
                    .warnings
                    .push(format!("任务终态暂未保存：{}", error.message));
            }
        }
        session.progress = None;
        session.staging_graph = None;
        session.status = "paused".into();
        session.warnings.push(message.into());
        let mut update = self.analysis_ack(session);
        update["message"] = json!(message);
        self.post(None, "analysis-progress", update)?;
        Ok(())
    }

    fn advance_archive_validation(
        &mut self,
        session: &mut Session,
        project: &Project,
    ) -> Result<bool> {
        let Some(active) = session
            .archive
            .as_ref()
            .filter(|archive| archive.validating)
        else {
            return Ok(false);
        };
        let files = HostFiles { project };
        let page = AtlasStore::new(&files, &session.root)
            .archive_inputs(
                &active.summary.run_id,
                active.validation_cursor.as_deref(),
                BATCH_FILES,
            )
            .map_err(archive::error)?;
        if let Some(page) = page.as_ref() {
            if page.generation != active.summary.generation {
                return Err(BridgeError::new(
                    "ANALYSIS_CHECKPOINT",
                    "归档核验期间提交代际发生变化",
                ));
            }
            archive::verify_inputs(
                project,
                &session.root,
                &session.workspace.config.analysis,
                &page.inputs,
            )?;
        }
        let active = session.archive.as_mut().expect("checked archive");
        active.validation_cursor = page.and_then(|page| page.next_cursor);
        active.validating = active.validation_cursor.is_some();
        let validating = active.validating;
        let mut update = self.analysis_ack(session);
        update["message"] = json!(if validating {
            "正在逐页核验已保存源码，未加载整张归档图。"
        } else {
            "已保存输入核验完成，将从已提交批次继续。"
        });
        self.post(None, "analysis-progress", update)?;
        host::schedule(
            &analysis_timer(&session.analysis_task.as_ref().expect("active task").id),
            250,
        )?;
        Ok(true)
    }

    pub(super) fn advance_bounded_refresh(
        &mut self,
        session: &mut Session,
        project: &Project,
    ) -> Result<()> {
        if session
            .analysis_task
            .as_ref()
            .is_some_and(|task| task.mode.as_deref() == Some("scope"))
        {
            return self.advance_bounded_scope(session, project);
        }
        let Some(mut progress) = session.progress.clone() else {
            return Ok(());
        };
        let Some(active) = &session.analysis_task else {
            return Ok(());
        };
        if active.status != "running"
            || progress
                .task
                .as_ref()
                .is_none_or(|task| task.id != active.id)
        {
            return Ok(());
        }
        if progress.config_hash != config_hash(&session.workspace.config.analysis) {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "分析配置已变化，不能继续旧任务",
            ));
        }
        if self.advance_archive_validation(session, project)? {
            return Ok(());
        }
        let task = host::begin_task("Atlas：分批归档项目源码", true);
        let partitioned_batch = progress.relation_run.is_some();
        let requested = progress.batch_size();
        let (part, warnings, page, archived) = {
            let (input, warnings, discovered, page) = collect_project(
                project,
                &session.root,
                &session.workspace.config,
                &task,
                progress.scope.as_ref(),
                Some((progress.cursor, requested)),
            )?;
            if !progress.listing_hash.is_empty() && progress.listing_hash != page.signature {
                return Err(BridgeError::new(
                    "ANALYSIS_CHECKPOINT",
                    "源码文件列表已变化；已提交归档保留，请重新分析",
                ));
            }
            if page.total == 0
                || progress.cursor >= page.total
                || page.next_cursor <= progress.cursor
            {
                return Err(BridgeError::new(
                    "ANALYSIS_EMPTY",
                    "本次扫描没有可分析的源码文件",
                ));
            }
            let selected_count = page.targets.len();
            progress.total = page.total;
            progress.listing_hash.clone_from(&page.signature);
            session.progress = Some(progress.clone());
            if let Some(run) = &progress.relation_run {
                run.validate(&input, &page.targets)?;
            }
            let analyzed = relation_batches::analyze(
                progress.relation_run.as_ref(),
                &input,
                &page.targets,
                false,
            );
            proc_macro2::extra::invalidate_current_thread_spans();
            let mut part = match analyzed {
                Ok(graph) => graph,
                Err(error)
                    if selected_count > 1
                        && (error.contains("budget") || error.contains("limit")) =>
                {
                    session.warnings = warnings;
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        selected_count.div_ceil(2),
                        page.next_cursor,
                    );
                }
                Err(error) => {
                    let evidence = budget_evidence(std::slice::from_ref(&error));
                    let saved =
                        saved_budget_evidence(&session.workspace.config.analysis, &evidence);
                    let user_limited = !saved.is_empty();
                    return self.stop_full_limit(
                        session,
                        project,
                        if user_limited {
                            "budget-limit"
                        } else {
                            "working-set-limit"
                        },
                        if user_limited { saved } else { evidence },
                        &format!("单个目标未完整分析，本批未提交且此前归档保留：{error}"),
                    );
                }
            };
            part.coverage.files_discovered = part.coverage.files_discovered.max(discovered);
            apply_budget_evidence(&mut part.coverage, &warnings);
            let input_limits: Vec<_> = budget_evidence(&warnings)
                .into_iter()
                .filter(|entry| entry.code != "maxFiles")
                .collect();
            let working_limited = warnings
                .iter()
                .any(|line| line.contains("batchMaxTotalBytes"))
                || part.coverage.budget_exceeded.iter().any(|entry| {
                    matches!(
                        entry.code.as_str(),
                        "maxNodes"
                            | "maxEdges"
                            | "maxNodeBytes"
                            | "maxEdgeBytes"
                            | "maxGraphBytes"
                            | "maxTotalBytes"
                    )
                })
                || part.coverage.limitations.iter().any(|line| {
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
                });
            let retained: BTreeSet<_> = part
                .nodes
                .iter()
                .filter(|node| node.kind == "file" && !node.external)
                .filter_map(|node| node.source.as_ref().map(|source| source.path.as_str()))
                .collect();
            let has_parse_error = part
                .coverage
                .errors
                .iter()
                .any(|line| source_parse_error(line));
            let retained_count = page
                .targets
                .iter()
                .filter(|path| retained.contains(path.as_str()))
                .count();
            let missing = !has_parse_error && retained_count != page.targets.len();
            if working_limited || !input_limits.is_empty() || missing {
                if selected_count > 1 {
                    session.warnings = warnings;
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        selected_count.div_ceil(2),
                        page.next_cursor,
                    );
                }
                if !input_limits.is_empty() {
                    return self.stop_full_limit(
                        session,
                        project,
                        "budget-limit",
                        input_limits,
                        "单个目标达到已保存的输入预算；此前已提交结果保留，未继续读取后续文件。",
                    );
                }
                if relation_batches::can_split(&part) {
                    return self.defer_relation_split(
                        session,
                        progress,
                        &input,
                        &page.targets,
                        page.next_cursor,
                    );
                }
                let saved = saved_budget_evidence(
                    &session.workspace.config.analysis,
                    &part.coverage.budget_exceeded,
                );
                if !saved.is_empty() {
                    return self.stop_full_limit(
                        session,
                        project,
                        "budget-limit",
                        saved,
                        "单个目标达到已保存的图预算，本批未提交；此前已归档结果仍可读取。",
                    );
                }
                return self.stop_full_limit(session, project, "working-set-limit", part.coverage.budget_exceeded.clone(),
                    "单个目标或其必要上下文超过本批工作集，累计归档容量尚未用尽；此前结果保留，可读取较小范围。");
            }
            let archive_progress = crate::store::archive::ArchiveProgress {
                completed: page.next_cursor,
                total: page.total,
                listing_hash: page.signature.clone(),
                retained: session
                    .archive
                    .as_ref()
                    .filter(|archive| {
                        session
                            .analysis_task
                            .as_ref()
                            .is_some_and(|task| task.id == archive.task_id)
                    })
                    .map_or(0, |archive| archive.summary.progress.retained)
                    + retained_count,
                // Optional neighbour coverage does not change the discovered target listing.
                // This flag must remain stable as later batches need fewer neighbours.
                discovery_limited: warnings.iter().any(|line| {
                    !line.starts_with("context-incomplete:") && truncation_warning(line)
                }),
            };
            let appended = if let Some(run) = progress.relation_run.as_mut() {
                relation_batches::stage(
                    session,
                    project,
                    &input,
                    &part,
                    &page.targets,
                    archive_progress,
                    run,
                )
            } else {
                archive::append(
                    session,
                    project,
                    &input,
                    &part,
                    &page.targets,
                    archive_progress,
                )
                .map(Some)
            };
            let archived = match appended {
                Ok(Some(archive)) => {
                    progress.relation_run = None;
                    archive
                }
                Ok(None) => return self.defer_relation_page(session, progress, page.next_cursor),
                Err(error)
                    if error.code == "WORKING_SET_LIMIT" && progress.relation_run.is_some() =>
                {
                    return self.defer_relation_split(
                        session,
                        progress,
                        &input,
                        &page.targets,
                        page.next_cursor,
                    );
                }
                Err(error) if error.code == "ARCHIVE_BUDGET" && selected_count > 1 => {
                    session.warnings = warnings;
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        selected_count.div_ceil(2),
                        page.next_cursor,
                    );
                }
                Err(error) if error.code == "ARCHIVE_BUDGET" => {
                    return self.stop_full_limit(
                        session,
                        project,
                        "budget-limit",
                        error.budget_exceeded,
                        &error.message,
                    );
                }
                Err(error) => return Err(error),
            };
            (part, warnings, page, archived)
        };
        // Archive manifest is the commit point. Later preview/checkpoint writes cannot roll it back.
        if !partitioned_batch {
            progress.batch_committed(
                page.targets.len(),
                page.total.saturating_sub(page.next_cursor),
                batch_schedule::BatchPressure::from_graph(&part),
            );
        }
        // A fragment is not a representative batch: retain the normal restart
        // size set when isolating this dense file instead of learning one file.

        progress.cursor = page.next_cursor;
        progress.total = page.total;
        progress.listing_hash = page.signature;
        progress
            .snapshot_id
            .clone_from(&archived.summary.snapshot_id);
        progress.archive = Some((&archived.summary).into());
        session.archive = Some(archived);
        session.warnings = warnings;
        let initial_preview = session.graph.is_none();
        let mut graph = working_preview(session.staging_graph.take(), part, &progress);
        preserve_archive_diagnostics(
            &mut graph,
            &session.archive.as_ref().expect("committed archive").summary,
        );
        let complete = progress.cursor == progress.total;
        if let Some(active) = session.analysis_task.as_mut() {
            active.result = Some(ScopeResult {
                completed: progress.cursor,
                attempted: progress.cursor,
                total: progress.total,
                retained_files: session
                    .archive
                    .as_ref()
                    .map_or(0, |archive| archive.summary.progress.retained),
                unread: progress.total.saturating_sub(progress.cursor),
                budget_exceeded: Vec::new(),
            });
            if complete {
                active.status = "completed".into();
            }
            progress.task = Some(active.clone());
        }
        session.progress = if complete {
            None
        } else {
            Some(progress.clone())
        };
        if complete {
            session.graph = Some(demand::attach_catalog(graph, session));
            session.staging_graph = None;
        } else {
            if session.graph.is_none() {
                session.graph = Some(graph.clone());
            }
            session.staging_graph = Some(graph);
        }
        session.dirty = false;
        session.status = if complete { "partial" } else { "loading" }.into();
        let files = HostFiles { project };
        let storage = AtlasStore::new(&files, &session.root);
        let pointer_saved = match archive::save_current(
            project,
            session.archive.as_ref().expect("committed archive"),
        ) {
            Ok(()) => true,
            Err(error) => {
                session
                    .warnings
                    .push(format!("归档已提交，当前索引待同步：{}", error.message));
                false
            }
        };
        let cached = if complete {
            storage.cache_graph(session.graph.as_ref().expect("working graph"))
        } else {
            storage.cache_staging_graph(session.staging_graph.as_ref().expect("working staging"))
        };
        if let Err(error) = cached {
            session
                .warnings
                .push(format!("归档已提交，工作预览缓存未保存：{error}"));
        }
        if let Err(error) =
            save_progress(&files, (!complete || !pointer_saved).then_some(&progress))
        {
            session
                .warnings
                .push(format!("归档已提交，进度记录待同步：{}", error.message));
        }
        if let Some(active) = session.analysis_task.as_ref()
            && let Err(error) = save_task(&files, &session.workspace.config.project_id, active)
        {
            session
                .warnings
                .push(format!("归档已提交，任务记录待同步：{}", error.message));
        }
        if complete {
            self.post(None, "state", self.state(session))?;
        } else {
            let mut update = self.analysis_ack(session);
            update["stagedPaths"] = json!(page.targets);
            if initial_preview {
                update["graph"] = json!(session.graph);
            }
            update["warnings"] = json!(session.warnings);
            self.post(None, "analysis-progress", update)?;
            host::schedule(
                &analysis_timer(&session.analysis_task.as_ref().expect("active task").id),
                250,
            )?;
        }
        Ok(())
    }

    pub(super) fn begin_bounded_scope(
        &mut self,
        session: &mut Session,
        project: &Project,
        request_id: &str,
        mut selection: AnalysisSelection,
    ) -> Result<Value> {
        if request_id.is_empty() || request_id.len() > 200 || selection.is_file() {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "目录任务需要有效请求与明确目录范围",
            ));
        }
        if !selection.path.is_empty() {
            selection.path = relative_path(&session.root, &selection.path)
                .ok_or_else(|| BridgeError::new("INVALID_PATH", "目录必须位于当前项目内"))?;
        }
        if selection.kind != "layer" {
            selection.kind = "directory".into();
        }
        if excluded(&selection.path, &session.workspace.config.analysis) {
            return Err(BridgeError::new(
                "INVALID_SCOPE",
                "所选目录被当前分析配置排除",
            ));
        }
        if let Some(active) = session
            .analysis_task
            .as_ref()
            .filter(|task| task.status == "running")
        {
            if active.request_id == request_id
                && active
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.path == selection.path)
            {
                return Ok(self.analysis_ack(session));
            }
            if active.mode.as_deref() == Some("scope")
                && active
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.path != selection.path)
            {
                self.finish_bounded_scope(
                    session,
                    project,
                    "cancelled",
                    Some("replaced"),
                    Some("已切换到另一个明确选择的目录；上一目录已提交的结果仍保留。"),
                )?;
            } else {
                return Err(BridgeError::new(
                    "ANALYSIS_BUSY",
                    "已有分析任务运行，请先停止当前任务",
                ));
            }
        }
        validate_analysis_config(&session.workspace.config.analysis)?;
        if selection.kind == "layer"
            && !session
                .demand
                .known_paths()
                .iter()
                .any(|path| is_source_path(path) && selection.contains_path(path))
        {
            // 根目录通常仅有 src 等子目录；“解析当前”应完成本层而不是报“无源码”。
            if let Some(graph) = session.graph.as_mut() {
                demand::mark_layer_complete(graph, &selection.path);
                let files = HostFiles { project };
                if let Err(error) = AtlasStore::new(&files, &session.root).cache_graph(graph) {
                    session.warnings.push(format!("当前层标记未缓存：{error}"));
                }
            }
            let mut state = self.state(session);
            state["message"] =
                json!("当前层没有直接源码文件；子目录已列出，可继续右键「解析当前」。");
            return Ok(state);
        }
        let task = AnalysisTask {
            id: stable_id(
                "atlas-scope-task",
                &format!(
                    "{}\0{}\0{}\0{request_id}",
                    session.workspace.config.project_id, session.root, selection.path
                ),
            ),
            request_id: request_id.into(),
            status: "running".into(),
            mode: Some("scope".into()),
            scope: Some(selection.clone()),
            reason: None,
            result: Some(ScopeResult::default()),
        };
        let progress = AnalysisProgress {
            project_id: session.workspace.config.project_id.clone(),
            config_hash: config_hash(&session.workspace.config.analysis),
            listing_hash: String::new(),
            snapshot_id: String::new(),
            cursor: 0,
            total: 0,
            scope: Some(selection),
            batch_limit: None,
            successful_batches: 0,
            relation_run: None,
            task: Some(task.clone()),
            archive: Some(archive::Checkpoint {
                run_id: task.id.clone(),
                generation: 0,
                snapshot_id: String::new(),
            }),
        };
        let files = HostFiles { project };
        if progress
            .scope
            .as_ref()
            .is_some_and(|scope| scope.kind == "layer")
            && !session
                .graph
                .as_ref()
                .is_some_and(|graph| graph.nodes.iter().any(|node| node.source.is_some()))
            && let Some(cached) = demand::reusable_cache(project, session)
        {
            session.graph = Some(demand::attach_catalog(cached, session));
        }
        save_progress(&files, Some(&progress))?;
        save_task(&files, &progress.project_id, &task)?;
        host::schedule(&analysis_timer(&task.id), 250)?;
        session.archive = None;
        session.analysis_task = Some(task);
        session.progress = Some(progress);
        session.scope_analysis = None;
        session.staging_graph = None;
        session.analysis_mode = "scope".into();
        session.status = "loading".into();
        session.dirty = false;
        Ok(self.analysis_ack(session))
    }

    fn finish_bounded_scope(
        &mut self,
        session: &mut Session,
        project: &Project,
        status: &str,
        reason: Option<&str>,
        message: Option<&str>,
    ) -> Result<()> {
        let Some(task) = session.analysis_task.as_mut() else {
            return Ok(());
        };
        host::cancel_schedule(&analysis_timer(&task.id));
        task.status = status.into();
        task.reason = reason.map(str::to_string);
        if let Some(result) = task.result.as_mut() {
            result.unread = result.total.saturating_sub(result.completed);
        }
        session.progress = None;
        session.staging_graph = None;
        session.scope_analysis = None;
        if status == "completed"
            && let Some(scope) = session
                .analysis_task
                .as_ref()
                .and_then(|task| task.scope.as_ref())
            && scope.kind == "layer"
            && let Some(graph) = session.graph.as_mut()
        {
            demand::mark_layer_complete(graph, &scope.path);
        }
        session.analysis_mode = "scope".into();
        session.dirty = false;
        session.status = if status == "completed" {
            "partial"
        } else {
            "paused"
        }
        .into();
        if let Some(message) = message {
            session.warnings.push(message.into());
        }
        let files = HostFiles { project };
        // 最终图与终态只交付一次；运行时不在每批复制/序列化整张累计图。
        if session
            .analysis_task
            .as_ref()
            .and_then(|task| task.result.as_ref())
            .is_some_and(|result| result.completed > 0)
            && let Some(graph) = session.graph.as_ref()
            && let Err(error) = AtlasStore::new(&files, &session.root).cache_graph(graph)
        {
            session
                .warnings
                .push(format!("目录结果缓存未保存：{error}"));
        }
        // Keep a run lookup checkpoint until the current pointer is durably recoverable.
        // A completed archive is still readable even when the last pointer write failed.
        let pointer_saved = session
            .archive
            .as_ref()
            .map(|archive| archive::save_current(project, archive))
            .transpose();
        match pointer_saved {
            Ok(_) => {
                if let Err(error) = save_progress(&files, None) {
                    session
                        .warnings
                        .push(format!("目录任务状态未保存：{}", error.message));
                }
            }
            Err(error) => session.warnings.push(format!(
                "归档已提交，保留恢复记录等待当前索引同步：{}",
                error.message
            )),
        }
        if let Err(error) = save_task(
            &files,
            &session.workspace.config.project_id,
            session.analysis_task.as_ref().expect("scope task"),
        ) {
            session
                .warnings
                .push(format!("目录任务终态未保存：{}", error.message));
        }
        self.post(None, "state", self.state(session))?;
        Ok(())
    }

    fn stop_scope_budget(
        &mut self,
        session: &mut Session,
        project: &Project,
        exceeded: Vec<BudgetExceeded>,
    ) -> Result<()> {
        if let Some(result) = session
            .analysis_task
            .as_mut()
            .and_then(|task| task.result.as_mut())
        {
            result.budget_exceeded = exceeded;
        }
        let (completed, total) = session
            .analysis_task
            .as_ref()
            .and_then(|task| task.result.as_ref())
            .map(|result| (result.completed, result.total))
            .unwrap_or_default();
        self.finish_bounded_scope(session, project, "cancelled", Some("budget-limit"), Some(&format!(
            "目录分析达到累计预算，已保留 {completed} / {total} 个目标文件的结果；本批未纳入，后续文件未继续读取。可缩小目录范围或调整预算后重新开始。"
        )))
    }

    fn advance_bounded_scope(&mut self, session: &mut Session, project: &Project) -> Result<()> {
        let Some(mut progress) = session.progress.clone() else {
            return Ok(());
        };
        let Some(active) = session.analysis_task.as_ref() else {
            return Ok(());
        };
        if active.status != "running"
            || active.mode.as_deref() != Some("scope")
            || progress
                .task
                .as_ref()
                .is_none_or(|task| task.id != active.id)
        {
            return Ok(());
        }
        if progress.config_hash != config_hash(&session.workspace.config.analysis) {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "目录分析配置已变化，旧任务已停止",
            ));
        }
        let selection = active
            .scope
            .clone()
            .ok_or_else(|| BridgeError::new("INVALID_SCOPE", "目录任务缺少固定范围"))?;
        if session.scope_analysis.is_none() {
            let mut known = session.demand.known_paths();
            if let Some(graph) = session.graph.as_ref() {
                known.extend(
                    graph
                        .nodes
                        .iter()
                        .filter(|node| node.kind == "file" && !node.external)
                        .filter_map(|node| node.source.as_ref().map(|source| source.path.clone())),
                );
            }
            session.scope_analysis = Some(scope::ScopeRun::new(
                project,
                &session.root,
                &session.workspace.config,
                &selection,
                known,
            )?);
        }
        let task = host::begin_task("Atlas：分批归档所选目录", true);
        let partitioned_batch = progress.relation_run.is_some();
        let requested = progress.batch_size();
        let old_completed = session
            .analysis_task
            .as_ref()
            .and_then(|task| task.result.as_ref())
            .map_or(0, |result| result.completed);
        let (batch, part, next_run, archived) = {
            let batch = match session
                .scope_analysis
                .as_ref()
                .expect("scope run")
                .next_batch_bounded(project, &task, requested)
            {
                Ok(batch) => batch,
                Err(error) if error.code == "WORKING_SET_LIMIT" => {
                    return self.finish_bounded_scope(
                        session,
                        project,
                        "cancelled",
                        Some("working-set-limit"),
                        Some(&error.message),
                    );
                }
                Err(error) => return Err(error),
            };
            progress.total = batch.total;
            progress.listing_hash.clone_from(&batch.listing_hash);
            if let Some(result) = session
                .analysis_task
                .as_mut()
                .and_then(|task| task.result.as_mut())
            {
                result.total = batch.total;
                result.attempted = batch.attempted;
                result.unread = result.total.saturating_sub(result.completed);
            }
            session.progress = Some(progress.clone());
            session.warnings = batch.warnings.clone();
            if !batch.budget_exceeded.is_empty() {
                if requested > 1 {
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        requested.div_ceil(2),
                        batch.attempted,
                    );
                }
                if batch
                    .budget_exceeded
                    .iter()
                    .any(|entry| entry.code == "batchMaxTotalBytes")
                {
                    return self.finish_bounded_scope(session, project, "cancelled", Some("working-set-limit"),
                        Some("单个目标及其上下文超过本批工作集；累计归档容量尚未用尽，已提交结果仍可读取。"));
                }
                return self.stop_scope_budget(session, project, batch.budget_exceeded.clone());
            }
            if batch.targets.is_empty() {
                return Err(BridgeError::new(
                    "SOURCE_UNAVAILABLE",
                    "本批没有可读取的目录目标，已保留此前结果",
                ));
            }
            if let Some(run) = &progress.relation_run {
                run.validate(&batch.input, &batch.targets)?;
            }
            let analyzed = relation_batches::analyze(
                progress.relation_run.as_ref(),
                &batch.input,
                &batch.targets,
                true,
            );
            proc_macro2::extra::invalidate_current_thread_spans();
            let part = match analyzed {
                Ok(graph) => graph,
                Err(error)
                    if batch.targets.len() > 1
                        && (error.contains("budget") || error.contains("limit")) =>
                {
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        batch.targets.len().div_ceil(2),
                        batch.attempted,
                    );
                }
                Err(error) => {
                    let evidence = budget_evidence(std::slice::from_ref(&error));
                    let saved =
                        saved_budget_evidence(&session.workspace.config.analysis, &evidence);
                    if !saved.is_empty() {
                        return self.stop_scope_budget(session, project, saved);
                    }
                    if !evidence.is_empty() {
                        if let Some(result) = session
                            .analysis_task
                            .as_mut()
                            .and_then(|task| task.result.as_mut())
                        {
                            result.budget_exceeded = evidence;
                        }
                        return self.finish_bounded_scope(
                            session,
                            project,
                            "cancelled",
                            Some("working-set-limit"),
                            Some(&error),
                        );
                    }
                    return Err(BridgeError::new("ANALYSIS_ERROR", error));
                }
            };
            if task.is_cancelled() {
                return Err(Error::Cancelled.into());
            }
            let output_limited = !part.coverage.budget_exceeded.is_empty()
                || part.coverage.limitations.iter().any(|line| {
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
                });
            let retained: BTreeSet<_> = part
                .nodes
                .iter()
                .filter(|node| node.kind == "file" && !node.external)
                .filter_map(|node| node.source.as_ref().map(|source| source.path.as_str()))
                .collect();
            let missing = batch
                .targets
                .iter()
                .any(|path| !retained.contains(path.as_str()));
            let has_parse_error = part
                .coverage
                .errors
                .iter()
                .any(|line| source_parse_error(line));
            if output_limited || (!has_parse_error && missing) {
                if batch.targets.len() > 1 {
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        batch.targets.len().div_ceil(2),
                        batch.attempted,
                    );
                }
                if relation_batches::can_split(&part) {
                    return self.defer_relation_split(
                        session,
                        progress,
                        &batch.input,
                        &batch.targets,
                        batch.attempted,
                    );
                }
                let saved = saved_budget_evidence(
                    &session.workspace.config.analysis,
                    &part.coverage.budget_exceeded,
                );
                if !saved.is_empty() {
                    return self.stop_scope_budget(session, project, saved);
                }
                if let Some(result) = session
                    .analysis_task
                    .as_mut()
                    .and_then(|task| task.result.as_mut())
                {
                    result.budget_exceeded = part.coverage.budget_exceeded.clone();
                }
                return self.finish_bounded_scope(
                    session,
                    project,
                    "cancelled",
                    Some("working-set-limit"),
                    Some(
                        "单个目标超过本批图工作集，当前批次未提交；已提交分片与累计容量保持可用。",
                    ),
                );
            }
            if let Some(error) = part
                .coverage
                .errors
                .iter()
                .find(|line| source_parse_error(line))
            {
                if batch.targets.len() > 1 {
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        batch.targets.len().div_ceil(2),
                        batch.attempted,
                    );
                }
                return Err(BridgeError::new(
                    "ANALYSIS_ERROR",
                    format!("本批源码解析失败，未纳入目录累计结果：{error}"),
                ));
            }
            let mut next_run = session.scope_analysis.as_ref().expect("scope run").clone();
            next_run.commit(&batch)?;
            let completed = old_completed + batch.targets.len();
            let archive_progress = crate::store::archive::ArchiveProgress {
                completed,
                retained: completed,
                total: batch.total,
                listing_hash: batch.listing_hash.clone(),
                discovery_limited: next_run.listing_truncated,
            };
            let appended = if let Some(run) = progress.relation_run.as_mut() {
                relation_batches::stage(
                    session,
                    project,
                    &batch.input,
                    &part,
                    &batch.targets,
                    archive_progress,
                    run,
                )
            } else {
                archive::append(
                    session,
                    project,
                    &batch.input,
                    &part,
                    &batch.targets,
                    archive_progress,
                )
                .map(Some)
            };
            let archived = match appended {
                Ok(Some(archive)) => {
                    progress.relation_run = None;
                    archive
                }
                Ok(None) => return self.defer_relation_page(session, progress, batch.attempted),
                Err(error)
                    if error.code == "WORKING_SET_LIMIT" && progress.relation_run.is_some() =>
                {
                    return self.defer_relation_split(
                        session,
                        progress,
                        &batch.input,
                        &batch.targets,
                        batch.attempted,
                    );
                }
                Err(error) if error.code == "ARCHIVE_BUDGET" && batch.targets.len() > 1 => {
                    return self.defer_analysis_batch(
                        session,
                        progress,
                        batch.targets.len().div_ceil(2),
                        batch.attempted,
                    );
                }
                Err(error) if error.code == "ARCHIVE_BUDGET" => {
                    return self.stop_scope_budget(session, project, error.budget_exceeded);
                }
                Err(error) => return Err(error),
            };
            (batch, part, next_run, archived)
        };
        let completed = archived.summary.progress.completed;
        if !partitioned_batch {
            progress.batch_committed(
                batch.targets.len(),
                next_run.total.saturating_sub(next_run.cursor),
                batch_schedule::BatchPressure::from_graph(&part),
            );
        }
        // A fragment is not a representative batch: retain the normal restart
        // size set when isolating this dense file instead of learning one file.

        progress.cursor = next_run.cursor;
        progress.total = next_run.total;
        progress
            .snapshot_id
            .clone_from(&archived.summary.snapshot_id);
        progress.archive = Some((&archived.summary).into());
        let base = ScopeDeltaBase::from_graph(session.graph.as_ref());
        let touched_nodes = part.nodes.iter().map(|node| node.id.clone()).collect();
        let touched_edges = part.edges.iter().map(|edge| edge.id.clone()).collect();
        let restored = (old_completed == 0
            && selection.kind == "layer"
            && session
                .graph
                .as_ref()
                .is_none_or(|graph| graph.nodes.iter().all(|node| node.source.is_none())))
        .then(|| demand::reusable_cache(project, session))
        .flatten();
        let old_display = restored.or_else(|| session.graph.take());
        let previous = if old_completed == 0 && selection.kind != "layer" {
            None
        } else {
            old_display.map(demand::detach_catalog)
        };
        let mut core = working_preview(previous, part, &progress);
        preserve_archive_diagnostics(&mut core, &archived.summary);
        let usage = ScopeUsage::measure(&core);
        session.demand.analysis_usage =
            Some(usage.value(next_run.input_usage(), &core.project.id, &core.snapshot_id));
        session.archive = Some(archived);
        let graph = demand::attach_catalog(core, session);
        let delta = base.delta(&graph, &touched_nodes, &touched_edges);
        let complete = next_run.cursor >= next_run.total;
        let listing_truncated = next_run.listing_truncated;
        session.graph = Some(graph);
        session.scope_analysis = Some(next_run);
        session.analysis_mode = "scope".into();
        session.dirty = false;
        session.status = "loading".into();
        if let Some(task) = session.analysis_task.as_mut() {
            if let Some(result) = task.result.as_mut() {
                result.completed = completed;
                result.attempted = completed;
                result.retained_files = completed;
                result.unread = result.total.saturating_sub(completed);
            }
            progress.task = Some(task.clone());
        }
        session.progress = Some(progress.clone());
        let files = HostFiles { project };
        if let Err(error) = archive::save_current(
            project,
            session.archive.as_ref().expect("committed archive"),
        ) {
            session
                .warnings
                .push(format!("归档已提交，当前索引待同步：{}", error.message));
        }
        if let Err(error) = save_progress(&files, Some(&progress)) {
            session
                .warnings
                .push(format!("归档已提交，目录进度待同步：{}", error.message));
        }
        if let Err(error) = save_task(
            &files,
            &session.workspace.config.project_id,
            session.analysis_task.as_ref().expect("scope task"),
        ) {
            session
                .warnings
                .push(format!("归档已提交，目录任务待同步：{}", error.message));
        }
        if complete {
            return self.finish_bounded_scope(
                session,
                project,
                if listing_truncated {
                    "cancelled"
                } else {
                    "completed"
                },
                listing_truncated.then_some("listing-limit"),
                listing_truncated.then_some(
                    "目录清单达到宿主或配置枚举边界；已归档当前已发现目标，未发现部分仍未知。",
                ),
            );
        }
        let mut update = self.analysis_ack(session);
        update["graphDelta"] = delta;
        update["demandScope"] = scope_state(session).unwrap_or(Value::Null);
        update["warnings"] = json!(session.warnings);
        self.post(None, "analysis-progress", update)?;
        host::schedule(
            &analysis_timer(&session.analysis_task.as_ref().expect("scope task").id),
            250,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod count_budget_tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn task(total: usize, mode: &str) -> AnalysisTask {
        let completed = total.saturating_sub(BATCH_FILES);
        AnalysisTask {
            id: "count-budget-task".into(),
            request_id: "count-budget-request".into(),
            status: "cancelled".into(),
            mode: Some(mode.into()),
            scope: (mode == "scope").then(|| AnalysisSelection {
                path: "src".into(),
                kind: "directory".into(),
                label: "src".into(),
            }),
            reason: Some("user-cancelled".into()),
            result: Some(ScopeResult {
                completed,
                attempted: completed,
                total,
                retained_files: completed,
                unread: total - completed,
                budget_exceeded: Vec::new(),
            }),
        }
    }

    #[test]
    fn task_records_accept_expanded_file_counts_and_reject_overflow() {
        let host = MockHost::install().with_capabilities(&["project.read", "project.write"]);
        host.set_project_root(Some("/count-budget"));
        let project = host.invocation().project().unwrap();
        let files = HostFiles { project: &project };
        for total in [50_001, MAX_ANALYSIS_FILES] {
            for mode in ["full", "scope"] {
                save_task(&files, "count-budget", &task(total, mode)).unwrap();
                let restored = load_task(&files, "count-budget").unwrap().unwrap();
                assert_eq!(restored.mode.as_deref(), Some(mode));
                assert_eq!(restored.result.unwrap().total, total);
            }
        }
        let oversized = task(MAX_ANALYSIS_FILES + 1, "full");
        assert_eq!(
            save_task(&files, "count-budget", &oversized)
                .unwrap_err()
                .code,
            "ANALYSIS_CHECKPOINT"
        );
        let record = TaskRecord {
            project_id: "count-budget".into(),
            task: oversized,
        };
        files
            .write(TASK_PATH, &serde_json::to_string(&record).unwrap())
            .unwrap();
        // A malformed primary recovers the last verified record.
        assert!(load_task(&files, "count-budget").unwrap().is_some());
        files.write(&format!("{TASK_PATH}.previous"), "{}").unwrap();
        assert_eq!(
            load_task(&files, "count-budget").unwrap_err().code,
            "ANALYSIS_CHECKPOINT"
        );
    }

    #[test]
    fn checkpoints_restore_expanded_file_counts_without_loading_sources() {
        let host = MockHost::install().with_capabilities(&["project.read", "project.write"]);
        host.set_project_root(Some("/count-budget"));
        let project = host.invocation().project().unwrap();
        let files = HostFiles { project: &project };
        let config = AnalysisConfig::default();
        // Small-record validation accepts the count boundary without loading source or graph.
        for total in [50_001, MAX_ANALYSIS_FILES] {
            let progress = AnalysisProgress {
                project_id: "count-budget".into(),
                config_hash: config_hash(&config),
                listing_hash: "listing".into(),
                snapshot_id: "snapshot".into(),
                cursor: total - BATCH_FILES,
                total,
                scope: None,
                task: Some(task(total, "full")),
                archive: None,
                batch_limit: Some(2),
                successful_batches: 0,
                relation_run: None,
            };
            assert_eq!(progress.clone().batch_size(), 2);
            save_progress(&files, Some(&progress)).unwrap();
            let restored = load_progress(&files).unwrap().unwrap();
            assert_eq!(restored.cursor, total - BATCH_FILES);
            assert_eq!(restored.total, total);
            assert_eq!(restored.batch_size(), INITIAL_BATCH_FILES);
            assert!(restored.batch_limit.is_none());
        }
        let mut invalid = load_progress(&files).unwrap().unwrap();
        invalid.task = None;
        invalid.total = MAX_ANALYSIS_FILES + 1;
        assert_eq!(
            save_progress(&files, Some(&invalid)).unwrap_err().code,
            "ANALYSIS_CHECKPOINT"
        );
        invalid.total = MAX_ANALYSIS_FILES;
        invalid.cursor = invalid.total + 1;
        assert_eq!(
            save_progress(&files, Some(&invalid)).unwrap_err().code,
            "ANALYSIS_CHECKPOINT"
        );
        assert_eq!(
            load_progress(&files).unwrap().unwrap().total,
            MAX_ANALYSIS_FILES
        );
    }

    #[test]
    fn batch_limit_recovers_after_four_light_commits() {
        let mut progress = AnalysisProgress {
            project_id: "test".into(),
            config_hash: "config".into(),
            listing_hash: "listing".into(),
            snapshot_id: "snapshot".into(),
            cursor: 0,
            total: 1000,
            scope: None,
            task: None,
            archive: None,
            batch_limit: None,
            successful_batches: 0,
            relation_run: None,
        };
        assert_eq!(progress.batch_size(), INITIAL_BATCH_FILES);
        progress.batch_rejected(4);
        assert_eq!(progress.batch_size(), 4);
        for _ in 0..3 {
            progress.batch_committed(
                4,
                900,
                batch_schedule::BatchPressure::from_graph(&Graph {
                    config: AnalysisConfig::default(),
                    ..Default::default()
                }),
            );
        }
        assert_eq!(progress.batch_size(), 4);
        progress.batch_committed(
            4,
            900,
            batch_schedule::BatchPressure::from_graph(&Graph {
                config: AnalysisConfig::default(),
                ..Default::default()
            }),
        );
        assert_eq!(progress.batch_size(), 6);
        progress.batch_committed(
            6,
            900,
            batch_schedule::BatchPressure::from_graph(&Graph {
                config: AnalysisConfig::default(),
                ..Default::default()
            }),
        );
        progress.batch_rejected(3);
        assert_eq!(progress.batch_size(), 3);
        for _ in 0..4 {
            progress.batch_committed(
                3,
                900,
                batch_schedule::BatchPressure::from_graph(&Graph {
                    config: AnalysisConfig::default(),
                    ..Default::default()
                }),
            );
        }
        assert_eq!(progress.batch_size(), 5);
        // 尾页不足不能误认为触限，亦不应自动降低下一批上限。
        progress.batch_committed(
            2,
            0,
            batch_schedule::BatchPressure::from_graph(&Graph {
                config: AnalysisConfig::default(),
                ..Default::default()
            }),
        );
        assert_eq!(progress.batch_size(), 5);
        for _ in 0..30 {
            let size = progress.batch_size();
            progress.batch_committed(
                size,
                100,
                batch_schedule::BatchPressure::from_graph(&Graph {
                    config: AnalysisConfig::default(),
                    ..Default::default()
                }),
            );
        }
        assert_eq!(progress.batch_size(), BATCH_FILES);
        progress.batch_rejected(8);
        assert_eq!(progress.batch_size(), 8);
    }

    #[test]
    fn committed_preview_clears_only_display_budget_diagnostics() {
        let fragment = |index| Graph {
            config: AnalysisConfig {
                max_edge_bytes: 256 * 1024,
                ..Default::default()
            },
            nodes: ["caller", "callee"]
                .into_iter()
                .map(|id| GraphNode {
                    id: id.into(),
                    kind: "function".into(),
                    ..Default::default()
                })
                .collect(),
            edges: vec![GraphEdge {
                id: format!("edge-{index}"),
                from: "caller".into(),
                to: "callee".into(),
                kind: "calls".into(),
                evidence: "x".repeat(160 * 1024),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut previous = fragment(0);
        previous
            .coverage
            .errors
            .push("rust-parse: src/bad.rs: invalid syntax".into());
        previous.coverage.limitations.extend([
            "cross-batch-backfill-limit: older callers remain outside this window".into(),
            "input-limit: maxFiles=100; observed>=101".into(),
        ]);
        let part = fragment(1);
        assert!(scope_json_bytes(&previous.edges) <= previous.config.max_edge_bytes);
        assert!(scope_json_bytes(&part.edges) <= part.config.max_edge_bytes);
        let merged = add_fragment(Some(previous.clone()), part.clone(), 2, 2, "listing").unwrap();
        assert!(
            merged
                .coverage
                .budget_exceeded
                .iter()
                .any(|entry| entry.code == "maxEdgeBytes")
        );
        let progress = AnalysisProgress {
            project_id: "preview".into(),
            config_hash: "config".into(),
            listing_hash: "listing".into(),
            snapshot_id: "snapshot".into(),
            cursor: 2,
            total: 2,
            scope: None,
            task: None,
            archive: None,
            batch_limit: None,
            successful_batches: 0,
            relation_run: None,
        };
        let preview = working_preview(Some(previous), part, &progress);
        assert!(preview.coverage.budget_exceeded.is_empty());
        assert!(
            preview
                .coverage
                .limitations
                .iter()
                .all(|line| !line.starts_with("graph-byte-limit:"))
        );
        assert!(
            preview
                .coverage
                .limitations
                .iter()
                .any(|line| line.starts_with("archive-working-set:"))
        );
        assert!(
            preview
                .coverage
                .limitations
                .iter()
                .any(|line| line.starts_with("cross-batch-backfill-limit:"))
        );
        assert!(
            preview
                .coverage
                .limitations
                .iter()
                .any(|line| line.starts_with("input-limit:"))
        );
        assert_eq!(
            preview.coverage.errors,
            ["rust-parse: src/bad.rs: invalid syntax"]
        );
        assert!(scope_json_bytes(&preview.edges) <= preview.config.max_edge_bytes);
        assert!(preview.coverage.truncated);
    }

    #[test]
    fn host_query_cap_remains_visible_with_the_expanded_file_budget() {
        assert!(!discovery_query_saturated(
            HOST_FIND_FILES_LIMIT - 1,
            MAX_ANALYSIS_FILES
        ));
        assert!(discovery_query_saturated(
            HOST_FIND_FILES_LIMIT,
            MAX_ANALYSIS_FILES
        ));
        assert!(!discovery_query_saturated(20, 20));
        assert!(discovery_query_saturated(21, 20));
        let coverage = collection_coverage(
            &["discovery-page-limit: source listing may be incomplete".into()],
            HOST_FIND_FILES_LIMIT,
        );
        assert!(coverage.truncated);
        assert!(coverage.budget_exceeded.is_empty());
    }
}
