//! Java syntax analysis using the pinned, pure-Rust Java AST parser.
mod ast;
pub(super) mod catalog;
mod parse;

pub(super) use catalog::Catalog;
pub(crate) use parse::dependency_paths;

use super::{Engine, Focus, package_node_id, script::ScriptAnalysis, source::SourceFile};
use crate::model::*;
use java_lang::Span;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
struct Import {
    name: String,
    member: Option<String>,
    wildcard: bool,
    module: bool,
    span: Span,
}
#[derive(Clone)]
struct Method {
    id: String,
    arity: usize,
    varargs: bool,
    is_static: bool,
}
#[derive(Clone)]
struct Field {
    id: String,
    ty: Option<String>,
    owner: String,
    is_static: bool,
}
struct TypeInfo {
    id: String,
    name: String,
    qualified: String,
    outer: Option<String>,
    supers: Vec<String>,
    superclass: Option<String>,
    methods: BTreeMap<String, Vec<Method>>,
    fields: BTreeMap<String, Field>,
}
#[derive(Clone)]
enum Receiver {
    ImplicitThis,
    This,
    Super,
    Typed(String),
    Name(String),
    ThisField(String),
    Unknown,
}
enum Reference {
    Type(String),
    Method {
        receiver: Receiver,
        name: String,
        arity: Option<usize>,
        constructor: bool,
    },
    Field {
        receiver: Receiver,
        name: String,
    },
}
struct Relation {
    from: String,
    owner: String,
    target: Reference,
    kind: &'static str,
    span: Span,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    package_name: String,
    imports: Vec<Import>,
    types: BTreeMap<String, TypeInfo>,
    relations: Vec<Relation>,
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
            package_name: String::new(),
            imports: vec![],
            types: BTreeMap::new(),
            relations: vec![],
            pending_bytes: 0,
            limited: false,
            structure_limited: false,
        }
    }
}

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| path.ends_with(".java"))
        .cloned()
        .collect();
    let mut result = ScriptAnalysis::default();
    if paths.is_empty() {
        return Ok(result);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|focus| focus.contains(path))),
            path.clone(),
        )
    });
    let catalog = Catalog::build(engine);
    let mut modules = BTreeMap::new();
    let mut pending_count = 0usize;
    let mut pending_bytes = 0usize;
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let file_id = stable_id("java-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: file_id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: "Java compilation unit; AST syntax candidates".into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let mut module = Module::new(path.clone(), file_id, package);
        match parse::unit(&file.text) {
            Ok(unit) => {
                ast::extract(
                    engine,
                    &file,
                    &unit,
                    &mut module,
                    engine.input.config.max_edges.saturating_sub(pending_count),
                    engine
                        .input
                        .config
                        .max_edge_bytes
                        .saturating_sub(pending_bytes),
                );
                if !module.structure_limited {
                    engine.analyzed.insert(path.clone());
                }
            }
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("java-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
            }
        }
        pending_count += module.relations.len();
        pending_bytes += module.pending_bytes;
        if module.limited || module.structure_limited {
            engine.graph.coverage.truncated = true;
            engine.limitation(format!("java-structure-limit: {path}; bounded symbols or pending relationships were omitted and remain unknown"));
        }
        modules.insert(path, module);
    }
    let resolver = Resolver::new(&modules);
    let mut unresolved = 0usize;
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = engine.files[&module.path].clone();
        for import in &module.imports {
            if import.module {
                unresolved += 1;
                continue;
            }
            let targets = if import.wildcard && import.member.is_none() {
                let prefix = format!("{}.", import.name);
                resolver
                    .names
                    .range(prefix.clone()..)
                    .take_while(|(name, _)| name.starts_with(&prefix))
                    .filter(|(name, _)| {
                        name.rsplit_once('.')
                            .is_some_and(|(parent, _)| parent == import.name)
                    })
                    .filter_map(|(_, types)| resolver.unique(module, types))
                    .take(128)
                    .collect::<Vec<_>>()
            } else {
                resolver.exact(module, &import.name).into_iter().collect()
            };
            if targets.is_empty() {
                if !import.wildcard {
                    super::jvm::enqueue(
                        engine,
                        super::jvm::PendingRelation {
                            from: module.id.clone(),
                            path: module.path.clone(),
                            package_id: module.package.id.clone(),
                            type_candidates: vec![vec![import.name.clone()]],
                            member: None,
                            kind: "imports",
                            span: import.span.range(),
                        },
                    );
                } else {
                    unresolved += 1;
                }
            }
            for target in targets.into_iter().take(128) {
                relation(
                    engine,
                    &file,
                    &module.package,
                    &module.id,
                    &target.id,
                    "imports",
                    import.span,
                    format!(
                        "Java import {}; syntax candidate within supplied source",
                        import.name
                    ),
                );
            }
        }
        for pending in &module.relations {
            if let Some(target) = resolver.reference(module, pending) {
                if target != pending.from || pending.kind == "calls" {
                    relation(
                        engine,
                        &file,
                        &module.package,
                        &pending.from,
                        &target,
                        pending.kind,
                        pending.span,
                        format!(
                            "Java AST {} candidate; no classpath type checking or runtime dispatch",
                            pending.kind
                        ),
                    );
                }
            } else if !resolver.defer(engine, module, pending) {
                unresolved += 1;
            }
        }
    }
    catalog.add_dependencies(engine);
    if unresolved > 0 {
        engine.limitation(format!("java-reference-unresolved: {unresolved} imports/calls/types are external, ambiguous, dynamic or outside the supplied source; no global simple-name guessing"));
    }
    engine.limitation("java-syntax-only: Java AST structure with candidate imports, inheritance, types and calls; no javac, Maven/Gradle execution, annotation processing, Lombok generation, reflection or runtime dispatch");
    engine.limitation("java-resolution: supplied source packages/imports and explicit receiver types only; overloads resolve only when one declaration matches arity; compiler classpaths and external JAR/source lookup are not loaded");
    if let Some(focus) = focus {
        let selected: BTreeSet<_> = modules
            .keys()
            .filter(|path| focus.contains(path))
            .cloned()
            .collect();
        result.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|source| selected.contains(&source.path))
                })
                .map(|node| node.id.clone()),
        );
        loop {
            let before = result.protected_nodes.len();
            for node in &engine.graph.nodes {
                if result.protected_nodes.contains(&node.id)
                    && let Some(parent) = &node.parent_id
                {
                    result.protected_nodes.insert(parent.clone());
                }
            }
            if result.protected_nodes.len() == before {
                break;
            }
        }
        result.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|edge| edge.kind == "contains" && result.protected_nodes.contains(&edge.to))
                .map(|edge| edge.id.clone()),
        );
        if let Focus::File(path) = focus
            && path.ends_with(".java")
            && (modules
                .get(path)
                .is_none_or(|module| module.structure_limited))
        {
            return Err(format!(
                "file-focus-limit: requested Java file {path} did not fit the graph budget"
            ));
        }
    }
    Ok(result)
}

// Preserve the relation endpoints and original source evidence in one insertion call.
#[allow(clippy::too_many_arguments)]
fn relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    package: &PackageIdentity,
    from: &str,
    to: &str,
    kind: &str,
    span: Span,
    evidence: String,
) {
    let range = span.range();
    if file.text.get(range.clone()).is_none() {
        return;
    }
    if !engine.accepts_relation_at(from, kind, &file.path, &file.range(range.clone())) {
        return;
    }
    engine.add_edge(GraphEdge {
        from: from.into(),
        to: to.into(),
        kind: kind.into(),
        confidence: "candidate".into(),
        evidence,
        source: Some(engine.relation_anchor(file, package, from, kind, range)),
        ..Default::default()
    });
}

struct Resolver<'a> {
    names: BTreeMap<String, Vec<(&'a Module, &'a TypeInfo)>>,
    ids: BTreeMap<String, (&'a Module, &'a TypeInfo)>,
}
impl<'a> Resolver<'a> {
    fn new(modules: &'a BTreeMap<String, Module>) -> Self {
        let mut names: BTreeMap<String, Vec<_>> = BTreeMap::new();
        let mut ids = BTreeMap::new();
        for module in modules.values() {
            for ty in module.types.values() {
                names
                    .entry(ty.qualified.clone())
                    .or_default()
                    .push((module, ty));
                ids.insert(ty.id.clone(), (module, ty));
            }
        }
        Self { names, ids }
    }
    fn unique(
        &self,
        module: &Module,
        choices: &[(&'a Module, &'a TypeInfo)],
    ) -> Option<&'a TypeInfo> {
        let local: Vec<_> = choices
            .iter()
            .filter(|(owner, _)| owner.package.id == module.package.id)
            .collect();
        if local.len() == 1 {
            return Some(local[0].1);
        }
        if local.len() > 1 {
            return None;
        }
        (choices.len() == 1).then(|| choices[0].1)
    }
    fn exact(&self, module: &Module, name: &str) -> Option<&'a TypeInfo> {
        self.names
            .get(name)
            .and_then(|choices| self.unique(module, choices))
    }
    fn ty(&self, module: &Module, owner: &str, name: &str) -> Option<&'a TypeInfo> {
        if name.is_empty() {
            return None;
        }
        if name.contains('.')
            && let Some(ty) = self.exact(module, name)
        {
            return Some(ty);
        }
        let mut at = self.ids.get(owner).map(|(_, ty)| *ty);
        for _ in 0..48 {
            let Some(current) = at else {
                break;
            };
            if current.name == name {
                return Some(current);
            }
            if let Some(nested) = self.exact(module, &format!("{}.{}", current.qualified, name)) {
                return Some(nested);
            }
            at = current
                .outer
                .as_ref()
                .and_then(|id| self.ids.get(id))
                .map(|(_, ty)| *ty);
        }
        let first = name.split('.').next().unwrap_or(name);
        let imported: Vec<_> = module
            .imports
            .iter()
            .filter(|import| {
                !import.wildcard
                    && !import.module
                    && import.member.is_none()
                    && import.name.rsplit('.').next() == Some(first)
            })
            .collect();
        if !imported.is_empty() {
            if imported
                .iter()
                .map(|import| &import.name)
                .collect::<BTreeSet<_>>()
                .len()
                != 1
            {
                return None;
            }
            let mut resolved = BTreeSet::new();
            for import in imported {
                let suffix = &name[first.len()..];
                if let Some(ty) = self.exact(module, &format!("{}{suffix}", import.name)) {
                    resolved.insert(ty.id.clone());
                }
            }
            return if resolved.len() == 1 {
                self.ids
                    .get(resolved.first().expect("one type"))
                    .map(|(_, ty)| *ty)
            } else {
                None
            };
        }
        let local = if module.package_name.is_empty() {
            name.into()
        } else {
            format!("{}.{}", module.package_name, name)
        };
        if let Some(ty) = self.exact(module, &local) {
            return Some(ty);
        }
        let mut imported = BTreeSet::new();
        for import in &module.imports {
            if import.wildcard
                && import.member.is_none()
                && !import.module
                && let Some(ty) = self.exact(module, &format!("{}.{}", import.name, name))
            {
                imported.insert(ty.id.clone());
            }
        }
        if imported.len() == 1 {
            return self
                .ids
                .get(imported.first().expect("one type"))
                .map(|(_, ty)| *ty);
        }
        self.exact(module, &format!("java.lang.{name}"))
    }
    fn receiver(
        &self,
        module: &Module,
        owner: &str,
        receiver: &Receiver,
    ) -> Option<(&'a TypeInfo, bool)> {
        let current = self.ids.get(owner).map(|(_, ty)| *ty)?;
        match receiver {
            Receiver::This | Receiver::ImplicitThis => Some((current, false)),
            Receiver::Super => self
                .ty(module, owner, current.superclass.as_deref()?)
                .map(|ty| (ty, false)),
            Receiver::Typed(name) => self.ty(module, owner, name).map(|ty| (ty, false)),
            Receiver::ThisField(name) => {
                let field = self.field(current, name, &mut BTreeSet::new(), 0)?;
                self.field_type(field).map(|ty| (ty, false))
            }
            Receiver::Name(name) => {
                if let Some(field) = self.field(current, name, &mut BTreeSet::new(), 0) {
                    return self.field_type(field).map(|ty| (ty, false));
                }
                self.ty(module, owner, name).map(|ty| (ty, true))
            }
            Receiver::Unknown => None,
        }
    }
    fn method(
        &self,
        ty: &'a TypeInfo,
        name: &str,
        arity: Option<usize>,
        static_only: bool,
        visited: &mut BTreeSet<String>,
        depth: usize,
    ) -> Option<String> {
        if depth > 32 || !visited.insert(ty.id.clone()) {
            return None;
        }
        if let Some(methods) = ty.methods.get(name) {
            let candidates: Vec<_> = methods
                .iter()
                .filter(|method| {
                    (!static_only || arity.is_none() || method.is_static)
                        && arity.is_none_or(|arity| {
                            method.arity == arity
                                || (method.varargs && arity >= method.arity.saturating_sub(1))
                        })
                })
                .collect();
            return (candidates.len() == 1).then(|| candidates[0].id.clone());
        }
        if name == "<init>" {
            return None;
        }
        let (module, _) = self.ids.get(&ty.id)?;
        let mut resolved = BTreeSet::new();
        for name_parent in &ty.supers {
            if let Some(parent) = self.ty(module, &ty.id, name_parent)
                && let Some(id) = self.method(parent, name, arity, static_only, visited, depth + 1)
            {
                resolved.insert(id);
            }
        }
        (resolved.len() == 1).then(|| resolved.first().expect("one method").clone())
    }
    fn field(
        &self,
        ty: &'a TypeInfo,
        name: &str,
        visited: &mut BTreeSet<String>,
        depth: usize,
    ) -> Option<&'a Field> {
        if depth > 32 || !visited.insert(ty.id.clone()) {
            return None;
        }
        if let Some(field) = ty.fields.get(name) {
            return Some(field);
        }
        let (module, _) = self.ids.get(&ty.id)?;
        let fields: Vec<_> = ty
            .supers
            .iter()
            .filter_map(|parent| self.ty(module, &ty.id, parent))
            .filter_map(|parent| self.field(parent, name, visited, depth + 1))
            .collect();
        (fields.len() == 1).then(|| fields[0])
    }
    fn reference(&self, module: &Module, relation: &Relation) -> Option<String> {
        match &relation.target {
            Reference::Type(name) => self
                .ty(module, &relation.owner, name)
                .map(|ty| ty.id.clone()),
            Reference::Field { receiver, name } => {
                let (ty, _) = self.receiver(module, &relation.owner, receiver)?;
                if let Some(field) = self.field(ty, name, &mut BTreeSet::new(), 0) {
                    return Some(field.id.clone());
                }
                if !matches!(receiver, Receiver::ImplicitThis) {
                    return None;
                }
                let mut resolved = BTreeSet::new();
                for import in &module.imports {
                    if import
                        .member
                        .as_deref()
                        .is_some_and(|member| member == name || member == "*")
                        && let Some(ty) = self.exact(module, &import.name)
                        && let Some(field) = self.field(ty, name, &mut BTreeSet::new(), 0)
                        && field.is_static
                    {
                        resolved.insert(field.id.clone());
                    }
                }
                (resolved.len() == 1).then(|| resolved.first().expect("one static field").clone())
            }
            Reference::Method {
                receiver,
                name,
                arity,
                constructor,
            } => {
                let target = self.receiver(module, &relation.owner, receiver).and_then(
                    |(ty, static_only)| {
                        self.method(
                            ty,
                            if *constructor { "<init>" } else { name },
                            *arity,
                            static_only && !constructor,
                            &mut BTreeSet::new(),
                            0,
                        )
                        // A source type with no declared constructors still identifies a new-expression.
                        .or_else(|| {
                            (*constructor && !ty.methods.contains_key("<init>"))
                                .then(|| ty.id.clone())
                        })
                    },
                );
                if target.is_some() || !matches!(receiver, Receiver::ImplicitThis) || *constructor {
                    return target;
                }
                if let Some((_, current)) = self.ids.get(&relation.owner)
                    && self.has_method(current, name, &mut BTreeSet::new(), 0)
                {
                    return None;
                }
                // Only an unqualified call may refer to a static imported method.
                let mut resolved = BTreeSet::new();
                for import in &module.imports {
                    if import
                        .member
                        .as_deref()
                        .is_some_and(|member| member == name || member == "*")
                        && let Some(ty) = self.exact(module, &import.name)
                        && let Some(id) =
                            self.method(ty, name, *arity, true, &mut BTreeSet::new(), 0)
                    {
                        resolved.insert(id);
                    }
                }
                (resolved.len() == 1).then(|| resolved.first().expect("one static method").clone())
            }
        }
    }
    fn candidates(&self, module: &Module, owner: &str, name: &str) -> Vec<Vec<String>> {
        if name.is_empty() {
            return vec![];
        }
        let first = name.split('.').next().unwrap_or(name);
        let imports: BTreeSet<_> = module
            .imports
            .iter()
            .filter(|import| {
                !import.module
                    && !import.wildcard
                    && import.member.is_none()
                    && import.name.rsplit('.').next() == Some(first)
            })
            .map(|import| format!("{}{}", import.name, &name[first.len()..]))
            .collect();
        if !imports.is_empty() {
            return if imports.len() == 1 {
                vec![imports.into_iter().collect()]
            } else {
                vec![]
            };
        }
        let mut tiers = Vec::new();
        if name.contains('.') {
            tiers.push(vec![name.into()]);
        }
        let mut enclosing = self.ids.get(owner).map(|(_, ty)| *ty);
        for _ in 0..4 {
            let Some(ty) = enclosing else {
                break;
            };
            tiers.push(vec![format!("{}.{}", ty.qualified, name)]);
            enclosing = ty
                .outer
                .as_ref()
                .and_then(|id| self.ids.get(id))
                .map(|(_, ty)| *ty);
        }
        tiers.push(vec![if module.package_name.is_empty() {
            name.into()
        } else {
            format!("{}.{}", module.package_name, name)
        }]);
        let wildcard: Vec<_> = module
            .imports
            .iter()
            .filter(|import| import.wildcard && import.member.is_none() && !import.module)
            .take(32)
            .map(|import| format!("{}.{}", import.name, name))
            .collect();
        if !wildcard.is_empty() {
            tiers.push(wildcard);
        }
        tiers.push(vec![format!("java.lang.{name}")]);
        tiers
    }
    fn receiver_candidates(
        &self,
        module: &Module,
        owner: &str,
        receiver: &Receiver,
        member: &str,
    ) -> Vec<Vec<String>> {
        let Some((_, current)) = self.ids.get(owner) else {
            return vec![];
        };
        match receiver {
            Receiver::ImplicitThis | Receiver::This => {
                if self.has_method(current, member, &mut BTreeSet::new(), 0) {
                    return vec![];
                }
                let mut groups = Vec::new();
                for parent in &current.supers {
                    if self.ty(module, owner, parent).is_none() {
                        groups.extend(self.candidates(module, owner, parent));
                    }
                }
                if groups.is_empty() && matches!(receiver, Receiver::ImplicitThis) {
                    let imported: Vec<_> = module
                        .imports
                        .iter()
                        .filter(|import| {
                            import
                                .member
                                .as_deref()
                                .is_some_and(|name| name == member || name == "*")
                        })
                        .take(32)
                        .map(|import| import.name.clone())
                        .collect();
                    if !imported.is_empty() {
                        groups.push(imported);
                    }
                }
                groups
            }
            Receiver::Super => current
                .superclass
                .as_ref()
                .filter(|name| self.ty(module, owner, name).is_none())
                .map(|name| self.candidates(module, owner, name))
                .unwrap_or_default(),
            Receiver::Typed(name) => {
                if self.ty(module, owner, name).is_some() {
                    vec![]
                } else {
                    self.candidates(module, owner, name)
                }
            }
            Receiver::Name(name) | Receiver::ThisField(name) => {
                if let Some(field) = self.field(current, name, &mut BTreeSet::new(), 0) {
                    if self.field_type(field).is_some() {
                        return vec![];
                    }
                    let Some(ty) = &field.ty else {
                        return vec![];
                    };
                    let Some((declared, _)) = self.ids.get(&field.owner) else {
                        return vec![];
                    };
                    return self.candidates(declared, &field.owner, ty);
                }
                if matches!(receiver, Receiver::ThisField(_))
                    || self.ty(module, owner, name).is_some()
                {
                    vec![]
                } else {
                    self.candidates(module, owner, name)
                }
            }
            Receiver::Unknown => vec![],
        }
    }
    fn receiver_is_static(&self, module: &Module, owner: &str, receiver: &Receiver) -> bool {
        let Some((_, current)) = self.ids.get(owner) else {
            return false;
        };
        match receiver {
            Receiver::Name(name) => self.field(current, name, &mut BTreeSet::new(), 0).is_none(),
            // Without unresolved superclass candidates, the only deferred implicit
            // receiver is a static import. Explicit this/super remain instance receivers.
            Receiver::ImplicitThis => current
                .supers
                .iter()
                .all(|parent| self.ty(module, owner, parent).is_some()),
            _ => false,
        }
    }
    fn defer(&self, engine: &mut Engine<'_>, module: &Module, relation: &Relation) -> bool {
        let (type_candidates, member) = match &relation.target {
            Reference::Type(name) => (self.candidates(module, &relation.owner, name), None),
            Reference::Method {
                receiver,
                name,
                arity,
                constructor,
            } => (
                self.receiver_candidates(module, &relation.owner, receiver, name),
                Some(super::jvm::MemberTarget {
                    name: if *constructor {
                        "<init>".into()
                    } else {
                        name.clone()
                    },
                    arity: *arity,
                    kind: super::jvm::MemberKind::Callable,
                    static_only: !*constructor
                        && arity.is_some()
                        && self.receiver_is_static(module, &relation.owner, receiver),
                }),
            ),
            Reference::Field { receiver, name } => (
                self.receiver_candidates(module, &relation.owner, receiver, name),
                Some(super::jvm::MemberTarget {
                    name: name.clone(),
                    arity: None,
                    kind: super::jvm::MemberKind::Field,
                    static_only: self.receiver_is_static(module, &relation.owner, receiver),
                }),
            ),
        };
        if type_candidates.is_empty() {
            return false;
        }
        super::jvm::enqueue(
            engine,
            super::jvm::PendingRelation {
                from: relation.from.clone(),
                path: module.path.clone(),
                package_id: module.package.id.clone(),
                type_candidates,
                member,
                kind: relation.kind,
                span: relation.span.range(),
            },
        );
        true
    }
    fn field_type(&self, field: &Field) -> Option<&'a TypeInfo> {
        let (module, _) = self.ids.get(&field.owner)?;
        self.ty(module, &field.owner, field.ty.as_deref()?)
    }
    fn has_method(
        &self,
        ty: &TypeInfo,
        name: &str,
        visited: &mut BTreeSet<String>,
        depth: usize,
    ) -> bool {
        if depth > 32 || !visited.insert(ty.id.clone()) {
            return false;
        }
        if ty.methods.contains_key(name) {
            return true;
        }
        let Some((module, _)) = self.ids.get(&ty.id) else {
            return false;
        };
        ty.supers
            .iter()
            .filter_map(|parent| self.ty(module, &ty.id, parent))
            .any(|parent| self.has_method(parent, name, visited, depth + 1))
    }
}
