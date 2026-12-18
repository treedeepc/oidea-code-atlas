//! 默认只枚举真实路径；源码与关系按用户选择的范围读取，不恢复旧的整仓大图。
//! 每次展示一个有独立真实快照的有界分析片，再补无源码锚点的目录骨架。
use super::*;
use std::collections::VecDeque;

const CATALOG_FILES: usize = 10_000;
const PAGE_FILES: usize = 16;
const SOURCE_INPUT_FILES: usize = batch_schedule::MAX_TARGETS;
const MANIFEST_INPUT_FILES: usize = 8;
const INPUT_BYTES: usize = 8 * 1024 * 1024;
const WORKING_EDGE_BYTES: usize = 4 * 1024 * 1024;
const WORKING_GRAPH_BYTES: usize = 12 * 1024 * 1024;
// Cache records wrap a bounded graph; this allowance must not enlarge the graph itself.
const CACHE_RECORD_BYTES: usize = WORKING_GRAPH_BYTES + 4 * 1024;
const CACHE_SLOTS: usize = 4;
// 分批上下文与工作区身份规则变化后重建片段，避免混用旧版包名与覆盖结果。
const CACHE_VERSION: u32 = 6;

#[derive(Default)]
pub(super) struct DemandState {
    initialized: bool,
    paths: Vec<String>,
    manifests: Vec<String>,
    config_hash: String,
    listing_hash: String,
    pub(super) analysis_usage: Option<Value>,
}

impl DemandState {
    pub(super) fn register_ai_sources(&mut self, sources: &[String]) {
        self.paths.extend(sources.iter().cloned());
        self.paths.sort();
        self.paths.dedup();
    }
    pub(super) fn known_paths(&self) -> BTreeSet<String> {
        self.paths
            .iter()
            .chain(self.manifests.iter())
            .cloned()
            .collect()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CachedFragment {
    version: u32,
    fingerprint: String,
    graph_hash: String,
    graph: Graph,
}

pub(super) fn effective_config(saved: &AnalysisConfig) -> AnalysisConfig {
    let mut config = saved.clone();
    config.max_files = config
        .max_files
        .min(SOURCE_INPUT_FILES + MANIFEST_INPUT_FILES);
    config.max_total_bytes = config.max_total_bytes.min(INPUT_BYTES);
    config.max_nodes = config.max_nodes.min(6000);
    config.max_edges = config.max_edges.min(24_000);
    config.max_node_bytes = config.max_node_bytes.min(6 * 1024 * 1024);
    config.max_edge_bytes = config.max_edge_bytes.min(WORKING_EDGE_BYTES);
    config.max_graph_bytes = config.max_graph_bytes.min(WORKING_GRAPH_BYTES);
    config
}

/// 分层阅读使用与普通按需一致的每批 12 MiB 图/6000 节点安全界限，
/// 但允许批次之间累积项目配置中的文件数和读取字节账本；避免固定 40 文件后无法再前进。
pub(super) fn cumulative_config(saved: &AnalysisConfig) -> AnalysisConfig {
    let mut config = effective_config(saved);
    config.max_files = saved.max_files;
    config.max_total_bytes = saved.max_total_bytes;
    config
}

// 用与图传输相同的 serde 编码计数；不为统计额外分配完整 JSON 缓冲区。
#[derive(Default)]
struct JsonByteCounter(usize);

impl std::io::Write for JsonByteCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len())
            .ok_or_else(|| std::io::Error::other("JSON byte count overflow"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_bytes<T: serde::Serialize + ?Sized>(value: &T) -> Result<usize> {
    let mut count = JsonByteCounter::default();
    serde_json::to_writer(&mut count, value)
        .map_err(|error| BridgeError::new("SERIALIZE_ERROR", error.to_string()))?;
    Ok(count.0)
}

// 仅测本次真实输入和分析片；目录骨架不是已解析源码，不能混入这组预算用量。
// 结果绑定来源快照后保存在 DemandState，普通 state/selection 更新不重新遍历图。
pub(super) fn measure_usage(input: &ProjectInput, graph: &Graph) -> Result<Value> {
    Ok(json!({
        "projectId": graph.project.id,
        "snapshotId": graph.snapshot_id,
        "values": {
            "maxFiles": input.files.len(),
            "maxFileBytes": input.files.iter().map(|file| file.text.len()).max().unwrap_or(0),
            "maxTotalBytes": input.files.iter().map(|file| file.text.len()).sum::<usize>(),
            "maxNodes": graph.nodes.len(),
            "maxEdges": graph.edges.len(),
            "maxNodeBytes": json_bytes(&graph.nodes)?,
            "maxEdgeBytes": json_bytes(&graph.edges)?,
            "maxGraphBytes": json_bytes(graph)?,
        },
    }))
}

fn config_hash(config: &AnalysisConfig) -> String {
    stable_id(
        "demand-config",
        &format!(
            "multilanguage-inputs-v4-polyglot\0{}",
            serde_json::to_string(config).unwrap_or_default()
        ),
    )
}

fn pending_id(project: &str, kind: &str, path: &str) -> String {
    if kind == "directory" && path.is_empty() {
        stable_id("project-node", project)
    } else {
        stable_id("pending-source", &format!("{project}\0{kind}\0{path}"))
    }
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn catalog_graph(session: &Session) -> Graph {
    let id = &session.workspace.config.project_id;
    let mut graph = Graph {
        schema_version: SCHEMA_VERSION,
        snapshot_id: stable_id(
            "catalog-snapshot",
            &format!(
                "{id}\0{}\0{}",
                session.demand.listing_hash, session.demand.config_hash
            ),
        ),
        project: ProjectInfo {
            id: id.clone(),
            root: session.root.clone(),
            name: session.root.rsplit('/').next().unwrap_or("项目").into(),
            language: language::project_language(session.demand.paths.iter().map(String::as_str))
                .into(),
        },
        config: session.workspace.config.analysis.clone(),
        ..Default::default()
    };
    let mut directories = BTreeSet::from([String::new()]);
    for path in &session.demand.paths {
        let mut directory = parent_path(path);
        while !directory.is_empty() {
            directories.insert(directory.to_string());
            directory = parent_path(directory);
        }
    }
    for directory in directories {
        let root = directory.is_empty();
        let node_id = pending_id(id, "directory", &directory);
        let parent = (!root).then(|| pending_id(id, "directory", parent_path(&directory)));
        graph.nodes.push(GraphNode {
            id: node_id.clone(),
            name: if root {
                graph.project.name.clone()
            } else {
                directory.rsplit('/').next().unwrap_or(&directory).into()
            },
            qualified_name: directory.clone(),
            kind: if root { "project" } else { "directory" }.into(),
            parent_id: parent.clone(),
            pending_source: Some(PendingSource {
                path: directory,
                kind: "directory".into(),
            }),
            summary: "真实目录；展开仅浏览结构，可显式分析此目录".into(),
            ..Default::default()
        });
        if let Some(parent) = parent {
            graph.edges.push(catalog_edge(&parent, &node_id));
        }
    }
    for path in &session.demand.paths {
        let node_id = pending_id(id, "file", path);
        let parent = pending_id(id, "directory", parent_path(path));
        graph.nodes.push(GraphNode {
            id: node_id.clone(),
            name: path.rsplit('/').next().unwrap_or(path).into(),
            qualified_name: path.clone(),
            kind: "file".into(),
            parent_id: Some(parent.clone()),
            pending_source: Some(PendingSource {
                path: path.clone(),
                kind: "file".into(),
            }),
            summary: "尚未解析；点击后读取此文件及必要的模块入口".into(),
            ..Default::default()
        });
        graph.edges.push(catalog_edge(&parent, &node_id));
    }
    graph.coverage.files_discovered = session.demand.paths.len() + session.demand.manifests.len();
    graph.coverage.truncated = true;
    graph.coverage.limitations.push(
        "on-demand-catalog: 仅列出目录和文件，未读取源码；函数、类型和调用关系按需解析。".into(),
    );
    graph
}

fn catalog_edge(from: &str, to: &str) -> GraphEdge {
    GraphEdge {
        id: stable_id("catalog-contains", &format!("{from}\0{to}")),
        from: from.into(),
        to: to.into(),
        kind: "contains".into(),
        confidence: "confirmed".into(),
        evidence: "真实项目文件清单中的目录包含关系".into(),
        ..Default::default()
    }
}

pub(super) fn detach_catalog(mut graph: Graph) -> Graph {
    graph.nodes.retain_mut(|node| {
        if node.kind == "project"
            && node
                .pending_source
                .as_ref()
                .is_some_and(|pending| pending.kind == "directory" && pending.path.is_empty())
        {
            node.pending_source = None;
            return true;
        }
        node.pending_source.is_none()
    });
    let retained: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.as_str()).collect();
    graph.edges.retain(|edge| {
        !edge.id.starts_with("catalog-contains-")
            && retained.contains(edge.from.as_str())
            && retained.contains(edge.to.as_str())
    });
    graph
        .coverage
        .limitations
        .retain(|line| !line.starts_with("on-demand-scope:"));
    graph
}

/// 已完成的本层目录与仍待解析的子目录分别标记，不依赖全项目任务终态。
pub(super) fn mark_layer_complete(graph: &mut Graph, path: &str) {
    for node in &mut graph.nodes {
        if matches!(node.kind.as_str(), "directory" | "project")
            && (node
                .pending_source
                .as_ref()
                .is_some_and(|p| p.kind == "directory" && p.path == path)
                || node.qualified_name == path)
        {
            node.pending_source = None;
            node.summary = "当前层已解析；直接子文件已合并，子目录仍待解析".into();
        }
    }
}

pub(super) fn attach_catalog(mut graph: Graph, session: &Session) -> Graph {
    let catalog = catalog_graph(session);
    graph.project.language =
        language::project_language(session.demand.paths.iter().map(String::as_str)).into();
    graph.coverage.files_discovered = graph
        .coverage
        .files_discovered
        .max(catalog.coverage.files_discovered);
    graph.coverage.truncated = true;
    graph.coverage.limitations.push(
        "on-demand-scope: 当前快照只包含本次范围及必要入口；其余目录和文件仍是无源码锚点的清单。"
            .into(),
    );
    // The source core gets priority. Directory placeholders use only remaining resident
    // capacity; filling a reading window must not prevent opening another real file.
    let mut remaining = graph
        .config
        .max_graph_bytes
        .min(WORKING_GRAPH_BYTES)
        .saturating_sub(
            json_bytes(&graph)
                .unwrap_or(usize::MAX)
                .saturating_add(4096),
        );
    let mut catalog_limited = false;
    let actual_files: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == "file" && !node.external)
        .filter_map(|node| {
            node.source
                .as_ref()
                .map(|source| (source.path.clone(), node.id.clone()))
        })
        .collect();
    let mut node_ids: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.clone()).collect();
    let mut replacement = BTreeMap::new();
    for node in catalog.nodes {
        if node.kind == "project"
            && let Some(existing) = graph.nodes.iter_mut().find(|existing| {
                existing.id == node.id && existing.kind == "project" && existing.source.is_none()
            })
        {
            // 真实项目根同时提供目录入口，保留其名称、说明和源码图身份。
            if !existing.summary.starts_with("当前层已解析") {
                existing.pending_source = node.pending_source.clone();
            }
            continue;
        }
        if let Some(pending) = &node.pending_source
            && pending.kind == "file"
            && let Some(actual) = actual_files.get(&pending.path)
        {
            replacement.insert(node.id, actual.clone());
            continue;
        }
        if !node_ids.contains(&node.id) {
            let bytes = json_bytes(&node).unwrap_or(usize::MAX).saturating_add(1);
            if bytes > remaining
                || graph.nodes.len() >= graph.config.max_nodes
                || node
                    .parent_id
                    .as_ref()
                    .is_some_and(|parent| !node_ids.contains(parent))
            {
                catalog_limited = true;
                continue;
            }
            remaining -= bytes;
            node_ids.insert(node.id.clone());
            graph.nodes.push(node);
        }
    }
    let mut edge_ids: BTreeSet<_> = graph.edges.iter().map(|edge| edge.id.clone()).collect();
    for mut edge in catalog.edges {
        if let Some(actual) = replacement.get(&edge.to) {
            edge.to.clone_from(actual);
            edge.id = stable_id("catalog-contains", &format!("{}\0{}", edge.from, edge.to));
        }
        if node_ids.contains(&edge.from)
            && node_ids.contains(&edge.to)
            && !edge_ids.contains(&edge.id)
        {
            let bytes = json_bytes(&edge).unwrap_or(usize::MAX).saturating_add(1);
            if bytes > remaining || graph.edges.len() >= graph.config.max_edges {
                catalog_limited = true;
                continue;
            }
            remaining -= bytes;
            edge_ids.insert(edge.id.clone());
            graph.edges.push(edge);
        }
    }
    if catalog_limited {
        graph.coverage.limitations.push(
            "catalog-working-set: 部分未解析目录占位未载入当前阅读窗口；真实源码核心优先保留，清单可按范围继续浏览。".into());
    }
    graph
}

/// 单文件/单层右键结果合成一张有上限的可复用源码图。
/// 目录占位从已有地图剥离后重新根据当前真实清单挂载，避免“解析当前”反复生成重复节点。
fn combine_reading_fragments(previous: Graph, mut next: Graph) -> Result<Graph> {
    let previous = detach_catalog(previous);
    if previous.project.id != next.project.id
        || normalize_root(&previous.project.root) != normalize_root(&next.project.root)
        || serde_json::to_value(&previous.config).ok() != serde_json::to_value(&next.config).ok()
    {
        return Ok(next);
    }
    let old_files = previous.coverage.files_analyzed;
    let completed_layers: BTreeSet<String> = previous
        .nodes
        .iter()
        .filter(|node| {
            ["directory", "project"].contains(&node.kind.as_str())
                && node.summary.starts_with("当前层已解析")
        })
        .map(|node| {
            if node.kind == "project" {
                String::new()
            } else {
                node.qualified_name.clone()
            }
        })
        .collect();
    let mut nodes: BTreeMap<String, GraphNode> = previous
        .nodes
        .into_iter()
        .map(|node| (node.id.clone(), node))
        .collect();
    let fresh: BTreeSet<_> = next.nodes.iter().map(|n| n.id.clone()).collect();
    for node in std::mem::take(&mut next.nodes) {
        nodes.insert(node.id.clone(), node);
    }
    let mut edges: BTreeMap<String, GraphEdge> = previous
        .edges
        .into_iter()
        .map(|edge| (edge.id.clone(), edge))
        .collect();
    for edge in std::mem::take(&mut next.edges) {
        edges.insert(edge.id.clone(), edge);
    }
    let mut packages: BTreeMap<String, PackageIdentity> = previous
        .packages
        .into_iter()
        .map(|package| (package.id.clone(), package))
        .collect();
    for package in std::mem::take(&mut next.packages) {
        packages.insert(package.id.clone(), package);
    }
    next.nodes = nodes.into_values().collect();
    next.project.language = language::project_language(
        next.nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .map(|source| source.path.as_str()),
    )
    .into();
    for path in completed_layers {
        mark_layer_complete(&mut next, &path);
    }
    next.edges = edges.into_values().collect();
    next.packages = packages.into_values().collect();
    next.coverage.files_discovered = next
        .coverage
        .files_discovered
        .max(previous.coverage.files_discovered);
    next.coverage.files_analyzed = old_files.max(next.coverage.files_analyzed);
    next.coverage.errors.extend(previous.coverage.errors);
    next.coverage
        .limitations
        .extend(previous.coverage.limitations);
    next.coverage.errors.sort();
    next.coverage.errors.dedup();
    next.coverage.limitations.sort();
    next.coverage.limitations.dedup();
    // 由已解析真实文件的哈希集合决定复合快照；反复解析同一未变更文件保持幂等。
    let file_identities: BTreeSet<_> = next
        .nodes
        .iter()
        .filter(|node| node.kind == "file" && !node.external)
        .filter_map(|node| node.source.as_ref())
        .map(|source| {
            (
                source.path.as_str(),
                source.content_hash.as_str(),
                source.unsaved,
            )
        })
        .collect();
    next.snapshot_id = stable_id(
        "demand-reading-cumulative",
        &format!("{}:{:?}", next.project.id, file_identities),
    );
    for node in &mut next.nodes {
        if let Some(source) = &mut node.source {
            source.snapshot_id.clone_from(&next.snapshot_id);
        }
    }
    for edge in &mut next.edges {
        if let Some(source) = &mut edge.source {
            source.snapshot_id.clone_from(&next.snapshot_id);
        }
    }
    incremental::stitch_cross_batch_calls(&mut next, &fresh);
    if next.nodes.len() > next.config.max_nodes
        || next.edges.len() > next.config.max_edges
        || json_bytes(&next)? > next.config.max_graph_bytes.min(WORKING_GRAPH_BYTES)
    {
        return Err(BridgeError::new(
            "ANALYSIS_MEMORY_BUDGET",
            "累计解析图达到本次阅读工作集上限；当前结果已保留，可缩小范围继续分层阅读",
        ));
    }
    Ok(next)
}

/// 只在用户明确继续解析时验证和载入上次已保存图；ready 本身始终只列目录。
pub(super) fn reusable_cache(project: &Project, session: &Session) -> Option<Graph> {
    let files = HostFiles { project };
    let graph = AtlasStore::new(&files, &session.root)
        .load_cached_graph()
        .ok()??;
    if graph.project.id != session.workspace.config.project_id
        || normalize_root(&graph.project.root) != normalize_root(&session.root)
        || (serde_json::to_value(&graph.config).ok()
            != serde_json::to_value(cumulative_config(&session.workspace.config.analysis)).ok()
            && serde_json::to_value(&graph.config).ok()
                != serde_json::to_value(effective_config(&session.workspace.config.analysis)).ok())
        || graph.coverage.files_analyzed == 0
        || graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("configuration-anchor-limit:"))
    {
        return None;
    }
    // 两种合法工作窗口都可来自当前规则；旧规则的锚点仅保留为历史证据。
    let current_configs = [
        analysis::config_fingerprint(&effective_config(&session.workspace.config.analysis)),
        analysis::config_fingerprint(&cumulative_config(&session.workspace.config.analysis)),
    ];
    // 旧片的哈希和 unsaved 来源都必须再次核验；避免重载后静默把历史源码当成当前快照。
    let open: BTreeSet<_> = host::open_editors()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|editor| relative_path(&session.root, &editor.path))
        .collect();
    let mut validated = BTreeSet::new();
    for anchor in graph
        .nodes
        .iter()
        .filter_map(|node| node.source.as_ref())
        .chain(graph.edges.iter().filter_map(|edge| edge.source.as_ref()))
    {
        if anchor.project_id != graph.project.id
            || !current_configs.contains(&anchor.analysis_config)
        {
            return None;
        }
        if anchor.unsaved && !open.contains(&anchor.path) {
            return None;
        }
        let key = (
            anchor.path.as_str(),
            anchor.content_hash.as_str(),
            anchor.unsaved,
        );
        if !validated.insert(key) {
            continue;
        }
        if !session.demand.known_paths().contains(&anchor.path)
            && !project.exists(&anchor.path).ok()?
        {
            return None;
        }
        let source = project.read_file(&anchor.path).ok()?;
        if source.len() > session.workspace.config.analysis.max_file_bytes
            || content_hash(&source) != anchor.content_hash
        {
            return None;
        }
        let unsaved = open.contains(&anchor.path)
            && project.read_bytes(&anchor.path).map_or(true, |bytes| {
                String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}') != source
            });
        if unsaved != anchor.unsaved {
            return None;
        }
    }
    Some(graph)
}

fn valid_selection(session: &Session, selection: &AnalysisSelection) -> Result<AnalysisSelection> {
    if !matches!(selection.kind.as_str(), "file" | "directory" | "package") {
        return Err(BridgeError::new(
            "INVALID_SCOPE",
            "按需范围必须是当前项目的文件或目录",
        ));
    }
    let path = if !selection.is_file() && selection.path.is_empty() {
        String::new()
    } else {
        relative_path(&session.root, &selection.path)
            .ok_or_else(|| BridgeError::new("INVALID_PATH", "按需路径必须在当前项目内"))?
    };
    if excluded(&path, &session.workspace.config.analysis)
        || (selection.is_file() && !is_source_path(&path))
    {
        return Err(BridgeError::new(
            "INVALID_PATH",
            "此路径不属于可读取的源码范围",
        ));
    }
    Ok(AnalysisSelection {
        path,
        ..selection.clone()
    })
}

pub(super) struct ContextInputs {
    pub sources: Vec<String>,
    pub manifests: Vec<String>,
    pub limitations: Vec<String>,
    pub requirements: BTreeMap<String, Vec<String>>,
}

pub(super) fn context_warning(
    targets: &[String],
    reason: &str,
    path: &str,
    limit: u64,
    observed: u64,
) -> String {
    let selected = targets
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "context-incomplete: targets=[{selected}]; reason={reason}; limit={limit}; observed>={observed}; context={path:?}; 本批仅保留有界邻居，未读取的跨文件关系仍为未知，后续目标继续分析"
    )
}

pub(super) fn context_is_available(
    path: &str,
    requirements: &BTreeMap<String, Vec<String>>,
    files: &[InputFile],
) -> bool {
    requirements.get(path).is_none_or(|required| {
        required
            .iter()
            .all(|path| files.iter().any(|file| &file.path == path))
    })
}

pub(super) fn required_context_error(path: &str, error: Error) -> BridgeError {
    let error: BridgeError = error.into();
    BridgeError::new(
        &error.code,
        format!(
            "目标的必要包/配置 {path:?} 无法读取，未回退到其它包或配置：{}",
            error.message
        ),
    )
}

/// Keep the nearest package identity and module configuration before optional neighbours.
/// Rust may inherit from any ancestor workspace, not only a manifest at the project root.
pub(super) fn required_manifests(
    project: &Project,
    config: &AnalysisConfig,
    path: &str,
) -> Result<Vec<String>> {
    if language::is_jvm_path(path) {
        return required_java_manifests(project, config, path);
    }
    if language::is_polyglot_path(path) {
        return required_polyglot_manifests(project, config, path);
    }
    let rust = path.ends_with(".rs");
    let mut directory = parent_path(path);
    let mut manifests = Vec::new();
    let mut package_found = false;
    let mut config_found = false;
    for _ in 0..64 {
        let names: &[&str] = if rust {
            &["Cargo.toml"]
        } else {
            &["package.json", "tsconfig.json", "jsconfig.json"]
        };
        let mut found_config_here = false;
        for name in names {
            if !rust
                && ((*name == "package.json" && package_found)
                    || (*name != "package.json" && config_found))
            {
                continue;
            }
            let candidate = if directory.is_empty() {
                (*name).into()
            } else {
                format!("{directory}/{name}")
            };
            if !excluded(&candidate, config) && project.exists(&candidate)? {
                manifests.push(candidate);
                if *name == "package.json" {
                    package_found = true;
                } else if !rust {
                    found_config_here = true;
                }
            }
        }
        config_found |= found_config_here;
        if directory.is_empty() || (!rust && package_found && config_found) {
            return Ok(manifests);
        }
        directory = parent_path(directory);
    }
    Err(BridgeError::new(
        "WORKING_SET_LIMIT",
        format!(
            "目标 {path:?} 的必要包/配置祖先超过规划边界（limit=64，observed>=65）；未猜测包身份，已提交结果保留"
        ),
    ))
}

// Java package identity is bound to supplied build descriptors. Ancestor Maven
// descriptors and Gradle settings are retained for provenance; no build is run.
fn required_java_manifests(
    project: &Project,
    config: &AnalysisConfig,
    path: &str,
) -> Result<Vec<String>> {
    let mut directory = parent_path(path);
    let mut manifests = Vec::new();
    let mut module_found = false;
    for _ in 0..64 {
        let mut found_here = false;
        for name in language::JAVA_MANIFEST_NAMES {
            if module_found && matches!(*name, "build.gradle" | "build.gradle.kts") {
                continue;
            }
            let candidate = if directory.is_empty() {
                (*name).to_string()
            } else {
                format!("{directory}/{name}")
            };
            if !excluded(&candidate, config) && project.exists(&candidate)? {
                found_here |= matches!(*name, "pom.xml" | "build.gradle" | "build.gradle.kts");
                manifests.push(candidate);
            }
        }
        module_found |= found_here;
        if directory.is_empty() {
            return Ok(manifests);
        }
        directory = parent_path(directory);
    }
    Err(BridgeError::new(
        "WORKING_SET_LIMIT",
        format!(
            "目标 {path:?} 的 JVM 模块/构建清单祖先超过规划边界（limit=64，observed>=65）；已提交结果保留"
        ),
    ))
}

fn required_polyglot_manifests(
    project: &Project,
    config: &AnalysisConfig,
    path: &str,
) -> Result<Vec<String>> {
    let family = if language::is_native_path(path) || language::is_objc_path(path) {
        "native"
    } else {
        language::language_id(path).unwrap_or("")
    };
    let mut directory = parent_path(path);
    let mut manifests = BTreeSet::new();
    for _ in 0..64 {
        for name in language::MANIFEST_NAMES.iter().copied().filter(|name| {
            language::manifest_family(name) == Some(family)
                && (language::is_package_manifest(name)
                    || matches!(
                        *name,
                        "Directory.Build.props"
                            | "Directory.Build.targets"
                            | "Directory.Packages.props"
                            | "packages.config"
                            | "go.work"
                    ))
        }) {
            let candidate = if directory.is_empty() {
                name.into()
            } else {
                format!("{directory}/{name}")
            };
            if !excluded(&candidate, config) && project.exists(&candidate)? {
                manifests.insert(candidate);
            }
        }
        let suffixes: &[&str] = match family {
            "csharp" => &["csproj"],
            "native" => &["vcxproj", "podspec"],
            "haskell" => &["cabal"],
            _ => &[],
        };
        for suffix in suffixes {
            let glob = if directory.is_empty() {
                format!("*.{suffix}")
            } else {
                format!("{directory}/*.{suffix}")
            };
            let found = project.find_files(&glob, 65)?;
            if found.len() >= 65 {
                return Err(BridgeError::new(
                    "WORKING_SET_LIMIT",
                    format!(
                        "目录 {directory:?} 的项目清单超过 64 份，无法确认唯一包归属；已保留先前结果"
                    ),
                ));
            }
            let root = project.root()?;
            for found in found {
                if let Some(candidate) = relative_path(&root, &found)
                    && parent_path(&candidate) == directory
                    && !excluded(&candidate, config)
                {
                    manifests.insert(candidate);
                }
            }
        }
        if family == "native" {
            // Xcode keeps the manifest inside a bundle beside its source tree.
            // Admit only bundles immediately within this ancestor, even if a host
            // implements the glob more broadly than one directory segment.
            let glob = if directory.is_empty() {
                "*.xcodeproj/project.pbxproj".into()
            } else {
                format!("{directory}/*.xcodeproj/project.pbxproj")
            };
            let found = project.find_files(&glob, 65)?;
            if found.len() >= 65 {
                return Err(BridgeError::new(
                    "WORKING_SET_LIMIT",
                    format!(
                        "目录 {directory:?} 的 Xcode 项目清单超过 64 份，无法确认唯一包归属；已保留先前结果"
                    ),
                ));
            }
            let root = project.root()?;
            for found in found {
                if let Some(candidate) = relative_path(&root, &found) {
                    let bundle = parent_path(&candidate);
                    if candidate.ends_with("/project.pbxproj")
                        && bundle.ends_with(".xcodeproj")
                        && parent_path(bundle) == directory
                        && !excluded(&candidate, config)
                    {
                        manifests.insert(candidate);
                    }
                }
            }
        }
        if manifests.len() > 128 {
            return Err(BridgeError::new(
                "WORKING_SET_LIMIT",
                "必要构建清单超过 128 份；未猜测包身份，已保留先前结果",
            ));
        }
        if directory.is_empty() {
            return Ok(manifests.into_iter().collect());
        }
        directory = parent_path(directory);
    }
    Err(BridgeError::new(
        "WORKING_SET_LIMIT",
        format!("目标 {path:?} 的必要构建清单祖先超过 64 层；已保留先前结果"),
    ))
}

struct ContextCollector<'a> {
    project: &'a Project,
    config: &'a AnalysisConfig,
    targets: &'a [String],
    sources: BTreeSet<String>,
    manifests: BTreeSet<String>,
    bytes: u64,
    limitations: BTreeMap<&'static str, String>,
    requirements: BTreeMap<String, Vec<String>>,
}

impl ContextCollector<'_> {
    fn notice(&mut self, reason: &'static str, path: &str, limit: u64, observed: u64) {
        self.limitations
            .entry(reason)
            .or_insert_with(|| context_warning(self.targets, reason, path, limit, observed));
    }

    fn byte_limit(&self) -> u64 {
        self.config.max_total_bytes.min(INPUT_BYTES) as u64
    }

    /// A neighbour and its own identity/configuration are admitted together.
    /// Never use a neighbouring package/configuration that will not be in the actual input.
    fn source(&mut self, path: &str) -> bool {
        if self.sources.contains(path) || excluded(path, self.config) || !is_source_path(path) {
            return false;
        }
        if self.sources.len() >= SOURCE_INPUT_FILES {
            self.notice(
                "source-files",
                path,
                SOURCE_INPUT_FILES as u64,
                self.sources.len() as u64 + 1,
            );
            return false;
        }
        let stat = match self.project.stat(path) {
            Ok(stat) => stat,
            Err(_) => {
                self.notice("source-unavailable", path, 0, 1);
                return false;
            }
        };
        if stat.kind != FileKind::File {
            self.notice("source-not-file", path, 0, 1);
            return false;
        }
        if stat.size > self.config.max_file_bytes as u64 {
            self.notice(
                "source-bytes",
                path,
                self.config.max_file_bytes as u64,
                stat.size,
            );
            return false;
        }
        let required = match required_manifests(self.project, self.config, path) {
            Ok(paths) => paths,
            Err(error) => {
                if error.code == "WORKING_SET_LIMIT" {
                    self.notice("identity-depth", path, 64, 65);
                } else {
                    self.notice("identity-unavailable", path, 0, 1);
                }
                return false;
            }
        };
        let additional: Vec<_> = required
            .iter()
            .filter(|path| !self.manifests.contains(*path))
            .cloned()
            .collect();
        if self.manifests.len().saturating_add(additional.len()) > MANIFEST_INPUT_FILES {
            self.notice(
                "manifest-files",
                path,
                MANIFEST_INPUT_FILES as u64,
                self.manifests.len().saturating_add(additional.len()) as u64,
            );
            return false;
        }
        let mut added_bytes = stat.size;
        for manifest in &additional {
            let Ok(stat) = self.project.stat(manifest) else {
                self.notice("manifest-unavailable", manifest, 0, 1);
                return false;
            };
            if stat.kind != FileKind::File {
                self.notice("manifest-not-file", manifest, 0, 1);
                return false;
            }
            if stat.size > self.config.max_file_bytes as u64 {
                self.notice(
                    "manifest-bytes",
                    manifest,
                    self.config.max_file_bytes as u64,
                    stat.size,
                );
                return false;
            }
            added_bytes = added_bytes.saturating_add(stat.size);
        }
        if self.bytes.saturating_add(added_bytes) > self.byte_limit() {
            self.notice(
                "input-bytes",
                path,
                self.byte_limit(),
                self.bytes.saturating_add(added_bytes),
            );
            return false;
        }
        self.bytes = self.bytes.saturating_add(added_bytes);
        self.manifests.extend(additional);
        self.sources.insert(path.into());
        self.requirements.insert(path.into(), required);
        true
    }

    fn optional_manifest(&mut self, path: &str) {
        if self.manifests.contains(path) {
            return;
        }
        if self.manifests.len() >= MANIFEST_INPUT_FILES {
            self.notice(
                "manifest-files",
                path,
                MANIFEST_INPUT_FILES as u64,
                self.manifests.len() as u64 + 1,
            );
            return;
        }
        let Ok(stat) = self.project.stat(path) else {
            self.notice("manifest-unavailable", path, 0, 1);
            return;
        };
        if stat.kind != FileKind::File || stat.size > self.config.max_file_bytes as u64 {
            self.notice(
                "manifest-bytes",
                path,
                self.config.max_file_bytes as u64,
                stat.size,
            );
            return;
        }
        if self.bytes.saturating_add(stat.size) > self.byte_limit() {
            self.notice(
                "input-bytes",
                path,
                self.byte_limit(),
                self.bytes.saturating_add(stat.size),
            );
            return;
        }
        self.bytes = self.bytes.saturating_add(stat.size);
        self.manifests.insert(path.into());
    }
}

/// Expand one admitted candidate only. A bounded neighbour window is useful evidence,
/// not a requirement to fit the entire transitive import closure into the same call.
pub(super) fn context_paths(
    project: &Project,
    config: &AnalysisConfig,
    targets: &[String],
    known_paths: &BTreeSet<String>,
    required: &[String],
) -> Result<ContextInputs> {
    let mut collector = ContextCollector {
        project,
        config,
        targets,
        sources: targets.iter().cloned().collect(),
        manifests: required.iter().cloned().collect(),
        bytes: 0,
        limitations: BTreeMap::new(),
        requirements: BTreeMap::new(),
    };
    let mut target_limited = false;
    for path in collector.sources.iter().chain(collector.manifests.iter()) {
        let stat = project.stat(path)?;
        collector.bytes = collector.bytes.saturating_add(stat.size);
        target_limited |= stat.kind != FileKind::File || stat.size > config.max_file_bytes as u64;
    }
    // Leave actual target/required-input rejection to the reader, which records exact budgets.
    if target_limited || collector.bytes > collector.byte_limit() {
        return Ok(ContextInputs {
            sources: Vec::new(),
            manifests: required.to_vec(),
            limitations: Vec::new(),
            requirements: BTreeMap::new(),
        });
    }

    let mut locks = Vec::new();
    let mut directories = BTreeSet::new();
    for target in targets.iter().filter(|path| path.ends_with(".rs")) {
        let mut directory = parent_path(target);
        for _ in 0..64 {
            if directories.insert(directory.to_string()) {
                for name in ["mod.rs", "lib.rs", "main.rs"] {
                    let path = if directory.is_empty() {
                        name.into()
                    } else {
                        format!("{directory}/{name}")
                    };
                    if !excluded(&path, config) && project.exists(&path)? {
                        collector.source(&path);
                    }
                }
                if !directory.is_empty() {
                    let path = format!("{directory}.rs");
                    if !excluded(&path, config) && project.exists(&path)? {
                        collector.source(&path);
                    }
                }
                let lock = if directory.is_empty() {
                    "Cargo.lock".into()
                } else {
                    format!("{directory}/Cargo.lock")
                };
                if !excluded(&lock, config) && project.exists(&lock)? {
                    locks.push(lock);
                }
            }
            if directory.is_empty() {
                break;
            }
            directory = parent_path(directory);
        }
    }

    let mut known = known_paths.clone();
    known.extend(targets.iter().cloned());
    let mut markdown_index = None;
    let mut queue: VecDeque<_> = targets
        .iter()
        .filter(|path| !path.ends_with(".rs"))
        .cloned()
        .collect();
    let mut visited = BTreeSet::new();
    let mut loaded_configs = BTreeSet::new();
    let mut unavailable_configs = BTreeSet::new();
    let mut configs = Vec::new();
    let mut scanned_bytes = 0usize;
    while let Some(path) = queue.pop_front() {
        if !visited.insert(path.clone()) {
            continue;
        }
        // Only retained configs participate; failed nearest configs cannot fall through to aliases
        // from a farther ancestor while planning dependencies.
        let pending_configs: Vec<_> = collector
            .manifests
            .iter()
            .filter(|path| {
                matches!(
                    path.rsplit('/').next(),
                    Some("tsconfig.json" | "jsconfig.json")
                )
            })
            .filter(|path| !loaded_configs.contains(*path))
            .cloned()
            .collect();
        for config_path in pending_configs {
            loaded_configs.insert(config_path.clone());
            let limit = config.max_file_bytes.min(256 * 1024);
            let stat = match project.stat(&config_path) {
                Ok(stat) if stat.kind == FileKind::File => stat,
                _ => {
                    collector.notice("configuration-unavailable", &config_path, 0, 1);
                    unavailable_configs.insert(config_path);
                    continue;
                }
            };
            if stat.size > limit as u64 {
                collector.notice("configuration-bytes", &config_path, limit as u64, stat.size);
                unavailable_configs.insert(config_path);
                continue;
            }
            let text = match project.read_file(&config_path) {
                Ok(text) => text,
                Err(_) => {
                    collector.notice("configuration-unavailable", &config_path, 0, 1);
                    unavailable_configs.insert(config_path);
                    continue;
                }
            };
            if text.len() > limit {
                collector.notice(
                    "configuration-bytes",
                    &config_path,
                    limit as u64,
                    text.len() as u64,
                );
                unavailable_configs.insert(config_path);
                continue;
            }
            if scanned_bytes.saturating_add(text.len()) > INPUT_BYTES {
                collector.notice(
                    "planning-bytes",
                    &config_path,
                    INPUT_BYTES as u64,
                    scanned_bytes.saturating_add(text.len()) as u64,
                );
                unavailable_configs.insert(config_path);
                continue;
            }
            scanned_bytes += text.len();
            configs.push((config_path, text));
        }
        if required_manifests(project, config, &path)?
            .iter()
            .any(|path| unavailable_configs.contains(path))
        {
            continue;
        }
        let stat = match project.stat(&path) {
            Ok(stat) if stat.kind == FileKind::File => stat,
            _ => {
                collector.notice("source-unavailable", &path, 0, 1);
                continue;
            }
        };
        if stat.size > config.max_file_bytes as u64 {
            collector.notice(
                "source-bytes",
                &path,
                config.max_file_bytes as u64,
                stat.size,
            );
            continue;
        }
        if scanned_bytes.saturating_add(stat.size as usize) > INPUT_BYTES {
            collector.notice(
                "planning-bytes",
                &path,
                INPUT_BYTES as u64,
                (scanned_bytes as u64).saturating_add(stat.size),
            );
            continue;
        }
        let text = match project.read_file(&path) {
            Ok(text) => text,
            Err(_) => {
                collector.notice("source-unavailable", &path, 0, 1);
                continue;
            }
        };
        if text.len() > config.max_file_bytes {
            collector.notice(
                "source-bytes",
                &path,
                config.max_file_bytes as u64,
                text.len() as u64,
            );
            continue;
        }
        if scanned_bytes.saturating_add(text.len()) > INPUT_BYTES {
            collector.notice(
                "planning-bytes",
                &path,
                INPUT_BYTES as u64,
                scanned_bytes.saturating_add(text.len()) as u64,
            );
            continue;
        }
        scanned_bytes += text.len();
        if language::is_jvm_path(&path)
            || language::is_polyglot_path(&path)
            || language::is_markdown(&path)
        {
            let dependencies = if language::is_markdown(&path) {
                markdown_index
                    .get_or_insert_with(|| analysis::markdown::Index::new(known.iter()))
                    .dependencies(&path, &text)
            } else {
                analysis::static_dependency_paths(&path, &text, &known)
            };
            if dependencies.len() >= 128 {
                collector.notice("dependency-window", &path, 128, dependencies.len() as u64);
            }
            for dependency in dependencies.into_iter().take(128) {
                if collector.source(&dependency) {
                    queue.push_back(dependency);
                }
            }
            continue;
        }
        let dependencies = analysis::source_dependencies(&path, &text);
        if dependencies.len() >= 128 {
            collector.notice("dependency-window", &path, 128, dependencies.len() as u64);
        }
        for request in dependencies {
            let Some(dependency) = analysis::resolve_source_path(
                &request.resolution_path,
                &request.specifier,
                &known,
                &configs,
            ) else {
                continue;
            };
            if collector.source(&dependency) {
                queue.push_back(dependency);
            }
        }
    }
    // Locks improve dependency resolution but cannot displace a target's identity/configuration.
    for lock in locks {
        collector.optional_manifest(&lock);
    }
    Ok(ContextInputs {
        sources: collector
            .sources
            .into_iter()
            .filter(|path| !targets.contains(path))
            .collect(),
        manifests: collector.manifests.into_iter().collect(),
        limitations: collector.limitations.into_values().collect(),
        requirements: collector.requirements,
    })
}

fn collect_inputs(
    project: &Project,
    session: &Session,
    targets: &[String],
    single_file: bool,
    task: &host::Task,
) -> Result<(ProjectInput, Vec<String>)> {
    let config = effective_config(&session.workspace.config.analysis);
    let plan = scope::planned_inputs(
        project,
        &session.workspace.config.analysis,
        targets,
        &session.demand.known_paths(),
    )?;
    let targets = plan.targets;
    let paths = plan.paths;
    let mut warnings = plan.limitations;
    let required_manifests = plan.required_manifests;
    let context_requirements = plan.context_requirements;
    let open_paths: BTreeSet<_> = host::open_editors()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|editor| relative_path(&session.root, &editor.path))
        .collect();
    let mut files = Vec::new();
    let mut total_bytes = 0;
    for (index, path) in paths.iter().take(config.max_files).enumerate() {
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let optional = !targets.contains(path) && !required_manifests.contains(path);
        if optional && !context_is_available(path, &context_requirements, &files) {
            warnings.push(context_warning(
                &targets,
                "configuration-unavailable",
                path,
                0,
                1,
            ));
            continue;
        }
        task.report(index as u32, Some(paths.len() as u32), Some(path));
        if let Ok(stat) = project.stat(path)
            && (stat.kind != FileKind::File || stat.size > config.max_file_bytes as u64)
        {
            if required_manifests.contains(path) {
                return Err(BridgeError::new(
                    "SOURCE_CONTEXT_UNAVAILABLE",
                    format!(
                        "目标的必要包/配置 {path:?} 不是普通文件或超过读取上限；未回退到其它配置"
                    ),
                ));
            }
            if single_file && targets.first() == Some(path) {
                return Err(BridgeError::new(
                    "SOURCE_LIMIT",
                    "所选文件不是普通文件或超过单文件读取上限",
                ));
            }
            if optional {
                warnings.push(context_warning(
                    &targets,
                    "source-bytes",
                    path,
                    config.max_file_bytes as u64,
                    stat.size,
                ));
            } else {
                warnings.push(format!("按需读取跳过非普通文件或过大文件：{path}"));
            }
            continue;
        }
        let text = match project.read_file(path) {
            Ok(text) => text,
            Err(error) if required_manifests.contains(path) => {
                return Err(required_context_error(path, error));
            }
            Err(error) if single_file && targets.first() == Some(path) => return Err(error.into()),
            Err(error) => {
                if optional {
                    warnings.push(context_warning(&targets, "source-unavailable", path, 0, 1));
                } else {
                    warnings.push(format!("按需读取失败：{path}：{error}"));
                }
                continue;
            }
        };
        if text.len() > config.max_file_bytes || total_bytes + text.len() > config.max_total_bytes {
            if required_manifests.contains(path) {
                return Err(BridgeError::new(
                    "SOURCE_CONTEXT_UNAVAILABLE",
                    format!(
                        "目标的必要包/配置 {path:?} 实际内容超过本次读取边界；未回退到其它配置"
                    ),
                ));
            }
            if single_file && targets.first() == Some(path) {
                return Err(BridgeError::new(
                    "SOURCE_LIMIT",
                    "所选文件超过本次按需读取预算",
                ));
            }
            if optional {
                let (reason, limit, observed) = if text.len() > config.max_file_bytes {
                    ("source-bytes", config.max_file_bytes, text.len())
                } else {
                    (
                        "input-bytes",
                        config.max_total_bytes,
                        total_bytes + text.len(),
                    )
                };
                warnings.push(context_warning(
                    &targets,
                    reason,
                    path,
                    limit as u64,
                    observed as u64,
                ));
            } else {
                warnings.push(format!("按需读取预算已满，未读取：{path}"));
            }
            continue;
        }
        total_bytes += text.len();
        let unsaved = open_paths.contains(path)
            && project.read_bytes(path).map_or(true, |bytes| {
                String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}') != text
            });
        files.push(InputFile {
            path: path.clone(),
            text,
            unsaved,
        });
    }
    if !files.iter().any(|file| is_source_path(&file.path)) {
        return Err(BridgeError::new(
            "SOURCE_UNAVAILABLE",
            "所选范围没有可读取的源码",
        ));
    }
    let discovered = session
        .demand
        .paths
        .iter()
        .chain(session.demand.manifests.iter())
        .map(String::as_str)
        .chain(files.iter().map(|file| file.path.as_str()))
        .collect::<BTreeSet<_>>()
        .len();
    let mut initial_coverage = Coverage {
        files_discovered: discovered,
        truncated: true,
        limitations: vec![
            "on-demand-input: 只读取用户选择的有限源码及必要包清单、配置与祖先入口，不代表完整项目解析。"
                .into(),
        ],
        ..Default::default()
    };
    initial_coverage
        .limitations
        .extend(warnings.iter().cloned());
    Ok((
        ProjectInput {
            root: session.root.clone(),
            project_id: session.workspace.config.project_id.clone(),
            files,
            cargo_metadata: None,
            git_commit: None,
            config,
            initial_coverage,
        },
        warnings,
    ))
}

fn input_fingerprint(input: &ProjectInput, selection: Option<&AnalysisSelection>) -> String {
    let files: Vec<_> = input
        .files
        .iter()
        .map(|file| {
            json!({
                "path":file.path,"hash":content_hash(&file.text),"unsaved":file.unsaved
            })
        })
        .collect();
    stable_id(
        "demand-input",
        &json!({
            "version":CACHE_VERSION,"projectId":input.project_id,"root":input.root,
            "config":input.config,"selection":selection,"files":files,
        })
        .to_string(),
    )
}

fn cache_path(fingerprint: &str) -> String {
    let hash = fingerprint.rsplit('-').next().unwrap_or("00");
    let slot = usize::from_str_radix(&hash[..2], 16).unwrap_or(0) % CACHE_SLOTS;
    format!(".atlas/cache/demand-{slot:02}.json")
}

fn cache_valid(graph: &Graph, input: &ProjectInput) -> bool {
    if graph.schema_version != SCHEMA_VERSION
        || graph.project.id != input.project_id
        || normalize_root(&graph.project.root) != normalize_root(&input.root)
        || graph.nodes.len() > input.config.max_nodes
        || graph.edges.len() > input.config.max_edges
        || serde_json::to_value(&graph.config).ok() != serde_json::to_value(&input.config).ok()
        || graph.snapshot_id.is_empty()
        || graph.nodes.iter().any(|node| node.pending_source.is_some())
    {
        return false;
    }
    let files: BTreeMap<_, _> = input
        .files
        .iter()
        .map(|file| (file.path.as_str(), (content_hash(&file.text), file.unsaved)))
        .collect();
    let config = analysis::config_fingerprint(&input.config);
    graph
        .nodes
        .iter()
        .filter_map(|node| node.source.as_ref())
        .chain(graph.edges.iter().filter_map(|edge| edge.source.as_ref()))
        .all(|anchor| {
            anchor.project_id == input.project_id
                && anchor.snapshot_id == graph.snapshot_id
                && anchor.analysis_config == config
                && files
                    .get(anchor.path.as_str())
                    .is_some_and(|(hash, unsaved)| {
                        hash == &anchor.content_hash && *unsaved == anchor.unsaved
                    })
        })
}

fn read_cache(project: &Project, input: &ProjectInput, fingerprint: &str) -> Option<Graph> {
    let path = cache_path(fingerprint);
    let stat = project.stat(&path).ok()?;
    if stat.kind != FileKind::File || stat.size > CACHE_RECORD_BYTES as u64 {
        return None;
    }
    let text = project.read_file(&path).ok()?;
    if text.len() > CACHE_RECORD_BYTES {
        return None;
    }
    let cached: CachedFragment = serde_json::from_str(&text).ok()?;
    if cached.version != CACHE_VERSION
        || cached.fingerprint != fingerprint
        || !cache_valid(&cached.graph, input)
    {
        return None;
    }
    let graph_json = serde_json::to_string(&cached.graph).ok()?;
    if graph_json.len() > cached.graph.config.max_graph_bytes.min(WORKING_GRAPH_BYTES)
        || content_hash(&graph_json) != cached.graph_hash
    {
        return None;
    }
    Some(cached.graph)
}

fn write_cache(project: &Project, graph: &Graph, fingerprint: &str) -> Result<()> {
    let graph_hash = {
        let graph_json = serde_json::to_string(graph)
            .map_err(|error| BridgeError::new("CACHE_ERROR", error.to_string()))?;
        if graph_json.len() > graph.config.max_graph_bytes.min(WORKING_GRAPH_BYTES) {
            return Err(BridgeError::new(
                "CACHE_LIMIT",
                "本次图超过片段工作集上限；当前结果仍可阅读",
            ));
        }
        content_hash(&graph_json)
    };
    let cached = CachedFragment {
        version: CACHE_VERSION,
        fingerprint: fingerprint.into(),
        graph_hash,
        graph: graph.clone(),
    };
    let text = serde_json::to_string(&cached)
        .map_err(|error| BridgeError::new("CACHE_ERROR", error.to_string()))?;
    if text.len() > CACHE_RECORD_BYTES {
        return Err(BridgeError::new(
            "CACHE_LIMIT",
            "本次片段超过缓存记录上限；当前结果仍可阅读",
        ));
    }
    project.write_file(&cache_path(fingerprint), &text)?;
    Ok(())
}

fn analyze_fragment(
    project: &Project,
    input: &ProjectInput,
    selection: Option<&AnalysisSelection>,
    task: &host::Task,
    saved: &AtlasConfig,
) -> Result<(Graph, bool, Vec<String>, Option<archive::State>)> {
    let mut warnings = Vec::new();
    if let Some(selection) = selection.filter(|scope| scope.is_file()) {
        match archive::read_file(project, &input.root, saved, &selection.path, &input.files) {
            Ok(Some((graph, archived))) => return Ok((graph, true, warnings, Some(archived))),
            Ok(None) => {}
            Err(error) => warnings.push(format!(
                "归档来源未通过核验，已按当前源码重新分析：{}",
                error.message
            )),
        }
    }
    let fingerprint = input_fingerprint(input, selection);
    if let Some(mut graph) = read_cache(project, input, &fingerprint) {
        // 清单可在源码片未变化时更新；校对已发现输入口径，不重写源码身份或缓存。
        graph.coverage.files_discovered = input
            .initial_coverage
            .files_discovered
            .max(graph.coverage.files_analyzed);
        return Ok((graph, true, warnings, None));
    }
    if task.is_cancelled() {
        return Err(Error::Cancelled.into());
    }
    let analyzed = match selection {
        Some(selection) if selection.is_file() => {
            analysis::analyze_demand_file(input, &selection.path)
        }
        Some(selection) => analysis::analyze_demand_directory(input, &selection.path),
        None => analysis::analyze_demand_overview(input),
    };
    proc_macro2::extra::invalidate_current_thread_spans();
    let graph = analyzed.map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
    if task.is_cancelled() {
        return Err(Error::Cancelled.into());
    }
    if let Err(error) = write_cache(project, &graph, &fingerprint) {
        warnings.push(format!("按需缓存尚未保存：{}", error.message));
    }
    Ok((graph, false, warnings, None))
}

fn adopt_read_archive(session: &mut Session, loaded: Option<archive::State>) {
    if session
        .analysis_task
        .as_ref()
        .is_some_and(|task| task.status == "running")
    {
        return;
    }
    session.archive = loaded;
}

fn overview_targets(paths: &[String]) -> Vec<String> {
    let mut queues = BTreeMap::<(String, String), VecDeque<String>>::new();
    for path in analysis::schedule::ordered_paths(paths.iter().cloned(), |path| {
        u8::from(!analysis::schedule::is_entry(path))
    }) {
        if path.split('/').any(|part| {
            matches!(
                part,
                "tests" | "test" | "benches" | "examples" | "fixtures" | "testdata"
            )
        }) {
            continue;
        }
        let parts: Vec<_> = path.split('/').collect();
        let source = parts.iter().rposition(|part| *part == "src");
        let package = source.map_or_else(String::new, |at| parts[..at].join("/"));
        let partition = source
            .and_then(|at| parts.get(at + 1))
            .filter(|part| !is_source_path(part))
            .copied()
            .unwrap_or("")
            .to_string();
        queues
            .entry((package, partition))
            .or_default()
            .push_back(path);
    }
    let mut selected = Vec::new();
    while selected.len() < PAGE_FILES && queues.values().any(|queue| !queue.is_empty()) {
        for queue in queues.values_mut() {
            if let Some(path) = queue.pop_front() {
                selected.push(path);
            }
            if selected.len() == PAGE_FILES {
                break;
            }
        }
    }
    if selected.is_empty() {
        selected.extend(paths.iter().take(PAGE_FILES).cloned());
    }
    selected
}

impl AtlasBridge {
    pub(super) fn refresh_demand(
        &mut self,
        session: &mut Session,
        project: &Project,
        force: bool,
    ) -> Result<()> {
        let fingerprint = config_hash(&session.workspace.config.analysis);
        if session.demand.initialized
            && session.demand.config_hash == fingerprint
            && !force
            && !session.dirty
            && session.graph.is_some()
        {
            return Ok(());
        }
        let mut paths = BTreeSet::new();
        // 首次目录清单保留 bind 阶段的升级/恢复提示；后续刷新重新计算当前告警。
        let mut warnings = if session.demand.initialized {
            Vec::new()
        } else {
            session.warnings.clone()
        };
        let mut listing_clipped = false;
        for glob in language::SOURCE_GLOBS {
            let found = project.find_files(glob, (CATALOG_FILES + 1) as u32)?;
            listing_clipped |= discovery_query_saturated(found.len(), CATALOG_FILES);
            for path in found {
                if let Some(path) = relative_path(&session.root, &path)
                    && is_source_path(&path)
                    && !excluded(&path, &session.workspace.config.analysis)
                {
                    paths.insert(path);
                }
            }
        }
        if listing_clipped || paths.len() > CATALOG_FILES {
            warnings.push(
                "文件清单达到 10000 项；可直接从项目树选择尚未列出的目录或文件按需读取。".into(),
            );
        }
        for editor in host::open_editors().unwrap_or_default() {
            if let Some(path) = relative_path(&session.root, &editor.path)
                && is_source_path(&path)
                && !excluded(&path, &session.workspace.config.analysis)
            {
                paths.insert(path);
            }
        }
        let paths: Vec<_> = analysis::schedule::ordered_paths(paths, |path| {
            u8::from(!analysis::schedule::is_entry(path))
        })
        .into_iter()
        .take(CATALOG_FILES)
        .collect();
        let mut manifest_paths = BTreeSet::new();
        for name in language::MANIFEST_NAMES {
            for path in project.find_files(&format!("**/{name}"), 129)? {
                if let Some(path) = relative_path(&session.root, &path)
                    && !excluded(&path, &session.workspace.config.analysis)
                {
                    manifest_paths.insert(path);
                }
            }
        }
        for glob in language::NAMED_MANIFEST_GLOBS {
            for path in project.find_files(glob, 129)? {
                if let Some(path) = relative_path(&session.root, &path)
                    && !excluded(&path, &session.workspace.config.analysis)
                {
                    manifest_paths.insert(path);
                }
            }
        }
        let manifests: Vec<_> = manifest_paths.into_iter().take(128).collect();
        session.demand = DemandState {
            initialized: true,
            listing_hash: stable_id(
                "demand-listing",
                &format!("{}\0{}", paths.join("\0"), manifests.join("\0")),
            ),
            paths,
            manifests,
            config_hash: fingerprint,
            analysis_usage: None,
        };
        session.graph = Some(catalog_graph(session));
        session.analysis_mode = "on-demand".into();
        session.status = "catalog".into();
        session.dirty = false;
        session.settings_refresh_pending = false;
        session.warnings = warnings;
        Ok(())
    }

    pub(super) fn analyze_demand_scope(
        &mut self,
        session: &mut Session,
        project: &Project,
        node_id: &str,
    ) -> Result<Value> {
        let node = self.node(session, node_id)?;
        let pending = if let Some(pending) = node.pending_source {
            pending
        } else if node.kind == "file" && !node.external {
            let source = node.source.ok_or_else(|| {
                BridgeError::new("SOURCE_UNAVAILABLE", "此文件没有可读取的项目来源")
            })?;
            PendingSource {
                path: source.path,
                kind: "file".into(),
            }
        } else {
            return Err(BridgeError::new(
                "INVALID_SCOPE",
                "请选择文件或目录进行按需解析",
            ));
        };
        let selection = AnalysisSelection {
            path: pending.path,
            kind: pending.kind,
            label: node.name,
        };
        self.analyze_demand_selection(session, project, &selection)
    }

    /// 右键解析单个文件或函数所在文件。旧“分析此文件”接口仍保留其独立范围行为。
    pub(super) fn analyze_demand_current_file(
        &mut self,
        session: &mut Session,
        project: &Project,
        selection: &AnalysisSelection,
    ) -> Result<Value> {
        let selection = valid_selection(session, selection)?;
        if !selection.is_file() {
            return Err(BridgeError::new("INVALID_SCOPE", "请选择实际源码文件"));
        }
        if !session.demand.initialized {
            self.refresh_demand(session, project, false)?;
        }
        let task = host::begin_task("Atlas：解析当前文件", true);
        let targets = vec![selection.path.clone()];
        let (mut input, mut warnings) = collect_inputs(project, session, &targets, true, &task)?;
        input.config = cumulative_config(&session.workspace.config.analysis);
        let (fragment, cached, fragments_warnings, loaded_archive) = analyze_fragment(
            project,
            &input,
            Some(&selection),
            &task,
            &session.workspace.config,
        )?;
        warnings.extend(fragments_warnings);
        let from_archive = loaded_archive.is_some();
        adopt_read_archive(session, loaded_archive);
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let selected = fragment
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && !node.external)
            .find(|node| {
                node.source
                    .as_ref()
                    .is_some_and(|source| source.path == selection.path)
            })
            .map(|node| node.id.clone());
        let previous = session
            .graph
            .as_ref()
            .filter(|graph| graph.nodes.iter().any(|n| n.source.is_some()))
            .cloned()
            .or_else(|| reusable_cache(project, session));
        let graph = if !from_archive && let Some(previous) = previous {
            let fallback = fragment.clone();
            match combine_reading_fragments(previous, fragment) {
                Ok(graph) => graph,
                Err(error) if error.code == "ANALYSIS_MEMORY_BUDGET" => {
                    warnings.push("当前阅读窗口已切换到所选文件；旧片段缓存与阅读记录仍保留，未声称未归档内容已归档。".into());
                    fallback
                }
                Err(error) => return Err(error),
            }
        } else {
            fragment
        };
        let usage = measure_usage(&input, &graph)?;
        let graph = attach_catalog(graph, session);
        if json_bytes(&graph)? > graph.config.max_graph_bytes.min(WORKING_GRAPH_BYTES) {
            return Err(BridgeError::new(
                "ANALYSIS_MEMORY_BUDGET",
                "当前层源码及目录合计已达到本次图显示预算；请缩小范围",
            ));
        }
        let files = HostFiles { project };
        AtlasStore::new(&files, &session.root)
            .cache_graph(&graph)
            .map_err(|error| BridgeError::new("CACHE_ERROR", error))?;
        session.demand.analysis_usage = Some(usage);
        session.graph = Some(graph);
        session.analysis_mode = "on-demand".into();
        session.status = "partial".into();
        session.dirty = false;
        session.warnings = warnings;
        self.file_analysis_errors.remove(&session.root);
        let mut state = self.state(session);
        state["selectedNodeId"] = json!(selected);
        state["demandScope"] = json!({"path":selection.path,"kind":"file","completed":1,
            "total":1,"hasMore":false,"cacheHit":cached,"reusable":true});
        Ok(state)
    }

    pub(super) fn analyze_demand_selection(
        &mut self,
        session: &mut Session,
        project: &Project,
        selection: &AnalysisSelection,
    ) -> Result<Value> {
        let selection = valid_selection(session, selection)?;
        if !session.demand.initialized {
            self.refresh_demand(session, project, false)?;
        }
        // 旧页面或普通目录浏览只拿结构。显式目录分析由独立后台任务接管，
        // 不再通过重复点击在这里轮换 16 个文件并丢失上一页的源码图。
        if !selection.is_file() {
            self.refresh_demand(session, project, false)?;
            let mut state = self.state(session);
            let id = pending_id(
                &session.workspace.config.project_id,
                "directory",
                &selection.path,
            );
            state["selectedNodeId"] = json!(session.graph.as_ref().and_then(|graph| {
                graph
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .map(|node| &node.id)
            }));
            return Ok(state);
        }

        let task = host::begin_task("Atlas：按需解析所选源码", true);
        let targets = vec![selection.path.clone()];
        let (input, mut warnings) = collect_inputs(project, session, &targets, true, &task)?;
        let (graph, cache_hit, cache_warnings, loaded_archive) = analyze_fragment(
            project,
            &input,
            Some(&selection),
            &task,
            &session.workspace.config,
        )?;
        warnings.extend(cache_warnings);
        adopt_read_archive(session, loaded_archive);
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let selected = graph
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && !node.external)
            .find(|node| {
                node.source
                    .as_ref()
                    .is_some_and(|source| source.path == selection.path)
            })
            .map(|node| node.id.clone());
        session.demand.analysis_usage = Some(measure_usage(&input, &graph)?);
        session.graph = Some(attach_catalog(graph, session));
        session.analysis_mode = "on-demand".into();
        session.status = "partial".into();
        session.dirty = false;
        session.warnings = warnings;
        self.file_analysis_errors.remove(&session.root);
        let mut state = self.state(session);
        state["demandScope"] = json!({
            "path":selection.path,"kind":selection.kind,"completed":1,"total":1,
            "hasMore":false,"cacheHit":cache_hit,"listingTruncated":false,
            "inputFiles":input.files.iter().map(|file| &file.path).collect::<Vec<_>>(),
        });
        state["selectedNodeId"] = json!(selected);
        Ok(state)
    }

    pub(super) fn read_archive_file_page(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        if session
            .analysis_task
            .as_ref()
            .is_some_and(|task| task.status == "running")
        {
            return Err(BridgeError::new(
                "ANALYSIS_BUSY",
                "请完成或暂停当前分析后读取关系分片",
            ));
        }
        let path = required(payload, "path")?;
        let active = session
            .archive
            .as_ref()
            .filter(|archive| archive.loaded_for_reading)
            .and_then(|archive| archive.file_page.as_ref())
            .filter(|page| page.path == path)
            .ok_or_else(|| {
                BridgeError::new("STALE_SOURCE", "当前阅读文件已变化，请重新选择文件")
            })?;
        let cursor = match payload.get("cursor") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if active.next_cursor.as_ref() == Some(value) => {
                Some(value.as_str())
            }
            _ => {
                return Err(BridgeError::new(
                    "STALE_SOURCE",
                    "关系分片游标已变化，请重新选择文件",
                ));
            }
        };
        let task = host::begin_task("Atlas：读取文件关系分片", true);
        let (input, warnings) = collect_inputs(project, session, &[path.to_owned()], false, &task)?;
        let (graph, archived) = archive::read_file_page(
            project,
            &session.root,
            &session.workspace.config,
            path,
            &input.files,
            cursor,
        )?
        .ok_or_else(|| {
            BridgeError::new("STALE_SOURCE", "归档来源或配置已变化，请重新分析此文件")
        })?;
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let selected = graph
            .nodes
            .iter()
            .find(|node| {
                node.kind == "file"
                    && !node.external
                    && node
                        .source
                        .as_ref()
                        .is_some_and(|source| source.path == path)
            })
            .map(|node| node.id.clone());
        let usage = measure_usage(&input, &graph)?;
        let graph = attach_catalog(graph, session);
        if json_bytes(&graph)? > graph.config.max_graph_bytes.min(WORKING_GRAPH_BYTES) {
            return Err(BridgeError::new(
                "ANALYSIS_MEMORY_BUDGET",
                "文件关系分片及目录超过本次图显示窗口",
            ));
        }
        let files = HostFiles { project };
        AtlasStore::new(&files, &session.root)
            .cache_graph(&graph)
            .map_err(archive::error)?;
        session.graph = Some(graph);
        session.archive = Some(archived);
        session.demand.analysis_usage = Some(usage);
        session.analysis_mode = "on-demand".into();
        session.status = "partial".into();
        session.dirty = false;
        session.warnings = warnings;
        let mut state = self.state(session);
        state["selectedNodeId"] = json!(selected);
        Ok(state)
    }

    pub(super) fn prepare_demand_overview(
        &mut self,
        session: &mut Session,
        project: &Project,
    ) -> Result<()> {
        if !session.demand.initialized {
            self.refresh_demand(session, project, false)?;
        }
        let task = host::begin_task("Atlas：准备有界架构入口证据", true);
        let targets = overview_targets(&session.demand.paths);
        let (input, mut warnings) = collect_inputs(project, session, &targets, false, &task)?;
        let (graph, _, cache_warnings, loaded_archive) =
            analyze_fragment(project, &input, None, &task, &session.workspace.config)?;
        warnings.extend(cache_warnings);
        adopt_read_archive(session, loaded_archive);
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        session.demand.analysis_usage = Some(measure_usage(&input, &graph)?);
        session.graph = Some(attach_catalog(graph, session));
        session.analysis_mode = "on-demand".into();
        session.status = "partial".into();
        session.dirty = false;
        session.warnings = warnings;
        self.file_analysis_roots.remove(&session.root);
        Ok(())
    }
}
