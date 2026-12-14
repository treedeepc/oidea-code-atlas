use super::*;
fn descend_type(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let mut pending = vec![node];
    let mut found = BTreeSet::new();
    while let Some(child) = pending.pop() {
        if child.kind() == "type_identifier" {
            if let Some(name) = identifier(file, child) {
                found.insert(name);
            }
        } else if !matches!(
            child.kind(),
            "protocol_reference_list" | "parameterized_arguments" | "generic_arguments"
        ) {
            pending.extend(nodes(child));
        }
    }
    if found.len() == 1 {
        found.into_iter().next()
    } else {
        None
    }
}
fn decl_name(file: &SourceFile, mut node: Node<'_>) -> Option<String> {
    for _ in 0..24 {
        if let Some(name) = identifier(file, node) {
            return Some(name);
        }
        node = node.child_by_field_name("declarator").or_else(|| {
            nodes(node).into_iter().find(|child| {
                matches!(
                    child.kind(),
                    "identifier"
                        | "field_identifier"
                        | "pointer_declarator"
                        | "parenthesized_declarator"
                        | "array_declarator"
                )
            })
        })?;
    }
    None
}
fn function_declarator<'tree>(mut node: Node<'tree>) -> Option<Node<'tree>> {
    for _ in 0..24 {
        if node.kind() == "function_declarator" {
            let inner = node.child_by_field_name("declarator")?;
            return (inner.kind() == "identifier").then_some(node);
        }
        if !matches!(node.kind(), "pointer_declarator" | "attributed_declarator") {
            return None;
        }
        node = node.child_by_field_name("declarator")?;
    }
    None
}
fn parameters(node: Node<'_>) -> Vec<Node<'_>> {
    node.child_by_field_name("parameters")
        .map(nodes)
        .unwrap_or_default()
}
fn arity(file: &SourceFile, node: Node<'_>) -> Option<usize> {
    let params = parameters(node);
    if params.iter().any(|p| p.kind() == "variadic_parameter") {
        return None;
    }
    if params.len() == 1 && text(file, params[0]).trim() == "void" {
        return Some(0);
    }
    Some(
        params
            .iter()
            .filter(|p| p.kind() == "parameter_declaration")
            .count(),
    )
}
fn bind_parameters(file: &SourceFile, unit: &mut Unit, scope: usize, params: Vec<Node<'_>>) {
    for parameter in params {
        if let Some(declarator) = parameter.child_by_field_name("declarator")
            && let Some(name) = decl_name(file, declarator)
        {
            let ty = parameter
                .child_by_field_name("type")
                .and_then(|ty| descend_type(file, ty));
            unit.bind(scope, name, 0, ty.map_or(Binding::Unknown, Binding::Typed));
        }
    }
}
fn selector(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let parts = nodes(node);
    let labels: Vec<_> = parts
        .iter()
        .filter_map(|child| identifier(file, *child))
        .collect();
    if labels.is_empty() {
        return None;
    }
    let arguments = parts
        .iter()
        .filter(|child| child.kind() == "method_parameter")
        .count();
    let value = if arguments == 0 {
        (labels.len() == 1).then(|| labels[0].clone())?
    } else {
        if arguments != labels.len() {
            return None;
        }
        format!("{}:", labels.join(":"))
    };
    (value.len() <= 512).then_some(value)
}
fn message_selector(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let mut cursor = node.walk();
    let labels: Vec<_> = node
        .children_by_field_name("method", &mut cursor)
        .filter_map(|n| identifier(file, n))
        .collect();
    if labels.is_empty() {
        return None;
    }
    let mut cursor = node.walk();
    let colon_count = node
        .children(&mut cursor)
        .filter(|n| n.kind() == ":")
        .count();
    let name = if colon_count == 0 {
        (labels.len() == 1).then(|| labels[0].clone())?
    } else {
        if colon_count != labels.len() {
            return None;
        }
        format!("{}:", labels.join(":"))
    };
    (name.len() <= 512).then_some(name)
}
pub(super) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    tree: &Tree,
    unit: &mut Unit,
    known: &BTreeSet<String>,
    limits: (usize, usize),
) {
    let root = Context {
        parent: unit.id.clone(),
        scope: 0,
        class: None,
        category: false,
        class_method: false,
        callable: None,
        local: false,
        member_kind: None,
    };
    let mut pending = vec![(tree.root_node(), root)];
    let mut macro_count = 0;
    while let Some((node, mut ctx)) = pending.pop() {
        if unit.structure_limited {
            break;
        }
        let kind = node.kind();
        if matches!(
            kind,
            "comment"
                | "string_literal"
                | "char_literal"
                | "selector_expression"
                | "protocol_expression"
        ) {
            continue;
        }
        if kind == "preproc_include" {
            if let Some(path) = include_path(&file.path, node, &file.text, known) {
                if unit.includes.len() >= 128 {
                    unit.limited = true;
                    engine.graph.coverage.truncated = true;
                    engine.limitation("objc-import-limit: more than 128 literal imports");
                } else {
                    unit.includes.push(Include {
                        path,
                        span: node.byte_range(),
                    });
                }
            }
            continue;
        }
        if matches!(kind, "preproc_def" | "preproc_function_def") {
            if macro_count < 4096 {
                if let Some(name) = node
                    .child_by_field_name("name")
                    .and_then(|n| identifier(file, n))
                {
                    unit.bind(0, name, 0, Binding::Unknown);
                    macro_count += 1;
                }
            } else {
                unit.limited = true;
                engine.graph.coverage.truncated = true;
                engine.limitation("objc-macro-limit: more than 4096 macro names");
            }
            continue;
        }
        if matches!(
            kind,
            "class_interface" | "class_implementation" | "protocol_declaration"
        ) {
            let Some(name) = nodes(node)
                .into_iter()
                .find_map(|child| identifier(file, child))
            else {
                continue;
            };
            let category = node
                .child_by_field_name("category")
                .and_then(|n| identifier(file, n));
            let role = if kind == "class_implementation" {
                Role::Implementation
            } else {
                Role::Interface
            };
            let graph_kind = if category.is_some() {
                "category"
            } else if kind == "protocol_declaration" {
                "interface"
            } else {
                "class"
            };
            let display = category
                .as_ref()
                .map_or_else(|| name.clone(), |c| format!("{name}({c})"));
            let base = node
                .child_by_field_name("superclass")
                .and_then(|n| identifier(file, n));
            if let Some(index) = symbol(
                engine,
                file,
                unit,
                &ctx,
                node,
                display,
                graph_kind,
                role,
                false,
                role == Role::Implementation,
                false,
                None,
                base.clone(),
            ) {
                ctx.parent = unit.symbols[index].id.clone();
                ctx.scope = unit.scope(ctx.scope);
                ctx.class = Some(name);
                ctx.category = category.is_some();
                if let Some(base) = base {
                    let span = node.child_by_field_name("superclass").unwrap().byte_range();
                    relation(
                        engine,
                        file,
                        unit,
                        &ctx,
                        Target::Type(base),
                        "extends",
                        span,
                        limits,
                    );
                }
                for reference in nodes(node).into_iter().filter(|child| {
                    matches!(
                        child.kind(),
                        "parameterized_arguments" | "protocol_reference_list"
                    )
                }) {
                    let mut references = vec![reference];
                    while let Some(n) = references.pop() {
                        if n.kind() == "type_identifier" || n.kind() == "identifier" {
                            if let Some(name) = identifier(file, n) {
                                relation(
                                    engine,
                                    file,
                                    unit,
                                    &ctx,
                                    Target::Type(name),
                                    "implements",
                                    n.byte_range(),
                                    limits,
                                );
                            }
                        } else {
                            references.extend(nodes(n))
                        }
                    }
                }
            }
        } else if matches!(kind, "class_declaration" | "protocol_forward_declaration") {
            for child in nodes(node) {
                if let Some(name) = identifier(file, child) {
                    symbol(
                        engine,
                        file,
                        unit,
                        &ctx,
                        node,
                        name,
                        if kind == "class_declaration" {
                            "class"
                        } else {
                            "interface"
                        },
                        Role::Forward,
                        false,
                        false,
                        false,
                        None,
                        None,
                    );
                }
            }
            continue;
        } else if matches!(kind, "method_definition" | "method_declaration") {
            let Some(name) = selector(file, node) else {
                continue;
            };
            let class_method = text(file, node).trim_start().starts_with('+');
            let count = nodes(node)
                .iter()
                .filter(|n| n.kind() == "method_parameter")
                .count();
            if ctx.class.is_none() {
                continue;
            }
            if let Some(index) = symbol(
                engine,
                file,
                unit,
                &ctx,
                node,
                name,
                "method",
                Role::Other,
                class_method,
                kind == "method_definition",
                false,
                Some(count),
                None,
            ) {
                ctx.parent = unit.symbols[index].id.clone();
                ctx.callable = Some(ctx.parent.clone());
                ctx.class_method = class_method;
                ctx.local = true;
                ctx.scope = unit.scope(ctx.scope);
                for parameter in nodes(node)
                    .into_iter()
                    .filter(|n| n.kind() == "method_parameter")
                {
                    let name = nodes(parameter)
                        .into_iter()
                        .filter_map(|n| identifier(file, n))
                        .last();
                    if let Some(name) = name {
                        let ty =
                            direct(parameter, "method_type").and_then(|n| descend_type(file, n));
                        unit.bind(
                            ctx.scope,
                            name,
                            0,
                            ty.map_or(Binding::Unknown, Binding::Typed),
                        );
                    }
                }
            }
        } else if matches!(kind, "function_definition" | "declaration") {
            let declarators: Vec<_> = {
                let mut cursor = node.walk();
                node.children_by_field_name("declarator", &mut cursor)
                    .collect()
            };
            for declaration in declarators {
                if let Some(function) = function_declarator(declaration)
                    && let Some(name) = function
                        .child_by_field_name("declarator")
                        .and_then(|n| identifier(file, n))
                {
                    let is_static = nodes(node).iter().any(|n| {
                        n.kind() == "storage_class_specifier" && text(file, *n) == "static"
                    });
                    if let Some(index) = symbol(
                        engine,
                        file,
                        unit,
                        &ctx,
                        node,
                        name,
                        "function",
                        Role::Other,
                        false,
                        kind == "function_definition",
                        is_static,
                        arity(file, function),
                        None,
                    ) {
                        if kind == "function_definition" {
                            ctx.parent = unit.symbols[index].id.clone();
                            ctx.callable = Some(ctx.parent.clone());
                            ctx.local = true;
                            ctx.scope = unit.scope(ctx.scope);
                            bind_parameters(file, unit, ctx.scope, parameters(function));
                        }
                    }
                } else if let Some(name) = decl_name(file, declaration) {
                    let ty = node
                        .child_by_field_name("type")
                        .and_then(|n| descend_type(file, n));
                    unit.bind(
                        ctx.scope,
                        name.clone(),
                        if ctx.local { node.start_byte() } else { 0 },
                        ty.map_or(Binding::Unknown, Binding::Typed),
                    );
                    if !ctx.local {
                        symbol(
                            engine,
                            file,
                            unit,
                            &ctx,
                            node,
                            name,
                            "variable",
                            Role::Other,
                            false,
                            true,
                            false,
                            None,
                            None,
                        );
                    }
                }
            }
        } else if kind == "compound_statement" {
            ctx.scope = unit.scope(ctx.scope);
            ctx.local = true;
        } else if kind == "property_declaration" {
            ctx.member_kind = Some("property");
        } else if kind == "instance_variables" {
            ctx.member_kind = Some("field");
        } else if kind == "struct_declaration" && ctx.member_kind.is_some() {
            let ty = descend_type(file, node);
            for declaration in nodes(node)
                .into_iter()
                .filter(|n| n.kind() == "struct_declarator")
            {
                if let Some(name) = decl_name(file, declaration)
                    && let Some(index) = symbol(
                        engine,
                        file,
                        unit,
                        &ctx,
                        node,
                        name,
                        ctx.member_kind.unwrap(),
                        Role::Other,
                        false,
                        true,
                        false,
                        None,
                        None,
                    )
                {
                    if let Some(ty) = &ty {
                        let mut field_ctx = ctx.clone();
                        field_ctx.parent = unit.symbols[index].id.clone();
                        relation(
                            engine,
                            file,
                            unit,
                            &field_ctx,
                            Target::Type(ty.clone()),
                            "uses-type",
                            node.byte_range(),
                            limits,
                        );
                    }
                }
            }
            continue;
        } else if matches!(
            kind,
            "struct_specifier" | "union_specifier" | "enum_specifier"
        ) {
            if node.child_by_field_name("body").is_some()
                && let Some(name) = node
                    .child_by_field_name("name")
                    .and_then(|n| identifier(file, n))
            {
                let graph_kind = match kind {
                    "struct_specifier" => "struct",
                    "union_specifier" => "union",
                    _ => "enum",
                };
                if let Some(index) = symbol(
                    engine,
                    file,
                    unit,
                    &ctx,
                    node,
                    name,
                    graph_kind,
                    Role::Other,
                    false,
                    true,
                    false,
                    None,
                    None,
                ) {
                    ctx.parent = unit.symbols[index].id.clone();
                }
            }
        } else if kind == "type_definition" {
            if let Some(name) = node
                .child_by_field_name("declarator")
                .and_then(|n| decl_name(file, n))
            {
                symbol(
                    engine,
                    file,
                    unit,
                    &ctx,
                    node,
                    name,
                    "type",
                    Role::Other,
                    false,
                    true,
                    false,
                    None,
                    None,
                );
            }
        } else if kind == "message_expression" {
            if let Some(receiver) = node
                .child_by_field_name("receiver")
                .and_then(|n| identifier(file, n))
                && let Some(selector) = message_selector(file, node)
            {
                relation(
                    engine,
                    file,
                    unit,
                    &ctx,
                    Target::Message { receiver, selector },
                    "calls",
                    node.byte_range(),
                    limits,
                );
            }
        } else if kind == "call_expression" {
            if let Some(name) = node
                .child_by_field_name("function")
                .and_then(|n| identifier(file, n))
            {
                let count = node
                    .child_by_field_name("arguments")
                    .map(nodes)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|n| n.kind() != "comment")
                    .count();
                relation(
                    engine,
                    file,
                    unit,
                    &ctx,
                    Target::Function(name, count),
                    "calls",
                    node.byte_range(),
                    limits,
                );
            }
        } else if kind == "type_identifier" {
            if let Some(name) = identifier(file, node) {
                relation(
                    engine,
                    file,
                    unit,
                    &ctx,
                    Target::Type(name),
                    "uses-type",
                    node.byte_range(),
                    limits,
                );
            }
        } else if matches!(kind, "block_literal" | "block_expression") {
            // Anonymous blocks have no stable named owner and may escape the current invocation.
            continue;
        }
        pending.extend(
            nodes(node)
                .into_iter()
                .rev()
                .map(|child| (child, ctx.clone())),
        );
    }
}
