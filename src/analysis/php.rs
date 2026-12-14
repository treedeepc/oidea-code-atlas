//! Static PHP CST declarations, namespace imports and conservative call candidates.
pub(super) mod common;
use super::{Engine, Focus, polyglot::parse_tree, script::ScriptAnalysis, source::SourceFile};
use common::*;
use std::collections::BTreeSet;
use tree_sitter::{Node, Tree};

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    analyze(engine, focus, Flavor::Php, extract)
}
fn name_node(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "name" | "qualified_name" | "relative_name" | "relative_scope"
    )
}
fn type_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "class_declaration" => Some("class"),
        "interface_declaration" => Some("interface"),
        "trait_declaration" => Some("trait"),
        "enum_declaration" => Some("enum"),
        _ => None,
    }
}
fn modifier(node: Node<'_>, kind: &str) -> bool {
    children(node).iter().any(|n| n.kind() == kind)
}
fn parameter_arity(parameters: Option<Node<'_>>) -> (usize, Option<usize>) {
    let mut minimum = 0;
    let mut maximum = 0;
    let mut variadic = false;
    if let Some(parameters) = parameters {
        for p in children(parameters).into_iter().filter(|n| {
            matches!(
                n.kind(),
                "simple_parameter" | "variadic_parameter" | "property_promotion_parameter"
            )
        }) {
            if p.kind() == "variadic_parameter" {
                variadic = true;
            } else {
                maximum += 1;
                if p.child_by_field_name("default_value").is_none() {
                    minimum += 1;
                }
            }
        }
    }
    (minimum, (!variadic).then_some(maximum))
}
fn arity(arguments: Option<Node<'_>>) -> Option<usize> {
    let Some(arguments) = arguments else {
        return Some(0);
    };
    let values = children(arguments);
    if values.iter().any(|n| {
        matches!(n.kind(), "variadic_unpacking" | "variadic_placeholder")
            || n.child_by_field_name("name").is_some()
            || children(*n)
                .iter()
                .any(|c| c.kind() == "variadic_unpacking")
    }) {
        return None;
    }
    Some(values.iter().filter(|n| n.kind() == "argument").count())
}
fn object_type<'a>(file: &'a SourceFile, node: Node<'_>) -> Option<&'a str> {
    children(node)
        .into_iter()
        .find(|n| name_node(*n))
        .map(|n| text(file, n))
}
fn receiver(file: &SourceFile, node: Node<'_>, ctx: &Context, scopes: &[Scope]) -> Receiver {
    let value = text(file, node);
    if value == "$this" {
        return Receiver::This;
    }
    if node.kind() == "variable_name" {
        return binding(scopes, ctx.scope, value.trim_start_matches('$'))
            .and_then(|v| v.clone())
            .map_or(Receiver::Unknown, Receiver::Typed);
    }
    if matches!(
        node.kind(),
        "member_access_expression" | "nullsafe_member_access_expression"
    ) && node
        .child_by_field_name("object")
        .is_some_and(|n| text(file, n) == "$this")
        && let Some(name) = node
            .child_by_field_name("name")
            .filter(|n| n.kind() == "name")
    {
        return Receiver::Field(text(file, name).into());
    }
    if node.kind() == "object_creation_expression" {
        return object_type(file, node).map_or(Receiver::Unknown, |s| Receiver::Typed(s.into()));
    }
    if value.eq_ignore_ascii_case("self") {
        return Receiver::This;
    }
    if value.eq_ignore_ascii_case("parent") {
        return Receiver::Parent;
    }
    if value.eq_ignore_ascii_case("static") {
        return Receiver::Unknown;
    }
    if name_node(node) {
        return Receiver::Named(value.into());
    }
    Receiver::Unknown
}
fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    tree: &Tree,
    module: &mut Module,
    budget: &mut Budget,
) {
    let context = initial_context(module, file.text.len());
    let mut scopes = vec![Scope::default()];
    walk(
        engine,
        file,
        module,
        budget,
        &mut scopes,
        tree.root_node(),
        context,
    );
}
#[allow(clippy::too_many_arguments)]
fn walk(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    scopes: &mut Vec<Scope>,
    node: Node<'_>,
    mut ctx: Context,
) {
    if matches!(node.kind(), "comment" | "string" | "nowdoc" | "text") {
        return;
    }
    if matches!(
        node.kind(),
        "anonymous_function" | "arrow_function" | "anonymous_class"
    ) {
        module.unknown += 1;
        return;
    }
    if node.kind() == "namespace_definition" {
        let name = node
            .child_by_field_name("name")
            .map_or("", |n| text(file, n))
            .replace('\\', ".");
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            name.clone(),
            "namespace",
            "",
            0,
            Some(0),
            false,
            false,
            None,
        ) else {
            return;
        };
        ctx.parent = module.symbols[id].id.clone();
        ctx.namespace = name;
        ctx.owner = None;
        ctx.callable = None;
        ctx.namespace_range = node
            .child_by_field_name("body")
            .map_or(node.start_byte()..file.text.len(), |n| n.byte_range());
        if let Some(body) = node.child_by_field_name("body") {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    if let Some(kind) = type_kind(node.kind()) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            text(file, name).into(),
            kind,
            "",
            0,
            Some(0),
            false,
            false,
            None,
        ) else {
            return;
        };
        ctx.owner = Some(id);
        ctx.parent = module.symbols[id].id.clone();
        ctx.callable = None;
        ctx.scope = new_scope(scopes, 0);
        for clause in children(node)
            .into_iter()
            .filter(|n| matches!(n.kind(), "base_clause" | "class_interface_clause"))
        {
            let relationship = if clause.kind() == "base_clause" {
                "extends"
            } else {
                "implements"
            };
            for base in children(clause).into_iter().filter(|n| name_node(*n)) {
                let target = text(file, base).to_string();
                module.symbols[id].supers.push(target.clone());
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Type(target),
                    relationship,
                    base.byte_range(),
                );
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    if matches!(node.kind(), "function_definition" | "method_declaration") {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let value = text(file, name);
        let kind = if value.eq_ignore_ascii_case("__construct") && ctx.owner.is_some() {
            "constructor"
        } else if node.kind() == "method_declaration" {
            "method"
        } else {
            "function"
        };
        let parameters = node.child_by_field_name("parameters");
        let (minimum, maximum) = parameter_arity(parameters);
        let signature = parameters.map_or("", |n| text(file, n));
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            value.into(),
            kind,
            signature,
            minimum,
            maximum,
            modifier(node, "static_modifier"),
            false,
            None,
        ) else {
            return;
        };
        ctx.parent = module.symbols[id].id.clone();
        ctx.callable = Some(id);
        ctx.scope = new_scope(scopes, 0);
        if let Some(parameters) = parameters {
            for p in children(parameters).into_iter().filter(|n| {
                matches!(
                    n.kind(),
                    "simple_parameter" | "variadic_parameter" | "property_promotion_parameter"
                )
            }) {
                if let Some(name) = p.child_by_field_name("name") {
                    let ty = p
                        .child_by_field_name("type")
                        .and_then(|n| normalized_type(text(file, n)));
                    scopes[ctx.scope]
                        .bindings
                        .insert(text(file, name).trim_start_matches('$').into(), ty.clone());
                    if let Some(type_node) = p.child_by_field_name("type") {
                        types(engine, file, module, budget, &ctx, type_node);
                    }
                    if p.kind() == "property_promotion_parameter"
                        && let Some(owner) = ctx.owner
                    {
                        let mut property_ctx = ctx.clone();
                        property_ctx.parent = module.symbols[owner].id.clone();
                        property_ctx.callable = None;
                        declare(
                            engine,
                            file,
                            module,
                            &property_ctx,
                            p,
                            text(file, name).trim_start_matches('$').into(),
                            "property",
                            "",
                            0,
                            Some(0),
                            false,
                            false,
                            ty,
                        );
                    }
                }
            }
        }
        if let Some(returns) = node.child_by_field_name("return_type") {
            types(engine, file, module, budget, &ctx, returns);
        }
        if let Some(body) = node.child_by_field_name("body") {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    match node.kind() {
        "namespace_use_declaration" => {
            let imports = imports(file, node, ctx.namespace_range.clone());
            for import in imports {
                if module.imports.len() >= engine.input.config.max_nodes {
                    module.limited = true;
                    break;
                }
                let mut import_ctx = ctx.clone();
                import_ctx.parent = module.id.clone();
                import_ctx.owner = None;
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &import_ctx,
                    Target::Import(import.clone()),
                    "imports",
                    import.span.clone(),
                );
                module.imports.push(import);
            }
            return;
        }
        "use_declaration" => {
            if let Some(owner) = ctx.owner {
                for name in children(node).into_iter().filter(|n| name_node(*n)) {
                    module.symbols[owner].supers.push(text(file, name).into());
                    enqueue(
                        engine,
                        file,
                        module,
                        budget,
                        &ctx,
                        Target::Type(text(file, name).into()),
                        "uses-type",
                        name.byte_range(),
                    );
                }
                if children(node).iter().any(|n| n.kind() == "use_list") {
                    module.unknown += 1;
                }
            }
            return;
        }
        "property_declaration" => {
            for property in children(node)
                .into_iter()
                .filter(|n| n.kind() == "property_element")
            {
                let Some(name) = property.child_by_field_name("name") else {
                    continue;
                };
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|n| normalized_type(text(file, n)));
                if let Some(id) = declare(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    text(file, name).trim_start_matches('$').into(),
                    "property",
                    "",
                    0,
                    Some(0),
                    modifier(node, "static_modifier"),
                    false,
                    ty,
                ) {
                    let mut property_ctx = ctx.clone();
                    property_ctx.parent = module.symbols[id].id.clone();
                    if let Some(ty) = node.child_by_field_name("type") {
                        types(engine, file, module, budget, &property_ctx, ty);
                    }
                    if let Some(value) = property.child_by_field_name("default_value") {
                        walk(engine, file, module, budget, scopes, value, property_ctx);
                    }
                }
            }
            return;
        }
        "enum_case" | "const_element" => {
            let name = node
                .child_by_field_name("name")
                .or_else(|| children(node).into_iter().find(|n| n.kind() == "name"));
            if let Some(name) = name {
                let kind = if node.kind() == "enum_case" {
                    "variant"
                } else {
                    "const"
                };
                declare(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    text(file, name).into(),
                    kind,
                    "",
                    0,
                    Some(0),
                    true,
                    false,
                    None,
                );
            }
        }
        "assignment_expression" | "augmented_assignment_expression" => {
            if let (Some(left), Some(right)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) {
                walk(engine, file, module, budget, scopes, right, ctx.clone());
                if left.kind() == "variable_name" {
                    let ty = if right.kind() == "object_creation_expression" {
                        object_type(file, right).and_then(normalized_type)
                    } else {
                        None
                    };
                    scopes[ctx.scope]
                        .bindings
                        .insert(text(file, left).trim_start_matches('$').into(), ty);
                } else {
                    walk(engine, file, module, budget, scopes, left, ctx);
                }
                return;
            }
        }
        "function_call_expression" => {
            if let Some(function) = node
                .child_by_field_name("function")
                .filter(|n| name_node(*n))
            {
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Call {
                        receiver: Receiver::Free,
                        name: text(file, function).into(),
                        arity: arity(node.child_by_field_name("arguments")),
                        constructor: false,
                        static_only: false,
                    },
                    "calls",
                    node.byte_range(),
                );
            } else {
                module.unknown += 1;
            }
        }
        "member_call_expression" | "nullsafe_member_call_expression" | "scoped_call_expression" => {
            let scope = node
                .child_by_field_name("object")
                .or_else(|| node.child_by_field_name("scope"));
            if let (Some(scope), Some(name)) = (
                scope,
                node.child_by_field_name("name")
                    .filter(|n| n.kind() == "name"),
            ) {
                let recv = receiver(file, scope, &ctx, scopes);
                let static_only =
                    node.kind() == "scoped_call_expression" && matches!(recv, Receiver::Named(_));
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Call {
                        receiver: recv,
                        name: text(file, name).into(),
                        arity: arity(node.child_by_field_name("arguments")),
                        constructor: false,
                        static_only,
                    },
                    "calls",
                    node.byte_range(),
                );
            } else {
                module.unknown += 1;
            }
        }
        "object_creation_expression" => {
            if let Some(ty) = object_type(file, node) {
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Type(ty.into()),
                    "uses-type",
                    node.byte_range(),
                );
                let arguments = children(node).into_iter().find(|n| n.kind() == "arguments");
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Call {
                        receiver: Receiver::Named(ty.into()),
                        name: "__construct".into(),
                        arity: arity(arguments),
                        constructor: true,
                        static_only: false,
                    },
                    "calls",
                    node.byte_range(),
                );
            } else {
                module.unknown += 1;
            }
        }
        "include_expression"
        | "include_once_expression"
        | "require_expression"
        | "require_once_expression" => {
            let known = engine.files.keys().cloned().collect();
            if let Some(specifier) = static_include(file, node)
                && let Some(path) = relative_include(&file.path, &specifier, &known)
            {
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::File(path),
                    "imports",
                    node.byte_range(),
                );
            } else {
                module.unknown += 1;
            }
        }
        "instanceof_expression" => {
            if let Some(right) = node.child_by_field_name("right").filter(|n| name_node(*n)) {
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Type(text(file, right).into()),
                    "uses-type",
                    right.byte_range(),
                );
            }
        }
        _ => {}
    }
    let nodes = children(node);
    // PHP's semicolon namespaces change the context of subsequent siblings.
    let mut active = ctx;
    for (position, child) in nodes.iter().copied().enumerate() {
        if child.kind() == "namespace_definition" && child.child_by_field_name("body").is_none() {
            let name = child
                .child_by_field_name("name")
                .map_or("", |n| text(file, n))
                .replace('\\', ".");
            let mut declaration = active.clone();
            declaration.parent = module.id.clone();
            declaration.namespace = String::new();
            declaration.owner = None;
            if let Some(id) = declare(
                engine,
                file,
                module,
                &declaration,
                child,
                name.clone(),
                "namespace",
                "",
                0,
                Some(0),
                false,
                false,
                None,
            ) {
                active.parent = module.symbols[id].id.clone();
                active.namespace = name;
                active.owner = None;
                active.callable = None;
                let end = nodes[position + 1..]
                    .iter()
                    .find(|n| n.kind() == "namespace_definition")
                    .map_or(file.text.len(), |n| n.start_byte());
                active.namespace_range = child.start_byte()..end;
                active.scope = new_scope(scopes, 0);
            }
        } else {
            walk(engine, file, module, budget, scopes, child, active.clone());
        }
    }
}
fn types(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    ctx: &Context,
    node: Node<'_>,
) {
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        if node.kind() == "named_type" {
            if let Some(ty) = normalized_type(text(file, node)) {
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    ctx,
                    Target::Type(ty),
                    "uses-type",
                    node.byte_range(),
                );
            }
        } else {
            pending.extend(children(node));
        }
    }
}
fn imports(file: &SourceFile, node: Node<'_>, scope: std::ops::Range<usize>) -> Vec<Import> {
    let default_kind = if node
        .child_by_field_name("type")
        .is_some_and(|n| text(file, n) == "function")
    {
        ImportKind::Function
    } else {
        ImportKind::Type
    };
    if node
        .child_by_field_name("type")
        .is_some_and(|n| text(file, n) == "const")
    {
        return Vec::new();
    }
    let prefix = children(node)
        .into_iter()
        .find(|n| n.kind() == "namespace_name")
        .map_or(String::new(), |n| {
            text(file, n).trim_matches('\\').replace('\\', ".")
        });
    let clauses = if let Some(body) = node.child_by_field_name("body") {
        children(body)
    } else {
        children(node)
    };
    let mut result = Vec::new();
    for clause in clauses
        .into_iter()
        .filter(|n| n.kind() == "namespace_use_clause")
    {
        let kind = match clause.child_by_field_name("type").map(|n| text(file, n)) {
            Some("function") => ImportKind::Function,
            Some("const") => continue,
            _ => default_kind,
        };
        let alias = clause
            .child_by_field_name("alias")
            .map(|n| text(file, n).to_string());
        let target = children(clause)
            .into_iter()
            .find(|n| name_node(*n) && Some(*n) != clause.child_by_field_name("alias"));
        if let Some(target) = target {
            let name = text(file, target).trim_matches('\\').replace('\\', ".");
            result.push(Import {
                name: qualify(&prefix, &name),
                alias,
                kind,
                scope: scope.clone(),
                global: false,
                span: clause.byte_range(),
            });
        }
    }
    result
}
fn static_include(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let expression = children(node).into_iter().find(|n| n.kind() != "comment")?;
    static_path_expression(file, expression, 0)
}
fn static_path_expression(file: &SourceFile, node: Node<'_>, depth: usize) -> Option<String> {
    if depth > 8 {
        return None;
    }
    let value = text(file, node);
    if value == "__DIR__" {
        return Some(".".into());
    }
    if node.kind() == "parenthesized_expression" {
        return children(node)
            .into_iter()
            .find_map(|n| static_path_expression(file, n, depth + 1));
    }
    if node.kind() == "binary_expression"
        && node
            .child_by_field_name("operator")
            .is_some_and(|n| text(file, n) == ".")
    {
        let left = static_path_expression(file, node.child_by_field_name("left")?, depth + 1)?;
        let right = static_path_expression(file, node.child_by_field_name("right")?, depth + 1)?;
        return Some(format!("{left}{right}"));
    }
    if !matches!(node.kind(), "string" | "encapsed_string") {
        return None;
    }
    let quote = value.as_bytes().first()?;
    if !matches!(quote, b'\'' | b'"') || value.as_bytes().last() != Some(quote) || value.len() < 2 {
        return None;
    }
    let inner = &value[1..value.len() - 1];
    (!inner.contains(['$', '\\'])).then(|| inner.into())
}
pub(crate) fn dependency_paths(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(source, Flavor::Php.grammar(), "PHP") else {
        return Vec::new();
    };
    let file = SourceFile::new(
        path.into(),
        &crate::model::InputFile {
            path: path.into(),
            text: source.into(),
            unsaved: false,
        },
    );
    let mut pending = vec![tree.root_node()];
    let mut names = BTreeSet::new();
    let mut exact = BTreeSet::new();
    while let Some(node) = pending.pop() {
        if node.kind() == "namespace_use_declaration" {
            for import in imports(&file, node, 0..source.len()) {
                if let Some(name) = import.name.rsplit('.').next() {
                    names.insert(name.to_string());
                }
            }
        }
        if matches!(node.kind(), "named_type" | "object_creation_expression") {
            let value = if node.kind() == "named_type" {
                Some(text(&file, node))
            } else {
                object_type(&file, node)
            };
            if let Some(value) = value {
                names.insert(value.rsplit('\\').next().unwrap_or(value).to_string());
            }
        }
        if matches!(
            node.kind(),
            "include_expression"
                | "include_once_expression"
                | "require_expression"
                | "require_once_expression"
        ) && let Some(specifier) = static_include(&file, node)
            && let Some(target) = relative_include(path, &specifier, known)
        {
            exact.insert(target);
        }
        pending.extend(children(node));
    }
    let directory = path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut candidates: Vec<_> = known
        .iter()
        .filter(|candidate| candidate.as_str() != path && Flavor::Php.accepts(candidate))
        .filter(|candidate| {
            candidate.rsplit_once('/').map_or("", |(d, _)| d) == directory
                || candidate
                    .rsplit('/')
                    .next()
                    .and_then(|n| n.rsplit_once('.'))
                    .is_some_and(|(stem, _)| names.contains(stem))
        })
        .cloned()
        .collect();
    candidates.sort_by_key(|p| (!exact.contains(p), p.clone()));
    exact.extend(candidates.into_iter().take(128));
    exact.into_iter().collect()
}
