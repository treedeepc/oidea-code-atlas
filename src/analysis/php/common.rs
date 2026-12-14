//! Shared bounded declaration/relationship index for PHP, C#, Dart, Swift and Scala CST adapters.
use crate::analysis::{
    Engine, Focus, clip_text, package_node_id,
    polyglot::{Catalog, add_relation, parse_tree},
    script::ScriptAnalysis,
    source::SourceFile,
};
use crate::model::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use tree_sitter::{Node, Tree};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::analysis) enum Flavor {
    Php,
    Csharp,
    Dart,
    Swift,
    Scala,
}
impl Flavor {
    pub fn id(self) -> &'static str {
        match self {
            Self::Php => "php",
            Self::Csharp => "csharp",
            Self::Dart => "dart",
            Self::Swift => "swift",
            Self::Scala => "scala",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Php => "PHP",
            Self::Csharp => "C#",
            Self::Dart => "Dart",
            Self::Swift => "Swift",
            Self::Scala => "Scala",
        }
    }
    pub fn accepts(self, path: &str) -> bool {
        crate::language::language_id(path) == Some(self.id())
    }
    pub fn grammar(self) -> tree_sitter::Language {
        match self {
            Self::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Self::Csharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Self::Dart => tree_sitter_dart::LANGUAGE.into(),
            Self::Swift => tree_sitter_swift::LANGUAGE.into(),
            Self::Scala => tree_sitter_scala::LANGUAGE.into(),
        }
    }
    pub fn key(self, name: &str) -> String {
        if self == Self::Php {
            name.to_ascii_lowercase()
        } else {
            name.into()
        }
    }
    pub fn display(self, name: &str) -> String {
        if self == Self::Php {
            name.replace('.', "\\")
        } else {
            name.into()
        }
    }
}
#[derive(Clone)]
pub(in crate::analysis) struct Symbol {
    pub id: String,
    pub name: String,
    pub qualified: String,
    pub parent: String,
    pub kind: &'static str,
    pub owner: Option<String>,
    pub namespace: String,
    pub minimum: usize,
    pub maximum: Option<usize>,
    pub is_static: bool,
    pub partial: bool,
    pub generic_arity: usize,
    pub ty: Option<String>,
    pub supers: Vec<String>,
    pub span: Range<usize>,
}
pub(in crate::analysis) fn is_type(kind: &str) -> bool {
    matches!(
        kind,
        "class"
            | "struct"
            | "interface"
            | "trait"
            | "enum"
            | "record"
            | "delegate"
            | "object"
            | "mixin"
    )
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::analysis) enum ImportKind {
    Type,
    Namespace,
    Function,
    Static,
}
#[derive(Clone)]
pub(in crate::analysis) struct Import {
    pub name: String,
    pub alias: Option<String>,
    pub kind: ImportKind,
    pub scope: Range<usize>,
    pub global: bool,
    pub span: Range<usize>,
}
#[derive(Clone)]
pub(in crate::analysis) enum Receiver {
    Current,
    Free,
    This,
    Parent,
    Named(String),
    Typed(String),
    Field(String),
    Unknown,
}
#[derive(Clone)]
pub(in crate::analysis) enum Target {
    Type(String),
    Base(String),
    Apply {
        name: String,
        arity: Option<usize>,
    },
    Call {
        receiver: Receiver,
        name: String,
        arity: Option<usize>,
        constructor: bool,
        static_only: bool,
    },
    Import(Import),
    File(String),
}
pub(in crate::analysis) struct Pending {
    pub from: String,
    pub owner: Option<String>,
    pub namespace: String,
    pub target: Target,
    pub kind: &'static str,
    pub span: Range<usize>,
}
pub(in crate::analysis) struct Module {
    pub path: String,
    pub id: String,
    pub package: PackageIdentity,
    pub flavor: Flavor,
    pub symbols: Vec<Symbol>,
    pub imports: Vec<Import>,
    pub pending: Vec<Pending>,
    pub limited: bool,
    pub unknown: usize,
}
#[derive(Default)]
pub(in crate::analysis) struct Budget {
    pub count: usize,
    pub bytes: usize,
}
#[derive(Clone)]
pub(in crate::analysis) struct Context {
    pub parent: String,
    pub owner: Option<usize>,
    pub callable: Option<usize>,
    pub namespace: String,
    pub namespace_range: Range<usize>,
    pub scope: usize,
}
#[derive(Default)]
pub(in crate::analysis) struct Scope {
    pub parent: Option<usize>,
    pub bindings: BTreeMap<String, Option<String>>,
    pub generics: BTreeSet<String>,
}
pub(in crate::analysis) fn new_scope(scopes: &mut Vec<Scope>, parent: usize) -> usize {
    let index = scopes.len();
    scopes.push(Scope {
        parent: Some(parent),
        ..Default::default()
    });
    index
}
pub(in crate::analysis) fn binding<'a>(
    scopes: &'a [Scope],
    mut scope: usize,
    name: &str,
) -> Option<&'a Option<String>> {
    loop {
        if let Some(value) = scopes[scope].bindings.get(name) {
            return Some(value);
        }
        scope = scopes[scope].parent?;
    }
}
pub(in crate::analysis) fn generic(scopes: &[Scope], mut scope: usize, name: &str) -> bool {
    let head = name.split(['.', '\\', '<']).next().unwrap_or(name);
    loop {
        if scopes[scope].generics.contains(head) {
            return true;
        }
        let Some(parent) = scopes[scope].parent else {
            return false;
        };
        scope = parent;
    }
}
pub(in crate::analysis) fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
pub(in crate::analysis) fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
pub(in crate::analysis) fn compact(value: &str) -> String {
    value.chars().filter(|c| !c.is_whitespace()).collect()
}
pub(in crate::analysis) fn qualify(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.into()
    } else {
        format!("{namespace}.{name}")
    }
}
pub(in crate::analysis) fn normalized_type(value: &str) -> Option<String> {
    let compact = compact(value);
    let compact = compact
        .trim_start_matches('?')
        .trim_end_matches('?')
        .trim_end_matches("[]");
    let mut name = String::new();
    let mut depth = 0usize;
    for ch in compact.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => name.push(ch),
            _ => {}
        }
    }
    let name = name.trim_end_matches(['*', '&']).trim_start_matches('@');
    if name.is_empty()
        || name.len() > 1024
        || name.contains(['|', '&', '(', ')', '[', ']', '$'])
        || matches!(
            name,
            "void"
                | "var"
                | "dynamic"
                | "int"
                | "bool"
                | "boolean"
                | "string"
                | "float"
                | "double"
                | "char"
                | "byte"
                | "sbyte"
                | "short"
                | "ushort"
                | "uint"
                | "long"
                | "ulong"
                | "decimal"
                | "object"
                | "mixed"
                | "array"
                | "callable"
                | "iterable"
                | "never"
                | "null"
                | "false"
                | "true"
                | "nint"
                | "nuint"
        )
    {
        None
    } else {
        Some(name.into())
    }
}
pub(in crate::analysis) fn scoped_type(
    scopes: &[Scope],
    scope: usize,
    value: &str,
) -> Option<String> {
    normalized_type(value).filter(|name| !generic(scopes, scope, name))
}
pub(in crate::analysis) fn documentation(file: &SourceFile, node: Node<'_>) -> String {
    let Some(previous) = node.prev_named_sibling() else {
        return String::new();
    };
    if !previous.kind().contains("comment") {
        return String::new();
    }
    let between = &file.text[previous.end_byte()..node.start_byte()];
    if between.lines().count() > 2 {
        return String::new();
    }
    clip_text(text(file, previous), 2048)
}
#[allow(clippy::too_many_arguments)]
pub(in crate::analysis) fn declare(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    node: Node<'_>,
    name: String,
    kind: &'static str,
    signature: &str,
    minimum: usize,
    maximum: Option<usize>,
    is_static: bool,
    partial: bool,
    ty: Option<String>,
) -> Option<usize> {
    if name.len() > 1024 || signature.len() > 8192 {
        module.limited = true;
        return None;
    }
    let owner = ctx.owner.map(|id| module.symbols[id].qualified.clone());
    let namespace = owner.as_deref().unwrap_or(&ctx.namespace);
    let qualified = qualify(namespace, &name);
    let discriminator = if ctx.callable.is_some() {
        ctx.parent.as_str()
    } else {
        ""
    };
    let id = stable_id(
        &format!("{}-symbol", module.flavor.id()),
        &format!(
            "{}\0{}\0{qualified}\0{kind}\0{signature}\0{discriminator}",
            module.package.id, module.path
        ),
    );
    let display = module.flavor.display(&qualified);
    if engine
        .add_node(GraphNode {
            id: id.clone(),
            name: name.clone(),
            qualified_name: display.clone(),
            kind: kind.into(),
            parent_id: Some(ctx.parent.clone()),
            package_id: module.package.id.clone(),
            source: Some(engine.anchor(file, &module.package, &display, kind, node.byte_range())),
            documentation: documentation(file, node),
            summary: format!("{} syntax declaration", module.flavor.label()),
            conditions: [is_static.then_some("static"), partial.then_some("partial")]
                .into_iter()
                .flatten()
                .map(str::to_string)
                .collect(),
            ..Default::default()
        })
        .is_none()
    {
        module.limited = true;
        return None;
    }
    let index = module.symbols.len();
    module.symbols.push(Symbol {
        id,
        name,
        qualified,
        parent: ctx.parent.clone(),
        kind,
        owner,
        namespace: ctx.namespace.clone(),
        minimum,
        maximum,
        is_static,
        partial,
        generic_arity: if is_type(kind) && signature.starts_with('<') {
            signature.matches(',').count() + 1
        } else {
            0
        },
        ty,
        supers: Vec::new(),
        span: node.byte_range(),
    });
    Some(index)
}
pub(in crate::analysis) fn enqueue(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    ctx: &Context,
    target: Target,
    kind: &'static str,
    span: Range<usize>,
) {
    if engine.is_batch_context(&file.path) {
        return;
    }
    if matches!(
        &target,
        Target::Call {
            receiver: Receiver::Unknown,
            ..
        } | Target::Call { arity: None, .. }
            | Target::Apply { arity: None, .. }
    ) {
        module.unknown += 1;
        return;
    }
    // C# base-list entries resolve to extends or implements after indexing. Final edge
    // insertion applies the actual relationship partition; never filter on a guessed kind.
    if !matches!(target, Target::Base(_))
        && !engine.accepts_relation_at(&ctx.parent, kind, &file.path, &file.range(span.clone()))
    {
        return;
    }
    let bytes = std::mem::size_of::<Pending>()
        + ctx.parent.len()
        + ctx.namespace.len()
        + match &target {
            Target::Type(name)
            | Target::Base(name)
            | Target::File(name)
            | Target::Apply { name, .. } => name.len(),
            Target::Import(import) => {
                import.name.len() + import.alias.as_ref().map_or(0, String::len)
            }
            Target::Call { receiver, name, .. } => {
                name.len()
                    + match receiver {
                        Receiver::Named(s) | Receiver::Typed(s) | Receiver::Field(s) => s.len(),
                        _ => 0,
                    }
            }
        }
        + ctx.owner.map_or(0, |id| module.symbols[id].qualified.len());
    if budget.count >= engine.input.config.max_edges
        || budget.bytes.saturating_add(bytes) > engine.input.config.max_edge_bytes
    {
        module.limited = true;
        return;
    }
    budget.count += 1;
    budget.bytes += bytes;
    module.pending.push(Pending {
        from: ctx.parent.clone(),
        owner: ctx.owner.map(|id| module.symbols[id].qualified.clone()),
        namespace: ctx.namespace.clone(),
        target,
        kind,
        span,
    });
}
pub(in crate::analysis) fn initial_context(module: &Module, length: usize) -> Context {
    let namespace = match module.flavor {
        Flavor::Dart => module.path.replace('/', "."),
        Flavor::Swift => module
            .path
            .split_once("Sources/")
            .and_then(|(_, rest)| rest.split_once('/'))
            .map_or(String::new(), |(name, _)| name.into()),
        _ => String::new(),
    };
    Context {
        parent: module.id.clone(),
        owner: None,
        callable: None,
        namespace,
        namespace_range: 0..length,
        scope: 0,
    }
}
pub(in crate::analysis) fn analyze(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
    flavor: Flavor,
    extract: fn(&mut Engine<'_>, &SourceFile, &Tree, &mut Module, &mut Budget),
) -> Result<ScriptAnalysis, String> {
    let mut result = ScriptAnalysis::default();
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|p| flavor.accepts(p))
        .cloned()
        .collect();
    if paths.is_empty() {
        return Ok(result);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(path))),
            path.clone(),
        )
    });
    let catalog = Catalog::build(engine, flavor.id());
    let mut modules = BTreeMap::new();
    let mut budget = Budget::default();
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id(
            &format!("{}-file", flavor.id()),
            &format!("{}\0{path}", package.id),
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
                    "{} source; CST declarations and conservative syntax candidates",
                    flavor.label()
                ),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let tree = match parse_tree(&file.text, flavor.grammar(), flavor.label()) {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("{}-parse: {path}: {error}", flavor.id()));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let mut module = Module {
            path: path.clone(),
            id,
            package,
            flavor,
            symbols: Vec::new(),
            imports: Vec::new(),
            pending: Vec::new(),
            limited: false,
            unknown: 0,
        };
        extract(engine, &file, &tree, &mut module, &mut budget);
        if module.limited {
            engine.graph.coverage.truncated = true;
            engine.limitation(format!("{}-analysis-limit: declaration or pending relationship count/bytes exceeded the configured work window; source remains incomplete", flavor.id()));
        } else {
            engine.analyzed.insert(path.clone());
        }
        modules.insert(path, module);
    }
    let resolver = Resolver::new(&modules, flavor);
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = engine.files[&module.path].clone();
        for pending in &module.pending {
            let targets = resolver.resolve(module, pending);
            for (to, kind) in targets {
                add_relation(
                    engine,
                    &file,
                    &module.package,
                    &pending.from,
                    &to,
                    kind,
                    pending.span.clone(),
                    "Supplied CST syntax candidate; runtime dispatch and compiler overload selection are not resolved",
                );
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation(match flavor {
        Flavor::Php=>"php-syntax-only: variable functions/classes, magic methods, trait adaptations, dynamic properties, reflection, autoloader execution and conditional runtime definitions are not evaluated; only supplied unambiguous syntax candidates are linked",
        Flavor::Csharp=>"csharp-syntax-only: compiler overload inference, dynamic/delegate invocation, extension-method binding, reflection, generated source and preprocessor configuration are not evaluated; only supplied unambiguous syntax candidates are linked",
        Flavor::Dart=>"dart-syntax-only: conditional imports, extension dispatch, cascades, dynamic receivers, implicit generic inference and generated parts are not executed or guessed; only supplied unambiguous syntax candidates are linked",
        Flavor::Swift=>"swift-syntax-only: overload labels/type inference, protocol-extension dispatch, macros, conditional compilation and Package.swift execution are not resolved; only supplied unambiguous syntax candidates are linked",
        Flavor::Scala=>"scala-syntax-only: implicit/given conversion, extension dispatch, curried overload inference, macros and sbt execution are not resolved; only supplied unambiguous syntax candidates are linked",
    });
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
                .map(|n| n.id.clone()),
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
                .map(|e| e.id.clone()),
        );
    }
    Ok(result)
}

type Located<'a> = (&'a Module, &'a Symbol);
struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    types: BTreeMap<(String, String), Vec<Located<'a>>>,
    functions: BTreeMap<(String, String), Vec<Located<'a>>>,
    member_index: BTreeMap<(String, String, String), Vec<Located<'a>>>,
    field_index: BTreeMap<(String, String, String), Vec<Located<'a>>>,
    namespace_index: BTreeMap<(String, String), Vec<Located<'a>>>,
    global_imports: BTreeMap<String, Vec<&'a Import>>,
    flavor: Flavor,
}
impl<'a> Resolver<'a> {
    fn new(modules: &'a BTreeMap<String, Module>, flavor: Flavor) -> Self {
        let mut this = Self {
            modules,
            types: BTreeMap::new(),
            functions: BTreeMap::new(),
            member_index: BTreeMap::new(),
            field_index: BTreeMap::new(),
            namespace_index: BTreeMap::new(),
            global_imports: BTreeMap::new(),
            flavor,
        };
        for module in modules.values() {
            this.global_imports
                .entry(module.package.id.clone())
                .or_default()
                .extend(module.imports.iter().filter(|i| i.global));
            let top_level_parents: BTreeSet<_> = module
                .symbols
                .iter()
                .filter(|s| s.kind == "namespace")
                .map(|s| s.id.as_str())
                .chain(std::iter::once(module.id.as_str()))
                .collect();
            for symbol in &module.symbols {
                if let Some(owner) = &symbol.owner {
                    if matches!(symbol.kind, "method" | "constructor") {
                        let name = if symbol.kind == "constructor" {
                            "<init>".into()
                        } else {
                            flavor.key(&symbol.name)
                        };
                        this.member_index
                            .entry((module.package.id.clone(), flavor.key(owner), name))
                            .or_default()
                            .push((module, symbol));
                    } else if matches!(symbol.kind, "field" | "property") {
                        this.field_index
                            .entry((
                                module.package.id.clone(),
                                flavor.key(owner),
                                symbol.name.clone(),
                            ))
                            .or_default()
                            .push((module, symbol));
                    }
                }
                if symbol.kind == "namespace" {
                    this.namespace_index
                        .entry((module.package.id.clone(), symbol.qualified.clone()))
                        .or_default()
                        .push((module, symbol));
                }
                let index = if is_type(symbol.kind) {
                    &mut this.types
                } else if symbol.kind == "function"
                    && symbol.owner.is_none()
                    && top_level_parents.contains(symbol.parent.as_str())
                {
                    &mut this.functions
                } else {
                    continue;
                };
                index
                    .entry((module.package.id.clone(), flavor.key(&symbol.qualified)))
                    .or_default()
                    .push((module, symbol));
            }
        }
        this
    }
    fn imports<'b>(&'b self, module: &'b Module, at: usize) -> Vec<&'b Import> {
        let mut values: Vec<_> = module
            .imports
            .iter()
            .filter(|i| i.scope.contains(&at))
            .collect();
        if self.flavor == Flavor::Csharp
            && let Some(global) = self.global_imports.get(&module.package.id)
        {
            values.extend(global.iter().copied().filter(|import| {
                !module
                    .imports
                    .iter()
                    .any(|local| std::ptr::eq(local, *import))
            }));
        }
        values
    }
    fn unique_type(&self, module: &Module, names: &[String]) -> Option<Located<'a>> {
        let mut matches = Vec::new();
        for name in names {
            if let Some(found) = self
                .types
                .get(&(module.package.id.clone(), self.flavor.key(name)))
            {
                matches.extend(found.iter().copied().filter(|(decl, symbol)| {
                    self.flavor != Flavor::Dart
                        || decl.path == module.path
                        || !symbol.name.starts_with('_')
                }));
            }
        }
        matches.sort_by(|a, b| a.1.id.cmp(&b.1.id));
        matches.dedup_by(|a, b| a.1.id == b.1.id);
        if matches.len() == 1 {
            return matches.first().copied();
        }
        if !matches.is_empty()
            && matches.iter().all(|(_, s)| {
                s.partial
                    && s.qualified == matches[0].1.qualified
                    && s.generic_arity == matches[0].1.generic_arity
            })
        {
            return matches.first().copied();
        }
        None
    }
    fn type_groups(&self, module: &Module, p: &Pending, name: &str) -> Vec<Vec<String>> {
        let raw = name.trim_start_matches('@');
        let name = raw.replace('\\', ".").replace("global::", "");
        if self.flavor == Flavor::Swift && raw == "Self" {
            return vec![p.owner.iter().cloned().collect()];
        }
        if self.flavor == Flavor::Php {
            if raw.starts_with('\\') {
                return vec![vec![name.trim_start_matches('.').into()]];
            }
            if name.eq_ignore_ascii_case("self") {
                return vec![p.owner.iter().cloned().collect()];
            }
            if name.eq_ignore_ascii_case("static") {
                return Vec::new();
            }
            if let Some(rest) = name.strip_prefix("namespace.") {
                return vec![vec![qualify(&p.namespace, rest)]];
            }
            let (first, rest) = name
                .split_once('.')
                .map_or((name.as_str(), ""), |(a, b)| (a, b));
            let aliases: Vec<_> = self
                .imports(module, p.span.start)
                .into_iter()
                .filter(|i| {
                    i.kind == ImportKind::Type
                        && i.alias
                            .as_deref()
                            .unwrap_or_else(|| i.name.rsplit('.').next().unwrap_or(""))
                            .eq_ignore_ascii_case(first)
                })
                .map(|i| {
                    if rest.is_empty() {
                        i.name.clone()
                    } else {
                        qualify(&i.name, rest)
                    }
                })
                .collect();
            if !aliases.is_empty() {
                return vec![aliases];
            }
            return vec![vec![qualify(&p.namespace, &name)]];
        }
        if raw.starts_with("global::") {
            return vec![vec![name]];
        }
        let name = name.replace("::", ".");
        let (first, rest) = name
            .split_once('.')
            .map_or((name.as_str(), ""), |(a, b)| (a, b));
        let aliases: Vec<_> = self
            .imports(module, p.span.start)
            .into_iter()
            .filter(|i| i.alias.as_deref() == Some(first))
            .map(|i| {
                if rest.is_empty() {
                    i.name.clone()
                } else {
                    qualify(&i.name, rest)
                }
            })
            .collect();
        if !aliases.is_empty() {
            return vec![aliases];
        }
        let mut groups = Vec::new();
        if !name.contains('.')
            && let Some(owner) = &p.owner
        {
            let mut lexical = Some(owner.as_str());
            while let Some(current) = lexical {
                groups.push(vec![qualify(current, &name)]);
                lexical = current.rsplit_once('.').map(|(head, _)| head);
                if lexical == Some(p.namespace.as_str()) {
                    break;
                }
            }
        }
        let mut namespace = p.namespace.as_str();
        loop {
            groups.push(vec![qualify(namespace, &name)]);
            let Some((parent, _)) = namespace.rsplit_once('.') else {
                break;
            };
            namespace = parent;
        }
        let imported: Vec<_> = self
            .imports(module, p.span.start)
            .into_iter()
            .filter(|i| i.kind == ImportKind::Namespace && i.alias.is_none())
            .map(|i| qualify(&i.name, &name))
            .collect();
        if !imported.is_empty() {
            groups.push(imported);
        }
        groups.push(vec![name]);
        groups
    }
    fn type_named(&self, module: &Module, p: &Pending, name: &str) -> Option<Located<'a>> {
        for group in self.type_groups(module, p, name) {
            let exists = group.iter().any(|n| {
                self.types
                    .contains_key(&(module.package.id.clone(), self.flavor.key(n)))
            });
            if exists {
                return self.unique_type(module, &group);
            }
        }
        None
    }
    fn current(&self, module: &Module, p: &Pending) -> Option<Located<'a>> {
        self.unique_type(module, &p.owner.iter().cloned().collect::<Vec<_>>())
    }
    fn parent(&self, module: &Module, p: &Pending) -> Option<Located<'a>> {
        let (decl_module, symbol) = self.current(module, p)?;
        let parent = symbol.supers.first()?;
        let pending = Pending {
            from: symbol.id.clone(),
            owner: symbol.owner.clone(),
            namespace: symbol.namespace.clone(),
            target: Target::Type(parent.clone()),
            kind: "uses-type",
            span: symbol.span.clone(),
        };
        self.type_named(decl_module, &pending, parent)
    }
    fn receiver(&self, module: &Module, p: &Pending, receiver: &Receiver) -> Option<Located<'a>> {
        match receiver {
            Receiver::Current | Receiver::This => self.current(module, p),
            Receiver::Parent => self.parent(module, p),
            Receiver::Named(name) | Receiver::Typed(name) => {
                if let Some(name) = name.strip_prefix("@construction:") {
                    if self
                        .type_groups(module, p, name)
                        .iter()
                        .flatten()
                        .any(|key| {
                            self.functions
                                .contains_key(&(module.package.id.clone(), self.flavor.key(key)))
                        })
                    {
                        return None;
                    }
                    return self.type_named(module, p, name);
                }
                self.type_named(module, p, name)
            }
            Receiver::Field(name) => {
                let (_, owner) = self.current(module, p)?;
                let fields = self.field_index.get(&(
                    module.package.id.clone(),
                    self.flavor.key(&owner.qualified),
                    name.clone(),
                ))?;
                if fields.len() != 1 {
                    return None;
                }
                let (field_module, field) = fields[0];
                let ty = field.ty.as_deref()?;
                let ty = ty.strip_prefix("@construction:").unwrap_or(ty);
                if field
                    .ty
                    .as_deref()
                    .is_some_and(|t| t.starts_with("@construction:"))
                    && self
                        .type_groups(field_module, p, ty)
                        .iter()
                        .flatten()
                        .any(|key| {
                            self.functions.contains_key(&(
                                field_module.package.id.clone(),
                                self.flavor.key(key),
                            ))
                        })
                {
                    return None;
                }
                let pending = Pending {
                    from: field.id.clone(),
                    owner: field.owner.clone(),
                    namespace: field.namespace.clone(),
                    target: Target::Type(ty.into()),
                    kind: "uses-type",
                    span: field.span.clone(),
                };
                self.type_named(field_module, &pending, ty)
            }
            Receiver::Free | Receiver::Unknown => None,
        }
    }
    fn members(
        &self,
        found: Located<'a>,
        name: &str,
        arity: Option<usize>,
        static_only: bool,
        constructor: bool,
    ) -> Vec<String> {
        let mut work = vec![(found, 0usize)];
        let mut visited = BTreeSet::new();
        let mut targets = Vec::new();
        while let Some(((module, symbol), depth)) = work.pop() {
            if depth > 32 || !visited.insert((module.package.id.clone(), symbol.qualified.clone()))
            {
                continue;
            }
            let key = if constructor {
                "<init>".into()
            } else {
                self.flavor.key(name)
            };
            let declared = self.member_index.get(&(
                module.package.id.clone(),
                self.flavor.key(&symbol.qualified),
                key,
            ));
            let named: Vec<_> = declared
                .into_iter()
                .flatten()
                .map(|(_, s)| *s)
                .filter(|s| !constructor || !s.is_static)
                .filter(|s| {
                    self.flavor != Flavor::Dart
                        || !constructor
                        || if name.is_empty() || name == "<init>" {
                            s.name == symbol.name
                        } else {
                            s.name
                                .strip_prefix(&format!("{}.", symbol.name))
                                .is_some_and(|suffix| suffix == name)
                        }
                })
                .collect();
            if !named.is_empty() {
                targets.extend(
                    named
                        .into_iter()
                        .filter(|s| {
                            (!static_only || s.is_static)
                                && arity.is_some_and(|n| {
                                    n >= s.minimum && s.maximum.is_none_or(|max| n <= max)
                                })
                        })
                        .map(|s| s.id.clone()),
                );
                continue;
            }
            if constructor {
                if arity == Some(0)
                    && declared.is_none()
                    && (self.flavor != Flavor::Dart || name.is_empty() || name == "<init>")
                {
                    targets.push(symbol.id.clone());
                }
                continue;
            }
            for parent in &symbol.supers {
                let pending = Pending {
                    from: symbol.id.clone(),
                    owner: symbol.owner.clone(),
                    namespace: symbol.namespace.clone(),
                    target: Target::Type(parent.clone()),
                    kind: "uses-type",
                    span: symbol.span.clone(),
                };
                if let Some(next) = self.type_named(module, &pending, parent) {
                    work.push((next, depth + 1));
                }
            }
        }
        targets.sort();
        targets.dedup();
        targets
    }
    fn function(
        &self,
        module: &Module,
        p: &Pending,
        name: &str,
        arity: Option<usize>,
    ) -> Option<String> {
        let normalized = name.replace('\\', ".");
        let groups = if self.flavor != Flavor::Php {
            self.type_groups(module, p, name)
        } else if name.starts_with('\\') {
            vec![vec![normalized.trim_start_matches('.').into()]]
        } else {
            let imports: Vec<_> = self
                .imports(module, p.span.start)
                .into_iter()
                .filter(|i| {
                    i.kind == ImportKind::Function
                        && i.alias
                            .as_deref()
                            .unwrap_or_else(|| i.name.rsplit('.').next().unwrap_or(""))
                            .eq_ignore_ascii_case(name)
                })
                .map(|i| i.name.clone())
                .collect();
            if !imports.is_empty() {
                vec![imports]
            } else {
                let mut groups = vec![vec![qualify(&p.namespace, &normalized)]];
                if !normalized.contains('.') && !p.namespace.is_empty() {
                    groups.push(vec![normalized]);
                }
                groups
            }
        };
        for group in groups {
            let symbols: Vec<_> = group
                .iter()
                .filter_map(|name| {
                    self.functions
                        .get(&(module.package.id.clone(), self.flavor.key(name)))
                })
                .flatten()
                .copied()
                .filter(|(decl, symbol)| {
                    self.flavor != Flavor::Dart
                        || decl.path == module.path
                        || !symbol.name.starts_with('_')
                })
                .collect();
            if symbols.is_empty() {
                continue;
            }
            let found: Vec<_> = symbols
                .into_iter()
                .filter(|(_, s)| {
                    arity.is_some_and(|n| n >= s.minimum && s.maximum.is_none_or(|max| n <= max))
                })
                .collect();
            return (found.len() == 1).then(|| found[0].1.id.clone());
        }
        None
    }
    fn local_function(
        &self,
        module: &Module,
        p: &Pending,
        name: &str,
        arity: Option<usize>,
    ) -> Option<Vec<String>> {
        let mut parent = p.from.as_str();
        for _ in 0..64 {
            let named: Vec<_> = module
                .symbols
                .iter()
                .filter(|s| s.kind == "function" && s.parent == parent && s.name == name)
                .collect();
            if !named.is_empty() {
                return Some(
                    named
                        .into_iter()
                        .filter(|s| {
                            arity
                                .is_some_and(|n| n >= s.minimum && s.maximum.is_none_or(|m| n <= m))
                        })
                        .map(|s| s.id.clone())
                        .collect(),
                );
            }
            let symbol = module.symbols.iter().find(|s| s.id == parent)?;
            parent = &symbol.parent;
        }
        None
    }
    fn resolve(&self, module: &Module, p: &Pending) -> Vec<(String, &'static str)> {
        match &p.target {
            Target::Type(name) | Target::Base(name) => {
                let Some((_, symbol)) = self.type_named(module, p, name) else {
                    return Vec::new();
                };
                let kind = if matches!(p.target, Target::Base(_)) {
                    if symbol.kind == "interface"
                        && self
                            .current(module, p)
                            .is_some_and(|(_, s)| s.kind != "interface")
                    {
                        "implements"
                    } else {
                        "extends"
                    }
                } else {
                    p.kind
                };
                vec![(symbol.id.clone(), kind)]
            }
            Target::Import(import) => {
                let names = vec![import.name.clone()];
                if import.kind == ImportKind::Namespace && import.alias.is_none() {
                    if self.flavor == Flavor::Swift {
                        return self
                            .modules
                            .values()
                            .filter(|m| {
                                m.package.id == module.package.id
                                    && initial_context(m, 0).namespace == import.name
                            })
                            .map(|m| (m.id.clone(), "imports"))
                            .collect();
                    }
                    return self
                        .namespace_index
                        .get(&(module.package.id.clone(), import.name.clone()))
                        .into_iter()
                        .flatten()
                        .map(|(_, s)| (s.id.clone(), "imports"))
                        .collect();
                }
                if import.kind == ImportKind::Function {
                    let found = self
                        .functions
                        .get(&(module.package.id.clone(), self.flavor.key(&import.name)));
                    return found
                        .filter(|items| items.len() == 1)
                        .map(|items| vec![(items[0].1.id.clone(), "imports")])
                        .unwrap_or_default();
                }
                self.unique_type(module, &names)
                    .map(|(_, s)| vec![(s.id.clone(), "imports")])
                    .unwrap_or_default()
            }
            Target::File(path) => self
                .modules
                .get(path)
                .map(|m| vec![(m.id.clone(), "imports")])
                .unwrap_or_default(),
            Target::Apply { name, arity } => {
                if let Some(mut local) = self.local_function(module, p, name, *arity) {
                    return if local.len() == 1 {
                        vec![(local.remove(0), p.kind)]
                    } else {
                        Vec::new()
                    };
                }
                if let Some(found) = self.current(module, p) {
                    let mut methods = self.members(found, name, *arity, false, false);
                    let owner_has_name = self.member_index.contains_key(&(
                        module.package.id.clone(),
                        self.flavor.key(&found.1.qualified),
                        self.flavor.key(name),
                    ));
                    if methods.len() == 1 {
                        return vec![(methods.remove(0), p.kind)];
                    }
                    if !methods.is_empty() || owner_has_name {
                        return Vec::new();
                    }
                }
                let function = self.function(module, p, name, *arity);
                let found = self.type_named(module, p, name);
                if function.is_some() && found.is_some() {
                    return Vec::new();
                }
                if let Some(id) = function {
                    return vec![(id, p.kind)];
                }
                let Some(found) = found else {
                    return Vec::new();
                };
                let mut targets = self.members(found, "<init>", *arity, false, true);
                if targets.len() == 1 {
                    vec![(targets.remove(0), p.kind)]
                } else {
                    Vec::new()
                }
            }
            Target::Call {
                receiver,
                name,
                arity,
                constructor,
                static_only,
            } => {
                if matches!(receiver, Receiver::Free) {
                    return self
                        .function(module, p, name, *arity)
                        .map(|id| vec![(id, p.kind)])
                        .unwrap_or_default();
                }
                if self.flavor != Flavor::Php
                    && matches!(receiver, Receiver::Current)
                    && let Some(mut local) = self.local_function(module, p, name, *arity)
                {
                    return if local.len() == 1 {
                        vec![(local.remove(0), p.kind)]
                    } else {
                        Vec::new()
                    };
                }
                let mut targets = if let Some(found) = self.receiver(module, p, receiver) {
                    self.members(found, name, *arity, *static_only, *constructor)
                } else {
                    Vec::new()
                };
                if targets.is_empty()
                    && *constructor
                    && self.flavor == Flavor::Dart
                    && let Receiver::Named(raw) = receiver
                {
                    if let Some((owner, constructor_name)) = raw.rsplit_once('.')
                        && let Some(found) = self.type_named(module, p, owner)
                    {
                        targets.extend(self.members(found, constructor_name, *arity, false, true));
                    }
                }
                let own_name = self.current(module, p).is_some_and(|(m, s)| {
                    self.member_index.contains_key(&(
                        m.package.id.clone(),
                        self.flavor.key(&s.qualified),
                        self.flavor.key(name),
                    )) || self.field_index.contains_key(&(
                        m.package.id.clone(),
                        self.flavor.key(&s.qualified),
                        name.clone(),
                    ))
                });
                if targets.is_empty()
                    && self.flavor == Flavor::Dart
                    && !constructor
                    && matches!(receiver, Receiver::Named(_))
                {
                    if let Some(found) = self.receiver(module, p, receiver) {
                        targets.extend(self.members(found, name, *arity, false, true));
                    }
                }
                if targets.is_empty()
                    && !own_name
                    && matches!(self.flavor, Flavor::Csharp | Flavor::Scala)
                    && matches!(receiver, Receiver::Current)
                {
                    for import in self
                        .imports(module, p.span.start)
                        .into_iter()
                        .filter(|i| i.kind == ImportKind::Static)
                    {
                        if let Some(found) = self.unique_type(module, &[import.name.clone()]) {
                            targets.extend(self.members(found, name, *arity, true, false));
                        }
                    }
                    targets.sort();
                    targets.dedup();
                }
                if targets.is_empty()
                    && !own_name
                    && matches!(self.flavor, Flavor::Dart | Flavor::Swift | Flavor::Scala)
                    && matches!(receiver, Receiver::Current)
                {
                    if let Some(id) = self.function(module, p, name, *arity) {
                        targets.push(id);
                    }
                }
                if targets.is_empty()
                    && matches!(self.flavor, Flavor::Dart | Flavor::Swift | Flavor::Scala)
                    && let Receiver::Named(prefix) = receiver
                {
                    if self.imports(module, p.span.start).iter().any(|i| {
                        i.kind == ImportKind::Namespace
                            && (i.alias.as_deref() == Some(prefix)
                                || (self.flavor == Flavor::Swift
                                    && i.alias.is_none()
                                    && i.name == *prefix))
                    }) {
                        if let Some(id) = self.function(module, p, &qualify(prefix, name), *arity) {
                            targets.push(id);
                        }
                    }
                }
                if targets.len() == 1 {
                    vec![(targets.remove(0), p.kind)]
                } else {
                    Vec::new()
                }
            }
        }
    }
}

/// Normalize static project-relative include paths without escaping the supplied tree.
pub(in crate::analysis) fn relative_include(
    path: &str,
    specifier: &str,
    known: &BTreeSet<String>,
) -> Option<String> {
    if specifier.starts_with('/') || specifier.contains(':') || specifier.contains('\\') {
        return None;
    }
    let directory = path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut options = Vec::new();
    for base in [directory, ""] {
        let joined = if base.is_empty() {
            specifier.into()
        } else {
            format!("{base}/{specifier}")
        };
        let mut parts = Vec::new();
        let mut valid = true;
        for part in joined.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        valid = false;
                        break;
                    }
                }
                _ => parts.push(part),
            }
        }
        let value = parts.join("/");
        if valid && known.contains(&value) {
            options.push(value);
        }
    }
    options.sort();
    options.dedup();
    (options.len() == 1).then(|| options.remove(0))
}
