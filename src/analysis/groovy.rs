//! Bounded Groovy CST analysis. The parser never executes scripts or Gradle tasks.
mod extract;
mod parse;
use super::{
    Engine, Focus, clip_text, java::Catalog, package_node_id, script::ScriptAnalysis,
    source::SourceFile,
};
use crate::model::*;
pub(crate) use parse::dependency_paths;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Clone)]
struct Import {
    name: String,
    alias: Option<String>,
    member: Option<String>,
    wildcard: bool,
    range: Range<usize>,
}
#[derive(Clone)]
struct Method {
    id: String,
    name: String,
    minimum: usize,
    maximum: Option<usize>,
    is_static: bool,
    constructor: bool,
}
#[derive(Clone)]
struct Property {
    id: String,
    ty: Option<String>,
    is_static: bool,
}
struct TypeInfo {
    id: String,
    name: String,
    qualified: String,
    supers: Vec<String>,
    methods: BTreeMap<String, Vec<Method>>,
    properties: BTreeMap<String, Property>,
}
#[derive(Clone)]
enum Receiver {
    Current,
    This,
    ThisField(String),
    Super,
    Typed(String),
    Name(String),
    Script,
    Unknown,
}
enum Target {
    Type(String),
    Call {
        receiver: Receiver,
        name: String,
        arity: Option<usize>,
        constructor: bool,
    },
    Property {
        receiver: Receiver,
        name: String,
    },
}
struct Relation {
    from: String,
    owner: Option<String>,
    target: Target,
    kind: &'static str,
    range: Range<usize>,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    package_name: String,
    types: BTreeMap<String, TypeInfo>,
    functions: BTreeMap<String, Vec<Method>>,
    imports: Vec<Import>,
    relations: Vec<Relation>,
    limited: bool,
    structure_limited: bool,
    pending_bytes: usize,
}
impl Module {
    fn new(path: String, id: String, package: PackageIdentity) -> Self {
        Self {
            path,
            id,
            package,
            package_name: String::new(),
            types: BTreeMap::new(),
            functions: BTreeMap::new(),
            imports: Vec::new(),
            relations: Vec::new(),
            limited: false,
            structure_limited: false,
            pending_bytes: 0,
        }
    }
}
pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut result = ScriptAnalysis::default();
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| crate::language::is_groovy_path(path))
        .cloned()
        .collect();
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
        let id = stable_id("groovy-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: "Groovy source; CST declarations and conservative syntax candidates"
                    .into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let tree = match parse::tree(&file.text) {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("groovy-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let mut module = Module::new(path.clone(), id, package);
        extract::extract(
            engine,
            &file,
            &tree,
            &mut module,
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
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = &engine.files[&module.path].clone();
        for import in &module.imports {
            let found = resolver.import_target(module, import);
            if let Some(to) = found {
                add_relation(
                    engine,
                    file,
                    module,
                    &module.id,
                    &to,
                    "imports",
                    import.range.clone(),
                    "Supplied Groovy import declaration; syntax candidate",
                );
            } else if !import.wildcard {
                let member = import
                    .member
                    .as_ref()
                    .map(|member| super::jvm::MemberTarget {
                        name: member.clone(),
                        arity: None,
                        static_only: true,
                        kind: super::jvm::MemberKind::Any,
                    });
                super::jvm::enqueue(
                    engine,
                    super::jvm::PendingRelation {
                        from: module.id.clone(),
                        path: module.path.clone(),
                        package_id: module.package.id.clone(),
                        type_candidates: vec![vec![import.name.clone()]],
                        member,
                        kind: "imports",
                        span: import.range.clone(),
                    },
                );
            }
        }
        for relation in &module.relations {
            if let Some(to) = resolver.resolve(module, relation) {
                add_relation(
                    engine,
                    file,
                    module,
                    &relation.from,
                    &to,
                    relation.kind,
                    relation.range.clone(),
                    "Groovy CST syntax candidate; compiler overload selection, metaprogramming and runtime dispatch are not resolved",
                );
            } else if let Some((groups, member)) = resolver.cross_language(module, relation) {
                super::jvm::enqueue(
                    engine,
                    super::jvm::PendingRelation {
                        from: relation.from.clone(),
                        path: module.path.clone(),
                        package_id: module.package.id.clone(),
                        type_candidates: groups,
                        member,
                        kind: relation.kind,
                        span: relation.range.clone(),
                    },
                );
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation("groovy-syntax-only: dynamic def receivers, quoted/interpolated method names, methodMissing/metaClass, closure delegation, AST transforms and runtime Gradle/Jenkins DSL execution are not resolved; only supplied declarations and uniquely attributable syntax candidates are linked");
    if let Some(focus) = focus {
        result.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|source| focus.contains(&source.path))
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
                        .is_some_and(|source| focus.contains(&source.path))
                })
                .map(|edge| edge.id.clone()),
        );
        if !engine.graph.nodes.iter().any(|node| {
            node.kind == "file"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| focus.contains(&source.path))
        }) {
            return Err("file-focus-limit: no selected Groovy source fits the graph budget".into());
        }
    }
    Ok(result)
}
#[allow(clippy::too_many_arguments)]
fn add_relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &Module,
    from: &str,
    to: &str,
    kind: &str,
    range: Range<usize>,
    evidence: &str,
) {
    let source_range = file.range(range.clone());
    if !engine.accepts_relation_at(from, kind, &file.path, &source_range) {
        return;
    }
    engine.add_edge(GraphEdge {
        from: from.into(),
        to: to.into(),
        kind: kind.into(),
        confidence: "candidate".into(),
        evidence: evidence.into(),
        source: Some(engine.relation_anchor(file, &module.package, from, kind, range)),
        ..Default::default()
    });
}
type Located<'a> = (&'a Module, &'a TypeInfo);
struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    types: BTreeMap<String, Vec<Located<'a>>>,
}
impl<'a> Resolver<'a> {
    fn new(modules: &'a BTreeMap<String, Module>) -> Self {
        let mut types: BTreeMap<String, Vec<Located<'a>>> = BTreeMap::new();
        for module in modules.values() {
            for ty in module.types.values() {
                types
                    .entry(ty.qualified.clone())
                    .or_default()
                    .push((module, ty));
            }
        }
        Self { modules, types }
    }
    fn unique_type(&self, module: &Module, names: &[String]) -> Option<Located<'a>> {
        let mut matches: Vec<_> = names
            .iter()
            .flat_map(|name| self.types.get(name).into_iter().flatten().copied())
            .collect();
        matches.sort_by(|a, b| a.1.id.cmp(&b.1.id));
        matches.dedup_by(|a, b| a.1.id == b.1.id);
        if matches.len() > 1 {
            let local: Vec<_> = matches
                .iter()
                .copied()
                .filter(|(other, _)| other.package.id == module.package.id)
                .collect();
            if local.len() == 1 {
                return local.into_iter().next();
            }
        }
        (matches.len() == 1).then(|| matches[0])
    }
    fn type_groups(&self, module: &Module, owner: Option<&str>, name: &str) -> Vec<Vec<String>> {
        let name = extract::type_name(name);
        if name.is_empty() {
            return vec![];
        }
        let imports: Vec<_> = module
            .imports
            .iter()
            .filter(|import| !import.wildcard && import.member.is_none())
            .filter(|import| {
                import
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| import.name.rsplit('.').next().unwrap_or(""))
                    == name
            })
            .map(|import| import.name.clone())
            .collect();
        if !imports.is_empty() {
            return vec![imports];
        }
        let mut groups = vec![];
        if name.contains('.') {
            groups.push(vec![name.clone()]);
        }
        if let Some(owner) = owner.and_then(|id| module.types.get(id)) {
            if owner.name == name {
                groups.push(vec![owner.qualified.clone()]);
            }
            groups.push(vec![format!("{}.{}", owner.qualified, name)]);
        }
        groups.push(vec![if module.package_name.is_empty() {
            name.clone()
        } else {
            format!("{}.{}", module.package_name, name)
        }]);
        let wildcards: Vec<_> = module
            .imports
            .iter()
            .filter(|import| {
                import.wildcard
                    && import.member.is_none()
                    && import.alias.as_deref() != Some("static")
            })
            .map(|import| format!("{}.{}", import.name, name))
            .collect();
        if !wildcards.is_empty() {
            groups.push(wildcards);
        }
        groups
    }
    fn type_named(&self, module: &Module, owner: Option<&str>, name: &str) -> Option<Located<'a>> {
        for group in self.type_groups(module, owner, name) {
            if let Some(found) = self.unique_type(module, &group) {
                return Some(found);
            }
            if group.iter().any(|name| self.types.contains_key(name)) {
                return None;
            }
        }
        None
    }
    fn owner_type(&self, module: &Module, owner: Option<&str>) -> Option<Located<'a>> {
        let current = self.modules.get(&module.path)?;
        Some((current, current.types.get(owner?)?))
    }
    fn receiver(
        &self,
        module: &Module,
        owner: Option<&str>,
        receiver: &Receiver,
    ) -> Option<(Located<'a>, bool)> {
        match receiver {
            Receiver::Current | Receiver::This => {
                self.owner_type(module, owner).map(|found| (found, false))
            }
            Receiver::ThisField(name) => {
                let (current, ty) = self.owner_type(module, owner)?;
                let property = ty.properties.get(name)?;
                property
                    .ty
                    .as_ref()
                    .and_then(|name| self.type_named(current, Some(&ty.id), name))
                    .map(|found| (found, false))
            }
            Receiver::Super => {
                let (current, ty) = self.owner_type(module, owner)?;
                if ty.supers.len() != 1 {
                    return None;
                }
                self.type_named(current, Some(&ty.id), &ty.supers[0])
                    .map(|found| (found, false))
            }
            Receiver::Typed(name) => self
                .type_named(module, owner, name)
                .map(|found| (found, false)),
            Receiver::Name(name) => {
                if let Some((current, ty)) = self.owner_type(module, owner)
                    && let Some(property) = ty.properties.get(name)
                {
                    return property
                        .ty
                        .as_ref()
                        .and_then(|name| self.type_named(current, Some(&ty.id), name))
                        .map(|found| (found, false));
                }
                self.type_named(module, owner, name)
                    .map(|found| (found, true))
            }
            Receiver::Script | Receiver::Unknown => None,
        }
    }
    fn method(
        &self,
        found: Located<'a>,
        name: &str,
        arity: Option<usize>,
        static_only: bool,
        constructor: bool,
    ) -> Option<String> {
        let mut queue = vec![found];
        let mut seen = BTreeSet::new();
        let mut count = 0;
        while !queue.is_empty() && count < 32 {
            let level = std::mem::take(&mut queue);
            let mut matches = Vec::new();
            for (module, ty) in level {
                if !seen.insert(ty.id.clone()) {
                    continue;
                }
                if count >= 32 {
                    return None;
                }
                count += 1;
                // A closure-valued property can override normal method lookup dynamically.
                if !constructor && ty.properties.contains_key(name) {
                    return None;
                }
                let lookup = if constructor { ty.name.as_str() } else { name };
                for method in ty.methods.get(lookup).into_iter().flatten() {
                    if method.constructor != constructor
                        || (!constructor && method.name != name)
                        || static_only && !method.is_static
                    {
                        continue;
                    }
                    if arity.is_none_or(|arity| {
                        arity >= method.minimum && method.maximum.is_none_or(|max| arity <= max)
                    }) {
                        matches.push(method.id.clone());
                        if matches.len() > 1 {
                            return None;
                        }
                    }
                }
                if !constructor {
                    for base in &ty.supers {
                        if let Some(parent) = self.type_named(module, Some(&ty.id), base) {
                            queue.push(parent);
                        }
                    }
                }
                if constructor
                    && !ty
                        .methods
                        .get(&ty.name)
                        .is_some_and(|methods| methods.iter().any(|method| method.constructor))
                {
                    matches.push(ty.id.clone());
                }
            }
            matches.sort();
            matches.dedup();
            if !matches.is_empty() {
                return (matches.len() == 1).then(|| matches.remove(0));
            }
        }
        None
    }
    fn has_member_name(&self, found: Located<'a>, name: &str) -> bool {
        let mut queue = vec![found];
        let mut seen = BTreeSet::new();
        while let Some((module, ty)) = queue.pop() {
            if !seen.insert(ty.id.clone()) {
                continue;
            }
            if seen.len() > 32 {
                // A bounded lookup cannot prove that an inherited member is absent.
                return true;
            }
            if ty.properties.contains_key(name)
                || ty
                    .methods
                    .get(name)
                    .is_some_and(|methods| methods.iter().any(|method| !method.constructor))
            {
                return true;
            }
            for base in &ty.supers {
                if let Some(parent) = self.type_named(module, Some(&ty.id), base) {
                    queue.push(parent);
                }
            }
        }
        false
    }
    fn import_target(&self, module: &Module, import: &Import) -> Option<String> {
        if import.wildcard {
            return None;
        }
        let found = self.unique_type(module, std::slice::from_ref(&import.name))?;
        if let Some(member) = &import.member {
            self.method(found, member, None, true, false).or_else(|| {
                found
                    .1
                    .properties
                    .get(member)
                    .filter(|property| property.is_static)
                    .map(|property| property.id.clone())
            })
        } else {
            Some(found.1.id.clone())
        }
    }
    fn static_imports(&self, module: &Module, name: &str, arity: Option<usize>) -> Vec<String> {
        let mut found = Vec::new();
        for import in &module.imports {
            let member = if let Some(member) = &import.member {
                if import.alias.as_deref().unwrap_or(member) != name {
                    continue;
                }
                member.as_str()
            } else if import.wildcard && import.alias.as_deref() == Some("static") {
                name
            } else {
                continue;
            };
            if let Some(ty) = self.unique_type(module, std::slice::from_ref(&import.name))
                && let Some(id) = self.method(ty, member, arity, true, false)
            {
                found.push(id);
            }
        }
        found.sort();
        found.dedup();
        found
    }
    fn resolve(&self, module: &Module, relation: &Relation) -> Option<String> {
        let owner = relation.owner.as_deref();
        match &relation.target {
            Target::Type(name) => self
                .type_named(module, owner, name)
                .map(|(_, ty)| ty.id.clone()),
            Target::Call {
                receiver,
                name,
                arity,
                constructor,
            } => {
                if matches!(receiver, Receiver::Script) {
                    let matches: Vec<_> = module
                        .functions
                        .get(name)
                        .into_iter()
                        .flatten()
                        .filter(|method| {
                            arity.is_none_or(|arity| {
                                arity >= method.minimum
                                    && method.maximum.is_none_or(|max| arity <= max)
                            })
                        })
                        .collect();
                    if module.functions.contains_key(name) {
                        return (matches.len() == 1).then(|| matches[0].id.clone());
                    }
                }
                if let Some((found, static_only)) = self.receiver(module, owner, receiver)
                    && let Some(id) = self.method(
                        found,
                        name,
                        *arity,
                        static_only && !constructor,
                        *constructor,
                    )
                {
                    return Some(id);
                }
                if matches!(receiver, Receiver::Current)
                    && self
                        .owner_type(module, owner)
                        .is_some_and(|found| self.has_member_name(found, name))
                {
                    return None;
                }
                if !constructor && matches!(receiver, Receiver::Script | Receiver::Current) {
                    let mut found = self.static_imports(module, name, *arity);
                    return (found.len() == 1).then(|| found.remove(0));
                }
                None
            }
            Target::Property { receiver, name } => {
                let (found, static_only) = self.receiver(module, owner, receiver)?;
                found
                    .1
                    .properties
                    .get(name)
                    .filter(|property| !static_only || property.is_static)
                    .map(|property| property.id.clone())
            }
        }
    }
    fn cross_language(
        &self,
        module: &Module,
        relation: &Relation,
    ) -> Option<(Vec<Vec<String>>, Option<super::jvm::MemberTarget>)> {
        let owner = relation.owner.as_deref();
        match &relation.target {
            Target::Type(name) => {
                let groups = self.type_groups(module, owner, name);
                // A known but ambiguous Groovy declaration must not become a different-language target.
                if groups
                    .iter()
                    .flatten()
                    .any(|name| self.types.contains_key(name))
                {
                    return None;
                }
                Some((groups, None))
            }
            Target::Call {
                receiver,
                name,
                arity,
                constructor,
            } => {
                if !matches!(receiver, Receiver::Current | Receiver::This)
                    && self.receiver(module, owner, receiver).is_some()
                {
                    // Keep the original language's static/instance and overload rejection.
                    return None;
                }
                let mut member_name = name.clone();
                let (groups, static_only) = match receiver {
                    Receiver::Typed(ty) => (self.type_groups(module, owner, ty), false),
                    Receiver::ThisField(name) => {
                        let (_, ty) = self.owner_type(module, owner)?;
                        let property = ty.properties.get(name)?;
                        (
                            self.type_groups(module, owner, property.ty.as_ref()?),
                            false,
                        )
                    }
                    Receiver::Name(ty) => {
                        if let Some((_, owner_type)) = self.owner_type(module, owner)
                            && let Some(property) = owner_type.properties.get(ty)
                        {
                            (
                                self.type_groups(module, owner, property.ty.as_ref()?),
                                false,
                            )
                        } else {
                            (self.type_groups(module, owner, ty), !constructor)
                        }
                    }
                    Receiver::Super => {
                        let (_, ty) = self.owner_type(module, owner)?;
                        if ty.supers.len() != 1 {
                            return None;
                        }
                        (self.type_groups(module, owner, &ty.supers[0]), false)
                    }
                    Receiver::Current | Receiver::This | Receiver::Script => {
                        if *constructor {
                            return None;
                        }
                        if let Some(found) = self.owner_type(module, owner) {
                            if self.has_member_name(found, name) {
                                return None;
                            }
                            if found.1.supers.len() == 1 {
                                let groups = self.type_groups(module, owner, &found.1.supers[0]);
                                return Some((
                                    groups,
                                    Some(super::jvm::MemberTarget {
                                        name: name.clone(),
                                        arity: *arity,
                                        static_only: false,
                                        kind: super::jvm::MemberKind::Callable,
                                    }),
                                ));
                            }
                            if !found.1.supers.is_empty() {
                                return None;
                            }
                        }
                        if matches!(receiver, Receiver::This) || module.functions.contains_key(name)
                        {
                            return None;
                        }
                        let imports: Vec<_> = module
                            .imports
                            .iter()
                            .filter(|import| {
                                import.member.as_ref().is_some_and(|member| {
                                    import.alias.as_deref().unwrap_or(member) == name
                                })
                            })
                            .collect();
                        if imports.len() != 1 {
                            return None;
                        }
                        member_name = imports[0].member.clone()?;
                        (vec![vec![imports[0].name.clone()]], true)
                    }
                    Receiver::Unknown => return None,
                };
                // Retain ambiguity rather than queuing a lower-priority foreign declaration.
                if groups
                    .iter()
                    .flatten()
                    .any(|name| self.types.contains_key(name))
                {
                    return None;
                }
                if *constructor {
                    member_name = "<init>".into();
                }
                Some((
                    groups,
                    Some(super::jvm::MemberTarget {
                        name: member_name,
                        arity: *arity,
                        static_only,
                        kind: super::jvm::MemberKind::Callable,
                    }),
                ))
            }
            Target::Property { .. } => None,
        }
    }
}
