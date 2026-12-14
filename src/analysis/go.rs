//! Go CST declarations and package/receiver aware syntax relationships.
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
    Type(Vec<String>, usize),
    TypeId(String),
    Shadow,
}
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    bindings: BTreeMap<String, Option<Binding>>,
}
struct Symbol {
    id: String,
    name: String,
    kind: &'static str,
    receiver: Option<String>,
    scope: usize,
}
struct Import {
    path: String,
    alias: Option<String>,
    span: Range<usize>,
}
struct Relation {
    from: String,
    target: Vec<String>,
    scope: usize,
    kind: &'static str,
    span: Range<usize>,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    name: String,
    directory: String,
    import_path: String,
    symbols: Vec<Symbol>,
    occurrences: BTreeMap<(usize, String, Option<String>), usize>,
    scopes: Vec<Scope>,
    imports: Vec<Import>,
    relations: Vec<Relation>,
    conditions: Vec<String>,
    pending_bytes: usize,
    metadata_bytes: usize,
    limited: bool,
}
impl Module {
    fn bind(&mut self, scope: usize, name: &str, binding: Binding, budget: usize) {
        if name == "_" || name.is_empty() {
            return;
        }
        let bytes = name.len()
            + 128
            + match &binding {
                Binding::Type(path, _) => path.iter().map(String::len).sum(),
                Binding::TypeId(id) => id.len(),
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
    fn scope(&mut self, parent: usize) -> usize {
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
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
fn field_nodes<'a>(node: Node<'a>, field: &str) -> Vec<Node<'a>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor).collect()
}
fn expression(file: &SourceFile, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" | "field_identifier" | "type_identifier" | "package_identifier" => {
            Some(vec![text(file, node).into()])
        }
        "selector_expression" => {
            let mut path = expression(file, node.child_by_field_name("operand")?)?;
            path.push(text(file, node.child_by_field_name("field")?).into());
            Some(path)
        }
        "qualified_type" => Some(vec![
            text(file, node.child_by_field_name("package")?).into(),
            text(file, node.child_by_field_name("name")?).into(),
        ]),
        "pointer_type"
        | "parenthesized_type"
        | "parenthesized_expression"
        | "generic_type"
        | "index_expression" => expression(
            file,
            node.child_by_field_name("type")
                .or_else(|| node.child_by_field_name("operand"))
                .or_else(|| node.named_child(0))?,
        ),
        _ => None,
    }
}
fn inferred_type(file: &SourceFile, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "composite_literal" => expression(file, node.child_by_field_name("type")?),
        "unary_expression" if text(file, node).trim_start().starts_with('&') => inferred_type(
            file,
            node.child_by_field_name("operand")
                .or_else(|| node.named_child(0))?,
        ),
        "parenthesized_expression" => inferred_type(file, node.named_child(0)?),
        "call_expression"
            if node
                .child_by_field_name("function")
                .is_some_and(|n| text(file, n) == "new") =>
        {
            expression(file, node.child_by_field_name("arguments")?.named_child(0)?)
        }
        _ => None,
    }
}
fn documentation(file: &SourceFile, node: Node<'_>) -> String {
    let node = if node.prev_named_sibling().is_none() {
        node.parent()
            .filter(|parent| parent.kind() == "type_declaration")
            .unwrap_or(node)
    } else {
        node
    };
    let mut comments = Vec::new();
    let mut previous = node.prev_named_sibling();
    let mut line = node.start_position().row;
    while let Some(part) = previous {
        if part.kind() != "comment" || part.end_position().row + 1 < line {
            break;
        }
        comments.push(
            text(file, part)
                .trim_start_matches("//")
                .trim_start_matches("/*")
                .trim_end_matches("*/")
                .trim(),
        );
        line = part.start_position().row;
        previous = part.prev_named_sibling();
        if comments.len() >= 32 {
            break;
        }
    }
    comments.reverse();
    clip_text(&comments.join("\n"), 4096)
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
        if matches!(node.kind(), "qualified_type" | "type_identifier") {
            if let Some(target) = expression(self.file, node) {
                self.relation(from, target, scope, "uses-type", node.byte_range());
            }
            return;
        }
        if matches!(
            node.kind(),
            "comment" | "interpreted_string_literal" | "raw_string_literal"
        ) {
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
        receiver: Option<String>,
    ) -> Option<String> {
        let qualified = if let Some(receiver) = &receiver {
            format!("{}.{}.{}", self.module.name, receiver, name)
        } else {
            format!("{}.{}", self.module.name, name)
        };
        let occurrence = self
            .module
            .occurrences
            .entry((scope, name.into(), receiver.clone()))
            .or_default();
        let duplicate = *occurrence;
        *occurrence += 1;
        let id = stable_id(
            "go-symbol",
            &format!(
                "{}\0{}\0{qualified}\0{kind}\0{duplicate}",
                self.module.package.id, self.file.path
            ),
        );
        let end = node
            .child_by_field_name("body")
            .map_or(node.end_byte(), |n| n.start_byte());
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
                visibility: if name.chars().next().is_some_and(char::is_uppercase) {
                    "public"
                } else {
                    "private"
                }
                .into(),
                signature: clip_text(
                    self.file
                        .text
                        .get(node.start_byte()..end)
                        .unwrap_or("")
                        .trim_end(),
                    2048,
                ),
                documentation: documentation(self.file, node),
                entry_point: kind == "function" && name == "main" && self.module.name == "main",
                conditions: self.module.conditions.clone(),
                ..Default::default()
            })
            .is_none()
        {
            self.module.limited = true;
            return None;
        }
        self.module.symbols.push(Symbol {
            id: id.clone(),
            name: name.into(),
            kind,
            receiver,
            scope,
        });
        Some(id)
    }
    fn parameters(&mut self, params: Node<'_>, scope: usize, from: &str) {
        for param in children(params) {
            let ty = param.child_by_field_name("type");
            let binding = ty
                .and_then(|n| expression(self.file, n))
                .map_or(Binding::Shadow, |path| Binding::Type(path, scope));
            for name in field_nodes(param, "name") {
                self.module.bind(
                    scope,
                    text(self.file, name),
                    binding.clone(),
                    self.max_metadata,
                );
            }
            if let Some(ty) = ty {
                self.types(ty, scope, from);
            }
        }
    }
    fn type_parameters(&mut self, node: Node<'_>, scope: usize) {
        if let Some(parameters) = node.child_by_field_name("type_parameters") {
            for parameter in children(parameters) {
                for name in field_nodes(parameter, "name") {
                    self.module.bind(
                        scope,
                        text(self.file, name),
                        Binding::Shadow,
                        self.max_metadata,
                    );
                }
            }
        }
    }
    fn visit(&mut self, node: Node<'_>, scope: usize, from: &str, owner: Option<&str>) {
        match node.kind() {
            "package_clause" => return,
            "import_spec" => {
                if let Some(path) = node.child_by_field_name("path") {
                    let raw = text(self.file, path);
                    let path = raw.trim_matches(['"', '\u{60}']).to_owned();
                    if path.contains('\\') || path.len() > 2048 {
                        return;
                    }
                    let alias = node
                        .child_by_field_name("name")
                        .map(|n| text(self.file, n).to_owned());
                    if self.module.imports.len() < 1024
                        && self.module.metadata_bytes + path.len() + 128 <= self.max_metadata
                    {
                        self.module.metadata_bytes += path.len() + 128;
                        self.module.imports.push(Import {
                            path,
                            alias,
                            span: node.byte_range(),
                        });
                    } else {
                        self.module.limited = true;
                    }
                }
                return;
            }
            "function_declaration" | "method_declaration" => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                let name = text(self.file, name).to_owned();
                let receiver = node
                    .child_by_field_name("receiver")
                    .and_then(|n| n.named_child(0))
                    .and_then(|n| n.child_by_field_name("type"))
                    .and_then(|n| expression(self.file, n))
                    .and_then(|parts| (parts.len() == 1).then(|| parts[0].clone()));
                let kind = if node.kind() == "method_declaration" {
                    "method"
                } else {
                    "function"
                };
                let Some(id) = self.declaration(node, scope, from, kind, &name, receiver) else {
                    return;
                };
                let inner = self.module.scope(scope);
                self.type_parameters(node, inner);
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.parameters(params, inner, &id);
                }
                if let Some(params) = node.child_by_field_name("receiver") {
                    self.parameters(params, inner, &id);
                }
                if let Some(result) = node.child_by_field_name("result") {
                    if result.kind() == "parameter_list" {
                        self.parameters(result, inner, &id);
                    } else {
                        self.types(result, inner, &id);
                    }
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body, inner, &id, None);
                }
                return;
            }
            "func_literal" => {
                let inner = self.module.scope(scope);
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.parameters(params, inner, from);
                }
                if let Some(result) = node.child_by_field_name("result") {
                    self.types(result, inner, from);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body, inner, from, None);
                }
                return;
            }
            "type_spec" | "type_alias" => {
                let (Some(name), Some(ty)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("type"),
                ) else {
                    return;
                };
                let name = text(self.file, name).to_owned();
                let kind = if node.kind() == "type_alias" {
                    "type"
                } else {
                    match ty.kind() {
                        "struct_type" => "struct",
                        "interface_type" => "interface",
                        _ => "type",
                    }
                };
                let Some(id) = self.declaration(node, scope, from, kind, &name, None) else {
                    return;
                };
                if scope != 0 {
                    self.module
                        .bind(scope, &name, Binding::TypeId(id.clone()), self.max_metadata);
                }
                let inner = self.module.scope(scope);
                self.type_parameters(node, inner);
                self.visit(ty, inner, &id, Some(&name));
                return;
            }
            "method_elem" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let name = text(self.file, name).to_owned();
                    if let Some(id) = self.declaration(
                        node,
                        scope,
                        from,
                        "method",
                        &name,
                        owner.map(str::to_owned),
                    ) {
                        let inner = self.module.scope(scope);
                        if let Some(params) = node.child_by_field_name("parameters") {
                            self.parameters(params, inner, &id);
                        }
                        if let Some(result) = node.child_by_field_name("result") {
                            self.types(result, inner, &id);
                        }
                    }
                }
                return;
            }
            "field_declaration" => {
                let names = field_nodes(node, "name");
                if names.is_empty() {
                    if let Some(ty) = node.child_by_field_name("type") {
                        self.types(ty, scope, from);
                    }
                } else {
                    for name in names {
                        let name = text(self.file, name).to_owned();
                        if let Some(id) = self.declaration(
                            node,
                            scope,
                            from,
                            "field",
                            &name,
                            owner.map(str::to_owned),
                        ) {
                            if let Some(ty) = node.child_by_field_name("type") {
                                self.types(ty, scope, &id);
                            }
                        }
                    }
                }
                return;
            }
            "block"
            | "if_statement"
            | "for_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement" => {
                let inner = self.module.scope(scope);
                for child in children(node) {
                    self.visit(child, inner, from, owner);
                }
                return;
            }
            "short_var_declaration" | "assignment_statement" => {
                if let Some(left) = node.child_by_field_name("left") {
                    let right = node
                        .child_by_field_name("right")
                        .map(children)
                        .unwrap_or_default();
                    for (index, name) in children(left).into_iter().enumerate() {
                        if name.kind() != "identifier" {
                            continue;
                        }
                        let ty = right.get(index).and_then(|n| inferred_type(self.file, *n));
                        self.module.bind(
                            scope,
                            text(self.file, name),
                            ty.map_or(Binding::Shadow, |path| Binding::Type(path, scope)),
                            self.max_metadata,
                        );
                    }
                }
            }
            "var_spec" | "const_spec" => {
                let ty = node.child_by_field_name("type");
                let values = node
                    .child_by_field_name("value")
                    .map(children)
                    .unwrap_or_default();
                for (index, name) in field_nodes(node, "name").into_iter().enumerate() {
                    let value_type = ty
                        .and_then(|n| expression(self.file, n))
                        .or_else(|| values.get(index).and_then(|n| inferred_type(self.file, *n)));
                    self.module.bind(
                        scope,
                        text(self.file, name),
                        value_type.map_or(Binding::Shadow, |path| Binding::Type(path, scope)),
                        self.max_metadata,
                    );
                    if scope == 0 {
                        let name = text(self.file, name).to_owned();
                        let _ = self.declaration(
                            node,
                            scope,
                            from,
                            if node.kind() == "const_spec" {
                                "constant"
                            } else {
                                "variable"
                            },
                            &name,
                            None,
                        );
                    }
                }
                if let Some(ty) = ty {
                    self.types(ty, scope, from);
                }
                for value in values {
                    self.visit(value, scope, from, owner);
                }
                return;
            }
            "range_clause" => {
                if let Some(left) = node.child_by_field_name("left") {
                    for name in children(left) {
                        if name.kind() == "identifier" {
                            self.module.bind(
                                scope,
                                text(self.file, name),
                                Binding::Shadow,
                                self.max_metadata,
                            );
                        }
                    }
                }
            }
            "call_expression" => {
                if let Some(target) = node
                    .child_by_field_name("function")
                    .and_then(|n| expression(self.file, n))
                {
                    self.relation(from, target, scope, "calls", node.byte_range());
                }
            }
            "qualified_type" | "type_identifier" => {
                self.types(node, scope, from);
                return;
            }
            "comment" | "interpreted_string_literal" | "raw_string_literal" => return,
            _ => {}
        }
        for child in children(node) {
            self.visit(child, scope, from, owner);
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
        .filter(|p| crate::language::is_go_path(p))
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
    let catalog = Catalog::build(engine, "go");
    let mut modules = BTreeMap::new();
    let mut pending = 0usize;
    let mut pending_bytes = 0usize;
    let mut metadata = 0usize;
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id("go-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: "Go CST declarations; package and receiver syntax candidates".into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let tree = match parse_tree(&file.text, tree_sitter_go::LANGUAGE.into(), "Go") {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("go-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let package_name = children(tree.root_node())
            .into_iter()
            .find(|n| n.kind() == "package_clause")
            .and_then(|n| n.named_child(0))
            .map(|n| text(&file, n).to_owned())
            .unwrap_or_default();
        let directory = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let module_root = package
            .manifest_path
            .rsplit_once('/')
            .map_or("", |(dir, _)| dir);
        let suffix = if module_root.is_empty() {
            directory.as_str()
        } else {
            directory
                .strip_prefix(module_root)
                .unwrap_or("")
                .trim_start_matches('/')
        };
        let import_path = if package.manifest_path.ends_with("go.mod") {
            if suffix.is_empty() {
                package.name.clone()
            } else {
                format!("{}/{suffix}", package.name)
            }
        } else {
            String::new()
        };
        let conditions = file
            .text
            .lines()
            .take(64)
            .map(str::trim)
            .filter(|line| line.starts_with("//go:build ") || line.starts_with("// +build "))
            .map(str::to_owned)
            .collect();
        let mut module = Module {
            path: path.clone(),
            id: id.clone(),
            package,
            name: package_name,
            directory,
            import_path,
            symbols: vec![],
            occurrences: BTreeMap::new(),
            scopes: vec![Scope::default()],
            imports: vec![],
            relations: vec![],
            conditions,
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
        .visit(tree.root_node(), 0, &id, None);
        pending += module.relations.len();
        pending_bytes += module.pending_bytes;
        metadata += module.metadata_bytes;
        if module.limited {
            engine.graph.coverage.truncated = true;
            engine.limitation("go-work-limit: declaration, binding or pending relationship window exceeded; affected sources are not marked analyzed");
        } else {
            engine.analyzed.insert(path.clone());
        }
        modules.insert(path, module);
    }
    let resolver = Resolver::new(&modules);
    for module in modules.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = engine.files[&module.path].clone();
        for import in &module.imports {
            for target in resolver.import_modules(import) {
                add_relation(
                    engine,
                    &file,
                    &module.package,
                    &module.id,
                    &target.id,
                    "imports",
                    import.span.clone(),
                    "Supplied Go import and module/package declarations; syntax candidate",
                );
            }
        }
        for relation in &module.relations {
            if let Some(target) = resolver.resolve(
                module,
                relation.scope,
                &relation.target,
                relation.kind == "uses-type",
            ) {
                if relation.kind != "calls" || matches!(target.kind, "function" | "method") {
                    add_relation(
                        engine,
                        &file,
                        &module.package,
                        &relation.from,
                        &target.id,
                        relation.kind,
                        relation.span.clone(),
                        "Go CST syntax candidate; compiler type checking and runtime interface dispatch are not performed",
                    );
                }
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation("go-syntax-only: build tags and platform selection are retained but not evaluated; interface satisfaction, promoted embedded members, reflection, cgo, dot-import bindings, generated sources, function values and runtime interface dispatch are not resolved");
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
fn is_type(kind: &str) -> bool {
    matches!(kind, "struct" | "interface" | "type")
}
type Located<'a> = (&'a Module, &'a Symbol);
struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    import_paths: BTreeMap<String, Vec<&'a Module>>,
    symbols: BTreeMap<(String, String, String, String), Vec<Located<'a>>>,
    methods: BTreeMap<(String, String, String, String, String), Vec<Located<'a>>>,
}
impl<'a> Resolver<'a> {
    fn new(modules: &'a BTreeMap<String, Module>) -> Self {
        let mut symbols: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut methods: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut import_paths: BTreeMap<String, Vec<&Module>> = BTreeMap::new();
        for module in modules.values() {
            if !module.import_path.is_empty() && !module.name.ends_with("_test") {
                import_paths
                    .entry(module.import_path.clone())
                    .or_default()
                    .push(module);
            }
            for symbol in &module.symbols {
                if let Some(receiver) = &symbol.receiver {
                    if symbol.kind == "method" {
                        methods
                            .entry((
                                module.package.id.clone(),
                                module.directory.clone(),
                                module.name.clone(),
                                receiver.clone(),
                                symbol.name.clone(),
                            ))
                            .or_default()
                            .push((module, symbol));
                    }
                } else if symbol.scope == 0 {
                    symbols
                        .entry((
                            module.package.id.clone(),
                            module.directory.clone(),
                            module.name.clone(),
                            symbol.name.clone(),
                        ))
                        .or_default()
                        .push((module, symbol));
                }
            }
        }
        import_paths.retain(|_, entries| {
            entries
                .iter()
                .map(|m| (&m.package.id, &m.directory, &m.name))
                .collect::<BTreeSet<_>>()
                .len()
                == 1
        });
        Self {
            modules,
            import_paths,
            symbols,
            methods,
        }
    }
    fn package_located(&self, module: &Module, name: &str, ty: bool) -> Option<Located<'a>> {
        let items = self.symbols.get(&(
            module.package.id.clone(),
            module.directory.clone(),
            module.name.clone(),
            name.into(),
        ))?;
        if items.len() != 1 {
            return None;
        }
        (!ty || is_type(items[0].1.kind)).then_some(items[0])
    }
    fn package_symbol(&self, module: &Module, name: &str, ty: bool) -> Option<&'a Symbol> {
        self.package_located(module, name, ty)
            .map(|(_, symbol)| symbol)
    }
    fn method(&self, module: &Module, receiver: &str, name: &str) -> Option<&'a Symbol> {
        let items = self.methods.get(&(
            module.package.id.clone(),
            module.directory.clone(),
            module.name.clone(),
            receiver.into(),
            name.into(),
        ))?;
        (items.len() == 1).then(|| items[0].1)
    }
    fn import_modules(&self, import: &Import) -> Vec<&'a Module> {
        self.import_paths
            .get(&import.path)
            .cloned()
            .unwrap_or_default()
    }
    fn import_for(&self, module: &Module, alias: &str) -> Option<&'a Module> {
        let mut found = Vec::new();
        for import in &module.imports {
            if matches!(import.alias.as_deref(), Some("_" | ".")) {
                continue;
            }
            let targets = self.import_modules(import);
            let Some(target) = targets.first() else {
                continue;
            };
            if import.alias.as_deref().unwrap_or(&target.name) == alias {
                found.push(*target);
            }
        }
        (found.len() == 1).then(|| found[0])
    }
    fn lookup<'m>(
        &self,
        module: &'m Module,
        mut scope: usize,
        name: &str,
    ) -> Option<&'m Option<Binding>> {
        loop {
            if let Some(binding) = module.scopes[scope].bindings.get(name) {
                return Some(binding);
            }
            scope = module.scopes[scope].parent?;
        }
    }
    fn type_target(&self, module: &Module, scope: usize, path: &[String]) -> Option<Located<'a>> {
        if path.len() == 1 {
            if let Some(binding) = self.lookup(module, scope, &path[0]) {
                if let Some(Binding::TypeId(id)) = binding {
                    let original = self.modules.get(&module.path)?;
                    return original
                        .symbols
                        .iter()
                        .find(|s| &s.id == id)
                        .map(|s| (original, s));
                }
                return None;
            }
            self.package_located(module, &path[0], true)
        } else if path.len() == 2 {
            if self.lookup(module, scope, &path[0]).is_some() {
                return None;
            }
            let target = self.import_for(module, &path[0])?;
            if !path[1].chars().next().is_some_and(char::is_uppercase) {
                return None;
            }
            self.package_located(target, &path[1], true)
        } else {
            None
        }
    }
    fn resolve(
        &self,
        module: &Module,
        scope: usize,
        path: &[String],
        ty: bool,
    ) -> Option<&'a Symbol> {
        if ty {
            return self.type_target(module, scope, path).map(|(_, s)| s);
        }
        if path.len() == 1 {
            if self.lookup(module, scope, &path[0]).is_some() {
                return None;
            }
            return self.package_symbol(module, &path[0], false);
        }
        if path.len() != 2 {
            return None;
        }
        if let Some(binding) = self.lookup(module, scope, &path[0]) {
            let Some(Binding::Type(receiver, source_scope)) = binding else {
                return None;
            };
            let (target, type_symbol) = self.type_target(module, *source_scope, receiver)?;
            if (target.package.id != module.package.id || target.directory != module.directory)
                && !path[1].chars().next().is_some_and(char::is_uppercase)
            {
                return None;
            }
            return self.method(target, &type_symbol.name, &path[1]);
        }
        if let Some(target) = self.import_for(module, &path[0]) {
            if !path[1].chars().next().is_some_and(char::is_uppercase) {
                return None;
            }
            return self.package_symbol(target, &path[1], false);
        }
        let (target, type_symbol) = self.type_target(module, scope, &path[..1])?;
        self.method(target, &type_symbol.name, &path[1])
    }
}
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(text, tree_sitter_go::LANGUAGE.into(), "Go") else {
        return vec![];
    };
    let input = InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    };
    let file = SourceFile::new(path.into(), &input);
    let directory = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut found: BTreeSet<_> = known
        .iter()
        .filter(|p| {
            crate::language::is_go_path(p)
                && p.rsplit_once('/').map_or("", |(dir, _)| dir) == directory
        })
        .take(128)
        .cloned()
        .collect();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if node.kind() == "import_spec"
            && let Some(source) = node.child_by_field_name("path")
        {
            let import = self::text(&file, source).trim_matches(['"', '\u{60}']);
            let pieces: Vec<_> = import.split('/').collect();
            for start in 0..pieces.len() {
                let suffix = pieces[start..].join("/");
                let candidates: Vec<_> = known
                    .iter()
                    .filter(|p| crate::language::is_go_path(p))
                    .filter(|p| {
                        let dir = p.rsplit_once('/').map_or("", |(dir, _)| dir);
                        dir == suffix || dir.ends_with(&format!("/{suffix}"))
                    })
                    .take(128)
                    .cloned()
                    .collect();
                if !candidates.is_empty() {
                    for candidate in candidates {
                        if found.len() < 128 {
                            found.insert(candidate);
                        }
                    }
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
