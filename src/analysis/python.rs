//! Python CST declarations and conservative, scope-aware syntax relationships.
use super::{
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
use tree_sitter::Node;

#[derive(Clone)]
enum Binding {
    Declaration(String),
    Instance {
        path: Vec<String>,
        scope: usize,
    },
    InstanceId(String),
    Import {
        module: String,
        member: Option<String>,
        unaliased: bool,
    },
    Shadow,
}
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    class: bool,
    function: bool,
    owner: String,
    bindings: BTreeMap<String, Option<Binding>>,
}
struct Symbol {
    kind: &'static str,
    members: Option<usize>,
}
struct Relation {
    from: String,
    target: Vec<String>,
    scope: usize,
    kind: &'static str,
    span: Range<usize>,
}
struct Import {
    module: String,
    member: Option<String>,
    span: Range<usize>,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    scopes: Vec<Scope>,
    symbols: BTreeMap<String, Symbol>,
    imports: Vec<Import>,
    relations: Vec<Relation>,
    pending_bytes: usize,
    metadata_bytes: usize,
    limited: bool,
}
impl Module {
    fn bind(&mut self, scope: usize, name: &str, binding: Binding, budget: usize) {
        if name.is_empty() || name.len() > 1024 {
            return;
        }
        let bytes = name.len()
            + 128
            + match &binding {
                Binding::Declaration(id) | Binding::InstanceId(id) => id.len(),
                Binding::Instance { path, .. } => path.iter().map(String::len).sum(),
                Binding::Import { module, member, .. } => {
                    module.len() + member.as_ref().map_or(0, String::len)
                }
                Binding::Shadow => 0,
            };
        if self.metadata_bytes.saturating_add(bytes) > budget {
            self.limited = true;
            return;
        }
        self.metadata_bytes += bytes;
        use std::collections::btree_map::Entry;
        match self.scopes[scope].bindings.entry(name.into()) {
            Entry::Vacant(entry) => {
                entry.insert(Some(binding));
            }
            Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    fn scope(&mut self, parent: usize, owner: String, class: bool, function: bool) -> usize {
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
            class,
            function,
            owner,
            bindings: BTreeMap::new(),
        });
        id
    }
}
fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
fn expression(file: &SourceFile, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" | "dotted_name" => {
            let value = text(file, node);
            (value.len() <= 2048).then(|| value.split('.').map(str::to_owned).collect())
        }
        "attribute" => {
            let mut result = expression(file, node.child_by_field_name("object")?)?;
            result.push(text(file, node.child_by_field_name("attribute")?).into());
            Some(result)
        }
        "type" | "parenthesized_expression" | "generic_type" | "subscript" => expression(
            file,
            node.child_by_field_name("value")
                .or_else(|| node.named_child(0))?,
        ),
        _ => None,
    }
}
fn identifier_names(file: &SourceFile, node: Node<'_>) -> Vec<String> {
    if node.kind() == "identifier" {
        return vec![text(file, node).into()];
    }
    if matches!(
        node.kind(),
        "tuple_pattern"
            | "list_pattern"
            | "pattern_list"
            | "list_splat_pattern"
            | "dictionary_splat_pattern"
            | "tuple"
            | "list"
    ) {
        return children(node)
            .into_iter()
            .flat_map(|n| identifier_names(file, n))
            .collect();
    }
    Vec::new()
}
fn docstring(file: &SourceFile, node: Node<'_>) -> String {
    node.child_by_field_name("body")
        .and_then(|n| n.named_child(0))
        .filter(|n| n.kind() == "expression_statement")
        .and_then(|n| n.named_child(0))
        .filter(|n| n.kind() == "string")
        .map(|n| clip_text(text(file, n).trim_matches(['\'', '"']).trim(), 4096))
        .unwrap_or_default()
}

struct Extract<'a, 'b> {
    engine: &'a mut Engine<'b>,
    file: &'a SourceFile,
    module: &'a mut Module,
    max_pending: usize,
    max_pending_bytes: usize,
    max_metadata: usize,
}
impl Extract<'_, '_> {
    fn relation(
        &mut self,
        from: &str,
        target: Vec<String>,
        scope: usize,
        kind: &'static str,
        span: Range<usize>,
    ) {
        if self.engine.is_batch_context(&self.file.path)
            || target.is_empty()
            || !self.engine.accepts_relation_at(
                from,
                kind,
                &self.file.path,
                &self.file.range(span.clone()),
            )
        {
            return;
        }
        let bytes = from.len() + target.iter().map(String::len).sum::<usize>() + 128;
        if self.module.relations.len() >= self.max_pending
            || self.module.pending_bytes.saturating_add(bytes) > self.max_pending_bytes
        {
            self.module.limited = true;
            return;
        }
        self.module.pending_bytes += bytes;
        self.module.relations.push(Relation {
            from: from.into(),
            target,
            scope,
            kind,
            span,
        });
    }
    fn types(&mut self, node: Node<'_>, scope: usize, from: &str) {
        if matches!(node.kind(), "string" | "comment") {
            return;
        }
        if let Some(name) = expression(self.file, node)
            && matches!(node.kind(), "identifier" | "attribute" | "dotted_name")
        {
            self.relation(from, name, scope, "uses-type", node.byte_range());
            return;
        }
        for child in children(node) {
            self.types(child, scope, from);
        }
    }
    fn declaration(
        &mut self,
        node: Node<'_>,
        scope: usize,
        from: &str,
        kind: &'static str,
        name: &str,
    ) -> Option<String> {
        let owner = &self.module.scopes[scope].owner;
        let qualified = if owner.is_empty() {
            name.into()
        } else {
            format!("{owner}.{name}")
        };
        let repeated = self.module.scopes[scope].bindings.contains_key(name);
        let ordinal = if repeated {
            format!("#{}", self.module.symbols.len())
        } else {
            String::new()
        };
        let id = stable_id(
            "python-symbol",
            &format!(
                "{}\0{}\0{qualified}\0{kind}{ordinal}",
                self.module.package.id, self.file.path
            ),
        );
        let signature_end = node
            .child_by_field_name("body")
            .map_or(node.end_byte(), |body| body.start_byte());
        if self
            .engine
            .add_node(GraphNode {
                id: id.clone(),
                name: name.into(),
                qualified_name: qualified,
                kind: kind.into(),
                parent_id: Some(from.into()),
                package_id: self.module.package.id.clone(),
                source: Some(self.engine.anchor(
                    self.file,
                    &self.module.package,
                    name,
                    kind,
                    node.byte_range(),
                )),
                visibility: if name.starts_with('_') {
                    "private"
                } else {
                    "public"
                }
                .into(),
                signature: clip_text(
                    self.file
                        .text
                        .get(node.start_byte()..signature_end)
                        .unwrap_or("")
                        .trim_end(),
                    2048,
                ),
                documentation: docstring(self.file, node),
                entry_point: name == "main" && kind == "function",
                ..Default::default()
            })
            .is_none()
        {
            self.module.limited = true;
            return None;
        }
        self.module.symbols.insert(
            id.clone(),
            Symbol {
                kind,
                members: None,
            },
        );
        self.module.bind(
            scope,
            name,
            Binding::Declaration(id.clone()),
            self.max_metadata,
        );
        Some(id)
    }
    fn parameters(
        &mut self,
        params: Node<'_>,
        scope: usize,
        annotation_scope: usize,
        from: &str,
        instance: Option<&str>,
    ) {
        let mut first = true;
        for param in children(params) {
            if matches!(param.kind(), "positional_separator" | "keyword_separator") {
                continue;
            }
            let name = if param.kind() == "identifier" {
                Some(param)
            } else {
                param.child_by_field_name("name").or_else(|| {
                    children(param)
                        .into_iter()
                        .find(|n| n.kind() == "identifier")
                })
            };
            if let Some(name) = name {
                let ty = param.child_by_field_name("type");
                let binding = if first && instance.is_some() {
                    Binding::InstanceId(instance.unwrap().into())
                } else if let Some(path) = ty.and_then(|n| expression(self.file, n)) {
                    Binding::Instance {
                        path,
                        scope: annotation_scope,
                    }
                } else {
                    Binding::Shadow
                };
                self.module
                    .bind(scope, text(self.file, name), binding, self.max_metadata);
                if let Some(ty) = ty {
                    self.types(ty, annotation_scope, from);
                }
            } else {
                for name in identifier_names(self.file, param) {
                    self.module
                        .bind(scope, &name, Binding::Shadow, self.max_metadata);
                }
            }
            if let Some(value) = param.child_by_field_name("value") {
                self.visit(value, annotation_scope, from);
            }
            first = false;
        }
    }
    fn imports(&mut self, node: Node<'_>, scope: usize) {
        let from = node.kind() == "import_from_statement";
        let base = node
            .child_by_field_name("module_name")
            .map(|n| {
                text(self.file, n)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
            })
            .unwrap_or_default();
        let mut cursor = node.walk();
        for item in node.children_by_field_name("name", &mut cursor) {
            let original = item.child_by_field_name("name").unwrap_or(item);
            let name = text(self.file, original).trim().to_owned();
            if name.len() > 2048 {
                self.module.limited = true;
                continue;
            }
            let alias = item
                .child_by_field_name("alias")
                .map(|n| text(self.file, n).to_owned());
            let unaliased = !from && alias.is_none();
            let (binding_name, module, member) = if from {
                (
                    alias.unwrap_or_else(|| name.clone()),
                    base.clone(),
                    Some(name.clone()),
                )
            } else if let Some(alias) = alias {
                (alias, name.clone(), None)
            } else {
                let first = name.split('.').next().unwrap_or("").to_owned();
                (first, name.clone(), None)
            };
            self.module.bind(
                scope,
                &binding_name,
                Binding::Import {
                    module,
                    member,
                    unaliased,
                },
                self.max_metadata,
            );
            if self.module.imports.len() < 1024
                && self.module.metadata_bytes + name.len() + base.len() + 64 <= self.max_metadata
            {
                self.module.metadata_bytes += name.len() + base.len() + 64;
                self.module.imports.push(Import {
                    module: if from { base.clone() } else { name.clone() },
                    member: from.then_some(name),
                    span: item.byte_range(),
                });
            } else {
                self.module.limited = true;
            }
        }
    }
    fn visit(&mut self, node: Node<'_>, scope: usize, from: &str) {
        match node.kind() {
            "class_definition" => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                let name = text(self.file, name).to_owned();
                let Some(id) = self.declaration(node, scope, from, "class", &name) else {
                    return;
                };
                if let Some(bases) = node.child_by_field_name("superclasses") {
                    for base in children(bases) {
                        if let Some(target) = expression(self.file, base) {
                            self.relation(&id, target, scope, "extends", base.byte_range());
                        }
                    }
                }
                let qualified = if self.module.scopes[scope].owner.is_empty() {
                    name
                } else {
                    format!("{}.{}", self.module.scopes[scope].owner, name)
                };
                let inner = self.module.scope(scope, qualified, true, false);
                self.module.symbols.get_mut(&id).unwrap().members = Some(inner);
                self.type_parameters(node, inner);
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body, inner, &id);
                }
                return;
            }
            "function_definition" => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                let name = text(self.file, name).to_owned();
                let method = self.module.scopes[scope].class;
                let kind = if method { "method" } else { "function" };
                let Some(id) = self.declaration(node, scope, from, kind, &name) else {
                    return;
                };
                let qualified = if self.module.scopes[scope].owner.is_empty() {
                    name
                } else {
                    format!("{}.{}", self.module.scopes[scope].owner, name)
                };
                let inner = self.module.scope(scope, qualified, false, true);
                self.type_parameters(node, inner);
                let annotation_scope = self.module.scope(scope, String::new(), false, false);
                self.type_parameters(node, annotation_scope);
                let is_static = node
                    .parent()
                    .filter(|n| n.kind() == "decorated_definition")
                    .is_some_and(|parent| {
                        children(parent).iter().any(|n| {
                            n.kind() == "decorator" && text(self.file, *n).trim() == "@staticmethod"
                        })
                    });
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.parameters(
                        params,
                        inner,
                        annotation_scope,
                        &id,
                        (method && !is_static).then_some(from),
                    );
                }
                if let Some(ty) = node.child_by_field_name("return_type") {
                    self.types(ty, annotation_scope, &id);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body, inner, &id);
                }
                return;
            }
            "lambda" => {
                let inner = self.module.scope(scope, String::new(), false, true);
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.parameters(params, inner, scope, from, None);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body, inner, from);
                }
                return;
            }
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => {
                let inner = self.module.scope(scope, String::new(), false, true);
                for part in children(node) {
                    if part.kind() == "for_in_clause"
                        && let Some(left) = part.child_by_field_name("left")
                    {
                        for name in identifier_names(self.file, left) {
                            self.module
                                .bind(inner, &name, Binding::Shadow, self.max_metadata);
                        }
                    }
                }
                for child in children(node) {
                    self.visit(child, inner, from);
                }
                return;
            }
            "import_statement" | "import_from_statement" => {
                self.imports(node, scope);
                return;
            }
            "assignment" | "augmented_assignment" => {
                if let Some(left) = node.child_by_field_name("left") {
                    let ty = node.child_by_field_name("type");
                    let target_type = ty.and_then(|n| expression(self.file, n)).or_else(|| {
                        node.child_by_field_name("right")
                            .filter(|n| n.kind() == "call")
                            .and_then(|n| n.child_by_field_name("function"))
                            .and_then(|n| expression(self.file, n))
                    });
                    for name in identifier_names(self.file, left) {
                        let binding = target_type
                            .clone()
                            .map_or(Binding::Shadow, |path| Binding::Instance { path, scope });
                        self.module.bind(scope, &name, binding, self.max_metadata);
                    }
                    if let Some(ty) = ty {
                        self.types(ty, scope, from);
                    }
                }
            }
            "for_statement" | "for_in_clause" => {
                if let Some(left) = node.child_by_field_name("left") {
                    for name in identifier_names(self.file, left) {
                        self.module
                            .bind(scope, &name, Binding::Shadow, self.max_metadata);
                    }
                }
            }
            "named_expression" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.module.bind(
                        scope,
                        text(self.file, name),
                        Binding::Shadow,
                        self.max_metadata,
                    );
                }
            }
            "global_statement" | "nonlocal_statement" => {
                // A declaration changes Python's binding rules. Block that name rather than guess.
                for child in children(node) {
                    if child.kind() == "identifier" {
                        self.module.bind(
                            scope,
                            text(self.file, child),
                            Binding::Shadow,
                            self.max_metadata,
                        );
                    }
                }
            }
            "call" => {
                if let Some(target) = node
                    .child_by_field_name("function")
                    .and_then(|n| expression(self.file, n))
                {
                    self.relation(from, target, scope, "calls", node.byte_range());
                }
            }
            "type_alias_statement" => {
                if let Some(left) = node
                    .child_by_field_name("left")
                    .and_then(|n| expression(self.file, n))
                    && left.len() == 1
                {
                    let _ = self.declaration(node, scope, from, "type", &left[0]);
                }
                if let Some(right) = node.child_by_field_name("right") {
                    self.types(right, scope, from);
                }
                return;
            }
            "string" | "comment" => {
                return;
            }
            _ => {}
        }
        for child in children(node) {
            self.visit(child, scope, from);
        }
    }
    fn type_parameters(&mut self, node: Node<'_>, scope: usize) {
        if let Some(params) = node.child_by_field_name("type_parameters") {
            for part in children(params) {
                let name = part.named_child(0).unwrap_or(part);
                if let Some(path) = expression(self.file, name)
                    && path.len() == 1
                {
                    self.module
                        .bind(scope, &path[0], Binding::Shadow, self.max_metadata);
                }
            }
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
        .filter(|p| crate::language::is_python_path(p))
        .cloned()
        .collect();
    let mut result = ScriptAnalysis::default();
    if paths.is_empty() {
        return Ok(result);
    }
    paths.sort_by_key(|p| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(p))),
            p.clone(),
        )
    });
    let catalog = Catalog::build(engine, "python");
    let mut modules = BTreeMap::new();
    let mut pending = 0usize;
    let mut pending_bytes = 0usize;
    let mut metadata = 0usize;
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id("python-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                entry_point: path.ends_with("__main__.py"),
                summary: "Python CST declarations; scope-aware syntax candidates".into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let tree = match parse_tree(&file.text, tree_sitter_python::LANGUAGE.into(), "Python") {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("python-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let mut module = Module {
            path: path.clone(),
            id: id.clone(),
            package,
            scopes: vec![Scope::default()],
            symbols: BTreeMap::new(),
            imports: vec![],
            relations: vec![],
            pending_bytes: 0,
            metadata_bytes: 0,
            limited: false,
        };
        let max_pending = engine.input.config.max_edges.saturating_sub(pending);
        let max_pending_bytes = engine
            .input
            .config
            .max_edge_bytes
            .saturating_sub(pending_bytes);
        let max_metadata = engine.input.config.max_node_bytes.saturating_sub(metadata);
        Extract {
            engine,
            file: &file,
            module: &mut module,
            max_pending,
            max_pending_bytes,
            max_metadata,
        }
        .visit(tree.root_node(), 0, &id);
        pending += module.relations.len();
        pending_bytes += module.pending_bytes;
        metadata += module.metadata_bytes;
        if module.limited {
            engine.graph.coverage.truncated = true;
            engine.limitation("python-work-limit: declaration, binding or pending relationship window exceeded; affected sources are not marked analyzed");
        } else {
            engine.analyzed.insert(path.clone());
        }
        modules.insert(path, module);
    }
    let resolver = Resolver {
        modules: &modules,
        known: modules.keys().cloned().collect(),
    };
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = engine.files[&module.path].clone();
        for import in &module.imports {
            if let Some(to) = resolver
                .import(module, &import.module, import.member.as_deref(), 0)
                .and_then(|target| target.id(&resolver))
            {
                add_relation(
                    engine,
                    &file,
                    &module.package,
                    &module.id,
                    &to,
                    "imports",
                    import.span.clone(),
                    "Supplied Python import declaration; syntax candidate",
                );
            }
        }
        for relation in &module.relations {
            if let Some(target) = resolver.resolve(module, relation.scope, &relation.target, 0) {
                let callable = target
                    .symbol(&resolver)
                    .is_some_and(|symbol| matches!(symbol.kind, "function" | "method" | "class"));
                if relation.kind != "calls" || callable {
                    if let Some(to) = target.id(&resolver) {
                        add_relation(
                            engine,
                            &file,
                            &module.package,
                            &relation.from,
                            &to,
                            relation.kind,
                            relation.span.clone(),
                            "Python CST syntax candidate; dynamic dispatch and runtime imports are not evaluated",
                        );
                    }
                }
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation("python-syntax-only: runtime imports/sys.path changes, star imports, decorators, monkey patching, metaclasses, dynamic receivers and inherited dispatch are not evaluated; ambiguous or shadowed names remain unresolved");
    if let Some(focus) = focus {
        result.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|n| n.source.as_ref().is_some_and(|s| focus.contains(&s.path)))
                .map(|n| n.id.clone()),
        );
        result.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|e| e.source.as_ref().is_some_and(|s| focus.contains(&s.path)))
                .map(|e| e.id.clone()),
        );
    }
    Ok(result)
}
#[derive(Clone)]
enum Resolved {
    Symbol { path: String, id: String },
    Module(String),
}
impl Resolved {
    fn symbol<'a>(&self, resolver: &'a Resolver<'_>) -> Option<&'a Symbol> {
        match self {
            Self::Symbol { path, id } => resolver.modules.get(path)?.symbols.get(id),
            _ => None,
        }
    }
    fn id(&self, resolver: &Resolver<'_>) -> Option<String> {
        match self {
            Self::Symbol { id, .. } => Some(id.clone()),
            Self::Module(path) => Some(resolver.modules.get(path)?.id.clone()),
        }
    }
}
struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    known: BTreeSet<String>,
}
impl Resolver<'_> {
    fn import(
        &self,
        module: &Module,
        specifier: &str,
        member: Option<&str>,
        depth: usize,
    ) -> Option<Resolved> {
        if depth > 12 {
            return None;
        }
        if let Some(path) = module_path(
            &module.path,
            specifier,
            &self.known,
            Some(&module.package.manifest_path),
        ) {
            if let Some(member) = member {
                let other = self.modules.get(&path)?;
                if let Some(target) = self.resolve(
                    other,
                    0,
                    &member.split('.').map(str::to_owned).collect::<Vec<_>>(),
                    depth + 1,
                ) {
                    return Some(target);
                }
            } else {
                return Some(Resolved::Module(path));
            }
        }
        let member = member?;
        let specifier = if specifier.ends_with('.') {
            format!("{specifier}{member}")
        } else if specifier.is_empty() {
            member.into()
        } else {
            format!("{specifier}.{member}")
        };
        module_path(
            &module.path,
            &specifier,
            &self.known,
            Some(&module.package.manifest_path),
        )
        .map(Resolved::Module)
    }
    fn resolve(
        &self,
        module: &Module,
        scope: usize,
        path: &[String],
        depth: usize,
    ) -> Option<Resolved> {
        if path.is_empty() || depth > 12 {
            return None;
        }
        let mut current = scope;
        let binding = loop {
            if let Some(value) = module.scopes[current].bindings.get(&path[0]) {
                break value.as_ref()?;
            }
            let mut parent = module.scopes[current].parent?;
            if module.scopes[current].function && module.scopes[parent].class {
                parent = module.scopes[parent].parent?;
            }
            current = parent;
        };
        let mut consumed = 1;
        let mut result = match binding {
            Binding::InstanceId(_) if path.len() == 1 => return None,
            Binding::Declaration(id) | Binding::InstanceId(id) => Resolved::Symbol {
                path: module.path.clone(),
                id: id.clone(),
            },
            Binding::Shadow => return None,
            Binding::Instance { path: ty, scope } => {
                if path.len() < 2 {
                    return None;
                }
                let result = self.resolve(module, *scope, ty, depth + 1)?;
                if result.symbol(self)?.kind != "class" {
                    return None;
                }
                result
            }
            Binding::Import {
                module: specifier,
                member,
                unaliased,
            } => {
                if *unaliased {
                    let prefix: Vec<_> = specifier.split('.').collect();
                    if path.len() < prefix.len()
                        || !path
                            .iter()
                            .zip(&prefix)
                            .all(|(actual, expected)| actual == expected)
                    {
                        return None;
                    }
                    consumed = prefix.len();
                }
                self.import(module, specifier, member.as_deref(), depth + 1)?
            }
        };
        for member in &path[consumed..] {
            result = match &result {
                Resolved::Symbol {
                    path: other_path,
                    id,
                } => {
                    let other = self.modules.get(other_path)?;
                    let symbol = other.symbols.get(id)?;
                    let scope = symbol.members?;
                    if !other.scopes[scope].bindings.contains_key(member) {
                        return None;
                    }
                    self.resolve(other, scope, &[member.clone()], depth + 1)?
                }
                Resolved::Module(other_path) => {
                    let other = self.modules.get(other_path)?;
                    if let Some(target) = self.resolve(other, 0, &[member.clone()], depth + 1) {
                        target
                    } else {
                        let base = other_path
                            .strip_suffix("/__init__.py")
                            .or_else(|| other_path.strip_suffix("/__init__.pyi"))?;
                        let exact = format!("{base}/{member}");
                        select_module(&exact, &self.known).map(Resolved::Module)?
                    }
                }
            };
        }
        Some(result)
    }
}
fn select_module(stem: &str, known: &BTreeSet<String>) -> Option<String> {
    let primary = [format!("{stem}.py"), format!("{stem}/__init__.py")];
    let matches: Vec<_> = primary.into_iter().filter(|p| known.contains(p)).collect();
    if matches.len() == 1 {
        return matches.into_iter().next();
    }
    if !matches.is_empty() {
        return None;
    }
    let stubs = [format!("{stem}.pyi"), format!("{stem}/__init__.pyi")];
    let matches: Vec<_> = stubs.into_iter().filter(|p| known.contains(p)).collect();
    (matches.len() == 1).then(|| matches[0].clone())
}
fn module_path(
    importer: &str,
    specifier: &str,
    known: &BTreeSet<String>,
    manifest: Option<&str>,
) -> Option<String> {
    if specifier.is_empty() || specifier.len() > 2048 {
        return None;
    }
    let dots = specifier.bytes().take_while(|b| *b == b'.').count();
    let rest = specifier[dots..].replace('.', "/");
    let mut candidates = BTreeSet::new();
    if dots > 0 {
        let directory = importer.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut parts: Vec<_> = directory.split('/').filter(|s| !s.is_empty()).collect();
        if dots > parts.len() + 1 {
            return None;
        }
        for _ in 1..dots {
            parts.pop();
        }
        let base = parts.join("/");
        let stem = if rest.is_empty() {
            base
        } else if base.is_empty() {
            rest
        } else {
            format!("{base}/{rest}")
        };
        if let Some(path) = select_module(&stem, known) {
            candidates.insert(path);
        }
    } else {
        let mut roots = BTreeSet::from([String::new(), "src".into()]);
        if let Some(manifest) = manifest {
            let root = manifest.rsplit_once('/').map_or("", |(dir, _)| dir);
            if !root.is_empty() {
                roots.insert(root.into());
                roots.insert(format!("{root}/src"));
            }
        }
        if let Some((root, _)) = importer.split_once("/src/") {
            roots.insert(format!("{root}/src"));
        }
        for root in roots {
            let stem = if root.is_empty() {
                rest.clone()
            } else {
                format!("{root}/{rest}")
            };
            if let Some(path) = select_module(&stem, known) {
                candidates.insert(path);
            }
        }
    }
    (candidates.len() == 1).then(|| candidates.into_iter().next().unwrap())
}
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(text, tree_sitter_python::LANGUAGE.into(), "Python") else {
        return vec![];
    };
    let input = InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    };
    let file = SourceFile::new(path.into(), &input);
    let mut found = BTreeSet::new();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if matches!(node.kind(), "import_statement" | "import_from_statement") {
            let from = node.kind() == "import_from_statement";
            let base = node
                .child_by_field_name("module_name")
                .map(|n| {
                    self::text(&file, n)
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect::<String>()
                })
                .unwrap_or_default();
            let mut cursor = node.walk();
            for item in node.children_by_field_name("name", &mut cursor) {
                let name = self::text(&file, item.child_by_field_name("name").unwrap_or(item));
                let specifier = if from { base.as_str() } else { name };
                if let Some(target) = module_path(path, specifier, known, None) {
                    found.insert(target);
                }
                if from {
                    let combined = if base.ends_with('.') {
                        format!("{base}{name}")
                    } else {
                        format!("{base}.{name}")
                    };
                    if let Some(target) = module_path(path, &combined, known, None) {
                        found.insert(target);
                    }
                }
                if found.len() >= 128 {
                    break;
                }
            }
        }
        if found.len() >= 128 {
            break;
        }
        pending.extend(children(node));
    }
    found.remove(path);
    found.into_iter().collect()
}
