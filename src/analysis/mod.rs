//! 有界、确定性的多语言纯分析入口，不读取磁盘，也不执行项目代码。
//!
//! 源码关系只提供语法候选；结构归属与 Cargo metadata 的依赖解析才标为已确认。
mod cargo;
mod csharp;
mod dart;
mod elixir;
mod evidence;
mod go;
mod groovy;
mod haskell;
mod java;
mod jvm;
mod kotlin;
mod native;
mod objc;
mod odin;
mod partition;
mod php;
mod polyglot;
mod procedural;
mod python;
mod ruby;
mod scala;
mod swift;
mod zig;
pub use partition::RelationPartition;
#[cfg(test)]
mod json_bytes_tests;
mod frontmatter;
pub(crate) mod markdown;
mod rust;
pub(crate) mod schedule;
mod script;
mod source;
mod web;

use crate::language::{
    is_analysis_input, is_java_path, is_script_path, is_source_path, is_web_path, project_language,
};
use crate::model::*;
use source::{SourceFile, absolute_path, excluded, relative_path};
pub(crate) use source::{excluded as source_excluded, parse_rust_file, parse_rust_item};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

const MAX_EXCERPT_BYTES: usize = 2048;
const MAX_RELATION_EXCERPT_BYTES: usize = 256;
const ANALYSIS_SEMANTICS: &str = "atlas-multilanguage-markdown-v2";

/// Source anchors identify both the configured limits and the analysis semantics.
pub(crate) fn config_fingerprint(config: &AnalysisConfig) -> String {
    // AnalysisConfig contains only integers, strings, booleans and string vectors.
    let json = serde_json::to_string(config).expect("serializable analysis configuration");
    stable_id("analysis-config", &format!("{ANALYSIS_SEMANTICS}\0{json}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CargoGraphMode {
    Full,
    Demand,
}

/// 只分析调用方已经授权并提供的项目相对文件。
pub fn analyze(input: &ProjectInput) -> Result<Graph, String> {
    analyze_inner(input, None, None, CargoGraphMode::Full)
}

/// 仅为已授权的有界代表源码建立原文证据，不运行任何源码 AST 分析器。
/// 包身份来自已提供清单；不使用锁依赖闭包或 Cargo metadata。
pub fn source_evidence(input: &ProjectInput) -> Result<Graph, String> {
    let files: Vec<_> = input
        .files
        .iter()
        .filter(|file| {
            is_source_path(&file.path) || crate::language::is_package_manifest(&file.path)
        })
        .collect();
    let source_count = files
        .iter()
        .filter(|file| is_source_path(&file.path))
        .count();
    if source_count == 0
        || source_count > 16
        || files.len() > 48
        || files.iter().map(|file| file.text.len()).sum::<usize>() > 2 * 1024 * 1024
    {
        return Err("source-evidence-limit: provide 1–16 representative source files and at most 2 MiB including manifests".into());
    }
    let bounded = ProjectInput {
        root: input.root.clone(),
        project_id: input.project_id.clone(),
        files: files.into_iter().cloned().collect(),
        cargo_metadata: None,
        git_commit: input.git_commit.clone(),
        config: input.config.clone(),
        initial_coverage: input.initial_coverage.clone(),
    };
    analyze_inner_with_targets(
        &bounded,
        None,
        None,
        CargoGraphMode::Demand,
        None,
        true,
        None,
    )
}

/// 分批扫描只为本批目标输出内部关系；邻居提供真实声明和导出索引。
pub fn analyze_batch(input: &ProjectInput, targets: &[String]) -> Result<Graph, String> {
    analyze_batch_mode(input, targets, CargoGraphMode::Full, None)
}

pub fn analyze_demand_batch(input: &ProjectInput, targets: &[String]) -> Result<Graph, String> {
    analyze_batch_mode(input, targets, CargoGraphMode::Demand, None)
}

/// One bounded relation page for an oversized batch. All pages use the same
/// input/configuration identity; callers publish completion only after every leaf.
pub fn analyze_batch_partition(
    input: &ProjectInput,
    targets: &[String],
    partition: RelationPartition,
) -> Result<Graph, String> {
    if !partition.valid() {
        return Err("invalid-input: invalid relation partition".into());
    }
    analyze_batch_mode(input, targets, CargoGraphMode::Full, Some(partition))
}

pub fn analyze_demand_batch_partition(
    input: &ProjectInput,
    targets: &[String],
    partition: RelationPartition,
) -> Result<Graph, String> {
    if !partition.valid() {
        return Err("invalid-input: invalid relation partition".into());
    }
    analyze_batch_mode(input, targets, CargoGraphMode::Demand, Some(partition))
}

fn analyze_batch_mode(
    input: &ProjectInput,
    targets: &[String],
    mode: CargoGraphMode,
    partition: Option<RelationPartition>,
) -> Result<Graph, String> {
    let targets: BTreeSet<_> = targets.iter().cloned().collect();
    if targets.is_empty()
        || targets
            .iter()
            .any(|path| relative_path(path).as_ref() != Some(path) || !is_source_path(path))
    {
        return Err(
            "invalid-input: batch targets must be supplied project-relative source files".into(),
        );
    }
    if targets
        .iter()
        .any(|path| !input.files.iter().any(|file| &file.path == path))
    {
        return Err(budget_failure(
            "batch-target-input-limit: a requested target was not admitted to the source input"
                .into(),
            &input.initial_coverage,
        ));
    }
    analyze_inner_with_targets(input, None, None, mode, Some(targets), false, partition)
}

/// 按当前文件优先安排图预算，源码身份仍由原来的 Cargo/module 上下文确定。
pub fn analyze_file(input: &ProjectInput, relative: &str) -> Result<Graph, String> {
    let path = relative_path(relative)
        .filter(|path| is_source_path(path))
        .ok_or_else(|| {
            "invalid-input: file analysis requires a supported project-relative source path"
                .to_owned()
        })?;
    analyze_inner(input, None, Some(Focus::File(&path)), CargoGraphMode::Full)
}

/// 优先分析目录内已准入的受支持源码；空路径代表项目根，超限时保留有界部分。
pub fn analyze_directory(input: &ProjectInput, relative: &str) -> Result<Graph, String> {
    let path = if relative.is_empty() {
        String::new()
    } else {
        relative_path(relative).ok_or_else(|| {
            "invalid-input: directory analysis requires a project-relative path".to_owned()
        })?
    };
    analyze_inner(
        input,
        None,
        Some(Focus::Directory(&path)),
        CargoGraphMode::Full,
    )
}

/// 按需文件图保留真实锁文件身份，但不展开外部包的传递依赖闭包。
pub fn analyze_demand_file(input: &ProjectInput, relative: &str) -> Result<Graph, String> {
    let path = relative_path(relative)
        .filter(|path| is_source_path(path))
        .ok_or_else(|| {
            "invalid-input: file analysis requires a supported project-relative source path"
                .to_owned()
        })?;
    analyze_inner(
        input,
        None,
        Some(Focus::File(&path)),
        CargoGraphMode::Demand,
    )
}

/// 按需目录图只包含已提供源码及这些源码所属包的直接依赖。
pub fn analyze_demand_directory(input: &ProjectInput, relative: &str) -> Result<Graph, String> {
    let path = if relative.is_empty() {
        String::new()
    } else {
        relative_path(relative).ok_or_else(|| {
            "invalid-input: directory analysis requires a project-relative path".to_owned()
        })?
    };
    analyze_inner(
        input,
        None,
        Some(Focus::Directory(&path)),
        CargoGraphMode::Demand,
    )
}

/// 有界架构入口使用与按需文件相同的依赖边界，源码与锁文件文本保持原样。
pub fn analyze_demand_overview(input: &ProjectInput) -> Result<Graph, String> {
    analyze_inner(input, None, None, CargoGraphMode::Demand)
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
                is_source_path(path)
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
    analyze_inner(input, Some(package), None, CargoGraphMode::Full)
}

fn analyze_inner(
    input: &ProjectInput,
    external: Option<&PackageIdentity>,
    focus: Option<Focus<'_>>,
    cargo_graph: CargoGraphMode,
) -> Result<Graph, String> {
    analyze_inner_with_targets(input, external, focus, cargo_graph, None, false, None)
}

fn analyze_inner_with_targets(
    input: &ProjectInput,
    external: Option<&PackageIdentity>,
    focus: Option<Focus<'_>>,
    cargo_graph: CargoGraphMode,
    batch_targets: Option<BTreeSet<String>>,
    evidence_only: bool,
    relation_partition: Option<RelationPartition>,
) -> Result<Graph, String> {
    if input.root.trim().is_empty() {
        return Err("invalid-input: project root must not be empty".into());
    }
    let mut coverage = input.initial_coverage.clone();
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
                format!(
                    "scope-focus-empty: directory {path:?} has no supplied eligible source files"
                )
            }
        });
    }
    coverage.files_discovered = coverage.files_discovered.max(eligible.len());
    let mut snapshot_parts = vec![
        ANALYSIS_SEMANTICS.into(),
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
    if cargo_graph == CargoGraphMode::Demand {
        snapshot_parts.push("on-demand-direct-dependencies-v1".into());
    }
    if evidence_only {
        snapshot_parts.push("source-evidence-only-v1".into());
    }
    if let Some(targets) = &batch_targets {
        snapshot_parts.push(format!(
            "batch-target-relations-v1\0{}",
            targets.iter().cloned().collect::<Vec<_>>().join("\0")
        ));
    }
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
    if let Some(partition) = relation_partition {
        snapshot_parts.push(format!(
            "relation-partition-v1:{}:{}",
            partition.prefix, partition.bits
        ));
    }
    let snapshot_id = stable_id("snapshot", &snapshot_parts.join("\0"));
    // 清单与真实模块入口先准入，其余文件在各目录分支间轮转；不伪造模块归属。
    let ordered = schedule::ordered_paths(eligible.keys().cloned(), |path| {
        if crate::language::is_package_manifest(path) {
            0
        } else if schedule::is_entry(path) {
            1
        } else if path.ends_with("Cargo.lock") {
            2
        } else {
            3
        }
    });
    let mut files = BTreeMap::new();
    let mut input_bytes = 0usize;
    for path in ordered {
        let (file, unsaved) = eligible[&path];
        if file.text.len() > input.config.max_file_bytes {
            coverage.record_budget(
                "maxFileBytes",
                input.config.max_file_bytes,
                file.text.len(),
                "bytes",
            );
            coverage.errors.push(format!(
                "file-size-limit: maxFileBytes={}; observed={}; skipped {path}",
                input.config.max_file_bytes,
                file.text.len()
            ));
        } else if files.len() >= input.config.max_files {
            coverage.record_budget(
                "maxFiles",
                input.config.max_files,
                coverage.files_discovered,
                "files",
            );
        } else if input_bytes.saturating_add(file.text.len()) > input.config.max_total_bytes {
            coverage.record_budget(
                "maxTotalBytes",
                input.config.max_total_bytes,
                input_bytes.saturating_add(file.text.len()),
                "bytes",
            );
        } else {
            input_bytes += file.text.len();
            let mut source = SourceFile::new(path.clone(), file);
            source.unsaved = unsaved;
            files.insert(path, source);
        }
    }
    // A requested scope must still exist after input admission. Dispatching by the admitted
    // language alone could otherwise turn an oversized focus into a successful unrelated graph.
    if let Some(selected) = focus
        && !files.keys().any(|path| selected.contains(path))
    {
        let error = match selected {
            Focus::File(path) => format!(
                "file-focus-limit: requested file {path} exceeds the configured source input budget"
            ),
            Focus::Directory(path) => format!(
                "scope-focus-limit: no source in directory {path:?} fits the configured input budget"
            ),
        };
        return Err(budget_failure(error, &coverage));
    }
    coverage.limitations.push(
        "syntax-only: calls, type references and trait implementations are candidates; no compiler type checking or dispatch resolution".into());
    if files.keys().any(|path| path.ends_with(".rs")) {
        coverage.limitations.push(
            "cfg-selection: cfg/cfg_attr and target/feature requirements are recorded but not evaluated; all supplied syntax branches may appear".into());
    }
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
        .unwrap_or("Source project")
        .to_owned();
    let mut engine = Engine {
        input,
        workspace_name: name.clone(),
        external: external.cloned(),
        cargo_graph,
        batch_targets,
        relation_partition,
        graph: Graph {
            schema_version: SCHEMA_VERSION,
            snapshot_id,
            project: ProjectInfo {
                id: project_id,
                root: input.root.clone(),
                name,
                language: project_language(files.keys().map(String::as_str)).into(),
            },
            config: input.config.clone(),
            coverage,
            ..Default::default()
        },
        files,
        analyzed: BTreeSet::new(),
        node_ids: BTreeSet::new(),
        edge_ids: BTreeSet::new(),
        node_bytes: 2,
        // 边预算对应整个JSON数组，包含空数组括号与后续分隔逗号。
        edge_bytes: 2,
        excerpt_limited: Cell::new(false),
        config_id: config_fingerprint(&input.config),
        jvm_pending: Vec::new(),
        jvm_pending_bytes: 0,
        jvm_members: Vec::new(),
    };
    let has_rust = engine.files.keys().any(|path| {
        path.ends_with(".rs")
            || matches!(path.rsplit('/').next(), Some("Cargo.toml" | "Cargo.lock"))
    });
    let has_web = engine.files.keys().any(|path| is_web_path(path));
    let has_java = engine.files.keys().any(|path| is_java_path(path));
    let has_kotlin = engine
        .files
        .keys()
        .any(|path| crate::language::is_kotlin_path(path));
    let has_groovy = engine
        .files
        .keys()
        .any(|path| crate::language::is_groovy_path(path));
    let has_polyglot = engine
        .files
        .keys()
        .any(|path| crate::language::is_polyglot_path(path));
    let polyglot_first = focus.is_some_and(|selected| {
        engine
            .files
            .keys()
            .any(|path| crate::language::is_polyglot_path(path) && selected.contains(path))
    });
    let kotlin_first = focus.is_some_and(|selected| {
        engine
            .files
            .keys()
            .any(|path| crate::language::is_kotlin_path(path) && selected.contains(path))
    });
    let groovy_first = focus.is_some_and(|selected| {
        engine
            .files
            .keys()
            .any(|path| crate::language::is_groovy_path(path) && selected.contains(path))
    });
    let java_first = focus.is_some_and(|selected| {
        engine
            .files
            .keys()
            .any(|path| is_java_path(path) && selected.contains(path))
    });
    let web_first = focus.is_some_and(|selected| {
        engine
            .files
            .keys()
            .any(|path| is_web_path(path) && selected.contains(path))
    });
    let mut catalog = if has_rust {
        cargo::build_catalog(&mut engine)?
    } else {
        cargo::Catalog::default()
    };
    if has_rust && cargo_graph == CargoGraphMode::Demand {
        cargo::restrict_to_input_dependencies(&mut engine, &mut catalog);
    }
    if evidence_only {
        return evidence::build(engine, catalog);
    }
    let requested_focus = focus;
    let focus = focus
        .filter(|selected| {
            engine
                .files
                .keys()
                .any(|path| path.ends_with(".rs") && selected.contains(path))
        })
        .map(|focus| match focus {
            Focus::File(path) => rust::plan_scope(&mut engine, &catalog, path, true),
            Focus::Directory(path) => rust::plan_scope(&mut engine, &catalog, path, false),
        })
        .transpose()
        .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    if external.is_none() {
        let node = GraphNode {
            id: stable_id("project-node", &engine.graph.project.id),
            name: engine.workspace_name.clone(),
            qualified_name: engine.workspace_name.clone(),
            kind: "project".into(),
            summary: "已提供源码的静态结构；语法关系尚未经类型或运行时解析".into(),
            ..Default::default()
        };
        engine.add_node(node);
    }
    if focus.is_none() {
        for record in &catalog.packages {
            engine.add_package(record);
        }
    }
    let markdown_first = requested_focus.is_some_and(|f| {
        engine
            .files
            .keys()
            .any(|path| crate::language::is_markdown(path) && f.contains(path))
    });
    let mut md_protection = if markdown_first {
        markdown::analyze(&mut engine, requested_focus)
    } else {
        script::ScriptAnalysis::default()
    };
    let mut web_protection = script::ScriptAnalysis::default();
    let mut java_protection = script::ScriptAnalysis::default();
    let mut kotlin_protection = script::ScriptAnalysis::default();
    let mut groovy_protection = script::ScriptAnalysis::default();
    let mut polyglot_protection = script::ScriptAnalysis::default();
    if has_polyglot && polyglot_first {
        polyglot_protection = analyze_polyglot_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_kotlin && kotlin_first {
        kotlin_protection = kotlin::analyze_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_groovy && groovy_first {
        groovy_protection = groovy::analyze_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_java && java_first {
        java_protection = java::analyze_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_web && web_first {
        web_protection = analyze_web_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    let focus = if has_rust {
        rust::analyze_sources(&mut engine, &catalog, focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?
    } else {
        None
    };
    if has_web && !web_first {
        web_protection = analyze_web_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_java && !java_first {
        java_protection = java::analyze_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_kotlin && !kotlin_first {
        kotlin_protection = kotlin::analyze_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_groovy && !groovy_first {
        groovy_protection = groovy::analyze_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if has_polyglot && !polyglot_first {
        polyglot_protection = analyze_polyglot_sources(&mut engine, requested_focus)
            .map_err(|error| budget_failure(error, &engine.graph.coverage))?;
    }
    if !markdown_first {
        md_protection = markdown::analyze(&mut engine, requested_focus);
    }
    let jvm_protection = jvm::resolve(&mut engine, requested_focus);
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
    engine.graph.packages.extend(
        catalog
            .packages
            .iter()
            .filter(|p| engine.node_ids.contains(&package_node_id(&p.identity.id)))
            .map(|p| p.identity.clone()),
    );
    engine.graph.packages.sort_by(|a, b| a.id.cmp(&b.id));
    engine.graph.packages.dedup_by(|a, b| a.id == b.id);
    engine.prune_batch_context();
    engine.graph.coverage.files_analyzed = engine
        .analyzed
        .iter()
        .filter(|path| {
            engine
                .batch_targets
                .as_ref()
                .is_none_or(|targets| targets.contains(path.as_str()))
        })
        .count();
    engine.graph.coverage.source_files_analyzed = engine
        .analyzed
        .iter()
        .filter(|path| is_source_path(path))
        .filter(|path| {
            engine
                .batch_targets
                .as_ref()
                .is_none_or(|targets| targets.contains(path.as_str()))
        })
        .count();
    if let Some(partition) = relation_partition {
        engine.graph.coverage.truncated = true;
        engine.limitation(format!("relation-partition: {}/{}; the complete file is the union of its committed relation pages", partition.prefix, partition.bits));
    }
    if engine.excerpt_limited.get() {
        engine.limitation("preview-text-limit: UTF-8-safe source previews are at most 2048 bytes on nodes and 256 bytes on relationships; complete ranges and whole-file hashes are retained; signatures/docs also have bounded previews");
    }
    let mut protected_nodes = focus
        .as_ref()
        .map_or_else(BTreeSet::new, |plan| plan.protected_nodes.clone());
    let mut protected_edges = focus
        .as_ref()
        .map_or_else(BTreeSet::new, |plan| plan.protected_edges.clone());
    protected_nodes.extend(md_protection.protected_nodes);
    protected_nodes.extend(web_protection.protected_nodes);
    protected_edges.extend(web_protection.protected_edges);
    protected_nodes.extend(java_protection.protected_nodes);
    protected_edges.extend(java_protection.protected_edges);
    protected_nodes.extend(kotlin_protection.protected_nodes);
    protected_edges.extend(kotlin_protection.protected_edges);
    protected_nodes.extend(groovy_protection.protected_nodes);
    protected_edges.extend(groovy_protection.protected_edges);
    protected_nodes.extend(polyglot_protection.protected_nodes);
    protected_edges.extend(polyglot_protection.protected_edges);
    protected_nodes.extend(jvm_protection.protected_nodes);
    protected_edges.extend(jvm_protection.protected_edges);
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
        } else if let Some(selected) = requested_focus {
            let code = match selected {
                Focus::File(_) => "file-focus-limit",
                Focus::Directory(_) => "scope-focus-limit",
            };
            format!("{code}: {error}")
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

fn analyze_polyglot_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<script::ScriptAnalysis, String> {
    fn family(path: &str) -> &str {
        match crate::language::language_id(path) {
            Some("c" | "cpp") => "native",
            Some(language) => language,
            None => "",
        }
    }
    let mut languages = [
        "python", "go", "php", "csharp", "native", "elixir", "haskell", "ruby", "odin", "zig",
        "dart", "swift", "scala", "objc",
    ];
    let mut present = BTreeSet::new();
    let mut focused = BTreeSet::new();
    for file in engine.files.values() {
        let language = if objc::is_header(&file.path, &file.text) {
            "objc"
        } else {
            family(&file.path)
        };
        present.insert(language.to_owned());
        if focus.is_some_and(|focus| focus.contains(&file.path)) {
            focused.insert(language.to_owned());
        }
    }
    languages.sort_by_key(|language| usize::from(!focused.contains(*language)));
    let mut result = script::ScriptAnalysis::default();
    for language in languages {
        if !present.contains(language) {
            continue;
        }
        let protection = match language {
            "python" => python::analyze_sources(engine, focus)?,
            "go" => go::analyze_sources(engine, focus)?,
            "php" => php::analyze_sources(engine, focus)?,
            "csharp" => csharp::analyze_sources(engine, focus)?,
            "native" => native::analyze_sources(engine, focus)?,
            "elixir" => elixir::analyze_sources(engine, focus)?,
            "haskell" => haskell::analyze_sources(engine, focus)?,
            "ruby" => ruby::analyze_sources(engine, focus)?,
            "odin" => odin::analyze_sources(engine, focus)?,
            "zig" => zig::analyze_sources(engine, focus)?,
            "dart" => dart::analyze_sources(engine, focus)?,
            "swift" => swift::analyze_sources(engine, focus)?,
            "scala" => scala::analyze_sources(engine, focus)?,
            "objc" => objc::analyze_sources(engine, focus)?,
            _ => unreachable!(),
        };
        result.protected_nodes.extend(protection.protected_nodes);
        result.protected_edges.extend(protection.protected_edges);
    }
    Ok(result)
}

pub(crate) fn static_dependency_paths(
    path: &str,
    text: &str,
    known: &BTreeSet<String>,
) -> Vec<String> {
    if objc::is_header(path, text) {
        return objc::dependency_paths(path, text, known);
    }
    match crate::language::language_id(path) {
        Some("python") => python::dependency_paths(path, text, known),
        Some("go") => go::dependency_paths(path, text, known),
        Some("php") => php::dependency_paths(path, text, known),
        Some("csharp") => csharp::dependency_paths(path, text, known),
        Some("c" | "cpp") => native::dependency_paths(path, text, known),
        Some("elixir") => elixir::dependency_paths(path, text, known),
        Some("haskell") => haskell::dependency_paths(path, text, known),
        Some("ruby") => ruby::dependency_paths(path, text, known),
        Some("odin") => odin::dependency_paths(path, text, known),
        Some("zig") => zig::dependency_paths(path, text, known),
        Some("dart") => dart::dependency_paths(path, text, known),
        Some("swift") => swift::dependency_paths(path, text, known),
        Some("scala") => scala::dependency_paths(path, text, known),
        Some("objc") => objc::dependency_paths(path, text, known),
        _ => jvm_dependency_paths(path, text, known),
    }
}

fn analyze_web_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<script::ScriptAnalysis, String> {
    let mut protection = script::analyze_sources(engine, focus)?;
    let web = web::analyze_sources(engine, focus)?;
    protection.protected_nodes.extend(web.protected_nodes);
    protection.protected_edges.extend(web.protected_edges);
    Ok(protection)
}

/// Preserve syntax origin when a container includes both scripts and styles with the same import.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SourceDependency {
    pub specifier: String,
    pub resolution_path: String,
}

/// Literal dependencies only; callers still enforce file/byte budgets and project containment.
pub(crate) fn jvm_dependency_paths(
    path: &str,
    text: &str,
    known: &BTreeSet<String>,
) -> Vec<String> {
    if crate::language::is_kotlin_path(path) {
        kotlin::dependency_paths(path, text, known)
    } else if crate::language::is_groovy_path(path) {
        groovy::dependency_paths(path, text, known)
    } else {
        java::dependency_paths(path, text, known)
    }
}

pub(crate) fn source_dependencies(path: &str, text: &str) -> Vec<SourceDependency> {
    let mut dependencies =
        if is_script_path(path) || crate::language::is_script_container_path(path) {
            script::module_specifiers(path, text)
                .into_iter()
                .map(|specifier| SourceDependency {
                    specifier,
                    resolution_path: path.into(),
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
    if crate::language::is_markup_path(path) || crate::language::is_style_path(path) {
        dependencies.extend(web::dependencies(path, text));
    }
    dependencies.sort();
    dependencies.dedup();
    dependencies.truncate(128);
    dependencies
}

pub(crate) fn resolve_source_path(
    importer: &str,
    specifier: &str,
    known: &BTreeSet<String>,
    configs: &[(String, String)],
) -> Option<String> {
    if is_script_path(importer) || crate::language::is_script_container_path(importer) {
        return script::resolve_module_path(importer, specifier, known, configs)
            .or_else(|| web::resolve_asset_path(importer, specifier, known));
    }
    web::resolve_asset_path(importer, specifier, known)
        .or_else(|| script::resolve_module_path(importer, specifier, known, configs))
}

fn budget_failure(error: String, coverage: &Coverage) -> String {
    if error.starts_with("scope-focus-empty:")
        || error.contains("not supplied or is excluded")
        || error.contains("module/source planning exceeded")
        || error.contains("no source context can be established")
    {
        return error;
    }
    if coverage.budget_exceeded.is_empty() {
        return error;
    }
    let evidence = coverage
        .budget_exceeded
        .iter()
        .map(|item| format!("{}={}; observed>={}", item.code, item.limit, item.observed))
        .collect::<Vec<_>>()
        .join("; ");
    format!("{error}; {evidence}")
}

fn is_source_input(path: &str) -> bool {
    is_analysis_input(path)
}

pub(super) fn package_node_id(package_id: &str) -> String {
    stable_id("package-node", package_id)
}

pub(super) struct Engine<'a> {
    input: &'a ProjectInput,
    // Stable workspace identity; graph.project.name may display a supplied Cargo package name.
    workspace_name: String,
    external: Option<PackageIdentity>,
    cargo_graph: CargoGraphMode,
    batch_targets: Option<BTreeSet<String>>,
    relation_partition: Option<RelationPartition>,
    graph: Graph,
    files: BTreeMap<String, SourceFile>,
    analyzed: BTreeSet<String>,
    node_ids: BTreeSet<String>,
    edge_ids: BTreeSet<String>,
    node_bytes: usize,
    edge_bytes: usize,
    excerpt_limited: Cell<bool>,
    config_id: String,
    jvm_pending: Vec<jvm::PendingRelation>,
    jvm_pending_bytes: usize,
    jvm_members: Vec<jvm::MemberDeclaration>,
}

impl Engine<'_> {
    fn accepts_relation_at(&self, from: &str, kind: &str, path: &str, range: &SourceRange) -> bool {
        self.relation_partition
            .is_none_or(|partition| partition.accepts_candidate(from, kind, path, range))
    }

    fn is_batch_context(&self, path: &str) -> bool {
        is_source_path(path)
            && self
                .batch_targets
                .as_ref()
                .is_some_and(|targets| !targets.contains(path))
    }

    fn prune_batch_context(&mut self) {
        if self.batch_targets.is_none() {
            return;
        }
        // 上下文只保留被本批引用的符号及真实父级，不冒充这些邻居的完整分析。
        let mut keep: BTreeSet<String> = self
            .graph
            .nodes
            .iter()
            .filter(|node| {
                node.source
                    .as_ref()
                    .is_none_or(|source| !self.is_batch_context(&source.path))
            })
            .map(|node| node.id.clone())
            .collect();
        for edge in &self.graph.edges {
            if edge.kind != "contains" {
                keep.insert(edge.from.clone());
                keep.insert(edge.to.clone());
            }
        }
        let parents: BTreeMap<_, _> = self
            .graph
            .nodes
            .iter()
            .filter_map(|node| {
                node.parent_id
                    .as_ref()
                    .map(|parent| (node.id.clone(), parent.clone()))
            })
            .collect();
        let mut queue: Vec<_> = keep.iter().cloned().collect();
        while let Some(id) = queue.pop() {
            if let Some(parent) = parents.get(&id)
                && keep.insert(parent.clone())
            {
                queue.push(parent.clone());
            }
        }
        self.graph.nodes.retain(|node| keep.contains(&node.id));
        self.graph
            .edges
            .retain(|edge| keep.contains(&edge.from) && keep.contains(&edge.to));
        self.limitation("batch-target-relations: only batch targets emit internal relationships; supplied neighbor declarations resolve cross-file references and are analyzed fully in their own batches");
    }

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
        if node.kind == "file" && self.batch_targets.is_some() {
            node.analysis_context_only = node
                .source
                .as_ref()
                .is_some_and(|source| self.is_batch_context(&source.path));
        }
        if self.node_ids.contains(&node.id) {
            return Some(node.id);
        }
        if self.graph.nodes.len() >= self.input.config.max_nodes {
            self.graph.coverage.record_budget(
                "maxNodes",
                self.input.config.max_nodes,
                self.graph.nodes.len() + 1,
                "nodes",
            );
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
        let limit = self.input.config.max_node_bytes;
        let bytes = json_bytes(&node)
            .unwrap_or(limit.saturating_add(1))
            .saturating_add(usize::from(!self.graph.nodes.is_empty()));
        if self.node_bytes.saturating_add(bytes) > limit {
            self.graph.coverage.record_budget(
                "maxNodeBytes",
                limit,
                self.node_bytes.saturating_add(bytes),
                "bytes",
            );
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
        if self.relation_partition.is_some_and(|partition| {
            !partition.accepts(
                &edge.from,
                &edge.kind,
                edge.source.as_ref().map(|s| (s.path.as_str(), &s.range)),
                &edge.to,
            )
        }) {
            return true;
        }
        if edge.kind != "contains"
            && edge
                .source
                .as_ref()
                .is_some_and(|source| self.is_batch_context(&source.path))
        {
            return true;
        }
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
        if self.graph.edges.len() >= self.input.config.max_edges {
            self.graph.coverage.record_budget(
                "maxEdges",
                self.input.config.max_edges,
                self.graph.edges.len() + 1,
                "edges",
            );
            return false;
        }
        let limit = self.input.config.max_edge_bytes;
        let bytes = json_bytes(&edge)
            .unwrap_or(limit.saturating_add(1))
            .saturating_add(usize::from(!self.graph.edges.is_empty()));
        if self.edge_bytes.saturating_add(bytes) > limit {
            self.graph.coverage.record_budget(
                "maxEdgeBytes",
                limit,
                self.edge_bytes.saturating_add(bytes),
                "bytes",
            );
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

/// 构建预算之外再检查实际 compact JSON；缓存使用相同表示，最大 16 MiB。
/// 先裁语义候选边，再裁叶子结构；范围与来源身份保持原值，不能截断身份字段。
fn bound_graph(
    graph: &mut Graph,
    protected_nodes: &BTreeSet<String>,
    protected_edges: &BTreeSet<String>,
    focus: Option<&rust::FocusPlan>,
) -> Result<(), String> {
    // Configuration anchors are cache provenance, including after fragment merges.
    // Keeping their hashes is required to reject relationships from an older alias configuration.
    let protected_nodes: BTreeSet<String> = protected_nodes
        .iter()
        .cloned()
        .chain(
            graph
                .nodes
                .iter()
                .filter(|node| node.kind == "configuration")
                .map(|node| node.id.clone()),
        )
        .collect();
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
    for item in graph_excess(graph)? {
        graph
            .coverage
            .record_budget(&item.code, item.limit, item.observed, &item.unit);
    }
    while !graph_fits(graph)? {
        let nodes_over = graph_excess(graph)?
            .iter()
            .any(|item| matches!(item.code.as_str(), "maxNodes" | "maxNodeBytes"));
        let semantic: Vec<_> = graph
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| edge.kind != "contains" && !protected_edges.contains(&edge.id))
            .map(|(index, _)| index)
            .collect();
        if !nodes_over && !semantic.is_empty() {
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
                return Err(budget_failure(
                    "graph-json-limit: protected graph/header exceeds the configured graph budget"
                        .into(),
                    &graph.coverage,
                ));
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

/// Count the same compact JSON bytes as serde_json::to_vec without retaining the encoded output.
pub(crate) fn json_bytes<T: serde::Serialize + ?Sized>(
    value: &T,
) -> Result<usize, serde_json::Error> {
    let mut counter = JsonByteCounter::default();
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

fn graph_excess(graph: &Graph) -> Result<Vec<BudgetExceeded>, String> {
    // 节点与关系预算均按整个数组的实际JSON字节收口，包含括号与逗号。
    let node_bytes = json_bytes(&graph.nodes).map_err(|error| error.to_string())?;
    let edge_bytes = json_bytes(&graph.edges).map_err(|error| error.to_string())?;
    let graph_bytes = json_bytes(graph).map_err(|error| error.to_string())?;
    Ok([
        (
            "maxNodes",
            graph.config.max_nodes,
            graph.nodes.len(),
            "nodes",
        ),
        (
            "maxEdges",
            graph.config.max_edges,
            graph.edges.len(),
            "edges",
        ),
        (
            "maxNodeBytes",
            graph.config.max_node_bytes,
            node_bytes,
            "bytes",
        ),
        (
            "maxEdgeBytes",
            graph.config.max_edge_bytes,
            edge_bytes,
            "bytes",
        ),
        (
            "maxGraphBytes",
            graph.config.max_graph_bytes,
            graph_bytes,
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
    .collect())
}

fn graph_fits(graph: &Graph) -> Result<bool, String> {
    Ok(graph_excess(graph)?.is_empty())
}

/// 外部依赖碎片合并后同样服从整图预算，不能让每个碎片分别绕过累计上限。
pub(crate) fn enforce_graph_budget(graph: &mut Graph) -> Result<(), String> {
    bound_graph(graph, &BTreeSet::new(), &BTreeSet::new(), None)
}
