//! 大项目按有界源码批次运行：一个宿主调用只读取和解析少量文件。
//! 清单/图快照和游标持久化在项目 .atlas 中；重载后只恢复尚未完成的批次。
//! 每批内可以确认语法调用；跨批关系不冒充已确认边，覆盖标记始终明确。
use super::*;

pub(super) const BATCH_FILES: usize = 32;
const PROGRESS_PATH: &str = ".atlas/cache/analysis-progress.json";
const MAX_PROGRESS_BYTES: usize = 4096;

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
}

pub(super) fn config_hash(config: &AnalysisConfig) -> String {
    stable_id(
        "atlas-analysis-config",
        &serde_json::to_string(config).unwrap_or_default(),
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
    {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析恢复记录的范围或索引无效",
        ));
    }
    Ok(Some(progress))
}

pub(super) fn discard_progress(project: &Project) -> Result<()> {
    save_progress(&HostFiles { project }, None)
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
fn stitch_cross_batch_calls(graph: &mut Graph, fresh_ids: &BTreeSet<String>) {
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
        if anchor.excerpt.len() > 2048 || anchor.excerpt.is_empty() {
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

fn add_fragment(
    previous: Option<&Graph>,
    mut piece: Graph,
    next_cursor: usize,
    total: usize,
    listing: &str,
) -> Result<Graph> {
    if let Some(previous) = previous {
        if previous.project.id != piece.project.id || previous.project.root != piece.project.root {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "批次的项目来源不一致",
            ));
        }
        let mut nodes: BTreeSet<_> = piece.nodes.iter().map(|n| n.id.clone()).collect();
        for item in &previous.nodes {
            if nodes.insert(item.id.clone()) {
                piece.nodes.push(item.clone());
            }
        }
        let mut edges: BTreeSet<_> = piece.edges.iter().map(|e| e.id.clone()).collect();
        for item in &previous.edges {
            if edges.insert(item.id.clone()) {
                piece.edges.push(item.clone());
            }
        }
        let mut packages: BTreeSet<_> = piece.packages.iter().map(|p| p.id.clone()).collect();
        for item in &previous.packages {
            if packages.insert(item.id.clone()) {
                piece.packages.push(item.clone());
            }
        }
        piece.coverage.files_analyzed += previous.coverage.files_analyzed;
        piece.coverage.files_discovered = piece
            .coverage
            .files_discovered
            .max(previous.coverage.files_discovered);
        piece.coverage.truncated |= previous.coverage.truncated;
        piece
            .coverage
            .errors
            .extend(previous.coverage.errors.clone());
        piece
            .coverage
            .limitations
            .extend(previous.coverage.limitations.clone());
        for exceeded in &previous.coverage.budget_exceeded {
            piece.coverage.record_budget(
                &exceeded.code,
                exceeded.limit,
                exceeded.observed,
                &exceeded.unit,
            );
        }
    }
    // 相同的模块入口会在每批重读以建立准确命名空间，覆盖数必须按
    // 实际唯一物理文件统计，而不是累计各批重复读取次数。
    let unique_files: BTreeSet<_> = piece
        .nodes
        .iter()
        .filter(|node| node.kind == "file" && !node.external)
        .filter_map(|node| node.source.as_ref().map(|a| a.path.as_str()))
        .collect();
    piece.coverage.files_analyzed = unique_files.len();
    piece.coverage.truncated = true;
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
    let fresh_ids = if let Some(previous) = previous {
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
    stitch_cross_batch_calls(&mut piece, &fresh_ids);
    piece.snapshot_id = stable_id(
        "atlas-batch-snapshot",
        &format!("{}:{next_cursor}:{total}", listing),
    );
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

impl AtlasBridge {
    /// 中小项目继续使用现有完整语义关联；大项目只调度，不在 ready/refresh 消息内同步扫描。
    pub(super) fn begin_bounded_refresh(
        &mut self,
        session: &mut Session,
        project: &Project,
        explicit: bool,
    ) -> Result<()> {
        if let Some(progress) = &session.progress
            && !explicit
        {
            session.status = "loading".into();
            host::schedule(&analysis_timer(&progress.project_id), 250)?;
            return Ok(());
        }
        if explicit {
            session.progress = None;
            session.staging_graph = None;
            save_progress(&HostFiles { project }, None)?;
        }
        let focused = self.file_analysis_roots.get(&session.root);
        // 用原生宿主文件列表探测，不在 Wasm 中读取源码；只做一次最多33项的查询。
        let is_small = project
            .find_files("**/*.rs", (BATCH_FILES + 1) as u32)?
            .len()
            <= BATCH_FILES;
        if is_small || session.workspace.config.analysis.max_files <= BATCH_FILES {
            return self.refresh(session, project);
        }
        let progress = AnalysisProgress {
            project_id: session.workspace.config.project_id.clone(),
            config_hash: config_hash(&session.workspace.config.analysis),
            listing_hash: String::new(),
            snapshot_id: String::new(),
            cursor: 0,
            total: 0,
            scope: focused.cloned(),
        };
        save_progress(&HostFiles { project }, Some(&progress))?;
        session.progress = Some(progress);
        session.status = "loading".into();
        session.dirty = true;
        self.post(None, "state", self.state(session))?;
        host::schedule(&analysis_timer(&session.workspace.config.project_id), 250)?;
        Ok(())
    }

    pub(super) fn advance_bounded_refresh(
        &mut self,
        session: &mut Session,
        project: &Project,
    ) -> Result<()> {
        let Some(mut progress) = session.progress.clone() else {
            return Ok(());
        };
        if progress.config_hash != config_hash(&session.workspace.config.analysis) {
            return Err(BridgeError::new(
                "ANALYSIS_CHECKPOINT",
                "模型或分析配置已变化，不能继续旧分析",
            ));
        }
        let task = host::begin_task("Atlas：分批分析 Rust 源码", true);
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
                "本次扫描没有可分析的 Rust 源文件",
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
        let part = part.map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        let next_cursor = (progress.cursor + BATCH_FILES).min(page.total);
        let previous = if progress.cursor == 0 {
            None
        } else {
            session.staging_graph.as_ref()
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
        let files = HostFiles { project };
        // 先保存新阶段图，再保存进度游标。与已显示的正式图分离：
        // 旧的上下游关系在新图完成前不消失，插件重启后也能继续阶段分析。
        let storage = AtlasStore::new(&files, &session.root);
        if next_cursor < page.total {
            storage.cache_staging_graph(&graph)?;
            save_progress(&files, Some(&progress))?;
            session.staging_graph = Some(graph.clone());
            // 无历史地图时允许显示已明确标注部分覆盖的阶段图。
            if session.graph.is_none() {
                session.graph = Some(graph);
            }
        } else {
            storage.cache_graph(&graph)?;
            save_progress(&files, None)?;
            session.graph = Some(graph);
            session.staging_graph = None;
        }
        session.progress = (next_cursor < page.total).then_some(progress);
        session.dirty = false;
        session.warnings = warnings;
        session.status = if session.progress.is_some() {
            "loading".into()
        } else {
            "partial".into()
        };
        task.report(
            next_cursor as u32,
            Some(page.total as u32),
            Some("分批分析已保存"),
        );
        self.post(None, "state", self.state(session))?;
        if session.progress.is_some() {
            host::schedule(&analysis_timer(&session.workspace.config.project_id), 250)?;
        }
        // 始终保留真实部分覆盖标签，绝不把未解析的跨批关系伪装为完整。
        let _ = discovered;
        Ok(())
    }
}
