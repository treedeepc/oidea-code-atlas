//! 有界、确定性的 Rust 纯分析入口，不读取磁盘，也不执行 Cargo。
//!
//! 源码关系只提供语法候选；结构归属与 Cargo metadata 的依赖解析才标为已确认。
mod cargo;
mod rust;
mod source;

use crate::model::*;
use source::{SourceFile, absolute_path, excluded, relative_path};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

pub(super) const MAX_GRAPH_BYTES: usize = 4 * 1024 * 1024;
const MAX_NODE_BYTES: usize = 5 * 1024 * 1024 / 2;
const MAX_EDGE_BYTES: usize = 1024 * 1024;
const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXCERPT_BYTES: usize = 2048;
const MAX_RELATION_EXCERPT_BYTES: usize = 256;

/// 只分析调用方已经授权并提供的项目相对文件。
pub fn analyze(input: &ProjectInput) -> Result<Graph, String> {
    analyze_inner(input, None, None)
}

/// 按当前文件优先安排图预算，源码身份仍由原来的 Cargo/module 上下文确定。
pub fn analyze_file(input: &ProjectInput, relative: &str) -> Result<Graph, String> {
    let path = relative_path(relative)
        .filter(|path| path.ends_with(".rs"))
        .ok_or_else(|| {
            "invalid-input: file analysis requires a project-relative Rust source path".to_owned()
        })?;
    analyze_inner(input, None, Some(Focus::File(&path)))
}

/// 优先分析目录内已准入的 Rust 源码；空路径代表项目根，超限时保留有界部分。
pub fn analyze_directory(input: &ProjectInput, relative: &str) -> Result<Graph, String> {
    let path = if relative.is_empty() {
        String::new()
    } else {
        relative_path(relative).ok_or_else(|| {
            "invalid-input: directory analysis requires a project-relative path".to_owned()
        })?
    };
    analyze_inner(input, None, Some(Focus::Directory(&path)))
}

#[derive(Clone, Copy)]
enum Focus<'a> {
    File(&'a str),
    Directory(&'a str),
}

impl Focus<'_> {
    fn contains(self, path: &str) -> bool {
        match self {
            Self::File(selected) => path == selected,
            Self::Directory(directory) => {
                path.ends_with(".rs")
                    && (directory.is_empty() || path.starts_with(&format!("{directory}/")))
            }
        }
    }
}

/// 对单个已授权外部包建立图碎片；保留权威包身份并使用绝对源码锚点。
/// 调用方合并碎片时，应保留当前项目的根目录与主图快照。
pub fn analyze_external(input: &ProjectInput, package: &PackageIdentity) -> Result<Graph, String> {
    if package.id.is_empty() || package.source.is_empty() {
        return Err(
            "invalid-package: external analysis requires a complete package identity".into(),
        );
    }
    analyze_inner(input, Some(package), None)
}

fn analyze_inner(
    input: &ProjectInput,
    external: Option<&PackageIdentity>,
    focus: Option<Focus<'_>>,
) -> Result<Graph, String> {
    if input.root.trim().is_empty() {
        return Err("invalid-input: project root must not be empty".into());
    }
    let mut coverage = Coverage::default();
    let config_json = serde_json::to_string(&input.config).map_err(|e| e.to_string())?;
    if config_json.len() > 64 * 1024 {
        return Err("config-size-limit: analysis config exceeds 64 KiB".into());
    }
    let mut eligible = BTreeMap::<String, (&InputFile, bool)>::new();
    for file in &input.files {
        let Some(path) = relative_path(&file.path) else {
            coverage
                .errors
                .push(format!("invalid-path: ignored input {:?}", file.path));
            continue;
        };
        if excluded(&path, &input.config.exclude) || !is_source_input(&path) {
            continue;
        }
        if let Some(previous) = eligible.get_mut(&path) {
            if previous.0.text != file.text {
                return Err(format!("duplicate-input: conflicting contents for {path}"));
            }
            previous.1 |= file.unsaved;
            continue;
        }
        eligible.insert(path, (file, file.unsaved));
    }
    if let Some(focus) = focus
        && !eligible.keys().any(|path| focus.contains(path))
    {
        return Err(match focus {
            Focus::File(path) => {
                format!("file-focus-limit: requested file {path} was not supplied or is excluded")
            }
            Focus::Directory(path) => {
                format!("scope-focus-empty: directory {path:?} has no supplied eligible Rust files")
            }
        });
    }
    coverage.files_discovered = eligible.len();
    let mut snapshot_parts = vec![
        input.root.clone(),
        input.project_id.clone(),
        config_json.clone(),
        input.git_commit.clone().unwrap_or_default(),
        input
            .cargo_metadata
            .as_deref()
            .map(content_hash)
            .unwrap_or_default(),
        external
            .map(|p| serde_json::to_string(p).unwrap_or_default())
            .unwrap_or_default(),
    ];
    if let Some(focus) = focus {
        snapshot_parts.push(match focus {
            Focus::File(path) => format!("file-focus-v1\0{path}"),
            Focus::Directory(path) => format!("directory-focus-v1\0{path}"),
        });
    }
    for (path, (file, unsaved)) in &eligible {
        snapshot_parts.push(format!(
            "{}\0{}\0{}",
            path,
            content_hash(&file.text),
            unsaved
        ));
    }
    let snapshot_id = stable_id("snapshot", &snapshot_parts.join("\0"));
    let mut ordered: Vec<_> = eligible.into_iter().collect();
    // 输入准入保持普通分析的规则；文件模式只调度已准入源码的图预算，
    // 不能挤掉真实模块祖先后再把选中文件伪装成未链接来源。
    ordered.sort_by_key(|(path, _)| (path.ends_with(".rs"), path.clone()));
    let mut files = BTreeMap::new();
    let mut input_bytes = 0usize;
    for (path, (file, unsaved)) in ordered {
        if file.text.len() > input.config.max_file_bytes {
            coverage.truncated = true;
            coverage.errors.push(format!(
                "file-size-limit: {} has {} bytes (limit {})",
                path,
                file.text.len(),
                input.config.max_file_bytes
            ));
        } else if files.len() >= input.config.max_files
            || input_bytes.saturating_add(file.text.len()) > MAX_INPUT_BYTES
        {
            coverage.truncated = true;
        } else {
            input_bytes += file.text.len();
            let mut source = SourceFile::new(path.clone(), file);
            source.unsaved = unsaved;
            files.insert(path, source);
        }
    }
    if coverage.files_discovered > files.len() {
        coverage.limitations.push(format!(
            "input-limit: analyzing {} of {} supplied eligible files; total input capped at 16 MiB; excluded directories are not counted",
            files.len(), coverage.files_discovered));
    }
    coverage.limitations.push(
        "syntax-only: calls, type references and trait implementations are candidates; no compiler type checking or dispatch resolution".into());
    coverage.limitations.push(
        "cfg-selection: cfg/cfg_attr and target/feature requirements are recorded but not evaluated; all supplied syntax branches may appear".into());
    coverage.limitations.push(
        "input-scope: only caller-supplied files are visible; macro expansion, build-script output and generated files are not synthesized".into());
    let project_id = if input.project_id.is_empty() {
        stable_id("project", input.root.trim_end_matches('/'))
    } else {
        input.project_id.clone()
    };
    let name = input
        .root
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("Rust project")
        .to_owned();
    let mut engine = Engine {
        input,
        external: external.cloned(),
        graph: Graph {
            schema_version: SCHEMA_VERSION,
            snapshot_id,
            project: ProjectInfo {
                id: project_id,
                root: input.root.clone(),
                name,
                language: "rust".into(),
            },
            config: input.config.clone(),
            coverage,
            ..Default::default()
        },
        files,
        analyzed: BTreeSet::new(),
        node_ids: BTreeSet::new(),
        edge_ids: BTreeSet::new(),
        limited_nodes: false,
        limited_edges: false,
        limited_bytes: false,
        node_bytes: 0,
        edge_bytes: 0,
        excerpt_limited: Cell::new(false),
        config_id: stable_id("analysis-config", &config_json),
    };
    let catalog = cargo::build_catalog(&mut engine)?;
    let focus = focus
        .map(|focus| match focus {
            Focus::File(path) => rust::plan_scope(&mut engine, &catalog, path, true),
            Focus::Directory(path) => rust::plan_scope(&mut engine, &catalog, path, false),
        })
        .transpose()?;
    if external.is_none() {
        let node = GraphNode {
            id: stable_id("project-node", &engine.graph.project.id),
            name: engine.graph.project.name.clone(),
            qualified_name: engine.graph.project.name.clone(),
            kind: "project".into(),
            summary: "已提供文件的 Rust 结构；语法关系尚未经类型解析".into(),
            ..Default::default()
        };
        engine.add_node(node);
    }
    if focus.is_none() {
        for record in &catalog.packages {
            engine.add_package(record);
        }
    }
    let focus = rust::analyze_sources(&mut engine, &catalog, focus)?;
    // 代码阅读优先：结构与源码调用先获得预算，Cargo 声明/锁依赖最后补入。
    for dependency in &catalog.dependencies {
        engine.add_edge(GraphEdge {
            id: String::new(),
            from: package_node_id(&dependency.from),
            to: package_node_id(&dependency.to),
            kind: dependency.kind.clone(),
            confidence: dependency.confidence.clone(),
            evidence: dependency.evidence.clone(),
            conditions: dependency.conditions.clone(),
            source: dependency
                .manifest
                .as_ref()
                .and_then(|path| engine.files.get(path))
                .and_then(|file| {
                    catalog
                        .packages
                        .iter()
                        .find(|p| p.identity.id == dependency.from)
                        .map(|package| {
                            engine.relation_anchor(
                                file,
                                &package.identity,
                                &dependency.alias,
                                "dependency",
                                0..file.text.len(),
                            )
                        })
                }),
        });
    }
    engine.graph.packages = catalog
        .packages
        .iter()
        .filter(|p| engine.node_ids.contains(&package_node_id(&p.identity.id)))
        .map(|p| p.identity.clone())
        .collect();
    engine.graph.coverage.files_analyzed = engine.analyzed.len();
    if engine.limited_nodes {
        engine.graph.coverage.truncated = true;
        engine.graph.coverage.limitations.push(format!(
            "node-limit: reached configured maximum of {} nodes",
            input.config.max_nodes
        ));
    }
    if engine.limited_edges {
        engine.graph.coverage.truncated = true;
        engine.graph.coverage.limitations.push(
            "edge-limit: relationships were bounded at 16 per configured node (maximum 250000)"
                .into(),
        );
    }
    if engine.excerpt_limited.get() {
        engine.limitation("preview-text-limit: UTF-8-safe source previews are at most 2048 bytes on nodes and 256 bytes on relationships; complete ranges and whole-file hashes are retained; signatures/docs also have bounded previews");
    }
    if engine.limited_bytes {
        engine.graph.coverage.truncated = true;
        engine.limitation("graph-byte-limit: bounded graph construction; structure has a 2.5 MiB budget and relationships a 1 MiB budget");
    }
    let mut protected_nodes = focus
        .as_ref()
        .map_or_else(BTreeSet::new, |plan| plan.protected_nodes.clone());
    let protected_edges = focus
        .as_ref()
        .map_or_else(BTreeSet::new, |plan| plan.protected_edges.clone());
    for edge in &engine.graph.edges {
        if protected_edges.contains(&edge.id) {
            protected_nodes.insert(edge.from.clone());
            protected_nodes.insert(edge.to.clone());
        }
    }
    bound_graph(
        &mut engine.graph,
        &protected_nodes,
        &protected_edges,
        focus.as_ref(),
    )
    .map_err(|error| {
        if let Some(plan) = &focus {
            format!("{}: {error}", plan.limit_code())
        } else {
            error
        }
    })?;
    engine.graph.coverage.limitations.sort();
    engine.graph.coverage.limitations.dedup();
    engine.graph.coverage.errors.sort();
    engine.graph.coverage.errors.dedup();
    engine.graph.nodes.sort_by(|a, b| a.id.cmp(&b.id));
    engine.graph.edges.sort_by(|a, b| a.id.cmp(&b.id));
    engine.graph.packages.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(engine.graph)
}

fn is_source_input(path: &str) -> bool {
    path.ends_with(".rs") || matches!(path.rsplit('/').next(), Some("Cargo.toml" | "Cargo.lock"))
}

pub(super) fn package_node_id(package_id: &str) -> String {
    stable_id("package-node", package_id)
}

pub(super) struct Engine<'a> {
    input: &'a ProjectInput,
    external: Option<PackageIdentity>,
    graph: Graph,
    files: BTreeMap<String, SourceFile>,
    analyzed: BTreeSet<String>,
    node_ids: BTreeSet<String>,
    edge_ids: BTreeSet<String>,
    limited_nodes: bool,
    limited_edges: bool,
    limited_bytes: bool,
    node_bytes: usize,
    edge_bytes: usize,
    excerpt_limited: Cell<bool>,
    config_id: String,
}

impl Engine<'_> {
    fn add_package(&mut self, record: &cargo::Package) {
        let source = record
            .manifest
            .as_ref()
            .and_then(|path| self.files.get(path))
            .map(|file| {
                self.anchor(
                    file,
                    &record.identity,
                    &record.identity.name,
                    "package",
                    0..file.text.len(),
                )
            });
        let node = GraphNode {
            id: package_node_id(&record.identity.id),
            name: record.identity.name.clone(),
            qualified_name: format!("{}@{}", record.identity.name, record.identity.version),
            kind: "package".into(),
            // 外部包是独立的依赖边界，不能伪装成项目源码目录的结构子节点。
            parent_id: if record.external || self.external.is_some() {
                None
            } else {
                Some(stable_id("project-node", &self.graph.project.id))
            },
            package_id: record.identity.id.clone(),
            source,
            external: self.external.is_some() || record.external,
            summary: format!(
                "{}; {}",
                record.identity.source,
                if record.identity.resolved {
                    "Cargo metadata identity"
                } else {
                    "declared/lock identity; resolution incomplete"
                }
            ),
            ..Default::default()
        };
        self.add_node(node);
    }

    fn anchor(
        &self,
        file: &SourceFile,
        package: &PackageIdentity,
        symbol: &str,
        kind: &str,
        bytes: std::ops::Range<usize>,
    ) -> SourceAnchor {
        if bytes.len() > MAX_EXCERPT_BYTES {
            self.excerpt_limited.set(true);
        }
        SourceAnchor {
            project_id: self.graph.project.id.clone(),
            package: package.clone(),
            snapshot_id: self.graph.snapshot_id.clone(),
            path: if self.external.is_some() {
                absolute_path(&self.input.root, &file.path)
            } else {
                file.path.clone()
            },
            symbol: symbol.into(),
            kind: kind.into(),
            range: file.range(bytes.clone()),
            content_hash: file.hash.clone(),
            excerpt: clip_text(&file.text[bytes], MAX_EXCERPT_BYTES),
            git_commit: self.input.git_commit.clone(),
            unsaved: file.unsaved,
            analysis_config: self.config_id.clone(),
        }
    }

    // 关系边只携带短预览，完整源码已在节点/文件中；定位范围、版本和全文哈希不能被截断。
    fn relation_anchor(
        &self,
        file: &SourceFile,
        package: &PackageIdentity,
        symbol: &str,
        kind: &str,
        bytes: std::ops::Range<usize>,
    ) -> SourceAnchor {
        let mut source = self.anchor(file, package, symbol, kind, bytes);
        if source.excerpt.len() > MAX_RELATION_EXCERPT_BYTES {
            source.excerpt = clip_text(&source.excerpt, MAX_RELATION_EXCERPT_BYTES);
            self.excerpt_limited.set(true);
        }
        source
    }

    fn add_node(&mut self, mut node: GraphNode) -> Option<String> {
        if self.node_ids.contains(&node.id) {
            return Some(node.id);
        }
        if self.graph.nodes.len() >= self.input.config.max_nodes {
            self.limited_nodes = true;
            return None;
        }
        for (text, limit) in [
            (&mut node.signature, 2048),
            (&mut node.documentation, 4096),
            (&mut node.summary, 2048),
        ] {
            if text.len() > limit {
                *text = clip_text(text, limit);
                self.excerpt_limited.set(true);
            }
        }
        let bytes = serde_json::to_vec(&node).map_or(MAX_NODE_BYTES + 1, |v| v.len());
        if self.node_bytes.saturating_add(bytes) > MAX_NODE_BYTES {
            self.limited_bytes = true;
            return None;
        }
        self.node_bytes += bytes;
        let id = node.id.clone();
        let parent = node.parent_id.clone();
        let conditions = node.conditions.clone();
        self.node_ids.insert(id.clone());
        self.graph.nodes.push(node);
        if let Some(parent) = parent
            && !self.add_edge(GraphEdge {
                from: parent,
                to: id.clone(),
                kind: "contains".into(),
                confidence: "confirmed".into(),
                evidence: "source/manifest structural containment".into(),
                conditions,
                ..Default::default()
            })
        {
            self.graph.nodes.pop();
            self.node_ids.remove(&id);
            self.node_bytes = self.node_bytes.saturating_sub(bytes);
            return None;
        }
        Some(id)
    }

    fn add_edge(&mut self, mut edge: GraphEdge) -> bool {
        if !self.node_ids.contains(&edge.from) || !self.node_ids.contains(&edge.to) {
            return false;
        }
        if edge.id.is_empty() {
            edge.id = stable_id(
                "edge",
                &serde_json::to_string(&(
                    &edge.from,
                    &edge.to,
                    &edge.kind,
                    &edge.evidence,
                    &edge.conditions,
                    edge.source.as_ref().map(|a| (&a.path, &a.range)),
                ))
                .unwrap_or_default(),
            );
        }
        if self.edge_ids.contains(&edge.id) {
            return true;
        }
        if self.graph.edges.len() >= self.input.config.max_nodes.saturating_mul(16).min(250_000) {
            self.limited_edges = true;
            return false;
        }
        let bytes = serde_json::to_vec(&edge).map_or(MAX_EDGE_BYTES + 1, |v| v.len());
        if self.edge_bytes.saturating_add(bytes) > MAX_EDGE_BYTES {
            self.limited_bytes = true;
            return false;
        }
        self.edge_bytes += bytes;
        self.edge_ids.insert(edge.id.clone());
        self.graph.edges.push(edge);
        true
    }

    fn limitation(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.graph.coverage.limitations.contains(&message) {
            self.graph.coverage.limitations.push(message);
        }
    }
}

pub(super) fn clip_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// 构建预算之外再检查实际 JSON，给宿主 8 MiB 消息上限留出工作区状态余量。
/// 先裁语义候选边，再裁叶子结构；范围与来源身份保持原值，不能截断身份字段。
fn bound_graph(
    graph: &mut Graph,
    protected_nodes: &BTreeSet<String>,
    protected_edges: &BTreeSet<String>,
    focus: Option<&rust::FocusPlan>,
) -> Result<(), String> {
    for messages in [&mut graph.coverage.errors, &mut graph.coverage.limitations] {
        let omitted = messages.len().saturating_sub(256);
        messages.truncate(256);
        for message in messages.iter_mut() {
            *message = clip_text(message, 4096);
        }
        if omitted != 0 {
            messages.push(format!(
                "diagnostic-limit: {omitted} additional diagnostics omitted"
            ));
        }
    }
    if let Some(plan) = focus {
        plan.report_scope(graph);
    }
    if graph_fits(graph)? {
        return Ok(());
    }
    graph.coverage.truncated = true;
    graph.coverage.limitations.push(
        "graph-json-limit: graph reduced to 4 MiB compact JSON and 8 MiB pretty JSON; omitted edges/nodes are unknown".into(),
    );
    while !graph_fits(graph)? {
        let semantic: Vec<_> = graph
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| edge.kind != "contains" && !protected_edges.contains(&edge.id))
            .map(|(index, _)| index)
            .collect();
        if !semantic.is_empty() {
            let remove: BTreeSet<_> = semantic
                .into_iter()
                .rev()
                .take(graph.edges.len().div_ceil(4).max(1))
                .collect();
            graph.edges = std::mem::take(&mut graph.edges)
                .into_iter()
                .enumerate()
                .filter_map(|(index, edge)| (!remove.contains(&index)).then_some(edge))
                .collect();
        } else {
            let parents: BTreeSet<_> = graph
                .nodes
                .iter()
                .filter_map(|node| node.parent_id.clone())
                .collect();
            let leaves: Vec<_> = graph
                .nodes
                .iter()
                .filter(|node| {
                    node.kind != "project"
                        && !parents.contains(&node.id)
                        && !protected_nodes.contains(&node.id)
                })
                .map(|node| node.id.clone())
                .collect();
            if leaves.is_empty() {
                return Err(
                    "graph-size-limit: graph header exceeds the 4 MiB serialization budget".into(),
                );
            }
            let remove: BTreeSet<_> = leaves
                .into_iter()
                .rev()
                .take(graph.nodes.len().div_ceil(4).max(1))
                .collect();
            graph.nodes.retain(|node| !remove.contains(&node.id));
            graph
                .edges
                .retain(|edge| !remove.contains(&edge.from) && !remove.contains(&edge.to));
            let packages: BTreeSet<_> = graph
                .nodes
                .iter()
                .map(|node| node.package_id.as_str())
                .collect();
            graph
                .packages
                .retain(|package| packages.contains(package.id.as_str()));
        }
        if let Some(plan) = focus {
            plan.report_scope(graph);
        }
    }
    Ok(())
}

fn graph_fits(graph: &Graph) -> Result<bool, String> {
    let compact = serde_json::to_vec(graph)
        .map_err(|e| format!("graph-serialize: {e}"))?
        .len();
    if compact > MAX_GRAPH_BYTES {
        return Ok(false);
    }
    // 缓存层使用 pretty JSON，缩进开销也必须计入它的 8 MiB 单文件上限。
    Ok(serde_json::to_vec_pretty(graph)
        .map_err(|e| format!("graph-serialize: {e}"))?
        .len()
        <= 2 * MAX_GRAPH_BYTES)
}
