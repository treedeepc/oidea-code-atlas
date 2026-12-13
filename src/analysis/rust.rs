use super::{
    Engine,
    cargo::{Catalog, Package, Target},
    package_node_id,
    source::{SourceFile, directory, join_relative},
};
use crate::model::*;
mod comments;
mod pending;

use proc_macro2::Span;
use quote::ToTokens;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
};
use syn::spanned::Spanned;
use syn::{
    Attribute, Item,
    visit::{self, Visit},
};

#[derive(Clone, Default)]
struct Context {
    package: PackageIdentity,
    target: String,
    target_kind: String,
    scope: Vec<String>,
    parent: String,
    // 规划文件预算时复用真实归属链，不根据目录名伪造 target/module。
    lineage: Vec<String>,
    file: String,
    module_dir: String,
    inline_depth: usize,
    conditions: Vec<String>,
    self_type: Option<Vec<String>>,
    generics: BTreeSet<String>,
    owner_symbol: Option<String>,
    comments: Option<Rc<comments::CommentIndex>>,
}

impl Context {
    fn descend(&mut self, id: String) {
        if self.lineage.last() != Some(&id) {
            self.lineage.push(id.clone());
        }
        self.parent = id;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Discover,
    Skeleton,
    Structure,
    Required,
    Nearby,
    FocusRelations,
    Complete,
}

/// 仅作为本次调度计划；不写入 analysis_config，也不改变符号及来源身份。
pub(super) struct FocusPlan {
    pub path: String,
    pub required: BTreeSet<String>,
    pub protected_nodes: BTreeSet<String>,
    pub protected_edges: BTreeSet<String>,
    selected_paths: BTreeSet<String>,
    branch_entries: BTreeMap<String, (String, BTreeSet<String>)>,
    skeleton: BTreeSet<String>,
    strict: bool,
    requested_nodes: usize,
    nearby: BTreeSet<String>,
    terms: BTreeSet<String>,
    unlinked: Vec<String>,
    steps: usize,
    limited: bool,
    nearby_limited: bool,
}

impl FocusPlan {
    pub fn required_package(&self, package: &str) -> bool {
        self.required.contains(&package_node_id(package))
    }
    pub fn limit_code(&self) -> &'static str {
        if self.strict {
            "file-focus-limit"
        } else {
            "scope-focus-limit"
        }
    }

    pub fn report_scope(&self, graph: &mut Graph) {
        if self.strict {
            return;
        }
        let files: BTreeSet<_> = graph
            .nodes
            .iter()
            .filter(|node| node.kind == "file")
            .filter_map(|node| node.source.as_ref())
            .filter(|source| self.selected_paths.contains(&source.path))
            .map(|source| &source.path)
            .collect();
        let retained = graph
            .nodes
            .iter()
            .filter(|node| self.required.contains(&node.id))
            .count();
        let partial = files.len() < self.selected_paths.len() || retained < self.requested_nodes;
        if partial {
            graph.coverage.truncated = true;
        }
        graph
            .coverage
            .limitations
            .retain(|line| !line.starts_with("directory-focus:"));
        graph.coverage.limitations.push(format!(
            "directory-focus: {:?}; retained {} of {} admitted Rust files and {} of {} planned source/ancestry nodes; partial={partial}; omitted relationships are unknown",
            self.path, files.len(), self.selected_paths.len(), retained, self.requested_nodes
        ));
    }
}

#[derive(Default)]
struct FocusTerms(BTreeSet<String>);
impl<'ast> Visit<'ast> for FocusTerms {
    fn visit_ident(&mut self, value: &'ast proc_macro2::Ident) {
        self.0.insert(ident(value));
    }
}

#[derive(Clone)]
struct Symbol {
    id: String,
    kind: String,
    conditions: Vec<String>,
}

#[derive(Clone)]
struct Import {
    path: Vec<String>,
    glob: bool,
}

#[derive(Clone)]
struct Pending {
    from: String,
    kind: &'static str,
    path: Vec<String>,
    context: Context,
    local_scope: Option<Vec<String>>,
    source: SourceAnchor,
    conditions: Vec<String>,
    evidence: String,
    estimated_bytes: usize,
}

// 调用优先保留；同一优先级再按文件和来源节点轮转，避免前面的巨型函数吞掉整张图。
fn relation_priority(kind: &str) -> u8 {
    match kind {
        "calls" => 0,
        "implements" => 1,
        "uses-type" => 2,
        _ => 3,
    }
}

struct RustAnalyzer<'a, 'b> {
    engine: &'a mut Engine<'b>,
    catalog: &'a Catalog,
    symbols: BTreeMap<(String, String), Vec<Symbol>>,
    imports: BTreeMap<(String, String), BTreeMap<String, Vec<Import>>>,
    pending: pending::Pool,
    pending_file_budget: usize,
    pending_file_count: usize,
    selected_file_budget: usize,
    selected_file_count: usize,
    linked: BTreeSet<String>,
    visited: BTreeSet<(String, String, String)>,
    counts: BTreeMap<&'static str, usize>,
    focus: Option<FocusPlan>,
    pass: Pass,
    structural_queue: VecDeque<(Context, Vec<String>)>,
}

pub(super) fn plan_scope(
    engine: &mut Engine<'_>,
    catalog: &Catalog,
    path: &str,
    strict: bool,
) -> Result<FocusPlan, String> {
    let selected_paths: BTreeSet<String> = engine
        .files
        .keys()
        .filter(|candidate| {
            candidate.ends_with(".rs")
                && if strict {
                    candidate.as_str() == path
                } else {
                    path.is_empty() || candidate.starts_with(&format!("{path}/"))
                }
        })
        .cloned()
        .collect();
    if selected_paths.is_empty() {
        return Err(format!(
            "{}: requested scope {path:?} has no admitted Rust file",
            if strict {
                "file-focus-limit"
            } else {
                "scope-focus-limit"
            }
        ));
    }
    let mut terms = FocusTerms::default();
    for selected in &selected_paths {
        if let Ok(ast) = super::parse_rust_file(&engine.files[selected].text) {
            terms.visit_file(&ast);
        }
    }
    let plan = FocusPlan {
        path: path.into(),
        required: BTreeSet::new(),
        protected_nodes: BTreeSet::new(),
        protected_edges: BTreeSet::new(),
        selected_paths,
        branch_entries: BTreeMap::new(),
        skeleton: BTreeSet::new(),
        strict,
        requested_nodes: 0,
        nearby: BTreeSet::new(),
        terms: terms.0,
        unlinked: vec![],
        steps: 0,
        limited: false,
        nearby_limited: false,
    };
    // 规划只看已经过输入上限/排除规则的文本；它不落图、不消耗构图预算。
    let coverage = engine.graph.coverage.clone();
    let analyzed = engine.analyzed.clone();
    let excerpt_limited = engine.excerpt_limited.get();
    let mut analyzer = RustAnalyzer::new(engine, catalog, Some(plan));
    analyzer.pass = Pass::Discover;
    analyzer.walk_sources();
    let mut plan = analyzer.focus.take().expect("file plan");
    analyzer.engine.graph.coverage = coverage;
    analyzer.engine.analyzed = analyzed;
    analyzer.engine.excerpt_limited.set(excerpt_limited);
    if plan.limited {
        return Err(format!(
            "{}: module/source planning exceeded 250000 syntax nodes",
            plan.limit_code()
        ));
    }
    if plan.required.is_empty() {
        return Err(format!(
            "{}: no source context can be established for {path}",
            plan.limit_code()
        ));
    }
    for (_, lineage) in plan.branch_entries.values() {
        plan.skeleton.extend(lineage.iter().cloned());
    }
    // 外部包仍默认折叠；先保留源码明确提到的声明别名对应的包边界。
    for dependency in &catalog.dependencies {
        if plan.required_package(&dependency.from)
            && plan.terms.contains(&dependency.alias.replace('-', "_"))
        {
            plan.nearby.insert(package_node_id(&dependency.to));
        }
    }
    Ok(plan)
}

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    catalog: &Catalog,
    focus: Option<FocusPlan>,
) -> Result<Option<FocusPlan>, String> {
    let mut analyzer = RustAnalyzer::new(engine, catalog, focus);
    if analyzer.focus.is_some() {
        if analyzer.focus.as_ref().is_some_and(|plan| !plan.strict) {
            analyzer.pass = Pass::Skeleton;
            analyzer.walk_sources();
            if let Some(plan) = &mut analyzer.focus {
                plan.protected_nodes.extend(
                    plan.skeleton
                        .intersection(&analyzer.engine.node_ids)
                        .cloned(),
                );
            }
            analyzer.next_pass(Pass::Required);
        } else {
            analyzer.pass = Pass::Required;
        }
        analyzer.walk_sources();
        analyzer.check_required()?;
        for package in &catalog.packages {
            if analyzer
                .focus
                .as_ref()
                .is_some_and(|plan| plan.nearby.contains(&package_node_id(&package.identity.id)))
            {
                analyzer.engine.add_package(package);
            }
        }
        analyzer.next_pass(Pass::Nearby);
        analyzer.walk_sources();
        // 先解析已保留的中心/邻居关系，再补其它源码，避免全项目结构边抢空关系预算。
        analyzer.next_pass(Pass::FocusRelations);
        analyzer.walk_sources();
        analyzer.resolve_relations();
        if let Some(plan) = &mut analyzer.focus {
            plan.protected_edges.extend(
                analyzer
                    .engine
                    .graph
                    .edges
                    .iter()
                    .filter(|edge| {
                        if plan.strict {
                            plan.required.contains(&edge.from) || plan.required.contains(&edge.to)
                        } else {
                            edge.kind == "contains"
                                && plan.protected_nodes.contains(&edge.from)
                                && plan.protected_nodes.contains(&edge.to)
                        }
                    })
                    .map(|edge| edge.id.clone()),
            );
        }
        for package in &catalog.packages {
            analyzer.engine.add_package(package);
        }
        analyzer.next_pass(Pass::Complete);
    } else {
        // 无聚焦时先给真实模块/文件入口分配一半结构预算，再生成详细符号。
        analyzer.pass = Pass::Structure;
        analyzer.walk_sources();
        analyzer.next_pass(Pass::Complete);
    }
    analyzer.walk_sources();
    analyzer.resolve_relations();
    for (kind, count) in &analyzer.counts {
        analyzer.engine.limitation(format!("{kind}: {count} syntax occurrences; omitted relationships are unknown, not proof of absence"));
    }
    if analyzer
        .focus
        .as_ref()
        .is_some_and(|plan| plan.nearby_limited)
    {
        analyzer.engine.limitation("file-neighbor-plan-limit: nearby symbol scheduling was bounded; omitted relations are unknown");
    }
    Ok(analyzer.focus)
}

// WASM32 的 usize 乘积在 4 MiB × 1024 文件就会溢出；比例在更宽整数中计算。
fn budget_share(total: usize, selected: usize, all: usize) -> usize {
    (total as u128 * selected as u128 / all.max(1) as u128).min(total as u128) as usize
}

impl<'a, 'b> RustAnalyzer<'a, 'b> {
    fn new(engine: &'a mut Engine<'b>, catalog: &'a Catalog, focus: Option<FocusPlan>) -> Self {
        let source_count = engine
            .files
            .keys()
            .filter(|path| path.ends_with(".rs"))
            .count()
            .max(1);
        let count_limit = engine.input.config.max_edges;
        // 候选还保留解析上下文和重复来源，解析、去重后才生成最终关系；
        // 仅预留最终边 JSON 的两倍会在输出仍能容纳时提前截断候选。
        let candidate_bytes = engine.input.config.max_edge_bytes.saturating_mul(4);
        // 范围内文件至少共享四分之一候选预算；大目录按文件占比获得配额。
        // 每条候选仍经过原有有界队列，总配额不随选中文件数量增加。
        let selected_count = focus.as_ref().map_or(0, |plan| plan.selected_paths.len());
        let selected_bytes = if selected_count == 0 {
            0
        } else {
            (candidate_bytes / 4).max(budget_share(candidate_bytes, selected_count, source_count))
        };
        let selected_relations = if selected_count == 0 {
            0
        } else {
            (count_limit / 4).max(budget_share(count_limit, selected_count, source_count))
        };
        let others = source_count.saturating_sub(selected_count).max(1);
        Self {
            engine,
            catalog,
            focus,
            pass: Pass::Complete,
            structural_queue: VecDeque::new(),
            symbols: BTreeMap::new(),
            imports: BTreeMap::new(),
            pending: pending::Pool::new(candidate_bytes, count_limit),
            pending_file_budget: (candidate_bytes - selected_bytes) / others,
            selected_file_budget: selected_bytes / selected_count.max(1),
            pending_file_count: (count_limit - selected_relations) / others,
            selected_file_count: selected_relations / selected_count.max(1),
            linked: BTreeSet::new(),
            visited: BTreeSet::new(),
            counts: BTreeMap::new(),
        }
    }

    fn next_pass(&mut self, pass: Pass) {
        self.pass = pass;
        self.structural_queue.clear();
        self.linked.clear();
        self.visited.clear();
        self.symbols.clear();
        self.imports.clear();
        self.pending.clear();
        self.counts.clear();
    }

    fn semantic_pass(&self) -> bool {
        matches!(self.pass, Pass::FocusRelations | Pass::Complete)
    }

    fn allowed(&self, id: &str) -> bool {
        let Some(plan) = &self.focus else {
            return true;
        };
        match self.pass {
            Pass::Skeleton => plan.skeleton.contains(id),
            Pass::Required => plan.required.contains(id),
            Pass::Nearby | Pass::FocusRelations => {
                plan.required.contains(id) || plan.nearby.contains(id)
            }
            _ => true,
        }
    }

    fn emit_node(&mut self, node: GraphNode) -> Option<String> {
        if self.pass == Pass::Discover {
            let plan = self.focus.as_mut().expect("file plan");
            plan.steps += 1;
            if plan.steps > 250_000 {
                plan.limited = true;
                return None;
            }
            return Some(node.id);
        }
        if self.pass == Pass::Structure
            && !self.engine.node_ids.contains(&node.id)
            && (self.engine.graph.nodes.len() >= self.engine.input.config.max_nodes / 2
                || self.engine.node_bytes >= self.engine.input.config.max_node_bytes / 2)
        {
            return None;
        }
        self.allowed(&node.id)
            .then(|| self.engine.add_node(node))
            .flatten()
    }

    fn record_plan(&mut self, context: &Context, id: &str, path: &str, name: &str) {
        if self.pass != Pass::Discover {
            return;
        }
        let plan = self.focus.as_mut().expect("file plan");
        if plan.selected_paths.contains(path) {
            plan.required.extend(context.lineage.iter().cloned());
            plan.required.insert(id.into());
            if !plan.strict && name.is_empty() {
                let relative = if plan.path.is_empty() {
                    path
                } else {
                    path.strip_prefix(&format!("{}/", plan.path))
                        .unwrap_or(path)
                };
                let branch = relative.split('/').next().unwrap_or(relative).to_owned();
                let priority = |candidate: &str| {
                    (
                        !super::schedule::is_entry(candidate),
                        candidate.matches('/').count(),
                        candidate.to_owned(),
                    )
                };
                let replace = plan
                    .branch_entries
                    .get(&branch)
                    .is_none_or(|(previous, _)| priority(path) < priority(previous));
                if replace {
                    let mut lineage: BTreeSet<_> = context.lineage.iter().cloned().collect();
                    lineage.insert(id.into());
                    plan.branch_entries.insert(branch, (path.into(), lineage));
                }
            }
        } else if plan.terms.contains(name) {
            let bound = self
                .engine
                .input
                .config
                .max_nodes
                .saturating_mul(4)
                .min(24_000);
            if plan.nearby.len().saturating_add(context.lineage.len() + 1) <= bound {
                plan.nearby.extend(context.lineage.iter().cloned());
                plan.nearby.insert(id.into());
            } else {
                plan.nearby_limited = true;
            }
        }
    }

    fn check_required(&mut self) -> Result<(), String> {
        let Some(plan) = &mut self.focus else {
            return Ok(());
        };
        plan.requested_nodes = plan.required.len();
        if plan.strict
            && plan
                .required
                .iter()
                .any(|id| !self.engine.node_ids.contains(id))
        {
            return Err(format!(
                "file-focus-limit: {} and its source ancestry/symbols exceed the configured node or graph budget",
                plan.path
            ));
        }
        let selected = self.engine.graph.nodes.iter().find(|node| {
            node.kind == "file"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| plan.selected_paths.contains(&source.path))
        });
        let Some(selected) = selected else {
            return Err(format!(
                "{}: no file in {:?} fits the source graph budget",
                plan.limit_code(),
                plan.path
            ));
        };
        if plan.strict {
            plan.protected_nodes = plan.required.clone();
        } else {
            // 目录允许部分结果；至少保护一个真实文件及父链，最终 JSON 裁剪也不能变回空范围。
            let mut current = Some(selected.id.clone());
            while let Some(id) = current {
                if !plan.protected_nodes.insert(id.clone()) {
                    break;
                }
                current = self
                    .engine
                    .graph
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .and_then(|node| node.parent_id.clone());
            }
            plan.required.retain(|id| self.engine.node_ids.contains(id));
        }
        for node in &self.engine.graph.nodes {
            if plan.required.contains(&node.id)
                && let Some(parent) = &node.parent_id
                && !self.engine.graph.edges.iter().any(|edge| {
                    edge.kind == "contains" && edge.from == *parent && edge.to == node.id
                })
            {
                return Err(format!(
                    "{}: structural relations for {} exceed the relationship budget",
                    plan.limit_code(),
                    plan.path
                ));
            }
        }
        Ok(())
    }

    fn walk_sources(&mut self) {
        for package in &self.catalog.packages {
            if package.external && self.engine.external.is_none() {
                continue;
            }
            for target in &package.targets {
                self.target(package, target);
            }
        }
        while let Some((context, mut stack)) = self.structural_queue.pop_front() {
            self.file(context, &mut stack);
        }
        let unlinked: Vec<String> = if self.pass != Pass::Discover
            && let Some(plan) = &self.focus
        {
            plan.unlinked.clone()
        } else {
            self.engine
                .files
                .keys()
                .filter(|path| path.ends_with(".rs") && !self.linked.contains(*path))
                .cloned()
                .collect()
        };
        if self.pass == Pass::Discover {
            self.focus.as_mut().expect("file plan").unlinked = unlinked.clone();
        }
        if self.pass == Pass::Complete && !unlinked.is_empty() {
            self.engine.limitation(format!("unlinked-files: {} supplied Rust files are not proven reachable from Cargo target/module declarations; shown in a separate group", unlinked.len()));
        }
        for path in unlinked {
            self.unlinked_file(&path);
        }
    }

    fn unlinked_file(&mut self, path: &str) {
        let Some(package) = self
            .catalog
            .packages
            .iter()
            .filter(|p| p.manifest.is_some())
            .filter(|p| {
                p.manifest
                    .as_ref()
                    .map(|m| directory(m))
                    .is_some_and(|dir| dir.is_empty() || path.starts_with(&format!("{dir}/")))
            })
            .max_by_key(|p| p.manifest.as_ref().map_or(0, String::len))
            .or_else(|| {
                self.catalog
                    .packages
                    .iter()
                    .find(|p| !p.external || self.engine.external.is_some())
            })
        else {
            return;
        };
        let target = stable_id("target", &format!("{}\0unlinked", package.identity.id));
        let parent = package_node_id(&package.identity.id);
        if !self.allowed(&target) {
            return;
        }
        if self.focus.is_some() && self.pass != Pass::Discover {
            self.engine.add_package(package);
        }
        if self
            .emit_node(GraphNode {
                id: target.clone(),
                name: "未链接文件".into(),
                qualified_name: format!("{}::<unlinked>", package.identity.name),
                kind: "target".into(),
                parent_id: Some(parent.clone()),
                package_id: package.identity.id.clone(),
                external: self.engine.external.is_some(),
                summary: "未证明属于当前 Cargo target；仅提供文件内语法结构".into(),
                ..Default::default()
            })
            .is_none()
        {
            return;
        }
        let context = Context {
            package: package.identity.clone(),
            target: target.clone(),
            target_kind: "unlinked".into(),
            scope: vec!["<unlinked>".into(), path.into()],
            parent: target.clone(),
            lineage: vec![parent, target],
            file: path.into(),
            module_dir: directory(path).into(),
            inline_depth: 0,
            conditions: vec!["module-linkage=unknown".into()],
            self_type: None,
            generics: BTreeSet::new(),
            owner_symbol: None,
            comments: None,
        };
        self.file(context, &mut vec![]);
    }

    fn count(&mut self, name: &'static str) {
        *self.counts.entry(name).or_default() += 1;
    }

    fn target(&mut self, package: &Package, target: &Target) {
        let id = stable_id(
            "target",
            &format!(
                "{}\0{}\0{}\0{}",
                package.identity.id, target.kind, target.name, target.path
            ),
        );
        if !self.allowed(&id) {
            return;
        }
        if self.focus.is_some() && self.pass != Pass::Discover {
            self.engine.add_package(package);
        }
        let source = self.engine.files.get(&target.path).map(|file| {
            self.engine.anchor(
                file,
                &package.identity,
                &target.name,
                "target",
                0..file.text.len(),
            )
        });
        if self
            .emit_node(GraphNode {
                id: id.clone(),
                name: target.name.clone(),
                qualified_name: format!(
                    "{}::{}[{}]",
                    package.identity.name, target.name, target.kind
                ),
                kind: "target".into(),
                parent_id: Some(package_node_id(&package.identity.id)),
                package_id: package.identity.id.clone(),
                source,
                external: self.engine.external.is_some(),
                conditions: target.conditions.clone(),
                entry_point: matches!(
                    target.kind.as_str(),
                    "bin" | "example" | "custom-build" | "test" | "bench"
                ),
                summary: format!("Cargo target kind={}; path={}", target.kind, target.path),
                ..Default::default()
            })
            .is_none()
        {
            return;
        }
        let context = Context {
            package: package.identity.clone(),
            target: id.clone(),
            target_kind: target.kind.clone(),
            scope: vec![],
            parent: id.clone(),
            lineage: vec![package_node_id(&package.identity.id), id],
            file: target.path.clone(),
            module_dir: directory(&target.path).into(),
            inline_depth: 0,
            conditions: target.conditions.clone(),
            self_type: None,
            generics: BTreeSet::new(),
            owner_symbol: None,
            comments: None,
        };
        self.file(context, &mut vec![]);
    }

    fn file(&mut self, mut context: Context, stack: &mut Vec<String>) {
        if self.pass == Pass::Structure
            && (self.engine.graph.nodes.len() >= self.engine.input.config.max_nodes / 2
                || self.engine.node_bytes >= self.engine.input.config.max_node_bytes / 2)
        {
            return;
        }
        if stack.len() >= 128 {
            self.engine.graph.coverage.truncated = true;
            self.engine
                .limitation("module-depth-limit: maximum nesting of 128 modules reached");
            return;
        }
        if stack.contains(&context.file) {
            self.engine
                .graph
                .coverage
                .errors
                .push(format!("module-cycle: {}", context.file));
            return;
        }
        let id = stable_id(
            "file-node",
            &format!(
                "{}\0{}\0{}",
                context.target,
                context.scope.join("::"),
                context.file
            ),
        );
        if !self.allowed(&id) {
            return;
        }
        self.record_plan(&context, &id, &context.file, "");
        let key = (
            context.target.clone(),
            context.scope.join("::"),
            context.file.clone(),
        );
        if !self.visited.insert(key) {
            return;
        }
        let Some(mut file) = self.engine.files.get(&context.file).cloned() else {
            self.engine.graph.coverage.errors.push(format!(
                "missing-source: target/module file {} was not supplied",
                context.file
            ));
            return;
        };
        self.linked.insert(file.path.clone());
        // 逐文件解析并立即消费 AST，避免先缓存全项目语法树再复制，放大 WASM 内存。
        let ast = match super::parse_rust_file(&file.text) {
            Ok(ast) => {
                // syn 会剥离 BOM/脚本首行；补回字节偏移后再转 UTF-16，保留原始行列。
                file.span_offset = usize::from(file.text.starts_with('\u{feff}'))
                    * '\u{feff}'.len_utf8()
                    + ast.shebang.as_ref().map_or(0, String::len);
                self.engine.analyzed.insert(file.path.clone());
                Some(ast)
            }
            Err(error) => {
                if error.to_string().starts_with("syntax-depth-limit:") {
                    self.engine.graph.coverage.truncated = true;
                    self.engine.limitation(error.to_string());
                }
                let position = error.span().start();
                self.engine.graph.coverage.errors.push(format!(
                    "rust-parse: {}:{}:{}: {error}; file structure retained, items unavailable",
                    file.path,
                    position.line,
                    position.column + 1
                ));
                None
            }
        };
        if let Some(ast) = &ast {
            if self.pass != Pass::Discover {
                context.comments = Some(Rc::new(comments::CommentIndex::new(&file, ast)));
            }
            context
                .conditions
                .extend(self.attribute_conditions(&ast.attrs));
            context.conditions.sort();
            context.conditions.dedup();
        }
        if self
            .emit_node(GraphNode {
                id: id.clone(),
                name: file.path.rsplit('/').next().unwrap_or(&file.path).into(),
                qualified_name: format!("{}::{}", context.package.name, file.path),
                kind: "file".into(),
                parent_id: Some(context.parent.clone()),
                package_id: context.package.id.clone(),
                source: Some(self.engine.anchor(
                    &file,
                    &context.package,
                    &file.path,
                    "file",
                    0..file.text.len(),
                )),
                external: self.engine.external.is_some(),
                conditions: context.conditions.clone(),
                documentation: ast
                    .as_ref()
                    .map(|a| {
                        if has_documentation(&a.attrs) {
                            documentation(&a.attrs)
                        } else {
                            context
                                .comments
                                .as_ref()
                                .map_or_else(String::new, |index| index.file_header(&file))
                        }
                    })
                    .unwrap_or_default(),
                summary: if ast.is_none() {
                    "语法解析失败；保留原始文件与版本锚点".into()
                } else {
                    String::new()
                },
                ..Default::default()
            })
            .is_none()
        {
            return;
        }
        context.descend(id);
        if let Some(ast) = ast {
            stack.push(file.path.clone());
            self.items(&ast.items, &context, &file, stack);
            stack.pop();
        }
    }

    // 声明字段在一个边界统一生成锚点，避免各类 AST 分支遗漏版本或范围信息。
    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        context: &Context,
        file: &SourceFile,
        name: &str,
        kind: &str,
        span: Span,
        attrs: &[Attribute],
        visibility: String,
        signature: String,
        entry_point: bool,
        symbol_path: Option<Vec<String>>,
    ) -> Option<String> {
        let bytes = file.span_bytes(span);
        let node_documentation = if has_documentation(attrs) {
            documentation(attrs)
        } else {
            context
                .comments
                .as_ref()
                .map_or_else(String::new, |index| index.leading(file, bytes.start))
        };
        let mut conditions = context.conditions.clone();
        conditions.extend(self.attribute_conditions(attrs));
        conditions.sort();
        conditions.dedup();
        let mut qualified_name = symbol_path
            .as_ref()
            .map(|path| qualified(&context.package.name, path))
            .unwrap_or_else(|| {
                qualified(
                    &context.package.name,
                    &[context.scope.clone(), vec![name.into()]].concat(),
                )
            });
        if matches!(kind, "method" | "type" | "constant")
            && let Some(owner) = &context.owner_symbol
        {
            qualified_name = format!("{owner}::{name}");
        }
        // 笔记依赖限定符号身份，而不是图节点 ID；同文件不同 impl/cfg 定义必须分开。
        let source_symbol = if conditions.is_empty() {
            qualified_name.clone()
        } else {
            format!("{} [{}]", qualified_name, conditions.join("; "))
        };
        let id = stable_id(
            "source-node",
            &format!(
                "{}\0{}\0{}\0{}\0{}\0{}",
                context.target, file.path, qualified_name, kind, bytes.start, bytes.end
            ),
        );
        self.record_plan(context, &id, &file.path, name);
        let node = GraphNode {
            id: id.clone(),
            name: name.into(),
            qualified_name,
            kind: kind.into(),
            parent_id: Some(context.parent.clone()),
            package_id: context.package.id.clone(),
            source: Some(
                self.engine
                    .anchor(file, &context.package, &source_symbol, kind, bytes),
            ),
            visibility,
            signature,
            documentation: node_documentation,
            external: self.engine.external.is_some(),
            entry_point,
            conditions: conditions.clone(),
            ..Default::default()
        };
        self.emit_node(node)?;
        if self.semantic_pass()
            && let Some(path) = symbol_path
        {
            self.symbols
                .entry((context.target.clone(), path.join("::")))
                .or_default()
                .push(Symbol {
                    id: id.clone(),
                    kind: kind.into(),
                    conditions,
                });
        }
        Some(id)
    }

    fn attribute_conditions(&mut self, attrs: &[Attribute]) -> Vec<String> {
        let result = conditions(attrs);
        if !result.is_empty() {
            self.count("cfg-not-evaluated");
        }
        if attrs.iter().any(|a| a.path().is_ident("derive")) {
            self.count("derive-not-expanded");
        }
        result
    }

    fn items(
        &mut self,
        items: &[Item],
        context: &Context,
        file: &SourceFile,
        stack: &mut Vec<String>,
    ) {
        // 文件栈不包含内联模块；按完整模块作用域限制混合嵌套，避免同文件递归绕过深度保护。
        if context.scope.len() >= 128 {
            self.engine.graph.coverage.truncated = true;
            self.engine
                .limitation("module-depth-limit: maximum nesting of 128 modules reached");
            return;
        }
        for item in items {
            if matches!(self.pass, Pass::Structure | Pass::Skeleton)
                && !matches!(item, Item::Mod(_))
            {
                continue;
            }
            if self.focus.is_none()
                && self.engine.graph.nodes.len() >= self.engine.input.config.max_nodes
            {
                self.engine.graph.coverage.record_budget(
                    "maxNodes",
                    self.engine.input.config.max_nodes,
                    self.engine.graph.nodes.len() + 1,
                    "nodes",
                );
                return;
            }
            match item {
                Item::Mod(module) => {
                    let name = ident(&module.ident);
                    let mut scope = context.scope.clone();
                    scope.push(name.clone());
                    let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "module",
                        module.span(),
                        &module.attrs,
                        visibility(&module.vis),
                        snippet(file, module.mod_token.span),
                        false,
                        Some(scope.clone()),
                    ) else {
                        continue;
                    };
                    let mut child = context.clone();
                    child.descend(id);
                    child.scope = scope;
                    child.conditions.extend(conditions(&module.attrs));
                    child.self_type = None;
                    let path_attr = path_attribute(&module.attrs);
                    let conditional_path = module.attrs.iter().any(|a| {
                        a.path().is_ident("cfg_attr")
                            && a.meta.to_token_stream().to_string().contains("path")
                    });
                    if conditional_path {
                        self.count("conditional-module-path");
                        continue;
                    }
                    if let Some((_, items)) = &module.content {
                        child.inline_depth += 1;
                        child.module_dir = path_attr
                            .as_deref()
                            .and_then(|p| join_relative(&context.module_dir, p))
                            .or_else(|| join_relative(&context.module_dir, &name))
                            .unwrap_or_default();
                        self.items(items, &child, file, stack);
                    } else {
                        let candidates = if let Some(path) = path_attr {
                            let base = if context.inline_depth == 0 {
                                directory(&context.file)
                            } else {
                                &context.module_dir
                            };
                            join_relative(base, &path).into_iter().collect::<Vec<_>>()
                        } else {
                            [format!("{name}.rs"), format!("{name}/mod.rs")]
                                .iter()
                                .filter_map(|path| join_relative(&context.module_dir, path))
                                .collect()
                        };
                        let available: Vec<_> = candidates
                            .iter()
                            .filter(|p| self.engine.files.contains_key(*p))
                            .cloned()
                            .collect();
                        if available.len() != 1 {
                            self.engine.graph.coverage.errors.push(format!(
                                "module-source: {}: mod {name}: {} supplied candidates ({})",
                                file.path,
                                available.len(),
                                candidates.join(", ")
                            ));
                            continue;
                        }
                        child.file = available[0].clone();
                        child.inline_depth = 0;
                        child.module_dir =
                            if child.file.ends_with("/mod.rs") || child.file == "mod.rs" {
                                directory(&child.file).into()
                            } else {
                                child.file.trim_end_matches(".rs").into()
                            };
                        if self.pass == Pass::Structure {
                            self.structural_queue.push_back((child, stack.clone()));
                        } else {
                            self.file(child, stack);
                        }
                    }
                }
                Item::Fn(function) => {
                    let name = ident(&function.sig.ident);
                    let mut path = context.scope.clone();
                    path.push(name.clone());
                    let entry = (name == "main"
                        && context.scope.is_empty()
                        && matches!(
                            context.target_kind.as_str(),
                            "bin" | "example" | "custom-build"
                        ))
                        || function
                            .attrs
                            .iter()
                            .any(|a| a.path().is_ident("test") || a.path().is_ident("bench"));
                    let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "function",
                        function.span(),
                        &function.attrs,
                        visibility(&function.vis),
                        signature(file, &function.vis, &function.sig),
                        entry,
                        Some(path),
                    ) else {
                        continue;
                    };
                    let mut child = context.clone();
                    child.descend(id.clone());
                    child.conditions.extend(conditions(&function.attrs));
                    child.generics.extend(generic_names(&function.sig.generics));
                    self.function(
                        &id,
                        &function.sig,
                        Some(&function.block),
                        &child,
                        file,
                        stack,
                    );
                }
                Item::Struct(item) => {
                    let name = ident(&item.ident);
                    let path = named_path(context, &name);
                    if let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "struct",
                        item.span(),
                        &item.attrs,
                        visibility(&item.vis),
                        format!(
                            "{}struct {}{}",
                            visibility_prefix(&item.vis),
                            name,
                            item.generics.to_token_stream()
                        ),
                        false,
                        Some(path),
                    ) {
                        let mut child = context.clone();
                        child.generics.extend(generic_names(&item.generics));
                        self.types(&id, &child, file, |visitor| visitor.visit_item_struct(item));
                    }
                }
                Item::Enum(item) => {
                    let name = ident(&item.ident);
                    let path = named_path(context, &name);
                    if let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "enum",
                        item.span(),
                        &item.attrs,
                        visibility(&item.vis),
                        format!(
                            "{}enum {}{}",
                            visibility_prefix(&item.vis),
                            name,
                            item.generics.to_token_stream()
                        ),
                        false,
                        Some(path),
                    ) {
                        let mut child = context.clone();
                        child.generics.extend(generic_names(&item.generics));
                        self.types(&id, &child, file, |visitor| visitor.visit_item_enum(item));
                    }
                }
                Item::Union(item) => {
                    let name = ident(&item.ident);
                    let path = named_path(context, &name);
                    if let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "union",
                        item.span(),
                        &item.attrs,
                        visibility(&item.vis),
                        format!("union {}{}", name, item.generics.to_token_stream()),
                        false,
                        Some(path),
                    ) {
                        let mut child = context.clone();
                        child.generics.extend(generic_names(&item.generics));
                        self.types(&id, &child, file, |visitor| visitor.visit_item_union(item));
                    }
                }
                Item::Trait(item) => self.trait_item(item, context, file, stack),
                Item::Impl(item) => self.impl_item(item, context, file, stack),
                Item::Type(item) => {
                    let name = ident(&item.ident);
                    let path = named_path(context, &name);
                    if let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "type",
                        item.span(),
                        &item.attrs,
                        visibility(&item.vis),
                        snippet(file, item.span()),
                        false,
                        Some(path),
                    ) {
                        let mut child = context.clone();
                        child.generics.extend(generic_names(&item.generics));
                        self.types(&id, &child, file, |visitor| visitor.visit_item_type(item));
                    }
                }
                Item::Const(item) => {
                    let name = ident(&item.ident);
                    let path = named_path(context, &name);
                    if let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "constant",
                        item.span(),
                        &item.attrs,
                        visibility(&item.vis),
                        format!("const {name}: {}", item.ty.to_token_stream()),
                        false,
                        Some(path),
                    ) {
                        self.expression(&id, &item.expr, context, file);
                        self.types(&id, context, file, |visitor| visitor.visit_type(&item.ty));
                    }
                }
                Item::Static(item) => {
                    let name = ident(&item.ident);
                    let path = named_path(context, &name);
                    if let Some(id) = self.node(
                        context,
                        file,
                        &name,
                        "constant",
                        item.span(),
                        &item.attrs,
                        visibility(&item.vis),
                        format!("static {name}: {}", item.ty.to_token_stream()),
                        false,
                        Some(path),
                    ) {
                        self.expression(&id, &item.expr, context, file);
                        self.types(&id, context, file, |visitor| visitor.visit_type(&item.ty));
                    }
                }
                Item::Use(item) => {
                    let mut imports = Vec::new();
                    flatten_use(&item.tree, vec![], &mut imports);
                    let key = (context.target.clone(), context.scope.join("::"));
                    for (alias, import) in imports {
                        self.imports
                            .entry(key.clone())
                            .or_default()
                            .entry(alias.clone())
                            .or_default()
                            .push(import.clone());
                        if import.glob {
                            self.count("glob-import-unresolved");
                        } else {
                            self.pending_relation(&context.parent, "references", import.path, context, None,
                                file, item.span(), conditions(&item.attrs), "use declaration; re-exports and namespace resolution are syntax candidates".into());
                        }
                    }
                }
                Item::Macro(item) => {
                    self.count("macro-not-expanded");
                    let name = item
                        .ident
                        .as_ref()
                        .map(ident)
                        .unwrap_or_else(|| format!("{}!", item.mac.path.to_token_stream()));
                    let path = item.ident.as_ref().map(|_| named_path(context, &name));
                    self.node(
                        context,
                        file,
                        &name,
                        "macro",
                        item.span(),
                        &item.attrs,
                        String::new(),
                        format!("{}! (tokens omitted)", item.mac.path.to_token_stream()),
                        false,
                        path,
                    );
                }
                Item::ExternCrate(item) => {
                    let alias = item
                        .rename
                        .as_ref()
                        .map(|(_, alias)| ident(alias))
                        .unwrap_or_else(|| ident(&item.ident));
                    self.imports
                        .entry((context.target.clone(), context.scope.join("::")))
                        .or_default()
                        .entry(alias)
                        .or_default()
                        .push(Import {
                            path: vec![ident(&item.ident)],
                            glob: false,
                        });
                    self.pending_relation(
                        &context.parent,
                        "references",
                        vec![ident(&item.ident)],
                        context,
                        None,
                        file,
                        item.span(),
                        conditions(&item.attrs),
                        "extern crate declaration; package binding is a syntax candidate".into(),
                    );
                }
                Item::ForeignMod(_) => self.count("foreign-items-unresolved"),
                Item::TraitAlias(_) => self.count("trait-alias-unresolved"),
                Item::Verbatim(_) => self.count("verbatim-items-unresolved"),
                _ => {}
            }
        }
    }

    fn trait_item(
        &mut self,
        item: &syn::ItemTrait,
        context: &Context,
        file: &SourceFile,
        stack: &mut Vec<String>,
    ) {
        let name = ident(&item.ident);
        let path = named_path(context, &name);
        let Some(id) = self.node(
            context,
            file,
            &name,
            "trait",
            item.span(),
            &item.attrs,
            visibility(&item.vis),
            format!(
                "trait {}{}: {}",
                name,
                item.generics.to_token_stream(),
                item.supertraits.to_token_stream()
            ),
            false,
            Some(path.clone()),
        ) else {
            return;
        };
        let mut child = context.clone();
        child.descend(id.clone());
        child.generics.extend(generic_names(&item.generics));
        child.self_type = Some(path.clone());
        child.owner_symbol = Some(qualified(&context.package.name, &path));
        child.conditions.extend(conditions(&item.attrs));
        self.types(&id, &child, file, |visitor| {
            visitor.visit_generics(&item.generics);
            for bound in &item.supertraits {
                visitor.visit_type_param_bound(bound);
            }
        });
        for member in &item.items {
            match member {
                syn::TraitItem::Fn(method) => {
                    let name = ident(&method.sig.ident);
                    let mut member_path = path.clone();
                    member_path.push(name.clone());
                    if let Some(id) = self.node(
                        &child,
                        file,
                        &name,
                        "method",
                        method.span(),
                        &method.attrs,
                        "trait".into(),
                        snippet(file, method.sig.span()),
                        false,
                        Some(member_path),
                    ) {
                        let mut body_context = child.clone();
                        body_context.descend(id.clone());
                        body_context.conditions.extend(conditions(&method.attrs));
                        body_context
                            .generics
                            .extend(generic_names(&method.sig.generics));
                        self.function(
                            &id,
                            &method.sig,
                            method.default.as_ref(),
                            &body_context,
                            file,
                            stack,
                        );
                    }
                }
                syn::TraitItem::Type(ty) => {
                    let name = ident(&ty.ident);
                    let mut member_path = path.clone();
                    member_path.push(name.clone());
                    if let Some(member_id) = self.node(
                        &child,
                        file,
                        &name,
                        "type",
                        ty.span(),
                        &ty.attrs,
                        "trait".into(),
                        snippet(file, ty.span()),
                        false,
                        Some(member_path),
                    ) {
                        self.types(&member_id, &child, file, |v| v.visit_trait_item_type(ty));
                    }
                }
                syn::TraitItem::Const(value) => {
                    let name = ident(&value.ident);
                    let mut member_path = path.clone();
                    member_path.push(name.clone());
                    if let Some(member_id) = self.node(
                        &child,
                        file,
                        &name,
                        "constant",
                        value.span(),
                        &value.attrs,
                        "trait".into(),
                        format!("const {name}: {}", value.ty.to_token_stream()),
                        false,
                        Some(member_path),
                    ) {
                        self.types(&member_id, &child, file, |v| v.visit_type(&value.ty));
                        if let Some((_, expression)) = &value.default {
                            self.expression(&member_id, expression, &child, file);
                        }
                    }
                }
                syn::TraitItem::Macro(_) => self.count("macro-not-expanded"),
                _ => {}
            }
        }
    }

    fn impl_item(
        &mut self,
        item: &syn::ItemImpl,
        context: &Context,
        file: &SourceFile,
        stack: &mut Vec<String>,
    ) {
        let self_text = item.self_ty.to_token_stream().to_string();
        let trait_text = item
            .trait_
            .as_ref()
            .map(|(_, path, _)| path.to_token_stream().to_string());
        let name = trait_text
            .as_ref()
            .map(|tr| format!("impl {tr} for {self_text}"))
            .unwrap_or_else(|| format!("impl {self_text}"));
        let Some(id) = self.node(
            context,
            file,
            &name,
            "impl",
            item.span(),
            &item.attrs,
            String::new(),
            format!(
                "impl {} {} {}",
                item.generics.to_token_stream(),
                name.trim_start_matches("impl "),
                item.generics.where_clause.to_token_stream()
            ),
            false,
            None,
        ) else {
            return;
        };
        let mut child = context.clone();
        child.descend(id.clone());
        child.conditions.extend(conditions(&item.attrs));
        child.generics.extend(generic_names(&item.generics));
        child.owner_symbol = Some(qualified(
            &context.package.name,
            &named_path(context, &name),
        ));
        child.self_type = match item.self_ty.as_ref() {
            syn::Type::Path(path) if path.qself.is_none() => {
                Some(absolutize(&path_segments(&path.path), &context.scope))
            }
            _ => None,
        };
        if let Some((negation, path, _)) = &item.trait_ {
            let mut extra = vec![];
            if negation.is_some() {
                extra.push("negative-impl=true".into());
            }
            self.pending_relation(
                &id,
                "implements",
                path_segments(path),
                &child,
                None,
                file,
                path.span(),
                extra,
                "explicit impl syntax; trait/type resolution and cfg activation are unverified"
                    .into(),
            );
        }
        self.types(&id, &child, file, |v| {
            v.visit_type(&item.self_ty);
            v.visit_generics(&item.generics);
        });
        for member in &item.items {
            match member {
                syn::ImplItem::Fn(method) => {
                    let name = ident(&method.sig.ident);
                    let member_path = child.self_type.as_ref().map(|path| {
                        let mut path = path.clone();
                        path.push(name.clone());
                        path
                    });
                    if let Some(id) = self.node(
                        &child,
                        file,
                        &name,
                        "method",
                        method.span(),
                        &method.attrs,
                        visibility(&method.vis),
                        signature(file, &method.vis, &method.sig),
                        false,
                        member_path,
                    ) {
                        let mut body_context = child.clone();
                        body_context.descend(id.clone());
                        body_context.conditions.extend(conditions(&method.attrs));
                        body_context
                            .generics
                            .extend(generic_names(&method.sig.generics));
                        self.function(
                            &id,
                            &method.sig,
                            Some(&method.block),
                            &body_context,
                            file,
                            stack,
                        );
                    }
                }
                syn::ImplItem::Const(value) => {
                    let name = ident(&value.ident);
                    let member_path = child
                        .self_type
                        .as_ref()
                        .map(|p| [p.clone(), vec![name.clone()]].concat());
                    if let Some(id) = self.node(
                        &child,
                        file,
                        &name,
                        "constant",
                        value.span(),
                        &value.attrs,
                        visibility(&value.vis),
                        format!("const {name}: {}", value.ty.to_token_stream()),
                        false,
                        member_path,
                    ) {
                        self.expression(&id, &value.expr, &child, file);
                        self.types(&id, &child, file, |v| v.visit_type(&value.ty));
                    }
                }
                syn::ImplItem::Type(value) => {
                    let name = ident(&value.ident);
                    let member_path = child
                        .self_type
                        .as_ref()
                        .map(|p| [p.clone(), vec![name.clone()]].concat());
                    if let Some(id) = self.node(
                        &child,
                        file,
                        &name,
                        "type",
                        value.span(),
                        &value.attrs,
                        visibility(&value.vis),
                        snippet(file, value.span()),
                        false,
                        member_path,
                    ) {
                        self.types(&id, &child, file, |v| v.visit_type(&value.ty));
                    }
                }
                syn::ImplItem::Macro(_) => self.count("macro-not-expanded"),
                _ => {}
            }
        }
    }

    fn function(
        &mut self,
        from: &str,
        signature: &syn::Signature,
        body: Option<&syn::Block>,
        context: &Context,
        file: &SourceFile,
        stack: &mut Vec<String>,
    ) {
        self.types(from, context, file, |v| v.visit_signature(signature));
        let Some(body) = body else {
            return;
        };
        let mut bindings = BindingCollector::default();
        for argument in &signature.inputs {
            bindings.visit_fn_arg(argument);
        }
        bindings.visit_block(body);
        let local_scope = [context.scope.clone(), vec![format!("<body:{from}>")]].concat();
        let mut collector = BodyCollector::new(bindings.names);
        collector.visit_block(body);
        self.collect_body(from, context, Some(local_scope.clone()), file, &collector);
        if !collector.items.is_empty() {
            let mut nested = context.clone();
            nested.scope = local_scope;
            nested.descend(from.into());
            self.items(&collector.items, &nested, file, stack);
        }
    }

    fn expression(
        &mut self,
        from: &str,
        expression: &syn::Expr,
        context: &Context,
        file: &SourceFile,
    ) {
        let mut bindings = BindingCollector::default();
        bindings.visit_expr(expression);
        let mut collector = BodyCollector::new(bindings.names);
        collector.visit_expr(expression);
        self.collect_body(from, context, None, file, &collector);
    }

    fn collect_body(
        &mut self,
        from: &str,
        context: &Context,
        local_scope: Option<Vec<String>>,
        file: &SourceFile,
        collector: &BodyCollector,
    ) {
        for relation in &collector.relations {
            let mut path = relation.path.clone();
            if relation.method {
                if relation.self_receiver {
                    if let Some(self_type) = &context.self_type {
                        path = [vec!["crate".into()], self_type.clone(), path].concat();
                    } else {
                        self.count("method-receiver-unresolved");
                        continue;
                    }
                } else {
                    self.count("method-receiver-unresolved");
                    continue;
                }
            }
            if path.first().is_some_and(|p| context.generics.contains(p)) {
                self.count("generic-dispatch-unresolved");
                continue;
            }
            self.pending_relation(from, relation.kind, path, context, local_scope.clone(), file, relation.span,
                relation.conditions.clone(), if relation.method {
                    "self method syntax candidate; receiver and dispatch not type checked".into()
                } else { "lexical syntax candidate; imports, shadowing and runtime execution are not semantically confirmed".into() });
        }
        for (kind, count) in &collector.counts {
            *self.counts.entry(kind).or_default() += count;
        }
        self.types(from, context, file, |visitor| {
            for path in &collector.types {
                visitor.visit_type_path(path);
            }
        });
    }

    fn types<'ast>(
        &mut self,
        from: &str,
        context: &Context,
        file: &SourceFile,
        collect: impl FnOnce(&mut TypeCollector<'ast>),
    ) {
        let mut visitor = TypeCollector::default();
        collect(&mut visitor);
        for (path, span) in visitor.paths {
            if path
                .first()
                .is_some_and(|name| context.generics.contains(name))
            {
                continue;
            }
            self.pending_relation(from, "uses-type", path, context, None, file, span, vec![],
                "type/bound syntax candidate; aliases, generic substitution and type resolution are unverified".into());
        }
    }

    // 候选边集中保留来源、条件和定位，预算检查不分散到各个语法分支。
    #[allow(clippy::too_many_arguments)]
    fn pending_relation(
        &mut self,
        from: &str,
        kind: &'static str,
        path: Vec<String>,
        context: &Context,
        local_scope: Option<Vec<String>>,
        file: &SourceFile,
        span: Span,
        extra: Vec<String>,
        evidence: String,
    ) {
        if path.is_empty() {
            return;
        }
        if self.pass == Pass::Discover {
            self.record_plan(
                context,
                from,
                &file.path,
                path.last().map_or("", String::as_str),
            );
            return;
        }
        if !self.semantic_pass() {
            return;
        }
        let focus_file = self
            .focus
            .as_ref()
            .is_some_and(|plan| plan.selected_paths.contains(&file.path));
        let file_budget = if focus_file {
            self.selected_file_budget
        } else {
            self.pending_file_budget
        };
        let file_count = if focus_file {
            self.selected_file_count
        } else {
            self.pending_file_count
        };
        let mut conditions = context.conditions.clone();
        conditions.extend(extra);
        conditions.sort();
        conditions.dedup();
        let source = self.engine.relation_anchor(
            file,
            &context.package,
            &path.join("::"),
            kind,
            file.span_bytes(span),
        );
        if !self
            .engine
            .accepts_relation_at(from, kind, &source.path, &source.range)
        {
            return;
        }
        let estimated_bytes = serde_json::to_vec(&source).map_or(4096, |bytes| bytes.len())
            + evidence.len()
            + from.len()
            + conditions.iter().map(String::len).sum::<usize>()
            + context.scope.iter().map(String::len).sum::<usize>()
            + 512;
        // 祖先链只用于结构规划，不随每条待解析关系复制，维持候选内存预算。
        let mut relation_context = context.clone();
        relation_context.lineage.clear();
        relation_context.comments = None;
        let pending = Pending {
            from: from.into(),
            kind,
            source,
            path,
            context: relation_context,
            local_scope,
            conditions,
            evidence,
            estimated_bytes,
        };
        if self.pending.push(pending, file_budget, file_count) != 0 {
            self.engine.graph.coverage.truncated = true;
            self.count("pending-relation-byte-limit");
        }
    }

    /// 依次发出各文件、各来源节点的候选；最后阶段仍服从配置的关系预算。
    fn fair_pending(&mut self) -> Vec<Pending> {
        let mut buckets =
            BTreeMap::<u8, BTreeMap<String, BTreeMap<String, VecDeque<Pending>>>>::new();
        let pending_count = self.pending.len();
        for (file, rows) in self.pending.take() {
            for row in rows {
                buckets
                    .entry(relation_priority(row.kind))
                    .or_default()
                    .entry(file.clone())
                    .or_default()
                    .entry(row.from.clone())
                    .or_default()
                    .push_back(row);
            }
        }
        let mut categories = BTreeMap::<u8, VecDeque<Pending>>::new();
        for (rank, mut files) in buckets {
            let ordered = categories.entry(rank).or_default();
            // 一次轮转只取每个文件的一条；文件内按调用者轮转，而不是先耗尽首个函数。
            let mut file_queues: Vec<VecDeque<VecDeque<Pending>>> = files
                .values_mut()
                .map(|owners| std::mem::take(owners).into_values().collect())
                .collect();
            while file_queues.iter().any(|queue| !queue.is_empty()) {
                for queue in &mut file_queues {
                    if let Some(mut owner) = queue.pop_front() {
                        if let Some(row) = owner.pop_front() {
                            ordered.push_back(row);
                        }
                        if !owner.is_empty() {
                            queue.push_back(owner);
                        }
                    }
                }
            }
        }
        let mut ordered = Vec::with_capacity(pending_count);
        // calls 加权而不独占：若先耗尽整个 calls 桶，1 MiB 图预算会吃掉所有类型与引用。
        while categories.values().any(|rows| !rows.is_empty()) {
            for rank in [0, 0, 0, 1, 2, 3] {
                if let Some(row) = categories.get_mut(&rank).and_then(VecDeque::pop_front) {
                    ordered.push(row);
                }
            }
        }
        if let Some(plan) = &self.focus {
            // 只让所选范围先出队；稳定排序保留范围内既有的跨种类、文件与调用者轮转。
            ordered.sort_by_key(|row| !plan.selected_paths.contains(&row.context.file));
        }
        ordered
    }

    fn resolve_relations(&mut self) {
        for pending in self.fair_pending() {
            let mut candidates = self.lookup(&pending);
            candidates.retain(|symbol| match pending.kind {
                "calls" => matches!(symbol.kind.as_str(), "function" | "method" | "struct"),
                "implements" => symbol.kind == "trait",
                "uses-type" => matches!(
                    symbol.kind.as_str(),
                    "struct" | "enum" | "union" | "trait" | "type"
                ),
                _ => true,
            });
            let external_boundary = candidates.is_empty();
            if external_boundary {
                candidates = self.external_packages(&pending);
            }
            candidates.sort_by(|a, b| a.id.cmp(&b.id));
            candidates.dedup_by(|a, b| a.id == b.id);
            if candidates.is_empty() {
                if pending.kind == "calls" {
                    self.count("call-target-unresolved");
                } else if pending.kind == "implements" {
                    self.count("trait-target-unresolved");
                }
                continue;
            }
            let ambiguous = candidates.len() > 1;
            for candidate in candidates {
                let mut conditions = pending.conditions.clone();
                conditions.extend(
                    candidate
                        .conditions
                        .iter()
                        .map(|condition| format!("target-condition={condition}")),
                );
                if external_boundary {
                    conditions.push("target-scope=external-package".into());
                    conditions.push("symbol-resolution=unverified".into());
                }
                conditions.sort();
                conditions.dedup();
                self.engine.add_edge(GraphEdge {
                    from: pending.from.clone(),
                    to: candidate.id,
                    kind: pending.kind.into(),
                    // 同名、cfg 分支与关联函数都可能产生多个候选，语法层绝不冒充已确认调用。
                    confidence: "candidate".into(),
                    evidence: format!(
                        "{}; path={}; ambiguous={ambiguous}{}",
                        pending.evidence,
                        pending.path.join("::"),
                        if external_boundary { "; external package boundary only; symbol and runtime dispatch are unverified" } else { "" }
                    ),
                    source: Some(pending.source.clone()),
                    conditions,
                    ..Default::default()
                });
            }
        }
    }

    // 外包默认不展开时，仍能从真正的文件/模块/函数连到明确声明的包边界。
    // 不按 Cargo.lock 全局短名猜调用：lock 中的传递依赖也不自动进入源码 extern prelude。
    fn external_packages(&self, pending: &Pending) -> Vec<Symbol> {
        let context = &pending.context;
        let mut paths = vec![pending.path.clone()];
        let mut result = vec![];
        let mut seen = BTreeSet::new();
        while let Some(path) = paths.pop() {
            if path.is_empty()
                || !seen.insert(path.clone())
                || seen.len() > 16
                || matches!(path[0].as_str(), "crate" | "self" | "super" | "Self")
            {
                continue;
            }
            let scope_keys = pending
                .local_scope
                .iter()
                .chain(std::iter::once(&context.scope));
            let mut aliases = None;
            let mut local_binding = false;
            for scope in scope_keys {
                let key = (context.target.clone(), scope.join("::"));
                if let Some(found) = self
                    .imports
                    .get(&key)
                    .and_then(|imports| imports.get(&path[0]))
                {
                    aliases = Some(found);
                    break;
                }
                let name = [scope.clone(), vec![path[0].clone()]].concat().join("::");
                if self.symbols.contains_key(&(context.target.clone(), name)) {
                    local_binding = true;
                    break;
                }
            }
            if local_binding {
                continue;
            }
            if let Some(aliases) = aliases {
                let mut changed = false;
                for alias in aliases.iter().filter(|alias| !alias.glob) {
                    let expanded = [alias.path.clone(), path[1..].to_vec()].concat();
                    if expanded != path {
                        paths.push(expanded);
                        changed = true;
                    }
                }
                // 显式别名优先于同名依赖；别名指向本地模块时不能回退成外包调用。
                if changed {
                    continue;
                }
            }
            for dependency in &self.catalog.dependencies {
                if dependency.from != context.package.id
                    || !matches!(
                        dependency.kind.as_str(),
                        "declares-dependency" | "resolves-dependency"
                    )
                    || dependency.alias.replace('-', "_") != path[0]
                {
                    continue;
                }
                if let Some(package) = self
                    .catalog
                    .packages
                    .iter()
                    .find(|package| package.identity.id == dependency.to && package.external)
                {
                    result.push(Symbol {
                        id: package_node_id(&package.identity.id),
                        kind: "package".into(),
                        conditions: dependency.conditions.clone(),
                    });
                }
            }
        }
        result
    }

    fn lookup(&self, pending: &Pending) -> Vec<Symbol> {
        let context = &pending.context;
        let mut path = pending.path.clone();
        if path.first().map(String::as_str) == Some("Self") {
            let Some(self_type) = &context.self_type else {
                return vec![];
            };
            path = [vec!["crate".into()], self_type.clone(), path[1..].to_vec()].concat();
        }
        let mut keys = BTreeSet::new();
        if let Some(local) = &pending.local_scope
            && !matches!(
                path.first().map(String::as_str),
                Some("crate" | "self" | "super")
            )
        {
            keys.insert((
                context.target.clone(),
                [local.clone(), path.clone()].concat().join("::"),
            ));
        }
        if matches!(
            path.first().map(String::as_str),
            Some("crate" | "self" | "super")
        ) {
            keys.insert((
                context.target.clone(),
                absolutize(&path, &context.scope).join("::"),
            ));
        } else {
            keys.insert((
                context.target.clone(),
                [context.scope.clone(), path.clone()].concat().join("::"),
            ));
            if let Some(aliases) = self
                .imports
                .get(&(context.target.clone(), context.scope.join("::")))
                .and_then(|imports| imports.get(&path[0]))
            {
                for alias in aliases.iter().filter(|a| !a.glob) {
                    let expanded = [alias.path.clone(), path[1..].to_vec()].concat();
                    keys.insert((
                        context.target.clone(),
                        absolutize(&expanded, &context.scope).join("::"),
                    ));
                    if !matches!(
                        expanded.first().map(String::as_str),
                        Some("crate" | "self" | "super")
                    ) {
                        keys.insert((context.target.clone(), expanded.join("::")));
                    }
                    self.cross_crate_keys(context, &expanded, &mut keys);
                }
            }
            self.cross_crate_keys(context, &path, &mut keys);
        }
        keys.into_iter()
            .filter_map(|key| self.symbols.get(&key))
            .flatten()
            .cloned()
            .collect()
    }

    fn cross_crate_keys(
        &self,
        context: &Context,
        path: &[String],
        keys: &mut BTreeSet<(String, String)>,
    ) {
        if path.len() < 2 {
            return;
        }
        let mut packages = BTreeSet::new();
        for dependency in &self.catalog.dependencies {
            if dependency.from == context.package.id
                && matches!(
                    dependency.kind.as_str(),
                    "declares-dependency" | "resolves-dependency"
                )
                && dependency.alias.replace('-', "_") == path[0]
            {
                packages.insert(dependency.to.clone());
            }
        }
        for package in &self.catalog.packages {
            if package.identity.id == context.package.id
                && package.identity.name.replace('-', "_") == path[0]
            {
                packages.insert(package.identity.id.clone());
            }
            if !packages.contains(&package.identity.id) {
                continue;
            }
            for target in &package.targets {
                if !matches!(target.kind.as_str(), "lib" | "rlib" | "proc-macro") {
                    continue;
                }
                let id = stable_id(
                    "target",
                    &format!(
                        "{}\0{}\0{}\0{}",
                        package.identity.id, target.kind, target.name, target.path
                    ),
                );
                keys.insert((id, path[1..].join("::")));
            }
        }
    }
}

#[derive(Default)]
struct BindingCollector {
    names: BTreeSet<String>,
}
impl<'ast> Visit<'ast> for BindingCollector {
    fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
        self.names.insert(ident(&pattern.ident));
        visit::visit_pat_ident(self, pattern);
    }
    fn visit_item(&mut self, item: &'ast Item) {
        // 函数内 use 会遮蔽同名函数；此层不跨局部导入猜测实际调用目标。
        if let Item::Use(item) = item {
            let mut imports = vec![];
            flatten_use(&item.tree, vec![], &mut imports);
            self.names.extend(imports.into_iter().map(|(name, _)| name));
        }
    }
}

struct RawRelation {
    kind: &'static str,
    path: Vec<String>,
    span: Span,
    method: bool,
    self_receiver: bool,
    conditions: Vec<String>,
}

struct BodyCollector {
    shadowed: BTreeSet<String>,
    relations: Vec<RawRelation>,
    types: Vec<syn::TypePath>,
    items: Vec<Item>,
    counts: BTreeMap<&'static str, usize>,
    conditions: Vec<String>,
}

impl BodyCollector {
    fn new(shadowed: BTreeSet<String>) -> Self {
        Self {
            shadowed,
            relations: vec![],
            types: vec![],
            items: vec![],
            counts: BTreeMap::new(),
            conditions: vec![],
        }
    }
    fn count(&mut self, name: &'static str) {
        *self.counts.entry(name).or_default() += 1;
    }
    fn path(&mut self, path: &syn::ExprPath, kind: &'static str, span: Span) {
        if path.qself.is_some() {
            self.count("qualified-dispatch-unresolved");
            return;
        }
        let segments = path_segments(&path.path);
        if segments
            .first()
            .is_some_and(|name| self.shadowed.contains(name))
        {
            if kind == "calls" {
                self.count("shadowed-call-unresolved");
            }
            return;
        }
        self.relations.push(RawRelation {
            kind,
            path: segments,
            span,
            method: false,
            self_receiver: false,
            conditions: self.conditions.clone(),
        });
    }
}

impl<'ast> Visit<'ast> for BodyCollector {
    fn visit_expr_call(&mut self, expression: &'ast syn::ExprCall) {
        let mut function = expression.func.as_ref();
        loop {
            function = match function {
                syn::Expr::Paren(value) => &value.expr,
                syn::Expr::Group(value) => &value.expr,
                _ => break,
            };
        }
        if let syn::Expr::Path(path) = function {
            self.path(path, "calls", expression.span());
        } else {
            self.count("dynamic-call-unresolved");
            self.visit_expr(&expression.func);
        }
        for argument in &expression.args {
            self.visit_expr(argument);
        }
    }
    fn visit_expr_method_call(&mut self, expression: &'ast syn::ExprMethodCall) {
        let self_receiver = matches!(expression.receiver.as_ref(),
            syn::Expr::Path(path) if path.qself.is_none() && path.path.is_ident("self"));
        self.relations.push(RawRelation {
            kind: "calls",
            path: vec![ident(&expression.method)],
            span: expression.span(),
            method: true,
            self_receiver,
            conditions: self.conditions.clone(),
        });
        self.visit_expr(&expression.receiver);
        for argument in &expression.args {
            self.visit_expr(argument);
        }
    }
    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        self.path(path, "references", path.span());
    }
    fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
        self.types.push(path.clone());
    }
    fn visit_item(&mut self, item: &'ast Item) {
        self.items.push(item.clone());
    }
    fn visit_macro(&mut self, _: &'ast syn::Macro) {
        // 宏内的 token 尚未展开；例如 stringify!(call()) 不能制造调用边。
        self.count("macro-not-expanded");
    }
    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.conditions
            .push("execution-context=closure-body".into());
        visit::visit_expr_closure(self, closure);
        self.conditions.pop();
    }
    fn visit_expr(&mut self, expression: &'ast syn::Expr) {
        let previous = self.conditions.len();
        let attrs = expression_attrs(expression);
        self.conditions.extend(conditions(attrs));
        if attrs
            .iter()
            .any(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"))
        {
            self.count("cfg-not-evaluated");
        }
        visit::visit_expr(self, expression);
        self.conditions.truncate(previous);
    }
}

#[derive(Default)]
struct TypeCollector<'ast> {
    paths: Vec<(Vec<String>, Span)>,
    marker: std::marker::PhantomData<&'ast ()>,
}
impl<'ast> Visit<'ast> for TypeCollector<'ast> {
    fn visit_type_path(&mut self, value: &'ast syn::TypePath) {
        if value.qself.is_none() {
            self.paths.push((path_segments(&value.path), value.span()));
        }
        visit::visit_type_path(self, value);
    }
    fn visit_trait_bound(&mut self, value: &'ast syn::TraitBound) {
        self.paths.push((path_segments(&value.path), value.span()));
        visit::visit_trait_bound(self, value);
    }
    fn visit_block(&mut self, _: &'ast syn::Block) {}
    fn visit_expr(&mut self, _: &'ast syn::Expr) {}
}

fn expression_attrs(expression: &syn::Expr) -> &[Attribute] {
    match expression {
        syn::Expr::Array(e) => &e.attrs,
        syn::Expr::Assign(e) => &e.attrs,
        syn::Expr::Async(e) => &e.attrs,
        syn::Expr::Await(e) => &e.attrs,
        syn::Expr::Binary(e) => &e.attrs,
        syn::Expr::Block(e) => &e.attrs,
        syn::Expr::Break(e) => &e.attrs,
        syn::Expr::Call(e) => &e.attrs,
        syn::Expr::Cast(e) => &e.attrs,
        syn::Expr::Closure(e) => &e.attrs,
        syn::Expr::Const(e) => &e.attrs,
        syn::Expr::Continue(e) => &e.attrs,
        syn::Expr::Field(e) => &e.attrs,
        syn::Expr::ForLoop(e) => &e.attrs,
        syn::Expr::Group(e) => &e.attrs,
        syn::Expr::If(e) => &e.attrs,
        syn::Expr::Index(e) => &e.attrs,
        syn::Expr::Infer(e) => &e.attrs,
        syn::Expr::Let(e) => &e.attrs,
        syn::Expr::Lit(e) => &e.attrs,
        syn::Expr::Loop(e) => &e.attrs,
        syn::Expr::Macro(e) => &e.attrs,
        syn::Expr::Match(e) => &e.attrs,
        syn::Expr::MethodCall(e) => &e.attrs,
        syn::Expr::Paren(e) => &e.attrs,
        syn::Expr::Path(e) => &e.attrs,
        syn::Expr::Range(e) => &e.attrs,
        syn::Expr::RawAddr(e) => &e.attrs,
        syn::Expr::Reference(e) => &e.attrs,
        syn::Expr::Repeat(e) => &e.attrs,
        syn::Expr::Return(e) => &e.attrs,
        syn::Expr::Struct(e) => &e.attrs,
        syn::Expr::Try(e) => &e.attrs,
        syn::Expr::TryBlock(e) => &e.attrs,
        syn::Expr::Tuple(e) => &e.attrs,
        syn::Expr::Unary(e) => &e.attrs,
        syn::Expr::Unsafe(e) => &e.attrs,
        syn::Expr::While(e) => &e.attrs,
        syn::Expr::Yield(e) => &e.attrs,
        _ => &[],
    }
}

fn path_segments(path: &syn::Path) -> Vec<String> {
    let mut segments: Vec<_> = path
        .segments
        .iter()
        .map(|segment| ident(&segment.ident))
        .collect();
    if path.leading_colon.is_some() {
        segments.insert(0, "::".into());
    }
    segments
}

fn ident(identifier: &syn::Ident) -> String {
    identifier.to_string().trim_start_matches("r#").into()
}
fn named_path(context: &Context, name: &str) -> Vec<String> {
    [context.scope.clone(), vec![name.into()]].concat()
}
fn qualified(package: &str, path: &[String]) -> String {
    format!("{package}::{}", path.join("::"))
}
fn visibility(value: &syn::Visibility) -> String {
    match value {
        syn::Visibility::Inherited => "private".into(),
        _ => value.to_token_stream().to_string(),
    }
}
fn visibility_prefix(value: &syn::Visibility) -> String {
    match value {
        syn::Visibility::Inherited => String::new(),
        _ => format!("{} ", value.to_token_stream()),
    }
}
fn signature(
    file: &SourceFile,
    visibility: &syn::Visibility,
    signature: &syn::Signature,
) -> String {
    format!(
        "{}{}",
        visibility_prefix(visibility),
        snippet(file, signature.span())
    )
}
fn snippet(file: &SourceFile, span: Span) -> String {
    file.text[file.span_bytes(span)].to_owned()
}
fn generic_names(generics: &syn::Generics) -> BTreeSet<String> {
    generics
        .params
        .iter()
        .filter_map(|parameter| match parameter {
            syn::GenericParam::Type(p) => Some(ident(&p.ident)),
            syn::GenericParam::Const(p) => Some(ident(&p.ident)),
            _ => None,
        })
        .collect()
}
fn conditions(attrs: &[Attribute]) -> Vec<String> {
    attrs
        .iter()
        .filter(|attribute| {
            attribute.path().is_ident("cfg") || attribute.path().is_ident("cfg_attr")
        })
        .map(|attribute| attribute.meta.to_token_stream().to_string())
        .collect()
}
fn has_documentation(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attribute| {
        attribute.path().is_ident("doc") && matches!(attribute.meta, syn::Meta::NameValue(_))
    })
}
fn documentation(attrs: &[Attribute]) -> String {
    attrs
        .iter()
        .filter_map(|attribute| attribute_string(attribute, "doc"))
        .map(|text| text.trim_start_matches(' ').to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}
fn path_attribute(attrs: &[Attribute]) -> Option<String> {
    attrs
        .iter()
        .find_map(|attribute| attribute_string(attribute, "path"))
}
fn attribute_string(attribute: &Attribute, name: &str) -> Option<String> {
    if attribute.path().is_ident(name)
        && let syn::Meta::NameValue(value) = &attribute.meta
        && let syn::Expr::Lit(value) = &value.value
        && let syn::Lit::Str(text) = &value.lit
    {
        Some(text.value())
    } else {
        None
    }
}
fn absolutize(path: &[String], scope: &[String]) -> Vec<String> {
    let mut result = scope.to_vec();
    let mut start = 0;
    if path.first().map(String::as_str) == Some("crate") {
        result.clear();
        start = 1;
    } else if path.first().map(String::as_str) == Some("self") {
        start = 1;
    } else {
        while path.get(start).map(String::as_str) == Some("super") {
            if result.pop().is_none() {
                return vec!["<invalid-super>".into()];
            }
            start += 1;
        }
    }
    result.extend_from_slice(&path[start..]);
    result
}
fn flatten_use(tree: &syn::UseTree, prefix: Vec<String>, output: &mut Vec<(String, Import)>) {
    match tree {
        syn::UseTree::Path(path) => {
            let mut prefix = prefix;
            prefix.push(ident(&path.ident));
            flatten_use(&path.tree, prefix, output);
        }
        syn::UseTree::Name(name) => {
            let value = ident(&name.ident);
            let (alias, path) = if value == "self" {
                (prefix.last().cloned().unwrap_or(value), prefix)
            } else {
                (value.clone(), [prefix, vec![value]].concat())
            };
            output.push((alias, Import { path, glob: false }));
        }
        syn::UseTree::Rename(rename) => {
            let value = ident(&rename.ident);
            let path = if value == "self" {
                prefix
            } else {
                [prefix, vec![value]].concat()
            };
            output.push((ident(&rename.rename), Import { path, glob: false }));
        }
        syn::UseTree::Glob(_) => output.push((
            "*".into(),
            Import {
                path: prefix,
                glob: true,
            },
        )),
        syn::UseTree::Group(group) => {
            for tree in &group.items {
                flatten_use(tree, prefix.clone(), output);
            }
        }
    }
}

#[cfg(test)]
mod budget_tests {
    use super::budget_share;
    #[test]
    fn budget_proportions_preserve_wasm32_large_directory_share() {
        assert!((4 * 1024 * 1024_u32).checked_mul(1024).is_none());
        assert_eq!(budget_share(4 * 1024 * 1024, 1024, 1024), 4 * 1024 * 1024);
        assert_eq!(budget_share(16 * 1024 * 1024, 256, 512), 8 * 1024 * 1024);
        assert_eq!(budget_share(250_000, 5000, 5000), 250_000);
    }
}
