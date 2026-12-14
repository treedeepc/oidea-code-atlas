//! Bounded C / C++ syntax analysis. No build, preprocessor or project code is run.
mod extract;

use super::{
    Engine, Focus, package_node_id,
    polyglot::{Catalog, add_relation, parse_tree},
    script::ScriptAnalysis,
    source::SourceFile,
};
use crate::model::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use tree_sitter::Tree;

#[derive(Clone)]
struct Symbol {
    id: String,
    name: String,
    qualified: String,
    kind: &'static str,
    signature: String,
    minimum: usize,
    maximum: Option<usize>,
    definition: bool,
    internal: bool,
    alias: Option<String>,
    bases: Vec<String>,
}
impl Symbol {
    fn callable(&self) -> bool {
        matches!(self.kind, "function" | "method" | "constructor")
    }
    fn is_type(&self) -> bool {
        matches!(self.kind, "class" | "struct" | "union" | "enum" | "type")
    }
}
#[derive(Clone)]
struct Include {
    path: String,
    span: Range<usize>,
}
#[derive(Clone)]
enum Receiver {
    Direct,
    Typed(String),
    Field { owner: String, name: String },
    Unknown,
}
#[derive(Clone)]
enum Target {
    Type(String),
    Tag(String),
    Call {
        name: String,
        receiver: Receiver,
        arity: usize,
    },
}
#[derive(Clone)]
struct Relation {
    from: String,
    namespace: String,
    owner: Option<String>,
    target: Target,
    kind: &'static str,
    span: Range<usize>,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    cpp: bool,
    symbols: Vec<Symbol>,
    symbol_occurrences: BTreeMap<String, usize>,
    fields: BTreeMap<(String, String), Option<String>>,
    includes: Vec<Include>,
    macros: BTreeSet<String>,
    relations: Vec<Relation>,
    pending_bytes: usize,
    limited: bool,
    structure_limited: bool,
}
impl Module {
    fn new(path: String, id: String, package: PackageIdentity, cpp: bool) -> Self {
        Self {
            path,
            id,
            package,
            cpp,
            symbols: vec![],
            symbol_occurrences: BTreeMap::new(),
            fields: BTreeMap::new(),
            includes: vec![],
            macros: BTreeSet::new(),
            relations: vec![],
            pending_bytes: 0,
            limited: false,
            structure_limited: false,
        }
    }
}

fn parsed(path: &str, text: &str) -> Result<(Tree, bool), String> {
    if crate::language::is_cpp_path(path) {
        return parse_tree(text, tree_sitter_cpp::LANGUAGE.into(), "C++").map(|tree| (tree, true));
    }
    let c = parse_tree(text, tree_sitter_c::LANGUAGE.into(), "C");
    match c {
        Ok(tree) => Ok((tree, false)),
        Err(error) if path.ends_with(".h") => {
            // Header suffix alone is ambiguous. A successful C++ parse is required.
            parse_tree(text, tree_sitter_cpp::LANGUAGE.into(), "C++")
                .map(|tree| (tree, true))
                .map_err(|_| error)
        }
        Err(error) => Err(error),
    }
}

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| {
            crate::language::is_native_path(path)
                && !super::objc::is_header(path, &engine.files[*path].text)
        })
        .cloned()
        .collect();
    let mut result = ScriptAnalysis::default();
    if paths.is_empty() {
        return Ok(result);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(path))),
            path.clone(),
        )
    });
    let catalog = Catalog::build(engine, "cpp");
    let known: BTreeSet<_> = paths.iter().cloned().collect();
    let mut modules = BTreeMap::new();
    let mut pending_count = 0usize;
    let mut pending_bytes = 0usize;
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id("native-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: "C/C++ declarations and uniquely attributable syntax candidates".into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let (tree, cpp) = match parsed(&path, &file.text) {
            Ok(value) => value,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("native-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        if cpp && path.ends_with(".h") {
            engine.limitation("native-header-language: a .h file rejected by the C parser was parsed successfully as C++; source identity is independent of this inference");
        }
        let mut module = Module::new(path.clone(), id, package, cpp);
        extract::extract(
            engine,
            &file,
            &tree,
            &mut module,
            &known,
            engine.input.config.max_edges.saturating_sub(pending_count),
            engine
                .input
                .config
                .max_edge_bytes
                .saturating_sub(pending_bytes),
        );
        pending_count = pending_count.saturating_add(module.relations.len());
        pending_bytes = pending_bytes.saturating_add(module.pending_bytes);
        if !module.limited && !module.structure_limited {
            engine.analyzed.insert(path.clone());
        }
        modules.insert(path, module);
    }
    let resolver = Resolver::new(&modules);
    for path in &resolver.limited {
        engine.analyzed.remove(path);
        engine.graph.coverage.truncated = true;
        engine.limitation("native-include-closure-limit: supplied include closure exceeds 256 files; source was not marked fully analyzed");
    }
    let node_positions: BTreeMap<_, _> = engine
        .graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.clone(), index))
        .collect();
    // Out-of-line C++ definitions retain their source identity while exposing method kinds.
    for module in modules.values() {
        for symbol in &module.symbols {
            if !symbol.callable() {
                continue;
            }
            let Some((prefix, _)) = symbol.qualified.rsplit_once("::") else {
                continue;
            };
            if resolver.unique_type(module, prefix, "").is_some()
                && let Some(index) = node_positions.get(&symbol.id)
            {
                let node = &mut engine.graph.nodes[*index];
                node.kind = if prefix.rsplit("::").next() == Some(symbol.name.as_str()) {
                    "constructor"
                } else {
                    "method"
                }
                .into();
            }
        }
    }
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = engine.files[&module.path].clone();
        for include in &module.includes {
            if let Some(target) = modules.get(&include.path) {
                add_relation(
                    engine,
                    &file,
                    &module.package,
                    &module.id,
                    &target.id,
                    "imports",
                    include.span.clone(),
                    "Literal include matched to one supplied project header; preprocessor configuration is not executed",
                );
            }
        }
        for relation in &module.relations {
            if let Some(to) = resolver.resolve(module, relation) {
                add_relation(
                    engine,
                    &file,
                    &module.package,
                    &relation.from,
                    &to,
                    relation.kind,
                    relation.span.clone(),
                    "C/C++ syntax candidate; overload type selection, macro expansion, templates and runtime dispatch are not evaluated",
                );
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation("native-syntax-only: C/C++ analysis reads supplied sources only; preprocessor branches are not evaluated, macros are not expanded, compiler include paths and link configuration are not executed, and function pointers, ambiguous overloads, template deduction, ADL and virtual runtime dispatch remain unresolved");
    if let Some(focus) = focus {
        result.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|s| focus.contains(&s.path))
                })
                .map(|node| node.id.clone()),
        );
        result.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|edge| {
                    edge.source
                        .as_ref()
                        .is_some_and(|s| focus.contains(&s.path))
                })
                .map(|edge| edge.id.clone()),
        );
        if !engine.graph.nodes.iter().any(|node| {
            node.kind == "file"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|s| focus.contains(&s.path))
        }) {
            return Err("file-focus-limit: no selected C/C++ source fits the graph budget".into());
        }
    }
    Ok(result)
}

type Located<'a> = (&'a Module, &'a Symbol);
struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    names: BTreeMap<String, Vec<Located<'a>>>,
    visible: BTreeMap<String, BTreeSet<String>>,
    limited: BTreeSet<String>,
}
impl<'a> Resolver<'a> {
    fn new(modules: &'a BTreeMap<String, Module>) -> Self {
        let mut names: BTreeMap<String, Vec<Located<'a>>> = BTreeMap::new();
        let mut visible = BTreeMap::new();
        let mut limited = BTreeSet::new();
        for module in modules.values() {
            for symbol in &module.symbols {
                names
                    .entry(symbol.qualified.clone())
                    .or_default()
                    .push((module, symbol));
            }
            let mut seen = BTreeSet::from([module.path.clone()]);
            let mut queue = vec![module.path.clone()];
            while let Some(path) = queue.pop() {
                if let Some(other) = modules.get(&path) {
                    for include in &other.includes {
                        if !seen.contains(&include.path) && seen.len() >= 256 {
                            limited.insert(module.path.clone());
                            continue;
                        }
                        if seen.insert(include.path.clone()) {
                            queue.push(include.path.clone());
                        }
                    }
                }
            }
            visible.insert(module.path.clone(), seen);
        }
        Self {
            modules,
            names,
            visible,
            limited,
        }
    }
    fn visible(&self, module: &Module, other: &Module) -> bool {
        self.visible
            .get(&module.path)
            .is_some_and(|paths| paths.contains(&other.path))
    }
    fn groups(namespace: &str, name: &str) -> Vec<String> {
        if name.starts_with("::") {
            return vec![name.trim_start_matches("::").into()];
        }
        let mut result = Vec::new();
        let mut prefix = namespace;
        loop {
            let candidate = if prefix.is_empty() {
                name.into()
            } else {
                format!("{prefix}::{name}")
            };
            if !result.contains(&candidate) {
                result.push(candidate);
            }
            let Some((parent, _)) = prefix.rsplit_once("::") else {
                if !prefix.is_empty() && !result.contains(&name.to_owned()) {
                    result.push(name.into());
                }
                break;
            };
            prefix = parent;
        }
        result
    }
    fn unique_type(&self, module: &Module, name: &str, namespace: &str) -> Option<Located<'a>> {
        self.unique_type_kind(module, name, namespace, false)
    }
    fn unique_type_kind(
        &self,
        module: &Module,
        name: &str,
        namespace: &str,
        tag: bool,
    ) -> Option<Located<'a>> {
        for qualified in Self::groups(namespace, name) {
            let mut candidates: Vec<_> = self
                .names
                .get(&qualified)
                .into_iter()
                .flatten()
                .copied()
                .filter(|(other, symbol)| {
                    symbol.is_type()
                        && (!tag || symbol.kind != "type")
                        && other.package.id == module.package.id
                        && self.visible(module, other)
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            // A named C tag and its typedef are separate namespaces; ordinary type names prefer aliases.
            if candidates.iter().any(|(_, symbol)| symbol.kind == "type") {
                candidates.retain(|(_, symbol)| symbol.kind == "type");
            } else if candidates.iter().any(|(_, symbol)| symbol.definition) {
                candidates.retain(|(_, symbol)| symbol.definition);
            }
            if candidates.len() == 1 {
                return Some(candidates[0]);
            }
            return None;
        }
        None
    }
    fn methods(
        &self,
        module: &Module,
        ty: &str,
        namespace: &str,
        method: &str,
        depth: usize,
    ) -> Option<String> {
        if depth > 12 {
            return None;
        }
        let (owner_module, owner) = self.unique_type(module, ty, namespace)?;
        if owner.kind == "type"
            && let Some(alias) = &owner.alias
        {
            return self.methods(owner_module, alias, namespace, method, depth + 1);
        }
        let qualified = format!("{}::{method}", owner.qualified);
        if self
            .names
            .get(&qualified)
            .is_some_and(|items| items.iter().any(|(_, s)| s.callable()))
        {
            return Some(qualified);
        }
        let mut inherited = BTreeSet::new();
        let base_namespace = owner.qualified.rsplit_once("::").map_or("", |(ns, _)| ns);
        for base in &owner.bases {
            if let Some(found) = self.methods(module, base, base_namespace, method, depth + 1) {
                inherited.insert(found);
            }
        }
        (inherited.len() == 1).then(|| inherited.into_iter().next().unwrap())
    }
    fn callable(&self, module: &Module, qualified: &str, arity: usize) -> Option<String> {
        let entries = self.names.get(qualified)?;
        let mut visible: Vec<_> = entries
            .iter()
            .copied()
            .filter(|(other, symbol)| {
                symbol.callable()
                    && symbol.minimum <= arity
                    && symbol.maximum.is_none_or(|maximum| arity <= maximum)
                    && other.package.id == module.package.id
                    && self.visible(module, other)
            })
            .collect();
        if visible.is_empty() {
            return None;
        }
        let signatures: BTreeSet<_> = visible
            .iter()
            .map(|(_, symbol)| &symbol.signature)
            .collect();
        if signatures.len() != 1 {
            return None;
        }
        let signature = *signatures.iter().next()?;
        let local_internal: Vec<_> = visible
            .iter()
            .copied()
            .filter(|(other, symbol)| {
                symbol.internal && other.path == module.path && symbol.definition
            })
            .collect();
        if local_internal.len() == 1 {
            return Some(local_internal[0].1.id.clone());
        }
        let definitions: Vec<_> = entries
            .iter()
            .copied()
            .filter(|(other, symbol)| {
                symbol.definition
                    && symbol.signature == *signature
                    && other.package.id == module.package.id
                    && (!symbol.internal || self.visible(module, other))
            })
            .collect();
        if definitions.len() == 1 {
            return Some(definitions[0].1.id.clone());
        }
        if definitions.len() > 1 {
            return None;
        }
        let local: Vec<_> = visible
            .iter()
            .copied()
            .filter(|(other, _)| other.path == module.path)
            .collect();
        if local.len() == 1 {
            return Some(local[0].1.id.clone());
        }
        visible.sort_by(|a, b| a.1.id.cmp(&b.1.id));
        visible.dedup_by(|a, b| a.1.id == b.1.id);
        (visible.len() == 1).then(|| visible[0].1.id.clone())
    }
    fn resolve(&self, module: &Module, relation: &Relation) -> Option<String> {
        match &relation.target {
            Target::Tag(name) => self
                .unique_type_kind(
                    module,
                    name,
                    relation.owner.as_deref().unwrap_or(&relation.namespace),
                    true,
                )
                .map(|(_, symbol)| symbol.id.clone()),
            Target::Type(name) => self
                .unique_type(
                    module,
                    name,
                    relation.owner.as_deref().unwrap_or(&relation.namespace),
                )
                .map(|(_, symbol)| symbol.id.clone()),
            Target::Call {
                name,
                receiver,
                arity,
            } => {
                if self
                    .visible
                    .get(&module.path)
                    .into_iter()
                    .flatten()
                    .any(|path| {
                        self.modules
                            .get(path)
                            .is_some_and(|other| other.macros.contains(name))
                    })
                {
                    return None;
                }
                match receiver {
                    Receiver::Unknown => None,
                    Receiver::Typed(ty) => {
                        let method = self.methods(module, ty, &relation.namespace, name, 0)?;
                        self.callable(module, &method, *arity)
                    }
                    Receiver::Field { owner, name: field } => {
                        let (owner_module, owner_type) =
                            self.unique_type(module, owner, &relation.namespace)?;
                        let ty = owner_module
                            .fields
                            .get(&(owner_type.qualified.clone(), field.clone()))?
                            .as_ref()?;
                        let method = self.methods(module, ty, &relation.namespace, name, 0)?;
                        self.callable(module, &method, *arity)
                    }
                    Receiver::Direct => {
                        if let Some(owner) = &relation.owner
                            && self
                                .unique_type(module, owner, &relation.namespace)
                                .is_some_and(|(other, ty)| {
                                    other
                                        .fields
                                        .contains_key(&(ty.qualified.clone(), name.clone()))
                                })
                        {
                            return None;
                        }
                        if let Some(owner) = &relation.owner
                            && !name.contains("::")
                            && let Some(method) =
                                self.methods(module, owner, &relation.namespace, name, 0)
                        {
                            return self.callable(module, &method, *arity);
                        }
                        for qualified in Self::groups(&relation.namespace, name) {
                            if let Some(entries) = self.names.get(&qualified)
                                && entries.iter().any(|(other, symbol)| {
                                    symbol.callable()
                                        && self.visible(module, other)
                                        && other.package.id == module.package.id
                                })
                            {
                                return self.callable(module, &qualified, *arity);
                            }
                        }
                        // Direct type construction refers to its uniquely declared constructor.
                        let (_, ty) = self.unique_type(module, name, &relation.namespace)?;
                        self.callable(module, &format!("{}::{}", ty.qualified, ty.name), *arity)
                    }
                }
            }
        }
    }
}

fn normalized(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}
fn include_path(
    importer: &str,
    value: &str,
    system: bool,
    known: &BTreeSet<String>,
) -> Option<String> {
    if value.is_empty() || value.len() > 1024 {
        return None;
    }
    if !system {
        let directory = importer
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory);
        let candidate = normalized(&format!("{directory}/{value}").trim_start_matches('/'))?;
        if known.contains(&candidate) && candidate != importer {
            return Some(candidate);
        }
    }
    if let Some(candidate) = normalized(value)
        && known.contains(&candidate)
        && candidate != importer
    {
        return Some(candidate);
    }
    // No configured compiler search directories are assumed.
    None
}
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok((tree, _)) = parsed(path, text) else {
        return vec![];
    };
    let mut found = BTreeSet::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if node.kind() == "preproc_include"
            && let Some(value) = node.child_by_field_name("path")
        {
            let raw = value.utf8_text(text.as_bytes()).unwrap_or("");
            if matches!(value.kind(), "string_literal" | "system_lib_string")
                && let Some(other) = include_path(
                    path,
                    raw.trim_matches(['"', '<', '>']),
                    raw.starts_with('<'),
                    known,
                )
            {
                found.insert(other);
            }
        }
        if found.len() >= 128 {
            break;
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return with_companions(path, found, known);
            }
        }
    }
    with_companions(path, found, known)
}
fn with_companions(
    path: &str,
    mut found: BTreeSet<String>,
    known: &BTreeSet<String>,
) -> Vec<String> {
    let sources: Vec<_> = found
        .iter()
        .chain(std::iter::once(&path.to_owned()))
        .cloned()
        .collect();
    for header in sources {
        if !matches!(
            header.rsplit('.').next(),
            Some("h" | "hh" | "hpp" | "hxx" | "h++")
        ) {
            continue;
        }
        let stem = header
            .rsplit_once('.')
            .map(|(base, _)| base)
            .unwrap_or(&header);
        for extension in ["c", "cc", "cpp", "cxx", "c++", "C"] {
            let companion = format!("{stem}.{extension}");
            if companion != path && known.contains(&companion) && found.len() < 160 {
                found.insert(companion);
            }
        }
    }
    found.remove(path);
    found.into_iter().collect()
}
