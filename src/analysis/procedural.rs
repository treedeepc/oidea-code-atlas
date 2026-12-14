//! Shared bounded declaration/index infrastructure for Odin and Zig; no compiler evaluation.
mod odin;
mod zig;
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
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Dialect {
    Odin,
    Zig,
}
impl Dialect {
    fn name(self) -> &'static str {
        match self {
            Self::Odin => "odin",
            Self::Zig => "zig",
        }
    }
    fn grammar(self) -> tree_sitter::Language {
        match self {
            Self::Odin => tree_sitter_odin::LANGUAGE.into(),
            Self::Zig => tree_sitter_zig::LANGUAGE.into(),
        }
    }
    fn accepts(self, path: &str) -> bool {
        crate::language::language_id(path) == Some(self.name())
    }
}
#[derive(Clone)]
enum Binding {
    Symbol(usize),
    Import(usize),
    Typed(String),
    Unknown,
}
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    bindings: BTreeMap<String, Vec<(usize, Binding)>>,
}
struct Symbol {
    id: String,
    name: String,
    qualified: String,
    kind: &'static str,
    scope: usize,
    minimum: usize,
    maximum: Option<usize>,
    public: bool,
    alias: Option<Vec<String>>,
    receiver_parameter: bool,
}
impl Symbol {
    fn callable(&self) -> bool {
        matches!(self.kind, "function" | "method")
    }
    fn is_type(&self) -> bool {
        matches!(
            self.kind,
            "struct" | "enum" | "union" | "type" | "opaque" | "error"
        )
    }
}
struct Import {
    paths: Vec<String>,
    span: Range<usize>,
}
struct Relation {
    from: String,
    scope: usize,
    at: usize,
    path: Vec<String>,
    kind: &'static str,
    arity: usize,
    span: Range<usize>,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    namespace: String,
    scopes: Vec<Scope>,
    symbols: Vec<Symbol>,
    members: BTreeMap<(String, String), Vec<usize>>,
    imports: Vec<Import>,
    relations: Vec<Relation>,
    ordinals: BTreeMap<String, usize>,
    pending_bytes: usize,
    limited: bool,
    structure_limited: bool,
}
impl Module {
    fn new(path: String, id: String, package: PackageIdentity) -> Self {
        Self {
            path,
            id,
            package,
            namespace: String::new(),
            scopes: vec![Scope::default()],
            symbols: vec![],
            members: BTreeMap::new(),
            imports: vec![],
            relations: vec![],
            ordinals: BTreeMap::new(),
            pending_bytes: 0,
            limited: false,
            structure_limited: false,
        }
    }
    fn bind(&mut self, scope: usize, name: String, at: usize, binding: Binding) {
        self.scopes[scope]
            .bindings
            .entry(name)
            .or_default()
            .push((at, binding));
    }
    fn scope(&mut self, parent: usize) -> usize {
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
            ..Default::default()
        });
        id
    }
}
#[derive(Clone)]
struct Context {
    parent: String,
    prefix: String,
    scope: usize,
    callable: Option<String>,
    local: bool,
    generic: BTreeSet<String>,
}
fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
fn direct<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    children(node)
        .into_iter()
        .find(|child| child.kind() == kind)
}
fn name_path(file: &SourceFile, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" | "field_identifier" => {
            let value = text(file, node);
            if value.len() > 512 || value.starts_with('@') {
                None
            } else {
                Some(vec![value.into()])
            }
        }
        "expression"
        | "type"
        | "type_expression"
        | "primary_type_expression"
        | "parenthesized_expression"
        | "constant_type"
        | "distinct_type" => {
            let named = children(node);
            (named.len() == 1)
                .then(|| name_path(file, named[0]))
                .flatten()
        }
        "member_expression" => {
            let nodes = children(node);
            if nodes.len() != 2 {
                return None;
            }
            let mut left = name_path(file, nodes[0])?;
            left.extend(name_path(file, nodes[1])?);
            Some(left)
        }
        "field_expression" => {
            let mut left = name_path(file, node.child_by_field_name("object")?)?;
            left.extend(name_path(file, node.child_by_field_name("member")?)?);
            Some(left)
        }
        "pointer_type" | "slice_type" | "nullable_type" | "error_union_type" | "field_type" => {
            let mut found = children(node)
                .into_iter()
                .filter_map(|child| name_path(file, child));
            let value = found.next()?;
            if found.next().is_some() {
                None
            } else {
                Some(value)
            }
        }
        _ => None,
    }
}
fn symbol(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    node: Node<'_>,
    name: String,
    kind: &'static str,
    minimum: usize,
    maximum: Option<usize>,
    public: bool,
    alias: Option<Vec<String>>,
    receiver_parameter: bool,
) -> Option<usize> {
    let qualified = if ctx.prefix.is_empty() {
        name.clone()
    } else {
        format!("{}.{}", ctx.prefix, name)
    };
    let signature_end = node.child_by_field_name("body").map_or_else(
        || {
            children(node)
                .into_iter()
                .find(|child| matches!(child.kind(), "block" | "procedure"))
                .map_or(node.end_byte(), |child| child.start_byte())
        },
        |body| body.start_byte(),
    );
    let signature = super::clip_text(
        file.text
            .get(node.start_byte()..signature_end)
            .unwrap_or("")
            .trim(),
        1024,
    );
    let key = format!("{qualified}\0{kind}\0{signature}");
    let ordinal = module.ordinals.entry(key.clone()).or_default();
    let occurrence = *ordinal;
    *ordinal += 1;
    let id = stable_id(
        "procedural-symbol",
        &format!("{}\0{}\0{key}\0{occurrence}", module.package.id, file.path),
    );
    if engine.add_node(GraphNode{
        id:id.clone(),name:name.clone(),qualified_name:qualified.clone(),kind:kind.into(),
        parent_id:Some(ctx.parent.clone()),package_id:module.package.id.clone(),
        source:Some(engine.anchor(file,&module.package,&qualified,kind,node.byte_range())),
        visibility:if public{"public"}else{"private"}.into(),signature,
        entry_point:name=="main"&&kind=="function",
        summary:"Source declaration; compiler, compile-time execution and runtime dispatch are not evaluated".into(),
        ..Default::default()
    }).is_none(){module.structure_limited=true;return None}
    let index = module.symbols.len();
    module.symbols.push(Symbol {
        id,
        name: name.clone(),
        qualified,
        kind,
        scope: ctx.scope,
        minimum,
        maximum,
        public,
        alias,
        receiver_parameter,
    });
    module
        .members
        .entry((ctx.prefix.clone(), name.clone()))
        .or_default()
        .push(index);
    module.bind(
        ctx.scope,
        name,
        if ctx.local { node.start_byte() } else { 0 },
        Binding::Symbol(index),
    );
    Some(index)
}
fn relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    path: Vec<String>,
    kind: &'static str,
    arity: usize,
    span: Range<usize>,
    limits: (usize, usize),
) {
    if path.is_empty()
        || path.len() > 16
        || path.iter().any(|part| part.len() > 512)
        || ctx.generic.contains(&path[0])
        || engine.is_batch_context(&file.path)
    {
        return;
    }
    let from = ctx.callable.as_ref().unwrap_or(&ctx.parent).clone();
    if !engine.accepts_relation_at(&from, kind, &file.path, &file.range(span.clone())) {
        return;
    }
    let bytes = 192 + from.len() + path.iter().map(String::len).sum::<usize>();
    if module.relations.len() >= limits.0.min(100_000)
        || module.pending_bytes.saturating_add(bytes) > limits.1.min(16 * 1024 * 1024)
    {
        module.limited = true;
        engine.graph.coverage.truncated = true;
        engine.limitation("procedural-pending-limit: Odin/Zig relation candidates exceed the bounded working window");
        return;
    }
    module.pending_bytes += bytes;
    module.relations.push(Relation {
        from,
        scope: ctx.scope,
        at: span.start,
        path,
        kind,
        arity,
        span,
    });
}
fn type_relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    node: Node<'_>,
    limits: (usize, usize),
) {
    if let Some(path) = name_path(file, node) {
        relation(
            engine,
            file,
            module,
            ctx,
            path,
            "uses-type",
            0,
            node.byte_range(),
            limits,
        );
    }
}
fn import(
    engine: &mut Engine<'_>,
    module: &mut Module,
    ctx: &Context,
    alias: String,
    paths: Vec<String>,
    span: Range<usize>,
) {
    if module.imports.len() >= 128 {
        module.limited = true;
        engine.graph.coverage.truncated = true;
        engine.limitation("procedural-import-limit: more than 128 Odin/Zig imports");
        return;
    }
    if paths.len() > 128 {
        module.limited = true;
        engine.graph.coverage.truncated = true;
        engine.limitation("procedural-package-window: imported Odin package exceeds 128 files; ambiguous partial package resolution is disabled");
        module.bind(
            ctx.scope,
            alias,
            if ctx.local { span.start } else { 0 },
            Binding::Unknown,
        );
        return;
    }
    let index = module.imports.len();
    module.imports.push(Import {
        paths,
        span: span.clone(),
    });
    module.bind(
        ctx.scope,
        alias,
        if ctx.local { span.start } else { 0 },
        Binding::Import(index),
    );
}
fn import_paths(
    path: &str,
    specifier: &str,
    known: &BTreeSet<String>,
    dialect: Dialect,
) -> Vec<String> {
    if specifier.contains(':') || specifier.len() > 1024 {
        return vec![];
    }
    let Some(candidate) = join_relative(directory(path), specifier) else {
        return vec![];
    };
    match dialect {
        Dialect::Zig => known
            .contains(&candidate)
            .then_some(candidate)
            .into_iter()
            .collect(),
        Dialect::Odin => known
            .iter()
            .filter(|other| other.ends_with(".odin") && directory(other) == candidate)
            .take(129)
            .cloned()
            .collect(),
    }
}
pub(super) fn analyze(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
    dialect: Dialect,
) -> Result<ScriptAnalysis, String> {
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| dialect.accepts(path))
        .cloned()
        .collect();
    let mut protection = ScriptAnalysis::default();
    if paths.is_empty() {
        return Ok(protection);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|focus| focus.contains(path))),
            path.clone(),
        )
    });
    let known: BTreeSet<_> = paths.iter().cloned().collect();
    let catalog = Catalog::build(engine, dialect.name());
    let mut modules = BTreeMap::new();
    let (mut count, mut bytes) = (0usize, 0usize);
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id(
            "procedural-file",
            &format!("{}\0{}\0{path}", package.id, dialect.name()),
        );
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: format!(
                    "{} syntax declarations and conservative relationships",
                    dialect.name()
                ),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let tree = match parse_tree(&file.text, dialect.grammar(), dialect.name()) {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("{}-parse: {path}: {error}", dialect.name()));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let mut module = Module::new(path.clone(), id, package);
        let limits = (
            engine.input.config.max_edges.saturating_sub(count),
            engine.input.config.max_edge_bytes.saturating_sub(bytes),
        );
        match dialect {
            Dialect::Odin => odin::extract(engine, &file, &tree, &mut module, &known, limits),
            Dialect::Zig => zig::extract(engine, &file, &tree, &mut module, &known, limits),
        }
        count = count.saturating_add(module.relations.len());
        bytes = bytes.saturating_add(module.pending_bytes);
        if !module.limited && !module.structure_limited {
            engine.analyzed.insert(path.clone());
        }
        modules.insert(path, module);
    }
    let resolver = Resolver::new(&modules, dialect);
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = &engine.files[&module.path].clone();
        for import in &module.imports {
            for path in &import.paths {
                if let Some(other) = modules.get(path) {
                    add_relation(
                        engine,
                        file,
                        &module.package,
                        &module.id,
                        &other.id,
                        "imports",
                        import.span.clone(),
                        "Literal import of a supplied source module",
                    );
                }
            }
        }
        for relation in &module.relations {
            if let Some((other, index, implicit)) =
                resolver.resolve(module, relation.scope, relation.at, &relation.path, 0)
            {
                let target = &other.symbols[index];
                let arity = relation.arity + usize::from(implicit && target.receiver_parameter);
                if (relation.kind == "calls"
                    && target.callable()
                    && target.minimum <= arity
                    && target.maximum.is_none_or(|max| arity <= max))
                    || (relation.kind == "uses-type" && target.is_type())
                {
                    add_relation(
                        engine,
                        file,
                        &module.package,
                        &relation.from,
                        &target.id,
                        relation.kind,
                        relation.span.clone(),
                        "Odin/Zig syntax candidate; compiler evaluation, generic instantiation, overload selection and dynamic receivers are not inferred",
                    );
                }
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation(format!("{}-syntax-only: compiler/build execution, conditional compilation, polymorphic/comptime evaluation, inferred function values, ambiguous declarations and unresolved external collections/modules are not resolved",dialect.name()));
    if let Some(focus) = focus {
        protection.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|s| focus.contains(&s.path))
                })
                .map(|n| n.id.clone()),
        );
        protection.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|edge| {
                    edge.source
                        .as_ref()
                        .is_some_and(|s| focus.contains(&s.path))
                })
                .map(|e| e.id.clone()),
        );
    }
    Ok(protection)
}
type Located<'a> = (&'a Module, usize, bool);
struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    dialect: Dialect,
    odin_roots: BTreeMap<(String, String, String, String), Vec<(&'a Module, usize)>>,
}
impl<'a> Resolver<'a> {
    fn new(modules: &'a BTreeMap<String, Module>, dialect: Dialect) -> Self {
        let mut roots: BTreeMap<_, Vec<_>> = BTreeMap::new();
        if dialect == Dialect::Odin {
            for module in modules.values() {
                for (index, symbol) in module.symbols.iter().enumerate() {
                    if symbol.scope == 0 {
                        roots
                            .entry((
                                module.package.id.clone(),
                                directory(&module.path).into(),
                                module.namespace.clone(),
                                symbol.name.clone(),
                            ))
                            .or_default()
                            .push((module, index));
                    }
                }
            }
        }
        Self {
            modules,
            dialect,
            odin_roots: roots,
        }
    }
    fn lookup<'b>(
        module: &'b Module,
        mut scope: usize,
        at: usize,
        name: &str,
    ) -> Option<&'b Binding> {
        loop {
            if let Some(items) = module.scopes[scope].bindings.get(name) {
                let eligible: Vec<_> = items
                    .iter()
                    .filter(|(position, _)| *position <= at)
                    .collect();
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
            scope = module.scopes[scope].parent?;
        }
    }
    fn member(
        &self,
        module: &'a Module,
        index: usize,
        parts: &[String],
        depth: usize,
        require_public: bool,
    ) -> Option<Located<'a>> {
        if depth > 16 {
            return None;
        }
        let symbol = &module.symbols[index];
        if require_public && !symbol.public {
            return None;
        }
        if let Some(alias) = &symbol.alias {
            let mut path = alias.clone();
            path.extend_from_slice(parts);
            return self.resolve(module, symbol.scope, usize::MAX, &path, depth + 1);
        }
        if parts.is_empty() {
            return Some((module, index, false));
        }
        if !symbol.is_type() {
            return None;
        }
        let entries = module
            .members
            .get(&(symbol.qualified.clone(), parts[0].clone()))?;
        if entries.len() != 1 {
            return None;
        }
        self.member(module, entries[0], &parts[1..], depth + 1, require_public)
    }
    fn resolve(
        &self,
        module: &'a Module,
        scope: usize,
        at: usize,
        path: &[String],
        depth: usize,
    ) -> Option<Located<'a>> {
        if depth > 16 || path.is_empty() {
            return None;
        }
        match Self::lookup(module, scope, at, &path[0]) {
            Some(Binding::Unknown) => None,
            Some(Binding::Symbol(index)) => {
                let symbol = &module.symbols[*index];
                if self.dialect == Dialect::Odin && symbol.scope == 0 && symbol.public {
                    let key = (
                        module.package.id.clone(),
                        directory(&module.path).into(),
                        module.namespace.clone(),
                        symbol.name.clone(),
                    );
                    // Odin top-level names belong to the whole package, including this file.
                    if self
                        .odin_roots
                        .get(&key)?
                        .iter()
                        .filter(|(other, candidate)| {
                            other.path == module.path || other.symbols[*candidate].public
                        })
                        .take(2)
                        .count()
                        != 1
                    {
                        return None;
                    }
                }
                self.member(module, *index, &path[1..], depth + 1, false)
            }
            Some(Binding::Typed(ty)) => {
                if path.len() < 2 {
                    return None;
                }
                let type_path: Vec<_> = ty.split('.').map(str::to_owned).collect();
                let (owner, index, _) = self.resolve(module, scope, at, &type_path, depth + 1)?;
                let (target, index, _) = self.member(
                    owner,
                    index,
                    &path[1..],
                    depth + 1,
                    owner.path != module.path,
                )?;
                Some((target, index, true))
            }
            Some(Binding::Import(index)) => {
                if path.len() < 2 {
                    return None;
                }
                let mut found = Vec::new();
                for imported in &module.imports[*index].paths {
                    let Some(other) = self.modules.get(imported) else {
                        continue;
                    };
                    if let Some(Binding::Symbol(symbol)) =
                        Self::lookup(other, 0, usize::MAX, &path[1])
                        && other.symbols[*symbol].public
                        && let Some(value) =
                            self.member(other, *symbol, &path[2..], depth + 1, true)
                    {
                        found.push(value);
                    }
                }
                if found.len() == 1 { found.pop() } else { None }
            }
            None if self.dialect == Dialect::Odin => {
                let key = (
                    module.package.id.clone(),
                    directory(&module.path).into(),
                    module.namespace.clone(),
                    path[0].clone(),
                );
                let entries = self.odin_roots.get(&key)?;
                let candidates: Vec<_> = entries
                    .iter()
                    .filter(|(other, index)| {
                        other.path == module.path || other.symbols[*index].public
                    })
                    .collect();
                if candidates.len() != 1 {
                    return None;
                }
                self.member(
                    candidates[0].0,
                    candidates[0].1,
                    &path[1..],
                    depth + 1,
                    candidates[0].0.path != module.path,
                )
            }
            None => None,
        }
    }
}
pub(super) fn dependency_paths(
    path: &str,
    text: &str,
    known: &BTreeSet<String>,
    dialect: Dialect,
) -> Vec<String> {
    let Ok(tree) = parse_tree(text, dialect.grammar(), dialect.name()) else {
        return vec![];
    };
    let mut found = BTreeSet::new();
    if dialect == Dialect::Odin {
        found.extend(
            known
                .iter()
                .filter(|other| {
                    other.ends_with(".odin")
                        && directory(other) == directory(path)
                        && other.as_str() != path
                })
                .take(128)
                .cloned(),
        );
    }
    let mut nodes = vec![tree.root_node()];
    while let Some(node) = nodes.pop() {
        let specifier = match dialect {
            Dialect::Odin if node.kind() == "import_declaration" => {
                direct(node, "string").and_then(|n| string_literal(text, n))
            }
            Dialect::Zig
                if node.kind() == "builtin_function"
                    && node
                        .utf8_text(text.as_bytes())
                        .unwrap_or("")
                        .trim_start()
                        .starts_with("@import") =>
            {
                direct(node, "arguments")
                    .and_then(|args| direct(args, "string"))
                    .and_then(|n| string_literal(text, n))
            }
            _ => None,
        };
        if let Some(specifier) = specifier {
            found.extend(import_paths(path, &specifier, known, dialect));
        }
        if found.len() >= 192 {
            break;
        }
        nodes.extend(children(node));
    }
    found.remove(path);
    found.into_iter().take(192).collect()
}
fn string_literal(text: &str, node: Node<'_>) -> Option<String> {
    let raw = node.utf8_text(text.as_bytes()).ok()?;
    if raw.len() > 2048 || raw.contains('\\') {
        return None;
    }
    raw.strip_prefix('"')?.strip_suffix('"').map(str::to_owned)
}
