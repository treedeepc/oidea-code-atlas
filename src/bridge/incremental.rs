//! 大项目按有界源码批次运行：一个宿主调用只读取和解析少量文件。
//! 清单/图快照和游标持久化在项目 .atlas 中；只有显式请求启动任务，重载不自动续跑。
//! 每批内可以确认语法调用；跨批关系不冒充已确认边，覆盖标记始终明确。
use super::*;

// Wasm 宿主只给 256 MiB，单批缩到 8 个源码文件，避免 AST、增量图与 JSON 同驻峰值。
pub(super) const BATCH_FILES: usize = 8;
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
                && result.total <= 50_000
        })
}

pub(super) fn load_task(files: &HostFiles<'_>, project_id: &str) -> Result<Option<AnalysisTask>> {
    let Some(raw) = files.read(TASK_PATH)? else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_PROGRESS_BYTES {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析任务记录超过大小限制",
        ));
    }
    let record: TaskRecord = serde_json::from_str(&raw)
        .map_err(|_| BridgeError::new("ANALYSIS_CHECKPOINT", "分析任务记录格式损坏"))?;
    if record.project_id != project_id || !valid_task(&record.task) {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析任务来源或状态无效",
        ));
    }
    Ok(Some(record.task))
}

fn save_task(files: &HostFiles<'_>, project_id: &str, task: &AnalysisTask) -> Result<()> {
    let record = TaskRecord {
        project_id: project_id.into(),
        task: task.clone(),
    };
    let raw = serde_json::to_string(&record)
        .map_err(|_| BridgeError::new("ANALYSIS_CHECKPOINT", "无法保存分析任务记录"))?;
    if raw.len() > MAX_PROGRESS_BYTES || !valid_task(task) {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析任务记录无效或过大",
        ));
    }
    files.write(TASK_PATH, &raw)?;
    Ok(())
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
}

pub(super) fn config_hash(config: &AnalysisConfig) -> String {
    stable_id(
        "atlas-analysis-config",
        &format!(
            "multilanguage-inputs-v1\0{}",
            serde_json::to_string(config).unwrap_or_default()
        ),
    )
}

pub(super) fn load_progress(files: &HostFiles<'_>) -> Result<Option<AnalysisProgress>> {
    let Some(raw) = files.read(PROGRESS_PATH)? else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_PROGRESS_BYTES {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析恢复记录超出安全大小限制",
        ));
    }
    let progress: AnalysisProgress = serde_json::from_str(&raw)
        .map_err(|_| BridgeError::new("ANALYSIS_CHECKPOINT", "分析恢复记录格式损坏"))?;
    if progress.project_id.is_empty()
        || progress.config_hash.is_empty()
        || progress.cursor > progress.total
        || (progress.cursor > 0 && progress.snapshot_id.is_empty())
        || progress.total > 50_000
        || progress.task.as_ref().is_some_and(|task| !valid_task(task))
    {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析恢复记录的范围或索引无效",
        ));
    }
    Ok(Some(progress))
}

/// 只读取约 4 KiB 的恢复信息，打开目录不会载入庞大的阶段图。
/// 旧任务或其他项目、配置的记录不能被当成可恢复断点。
pub(super) fn resumable_checkpoint(
    files: &HostFiles<'_>,
    project_id: &str,
    config: &AnalysisConfig,
) -> Result<Option<AnalysisProgress>> {
    let Some(progress) = load_progress(files)? else {
        return Ok(None);
    };
    if progress.project_id != project_id
        || progress.config_hash != config_hash(config)
        || progress.scope.is_some()
        || progress.listing_hash.is_empty()
        || progress.cursor == 0
        || progress.cursor >= progress.total
        || !files.project.exists(".atlas/cache/staging.json")?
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
    let text = progress
        .map(|p| serde_json::to_string(p).unwrap_or_default())
        .unwrap_or_default();
    if text.len() > MAX_PROGRESS_BYTES {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析恢复记录超出安全大小限制",
        ));
    }
    files.write(PROGRESS_PATH, &text)?;
    Ok(())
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
            let Ok(item) = syn::parse_str::<syn::ImplItemFn>(&anchor.excerpt) else {
                continue;
            };
            calls.visit_block(&item.block);
        } else {
            let Ok(item) = syn::parse_str::<syn::ItemFn>(&anchor.excerpt) else {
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
    fn exceeded(self, config: &AnalysisConfig) -> Vec<BudgetExceeded> {
        [
            ("maxNodes", config.max_nodes, self.nodes, "nodes"),
            ("maxEdges", config.max_edges, self.edges, "edges"),
            (
                "maxNodeBytes",
                config.max_node_bytes,
                self.node_bytes,
                "bytes",
            ),
            (
                "maxEdgeBytes",
                config.max_edge_bytes,
                self.edge_bytes,
                "bytes",
            ),
            (
                "maxGraphBytes",
                config.max_graph_bytes,
                self.graph_bytes,
                "bytes",
            ),
        ]
        .into_iter()
        .filter(|(_, limit, observed, _)| observed > limit)
        .map(|(code, limit, observed, unit)| BudgetExceeded {
            code: code.into(),
            limit,
            observed,
            unit: unit.into(),
        })
        .collect()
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

/// 合并先测完整候选；超限时用所有权搬回原前缀，不通过裁剪旧节点/边来容纳后续批次。
/// 只暂存本批覆盖的重复记录，既不 clone 整图，也不丢失原快照来源。
fn merge_scope_fragment(
    previous: Option<Graph>,
    mut piece: Graph,
    snapshot_id: &str,
    completed: usize,
    total: usize,
    input_files: usize,
) -> (Option<Graph>, Option<ScopeUsage>, Vec<BudgetExceeded>) {
    let mut old = previous;
    let old_node_ids: BTreeSet<_> = old
        .as_ref()
        .map(|g| g.nodes.iter().map(|n| n.id.clone()).collect())
        .unwrap_or_default();
    let old_edge_ids: BTreeSet<_> = old
        .as_ref()
        .map(|g| g.edges.iter().map(|e| e.id.clone()).collect())
        .unwrap_or_default();
    let piece_node_ids: BTreeSet<_> = piece.nodes.iter().map(|n| n.id.clone()).collect();
    let piece_edge_ids: BTreeSet<_> = piece.edges.iter().map(|e| e.id.clone()).collect();
    let fresh: BTreeSet<_> = piece_node_ids.difference(&old_node_ids).cloned().collect();
    let mut replaced_nodes = Vec::new();
    let mut replaced_edges = Vec::new();
    if let Some(prefix) = old.as_mut() {
        for node in std::mem::take(&mut prefix.nodes) {
            if piece_node_ids.contains(&node.id) {
                replaced_nodes.push(node);
            } else {
                piece.nodes.push(node);
            }
        }
        for edge in std::mem::take(&mut prefix.edges) {
            if piece_edge_ids.contains(&edge.id) {
                replaced_edges.push(edge);
            } else {
                piece.edges.push(edge);
            }
        }
        let packages: BTreeSet<_> = piece
            .packages
            .iter()
            .map(|package| package.id.clone())
            .collect();
        piece.packages.extend(
            prefix
                .packages
                .iter()
                .filter(|p| !packages.contains(&p.id))
                .cloned(),
        );
        piece.coverage.files_discovered = piece
            .coverage
            .files_discovered
            .max(prefix.coverage.files_discovered);
        piece
            .coverage
            .errors
            .extend(prefix.coverage.errors.iter().cloned());
        piece
            .coverage
            .limitations
            .extend(prefix.coverage.limitations.iter().cloned());
    }
    piece.project.language = language::project_language(
        piece
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .map(|source| source.path.as_str()),
    )
    .into();
    // 全局覆盖与实际输入预算共用已提交 ledger；源码目标进度另存于任务 result。
    // Cargo.toml / Cargo.lock 即使不产生 file 节点，也是真实读取并参与解析的输入。
    piece.coverage.files_analyzed = input_files;
    piece.coverage.truncated = true;
    piece
        .coverage
        .limitations
        .retain(|line| !line.starts_with("directory-source-batches:"));
    piece.coverage.limitations.push(format!(
        "directory-source-batches: retained {completed}/{total} selected source files; only the explicitly selected directory and necessary ancestor context were read; cross-batch relations remain conservative candidates"
    ));
    piece.coverage.errors.sort();
    piece.coverage.errors.dedup();
    piece.coverage.limitations.sort();
    piece.coverage.limitations.dedup();
    piece.nodes.sort_by(|a, b| a.id.cmp(&b.id));
    piece.edges.sort_by(|a, b| a.id.cmp(&b.id));
    piece.packages.sort_by(|a, b| a.id.cmp(&b.id));
    stitch_cross_batch_calls(&mut piece, &fresh);
    piece.snapshot_id = snapshot_id.into();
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
    let usage = ScopeUsage::measure(&piece);
    let exceeded = usage.exceeded(&piece.config);
    if exceeded.is_empty() {
        return (Some(piece), Some(usage), Vec::new());
    }
    if let Some(mut prefix) = old {
        prefix.nodes = piece
            .nodes
            .into_iter()
            .filter(|node| old_node_ids.contains(&node.id) && !piece_node_ids.contains(&node.id))
            .collect();
        prefix.nodes.extend(replaced_nodes);
        prefix.edges = piece
            .edges
            .into_iter()
            .filter(|edge| old_edge_ids.contains(&edge.id) && !piece_edge_ids.contains(&edge.id))
            .collect();
        prefix.edges.extend(replaced_edges);
        prefix.nodes.sort_by(|a, b| a.id.cmp(&b.id));
        prefix.edges.sort_by(|a, b| a.id.cmp(&b.id));
        for node in &mut prefix.nodes {
            if let Some(source) = &mut node.source {
                source.snapshot_id.clone_from(&prefix.snapshot_id);
            }
        }
        for edge in &mut prefix.edges {
            if let Some(source) = &mut edge.source {
                source.snapshot_id.clone_from(&prefix.snapshot_id);
            }
        }
        (Some(prefix), None, exceeded)
    } else {
        (None, None, exceeded)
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
                "batchSize":if progress.scope.is_some() {16} else {BATCH_FILES},
                "resumable":progress.scope.is_none()
            })),
            "analysisUsage":session.demand.analysis_usage.as_ref().filter(|_| session.analysis_mode == "scope"),
            "analysisCounts":counts.map(|graph| json!({
                "nodes":graph.nodes.len(),"edges":graph.edges.len(),
                "filesAnalyzed":graph.coverage.files_analyzed,
                "filesDiscovered":graph.coverage.files_discovered
            }))
        })
    }

    /// 显式继续以前的全量分析。只在此入口读 staging，绝不在 ready 中自动恢复。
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
        let staging = AtlasStore::new(&files, &session.root)
            .load_staging_graph()
            .map_err(|error| BridgeError::new("ANALYSIS_CHECKPOINT", error))?
            .ok_or_else(|| {
                BridgeError::new("ANALYSIS_CHECKPOINT", "阶段图缓存已丢失，请重新分析")
            })?;
        if staging.project.id != progress.project_id
            || staging.project.root != session.root
            || staging.snapshot_id != progress.snapshot_id
        {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "阶段图与已保存游标的项目或快照不匹配，不能继续旧结果",
            ));
        }
        // 崩溃或进程回收期间文件可能变化。只在用户明确续扫时核验已提交前缀的
        // 文件内容哈希；丢弃旧图会破坏笔记锚点，静默继续会拼接两个不同版本的源码。
        // 逐个读取+哈希，不把历史源码一并装入 256 MiB 的 Wasm 内存。
        if staging
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("configuration-anchor-limit:"))
        {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "阶段图未保留完整配置来源凭据，请重新分析",
            ));
        }
        let open: BTreeSet<_> = host::open_editors()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|editor| relative_path(&session.root, &editor.path))
            .collect();
        let mut checked = BTreeMap::<String, (String, bool)>::new();
        // 配置/包清单同样改变符号身份与依赖解析，恢复时与源码一起逐文件核验。
        for source in staging
            .nodes
            .iter()
            .filter(|node| !node.external)
            .filter_map(|node| node.source.as_ref())
            .chain(staging.edges.iter().filter_map(|edge| edge.source.as_ref()))
        {
            if source.project_id != progress.project_id
                || !source_file(&source.path)
                || excluded(&source.path, &session.workspace.config.analysis)
            {
                return Err(BridgeError::new(
                    "ANALYSIS_CHECKPOINT",
                    "阶段图包含不匹配的来源身份或已排除文件，请重新分析",
                ));
            }
            if let Some((hash, unsaved)) = checked.get(&source.path) {
                if hash != &source.content_hash || *unsaved != source.unsaved {
                    return Err(BridgeError::new(
                        "ANALYSIS_CHECKPOINT",
                        "同一文件的阶段来源哈希不一致，请重新分析",
                    ));
                }
                continue;
            }
            let text = project.read_file(&source.path).map_err(|_| {
                BridgeError::new(
                    "ANALYSIS_CHECKPOINT",
                    "之前分析过的文件已无法读取，请重新分析",
                )
            })?;
            let unsaved = open.contains(&source.path)
                && project.read_bytes(&source.path).map_or(true, |bytes| {
                    String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}') != text
                });
            if text.len() > session.workspace.config.analysis.max_file_bytes
                || content_hash(&text) != source.content_hash
                || unsaved != source.unsaved
            {
                return Err(BridgeError::new(
                    "ANALYSIS_CHECKPOINT",
                    "已读取源码在暂停期间发生变化，不能把旧结果并入新批次；请选择重新分析",
                ));
            }
            checked.insert(
                source.path.clone(),
                (source.content_hash.clone(), source.unsaved),
            );
        }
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
                retained_files: staging.coverage.files_analyzed,
                unread: progress.total.saturating_sub(progress.cursor),
                budget_exceeded: vec![],
            }),
        };
        progress.task = Some(task.clone());
        save_progress(&files, Some(&progress))?;
        save_task(&files, &progress.project_id, &task)?;
        host::schedule(&analysis_timer(&task.id), 250)?;
        session.analysis_task = Some(task);
        session.scope_analysis = None;
        session.analysis_mode = "full".into();
        session.progress = Some(progress);
        session.staging_graph = Some(staging);
        session.status = "loading".into();
        session.dirty = false;
        Ok(self.analysis_ack(session))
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
            task: Some(task.clone()),
        };
        let files = HostFiles { project };
        save_progress(&files, Some(&progress))?;
        save_task(&files, &progress.project_id, &task)?;
        // 任务 ID 隔离迟到定时器；旧任务的事件不能推进新任务。
        host::schedule(&analysis_timer(&task.id), 250)?;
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
        let task = host::begin_task("Atlas：分析项目源码", true);
        let (input, warnings, discovered, page) = collect_project(
            project,
            &session.root,
            &session.workspace.config,
            &task,
            progress.scope.as_ref(),
            Some((progress.cursor, BATCH_FILES)),
        )?;
        if !progress.listing_hash.is_empty() && progress.listing_hash != page.signature {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "源码文件列表已变化；原阶段成果保留，请重新分析",
            ));
        }
        if page.total == 0 || progress.cursor >= page.total {
            return Err(BridgeError::new(
                "ANALYSIS_EMPTY",
                "本次扫描没有可分析的源码文件",
            ));
        }
        progress.listing_hash = page.signature;
        progress.total = page.total;
        let part = match progress.scope.as_ref() {
            Some(scope) if scope.is_file() && progress.cursor == 0 => {
                analysis::analyze_file(&input, &scope.path)
            }
            Some(scope) if !scope.is_file() => analysis::analyze_directory(&input, &scope.path),
            _ => analysis::analyze(&input),
        };
        proc_macro2::extra::invalidate_current_thread_spans();
        let mut part = part.map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        part.coverage.files_discovered = part.coverage.files_discovered.max(discovered);
        apply_budget_evidence(&mut part.coverage, &warnings);
        // 只发送本批已形成真实文件锚点的路径（几百字节），不传输累计图副本。
        // 前端可立即将对应节点标记为“本批已解析·关系待整合”，不冒充已交付的源码图。
        let staged_paths: Vec<String> = part
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && !node.external)
            .filter_map(|node| node.source.as_ref().map(|source| source.path.clone()))
            .collect();
        let next_cursor = (progress.cursor + BATCH_FILES).min(page.total);
        let previous = if progress.cursor == 0 {
            None
        } else {
            session.staging_graph.take()
        };
        let graph = add_fragment(
            previous,
            part,
            next_cursor,
            page.total,
            &progress.listing_hash,
        )?;
        progress.cursor = next_cursor;
        progress.snapshot_id.clone_from(&graph.snapshot_id);
        if let Some(task) = &mut session.analysis_task {
            task.result = Some(ScopeResult {
                completed: next_cursor,
                attempted: next_cursor,
                total: page.total,
                retained_files: graph.coverage.files_analyzed,
                unread: page.total.saturating_sub(next_cursor),
                budget_exceeded: vec![],
            });
            progress.task = Some(task.clone());
        }
        let files = HostFiles { project };
        let storage = AtlasStore::new(&files, &session.root);
        let complete = next_cursor == page.total;
        let first_preview = !complete && session.graph.is_none();
        if complete {
            storage.cache_graph(&graph)?;
            save_progress(&files, None)?;
            let mut finished = session.analysis_task.as_ref().expect("active task").clone();
            finished.status = "completed".into();
            save_task(&files, &session.workspace.config.project_id, &finished)?;
            session.analysis_task = Some(finished);
            session.graph = Some(graph);
            session.staging_graph = None;
            session.progress = None;
        } else {
            storage.cache_staging_graph(&graph)?;
            save_progress(&files, Some(&progress))?;
            if let Some(task) = &session.analysis_task {
                save_task(&files, &session.workspace.config.project_id, task)?;
            }
            if first_preview {
                // 仅首次无图保留一个小批预览；其后阶段图以所有权移动，避免每批克隆整图。
                session.graph = Some(graph.clone());
            }
            session.staging_graph = Some(graph);
            session.progress = Some(progress);
        }
        session.dirty = false;
        session.warnings = warnings;
        session.status = if complete { "partial" } else { "loading" }.into();
        task.report(
            next_cursor as u32,
            Some(page.total as u32),
            Some("分析已保存"),
        );
        if complete {
            // 完成任务与最终图同时交付，避免先显示完成却仍停留在旧图。
            self.post(None, "state", self.state(session))?;
        } else {
            let mut update = self.analysis_ack(session);
            update["analyzedPaths"] = json!(staged_paths);
            if first_preview {
                update["graph"] = serde_json::to_value(&session.graph)
                    .map_err(|error| BridgeError::new("ANALYSIS_ERROR", error.to_string()))?;
            }
            self.post(None, "analysis-progress", update)?;
            host::schedule(
                &analysis_timer(&session.analysis_task.as_ref().expect("active task").id),
                250,
            )?;
        }
        Ok(())
    }
}

impl AtlasBridge {
    /// 一次明确目录授权创建任务；目录清单与源码读取全部留到下一次有界 timer。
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
            task: Some(task.clone()),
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
        if let Err(error) = save_progress(&files, None) {
            session
                .warnings
                .push(format!("目录任务状态未保存：{}", error.message));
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
        let task = host::begin_task("Atlas：分析所选目录", true);
        let batch = session
            .scope_analysis
            .as_ref()
            .expect("scope run")
            .next_batch(project, &task)?;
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
            return self.stop_scope_budget(session, project, batch.budget_exceeded.clone());
        }
        if batch.total == 0 {
            return self.finish_bounded_scope(
                session,
                project,
                "completed",
                Some("empty-directory"),
                Some("所选目录没有符合当前配置的源码文件。"),
            );
        }
        if batch.targets.is_empty() {
            return Err(BridgeError::new(
                "SOURCE_UNAVAILABLE",
                "本批没有可读取的目录目标，已保留此前结果",
            ));
        }
        let mut next_run = session.scope_analysis.as_ref().expect("scope run").clone();
        next_run.commit(&batch)?;
        let input_usage = next_run.input_usage();
        let input_files = input_usage
            .get("maxFiles")
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| {
                BridgeError::new("ANALYSIS_CHECKPOINT", "目录输入账本缺少有效文件计数")
            })?;
        let part = analysis::analyze_demand_directory(&batch.input, &selection.path);
        proc_macro2::extra::invalidate_current_thread_spans();
        let part = part.map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let parse_errors: Vec<_> = part
            .coverage
            .errors
            .iter()
            .filter(|message| {
                message.starts_with("rust-parse:")
                    || message.starts_with("cargo-parse:")
                    || message.starts_with("script-parse:")
                    || message.starts_with("package-parse:")
                    || message.starts_with("script-config-parse:")
                    || message.starts_with("markup-parse:")
                    || message.starts_with("style-parse:")
                    || message.starts_with("web-parse:")
            })
            .take(3)
            .cloned()
            .collect();
        if !parse_errors.is_empty() {
            return Err(BridgeError::new(
                "ANALYSIS_ERROR",
                format!(
                    "本批源码解析失败，未纳入目录累计结果：{}",
                    parse_errors.join("；")
                ),
            ));
        }
        if !part.coverage.budget_exceeded.is_empty() {
            return self.stop_scope_budget(session, project, part.coverage.budget_exceeded.clone());
        }
        if part
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("pending-relation-byte-limit:"))
        {
            return self.finish_bounded_scope(session, project, "cancelled", Some("relation-buffer-limit"), Some(
                "本批静态关系候选缓冲达到上限；已保留此前累计结果，本批未纳入，后续文件未继续读取。可选择更小的目录范围。"
            ));
        }
        let retained_targets: BTreeSet<_> = part
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && !node.external)
            .filter_map(|node| node.source.as_ref().map(|source| source.path.as_str()))
            .collect();
        if batch
            .targets
            .iter()
            .any(|path| !retained_targets.contains(path.as_str()))
        {
            return Err(BridgeError::new(
                "ANALYSIS_INCOMPLETE",
                "本批未完整保留所选文件，已停止且保留此前前缀",
            ));
        }
        let old_completed = session
            .analysis_task
            .as_ref()
            .and_then(|task| task.result.as_ref())
            .map_or(0, |result| result.completed);
        let completed = old_completed + batch.targets.len();
        let base = ScopeDeltaBase::from_graph(session.graph.as_ref());
        let touched_nodes = part.nodes.iter().map(|node| node.id.clone()).collect();
        let touched_edges = part.edges.iter().map(|edge| edge.id.clone()).collect();
        let old_display = session.graph.take();
        let previous_known_files: BTreeSet<_> = old_display
            .as_ref()
            .into_iter()
            .flat_map(|graph| &graph.nodes)
            .filter(|node| node.kind == "file" && !node.external)
            .filter_map(|node| node.source.as_ref().map(|s| s.path.as_str()))
            .collect();
        let cumulative_files = if selection.kind == "layer" {
            old_display
                .as_ref()
                .map_or(0, |g| g.coverage.files_analyzed)
                + batch
                    .targets
                    .iter()
                    .filter(|path| !previous_known_files.contains(path.as_str()))
                    .count()
        } else {
            input_files
        };
        let (previous, fallback) = if old_completed == 0 && selection.kind != "layer" {
            (None, old_display)
        } else {
            (old_display.map(demand::detach_catalog), None)
        };
        let (merged, usage, exceeded) = merge_scope_fragment(
            previous,
            part,
            &batch.aggregate_snapshot_id,
            completed,
            batch.total,
            cumulative_files,
        );
        if !exceeded.is_empty() {
            session.graph = merged
                .map(|graph| demand::attach_catalog(graph, session))
                .or(fallback);
            return self.stop_scope_budget(session, project, exceeded);
        }
        drop(fallback);
        let core = merged.expect("accepted scope graph");
        let usage = usage.expect("accepted scope graph bytes");
        session.demand.analysis_usage =
            Some(usage.value(input_usage, &core.project.id, &core.snapshot_id));
        let graph = demand::attach_catalog(core, session);
        let delta = base.delta(&graph, &touched_nodes, &touched_edges);
        let retained_files = graph
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && !node.external)
            .filter_map(|node| node.source.as_ref())
            .filter(|source| selection.contains_path(&source.path))
            .map(|source| source.path.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        progress.cursor = next_run.cursor;
        progress.snapshot_id.clone_from(&graph.snapshot_id);
        progress.total = next_run.total;
        let complete = next_run.cursor >= next_run.total;
        let listing_truncated = next_run.listing_truncated;
        session.graph = Some(graph);
        session.scope_analysis = Some(next_run);
        session.progress = Some(progress.clone());
        session.analysis_mode = "scope".into();
        session.dirty = false;
        session.status = "loading".into();
        if let Some(result) = session
            .analysis_task
            .as_mut()
            .and_then(|task| task.result.as_mut())
        {
            result.completed = completed;
            result.retained_files = retained_files;
            result.unread = result.total.saturating_sub(completed);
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
                listing_truncated
                    .then_some("目录清单达到有界枚举上限；已保留已纳入结果，未枚举部分仍未知。"),
            );
        }
        let files = HostFiles { project };
        // 记录小任务状态，运行时整图仅驻留一份；不承诺未实现的自动恢复。
        if let Err(error) = save_progress(&files, Some(&progress)) {
            session
                .warnings
                .push(format!("目录进度未保存：{}", error.message));
        }
        if let Err(error) = save_task(
            &files,
            &session.workspace.config.project_id,
            session.analysis_task.as_ref().expect("scope task"),
        ) {
            session
                .warnings
                .push(format!("目录任务未保存：{}", error.message));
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
