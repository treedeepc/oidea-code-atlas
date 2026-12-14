//! Objective-C source relationships. No Objective-C runtime or C++ compiler is evaluated.
mod extract;
use super::{
    Engine, Focus, package_node_id,
    polyglot::{Catalog, add_relation, join_relative, parse_tree},
    script::ScriptAnalysis,
    source::{SourceFile, directory},
};
use crate::model::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use tree_sitter::{Node, Tree};

fn nodes(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
fn direct<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    nodes(node).into_iter().find(|n| n.kind() == kind)
}
fn identifier(file: &SourceFile, node: Node<'_>) -> Option<String> {
    if matches!(
        node.kind(),
        "identifier" | "type_identifier" | "field_identifier"
    ) {
        let value = text(file, node);
        if value.len() <= 512 {
            Some(value.into())
        } else {
            None
        }
    } else {
        None
    }
}
/// A .h is owned by Objective-C only when its syntax contains a real ObjC declaration.
pub(super) fn is_header(path: &str, source: &str) -> bool {
    if !path.ends_with(".h") || !source.contains('@') {
        return false;
    }
    let Ok(tree) = parse_tree(source, tree_sitter_objc::LANGUAGE.into(), "objc-header") else {
        return false;
    };
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if matches!(
            node.kind(),
            "class_interface"
                | "class_implementation"
                | "class_declaration"
                | "protocol_declaration"
                | "protocol_forward_declaration"
        ) {
            return true;
        }
        if !matches!(node.kind(), "comment" | "string_literal") {
            pending.extend(nodes(node))
        }
    }
    false
}
fn accepts(path: &str, source: &str) -> bool {
    crate::language::is_objc_path(path) || is_header(path, source)
}
fn include_path(
    path: &str,
    node: Node<'_>,
    source: &str,
    known: &BTreeSet<String>,
) -> Option<String> {
    let value = node.child_by_field_name("path")?;
    if !matches!(value.kind(), "string_literal" | "system_lib_string") {
        return None;
    }
    let raw = value.utf8_text(source.as_bytes()).ok()?;
    if raw.len() > 2048 || raw.contains('\\') {
        return None;
    }
    let specifier = raw.get(1..raw.len().checked_sub(1)?)?;
    let local = join_relative(directory(path), specifier)?;
    if known.contains(&local) {
        return Some(local);
    }
    known.contains(specifier).then(|| specifier.to_owned())
}
pub(super) fn dependency_paths(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(source, tree_sitter_objc::LANGUAGE.into(), "objc") else {
        return vec![];
    };
    let mut result = BTreeSet::new();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if node.kind() == "preproc_include"
            && let Some(value) = include_path(path, node, source, known)
        {
            result.insert(value.clone());
            if let Some(stem) = value.strip_suffix(".h") {
                for extension in [".m", ".mm"] {
                    let implementation = format!("{stem}{extension}");
                    if known.contains(&implementation) {
                        result.insert(implementation);
                    }
                }
            }
        }
        if result.len() >= 192 {
            break;
        }
        pending.extend(nodes(node));
    }
    result.remove(path);
    result.into_iter().take(192).collect()
}
#[derive(Clone)]
enum Binding {
    Typed(String),
    Unknown,
}
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    bindings: BTreeMap<String, Vec<(usize, Binding)>>,
}
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Interface,
    Implementation,
    Forward,
    Other,
}
struct Symbol {
    id: String,
    name: String,
    kind: &'static str,
    class: Option<String>,
    role: Role,
    class_method: bool,
    definition: bool,
    is_static: bool,
    arity: Option<usize>,
    base: Option<String>,
}
struct Include {
    path: String,
    span: Range<usize>,
}
enum Target {
    Type(String),
    Function(String, usize),
    Message { receiver: String, selector: String },
}
struct Relation {
    from: String,
    scope: usize,
    at: usize,
    target: Target,
    kind: &'static str,
    span: Range<usize>,
    class: Option<String>,
    class_method: bool,
}
struct Unit {
    path: String,
    id: String,
    package: PackageIdentity,
    scopes: Vec<Scope>,
    symbols: Vec<Symbol>,
    includes: Vec<Include>,
    relations: Vec<Relation>,
    ordinals: BTreeMap<String, usize>,
    pending_bytes: usize,
    limited: bool,
    structure_limited: bool,
}
impl Unit {
    fn scope(&mut self, parent: usize) -> usize {
        let index = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
            ..Default::default()
        });
        index
    }
    fn bind(&mut self, scope: usize, name: String, at: usize, binding: Binding) {
        self.scopes[scope]
            .bindings
            .entry(name)
            .or_default()
            .push((at, binding));
    }
}
#[derive(Clone)]
struct Context {
    parent: String,
    scope: usize,
    class: Option<String>,
    category: bool,
    class_method: bool,
    callable: Option<String>,
    local: bool,
    member_kind: Option<&'static str>,
}
fn symbol(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    unit: &mut Unit,
    ctx: &Context,
    node: Node<'_>,
    name: String,
    kind: &'static str,
    role: Role,
    class_method: bool,
    definition: bool,
    is_static: bool,
    arity: Option<usize>,
    base: Option<String>,
) -> Option<usize> {
    let qualified = if kind == "method" {
        format!(
            "{}[{} {}]",
            if class_method { "+" } else { "-" },
            ctx.class.as_deref().unwrap_or("?"),
            name
        )
    } else if matches!(kind, "field" | "property") {
        format!("{}.{}", ctx.class.as_deref().unwrap_or(""), name)
    } else {
        name.clone()
    };
    let end = node
        .child_by_field_name("body")
        .or_else(|| direct(node, "compound_statement"))
        .map_or(node.end_byte(), |body| body.start_byte());
    let signature = super::clip_text(
        file.text.get(node.start_byte()..end).unwrap_or("").trim(),
        1024,
    );
    let key = format!("{kind}\0{qualified}\0{signature}");
    let ordinal = unit.ordinals.entry(key.clone()).or_default();
    let occurrence = *ordinal;
    *ordinal += 1;
    let id = stable_id(
        "objc-symbol",
        &format!("{}\0{}\0{key}\0{occurrence}", unit.package.id, file.path),
    );
    if engine.add_node(GraphNode{
        id:id.clone(),name:name.clone(),qualified_name:qualified.clone(),kind:kind.into(),
        parent_id:Some(ctx.parent.clone()),package_id:unit.package.id.clone(),
        source:Some(engine.anchor(file,&unit.package,&qualified,kind,node.byte_range())),
        visibility:if is_static{"private"}else{"public"}.into(),signature,
        entry_point:kind=="function"&&name=="main",
        summary:"Objective-C syntax declaration; runtime dispatch, categories loaded at runtime and preprocessing are not evaluated".into(),
        ..Default::default()
    }).is_none(){unit.structure_limited=true;return None}
    let index = unit.symbols.len();
    unit.symbols.push(Symbol {
        id,
        name,
        kind,
        class: ctx.class.clone(),
        role,
        class_method,
        definition,
        is_static,
        arity,
        base,
    });
    Some(index)
}
fn relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    unit: &mut Unit,
    ctx: &Context,
    target: Target,
    kind: &'static str,
    span: Range<usize>,
    limits: (usize, usize),
) {
    if engine.is_batch_context(&file.path) {
        return;
    }
    let from = ctx.callable.as_ref().unwrap_or(&ctx.parent).clone();
    if !engine.accepts_relation_at(&from, kind, &file.path, &file.range(span.clone())) {
        return;
    }
    let length = match &target {
        Target::Type(v) | Target::Function(v, _) => v.len(),
        Target::Message { receiver, selector } => receiver.len() + selector.len(),
    };
    if length > 1024 {
        return;
    }
    let bytes = 192 + from.len() + length;
    if unit.relations.len() >= limits.0.min(100_000)
        || unit.pending_bytes.saturating_add(bytes) > limits.1.min(16 * 1024 * 1024)
    {
        unit.limited = true;
        engine.graph.coverage.truncated = true;
        engine.limitation(
            "objc-pending-limit: relation candidates exceed the bounded working window",
        );
        return;
    }
    unit.pending_bytes += bytes;
    unit.relations.push(Relation {
        from,
        scope: ctx.scope,
        at: span.start,
        target,
        kind,
        span,
        class: ctx.class.clone(),
        class_method: ctx.class_method,
    });
}
pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut paths: Vec<_> = engine
        .files
        .values()
        .filter(|file| accepts(&file.path, &file.text))
        .map(|f| f.path.clone())
        .collect();
    let mut protection = ScriptAnalysis::default();
    if paths.is_empty() {
        return Ok(protection);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(path))),
            path.clone(),
        )
    });
    let known: BTreeSet<_> = engine.files.keys().cloned().collect();
    let catalog = Catalog::build(engine, "cpp");
    let mut units = BTreeMap::new();
    let (mut count, mut bytes) = (0usize, 0usize);
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id("objc-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: "Objective-C declarations and conservative source relationships".into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        if path.ends_with(".mm") {
            engine.limitation("objcxx-subset: .mm uses Objective-C/C syntax only; C++ templates, namespaces and C++ overload semantics require a compiler and unsupported grammar is reported as incomplete");
        }
        let tree = match parse_tree(&file.text, tree_sitter_objc::LANGUAGE.into(), "Objective-C") {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("objc-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let mut unit = Unit {
            path: path.clone(),
            id,
            package,
            scopes: vec![Scope::default()],
            symbols: vec![],
            includes: vec![],
            relations: vec![],
            ordinals: BTreeMap::new(),
            pending_bytes: 0,
            limited: false,
            structure_limited: false,
        };
        let limits = (
            engine.input.config.max_edges.saturating_sub(count),
            engine.input.config.max_edge_bytes.saturating_sub(bytes),
        );
        extract::extract(engine, &file, &tree, &mut unit, &known, limits);
        count = count.saturating_add(unit.relations.len());
        bytes = bytes.saturating_add(unit.pending_bytes);
        if !unit.limited && !unit.structure_limited {
            engine.analyzed.insert(path.clone());
        }
        units.insert(path, unit);
    }
    let resolver = Resolver::new(&units);
    for unit in units.values() {
        if engine.is_batch_context(&unit.path) {
            continue;
        }
        let file = engine.files[&unit.path].clone();
        let visible = resolver.visible(unit);
        if visible.len() >= 256 {
            engine.limitation("objc-include-limit: include visibility exceeds 256 supplied units");
            engine.graph.coverage.truncated = true;
            engine.analyzed.remove(&unit.path);
        }
        for include in &unit.includes {
            if let Some(other) = units.get(&include.path) {
                add_relation(
                    engine,
                    &file,
                    &unit.package,
                    &unit.id,
                    &other.id,
                    "imports",
                    include.span.clone(),
                    "Literal import/include of supplied Objective-C source",
                );
            }
        }
        for pending in &unit.relations {
            if let Some(target) = resolver.resolve(unit, &visible, pending) {
                add_relation(
                    engine,
                    &file,
                    &unit.package,
                    &pending.from,
                    &target.symbol.id,
                    pending.kind,
                    pending.span.clone(),
                    "Objective-C source candidate; runtime method dispatch, dynamically loaded categories, macros and cross-language ABI are not inferred",
                );
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation("objc-syntax-only: only supplied files and literal includes are considered; runtime dispatch, reflection, macro expansion, protocol-only receivers and ambiguous category implementations remain unresolved");
    if let Some(focus) = focus {
        protection.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|n| n.source.as_ref().is_some_and(|s| focus.contains(&s.path)))
                .map(|n| n.id.clone()),
        );
        protection.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|n| n.source.as_ref().is_some_and(|s| focus.contains(&s.path)))
                .map(|n| n.id.clone()),
        );
    }
    Ok(protection)
}
#[derive(Clone, Copy)]
struct Located<'a> {
    unit: &'a Unit,
    symbol: &'a Symbol,
}
struct Resolver<'a> {
    units: &'a BTreeMap<String, Unit>,
    types: BTreeMap<(String, String), Vec<Located<'a>>>,
    methods: BTreeMap<(String, String, String, bool), Vec<Located<'a>>>,
    functions: BTreeMap<(String, String), Vec<Located<'a>>>,
}
impl<'a> Resolver<'a> {
    fn new(units: &'a BTreeMap<String, Unit>) -> Self {
        let (mut types, mut methods, mut functions): (
            BTreeMap<_, Vec<_>>,
            BTreeMap<_, Vec<_>>,
            BTreeMap<_, Vec<_>>,
        ) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        for unit in units.values() {
            for symbol in &unit.symbols {
                let located = Located { unit, symbol };
                match symbol.kind {
                    "class" | "interface" | "struct" | "union" | "enum" | "type" => types
                        .entry((unit.package.id.clone(), symbol.name.clone()))
                        .or_default()
                        .push(located),
                    "method" => {
                        if let Some(class) = &symbol.class {
                            methods
                                .entry((
                                    unit.package.id.clone(),
                                    class.clone(),
                                    symbol.name.clone(),
                                    symbol.class_method,
                                ))
                                .or_default()
                                .push(located);
                        }
                    }
                    "function" => functions
                        .entry((unit.package.id.clone(), symbol.name.clone()))
                        .or_default()
                        .push(located),
                    _ => {}
                }
            }
        }
        Self {
            units,
            types,
            methods,
            functions,
        }
    }
    fn visible(&self, unit: &Unit) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![unit.path.clone()];
        while let Some(path) = pending.pop() {
            if !seen.insert(path.clone()) {
                continue;
            }
            if seen.len() >= 256 {
                break;
            }
            if let Some(other) = self.units.get(&path) {
                pending.extend(other.includes.iter().map(|i| i.path.clone()))
            }
        }
        seen
    }
    fn typed(&self, unit: &Unit, visible: &BTreeSet<String>, name: &str) -> Option<Located<'a>> {
        let entries = self.types.get(&(unit.package.id.clone(), name.into()))?;
        let mut found: Vec<_> = entries
            .iter()
            .copied()
            .filter(|e| visible.contains(&e.unit.path))
            .collect();
        let priority = |e: &Located<'_>| match e.symbol.role {
            Role::Interface => 0,
            Role::Other => 0,
            Role::Implementation => 1,
            Role::Forward => 2,
        };
        let best = found.iter().map(priority).min()?;
        found.retain(|entry| priority(entry) == best);
        if found.len() == 1 { found.pop() } else { None }
    }
    fn binding<'b>(unit: &'b Unit, mut scope: usize, at: usize, name: &str) -> Option<&'b Binding> {
        loop {
            if let Some(values) = unit.scopes[scope].bindings.get(name) {
                let eligible: Vec<_> = values.iter().filter(|(pos, _)| *pos <= at).collect();
                if let Some((position, binding)) =
                    eligible.iter().max_by_key(|(position, _)| position)
                {
                    if eligible
                        .iter()
                        .filter(|(other, _)| other == position)
                        .count()
                        > 1
                    {
                        return Some(&Binding::Unknown);
                    }
                    return Some(binding);
                }
            }
            scope = unit.scopes[scope].parent?;
        }
    }
    fn method(
        &self,
        unit: &Unit,
        visible: &BTreeSet<String>,
        class: &str,
        selector: &str,
        class_method: bool,
        depth: usize,
    ) -> Option<Located<'a>> {
        if depth > 16 {
            return None;
        }
        let class_type = self.typed(unit, visible, class)?;
        if class_type.symbol.kind != "class" {
            return None;
        }
        if let Some(entries) = self.methods.get(&(
            unit.package.id.clone(),
            class.into(),
            selector.into(),
            class_method,
        )) {
            let definitions: Vec<_> = entries
                .iter()
                .copied()
                .filter(|e| e.symbol.definition)
                .collect();
            if definitions.len() == 1 {
                return definitions.first().copied();
            }
            if definitions.len() > 1 {
                return None;
            }
            let declarations: Vec<_> = entries
                .iter()
                .copied()
                .filter(|e| visible.contains(&e.unit.path))
                .collect();
            if declarations.len() == 1 {
                return declarations.first().copied();
            }
            if !declarations.is_empty() {
                return None;
            }
        }
        self.method(
            unit,
            visible,
            class_type.symbol.base.as_deref()?,
            selector,
            class_method,
            depth + 1,
        )
    }
    fn resolve(
        &self,
        unit: &Unit,
        visible: &BTreeSet<String>,
        pending: &Relation,
    ) -> Option<Located<'a>> {
        match &pending.target {
            Target::Type(name) => {
                let target = self.typed(unit, visible, name)?;
                if pending.kind == "implements" && target.symbol.kind != "interface" {
                    return None;
                }
                if pending.kind == "extends" && target.symbol.kind != "class" {
                    return None;
                }
                Some(target)
            }
            Target::Function(name, arity) => {
                if Self::binding(unit, pending.scope, pending.at, name).is_some() {
                    return None;
                }
                let entries = self
                    .functions
                    .get(&(unit.package.id.clone(), name.clone()))?;
                let accessible: Vec<_> = entries
                    .iter()
                    .copied()
                    .filter(|e| {
                        visible.contains(&e.unit.path)
                            && (!e.symbol.is_static || e.unit.path == unit.path)
                            && e.symbol.arity.is_none_or(|n| n == *arity)
                    })
                    .collect();
                if accessible.is_empty() {
                    return None;
                }
                let local: Vec<_> = accessible
                    .iter()
                    .copied()
                    .filter(|e| e.symbol.is_static && e.unit.path == unit.path)
                    .collect();
                if !local.is_empty() {
                    return (local.len() == 1).then(|| local[0]);
                }
                let definitions: Vec<_> = entries
                    .iter()
                    .copied()
                    .filter(|e| {
                        e.symbol.definition
                            && !e.symbol.is_static
                            && e.symbol.arity.is_none_or(|n| n == *arity)
                    })
                    .collect();
                if definitions.len() == 1 {
                    return definitions.first().copied();
                }
                if definitions.len() > 1 {
                    return None;
                }
                (accessible.len() == 1).then(|| accessible[0])
            }
            Target::Message { receiver, selector } => {
                let (class, class_method) = if receiver == "self" {
                    (pending.class.clone()?, pending.class_method)
                } else if receiver == "super" {
                    let ty = self.typed(unit, visible, pending.class.as_deref()?)?;
                    (ty.symbol.base.clone()?, pending.class_method)
                } else {
                    match Self::binding(unit, pending.scope, pending.at, receiver) {
                        Some(Binding::Typed(ty)) => (ty.clone(), false),
                        Some(Binding::Unknown) => return None,
                        None => (receiver.clone(), true),
                    }
                };
                self.method(unit, visible, &class, selector, class_method, 0)
            }
        }
    }
}
