use super::*;
fn container(kind: &str) -> Option<&'static str> {
    match kind {
        "struct_declaration" => Some("struct"),
        "union_declaration" => Some("union"),
        "enum_declaration" => Some("enum"),
        "opaque_declaration" => Some("opaque"),
        "error_set_declaration" => Some("error"),
        _ => None,
    }
}
fn public(file: &SourceFile, node: Node<'_>) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| !child.is_named() && text(file, child) == "pub")
}
fn parameters(node: Node<'_>) -> Vec<Node<'_>> {
    direct(node, "parameters").map(children).unwrap_or_default()
}
fn import_specifier(file: &SourceFile, node: Node<'_>) -> Option<String> {
    if node.kind() != "builtin_function" {
        return None;
    }
    let builtin = direct(node, "builtin_identifier")?;
    if text(file, builtin) != "@import" {
        return None;
    }
    direct(node, "arguments")
        .and_then(|args| direct(args, "string"))
        .and_then(|string| string_literal(&file.text, string))
}
fn value_type(file: &SourceFile, node: Node<'_>, ctx: &Context) -> Option<String> {
    if let Some(path) = name_path(file, node) {
        return Some(path.join("."));
    }
    if node.kind() == "builtin_function"
        && text(file, node).trim() == "@This()"
        && !ctx.prefix.is_empty()
    {
        return Some(ctx.prefix.clone());
    }
    for child in children(node) {
        if matches!(
            child.kind(),
            "pointer_type" | "type_expression" | "primary_type_expression" | "nullable_type"
        ) && let Some(value) = value_type(file, child, ctx)
        {
            return Some(value);
        }
    }
    None
}
pub(super) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    tree: &Tree,
    module: &mut Module,
    known: &BTreeSet<String>,
    limits: (usize, usize),
) {
    let root = Context {
        parent: module.id.clone(),
        prefix: String::new(),
        scope: 0,
        callable: None,
        local: false,
        generic: BTreeSet::new(),
    };
    let mut pending = vec![(tree.root_node(), root)];
    while let Some((node, mut ctx)) = pending.pop() {
        if module.structure_limited {
            break;
        }
        let kind = node.kind();
        if matches!(
            kind,
            "comment"
                | "line_comment"
                | "doc_comment"
                | "string"
                | "multiline_string"
                | "character"
        ) {
            continue;
        }
        if kind == "variable_declaration" {
            let parts = children(node);
            let Some(name_node) = parts.iter().find(|n| n.kind() == "identifier") else {
                continue;
            };
            let Some(name) =
                name_path(file, *name_node).and_then(|p| (p.len() == 1).then(|| p[0].clone()))
            else {
                continue;
            };
            let value = parts.iter().rev().copied().find(|child| {
                child.start_byte() > name_node.end_byte()
                    && !matches!(
                        child.kind(),
                        "byte_alignment" | "address_space" | "link_section"
                    )
            });
            if let Some(specifier) = value.and_then(|value| import_specifier(file, value)) {
                import(
                    engine,
                    module,
                    &ctx,
                    name,
                    import_paths(&file.path, &specifier, known, Dialect::Zig),
                    node.byte_range(),
                );
                continue;
            }
            let aggregate =
                value.and_then(|value| container(value.kind()).map(|kind| (value, kind)));
            if let Some((_value, graph_kind)) = aggregate {
                if let Some(index) = symbol(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name,
                    graph_kind,
                    0,
                    Some(0),
                    public(file, node),
                    None,
                    false,
                ) {
                    ctx.parent = module.symbols[index].id.clone();
                    ctx.prefix = module.symbols[index].qualified.clone();
                    ctx.scope = module.scope(ctx.scope);
                    ctx.local = false;
                }
            } else if ctx.local {
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|ty| value_type(file, ty, &ctx))
                    .or_else(|| {
                        value
                            .filter(|value| value.kind() == "struct_initializer")
                            .and_then(|value| {
                                children(value)
                                    .into_iter()
                                    .find_map(|child| value_type(file, child, &ctx))
                            })
                    });
                module.bind(
                    ctx.scope,
                    name,
                    node.start_byte(),
                    ty.map_or(Binding::Unknown, Binding::Typed),
                );
            } else {
                let alias = value.and_then(|value| name_path(file, value));
                if let Some(index) = symbol(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name,
                    "constant",
                    0,
                    Some(0),
                    public(file, node),
                    alias,
                    false,
                ) {
                    if let Some(ty) = node.child_by_field_name("type") {
                        let mut value_ctx = ctx.clone();
                        value_ctx.parent = module.symbols[index].id.clone();
                        type_relation(engine, file, module, &value_ctx, ty, limits);
                    }
                }
            }
        } else if kind == "function_declaration" {
            let Some(name) = node
                .child_by_field_name("name")
                .and_then(|node| name_path(file, node))
                .and_then(|path| (path.len() == 1).then(|| path[0].clone()))
            else {
                continue;
            };
            let params = parameters(node);
            let minimum = params
                .iter()
                .filter(|param| param.kind() == "parameter")
                .count();
            let maximum = if params
                .iter()
                .any(|param| text(file, *param).contains("..."))
            {
                None
            } else {
                Some(minimum)
            };
            let receiver_parameter = params
                .first()
                .and_then(|param| param.child_by_field_name("name"))
                .is_some_and(|name| text(file, name) == "self");
            if let Some(index) = symbol(
                engine,
                file,
                module,
                &ctx,
                node,
                name,
                if ctx.prefix.is_empty() {
                    "function"
                } else {
                    "method"
                },
                minimum,
                maximum,
                public(file, node),
                None,
                receiver_parameter,
            ) {
                ctx.parent = module.symbols[index].id.clone();
                ctx.callable = Some(ctx.parent.clone());
                ctx.local = true;
                ctx.scope = module.scope(ctx.scope);
                for parameter in params {
                    if let Some(name) = parameter.child_by_field_name("name") {
                        let name = text(file, name).to_owned();
                        let ty = parameter
                            .child_by_field_name("type")
                            .and_then(|ty| value_type(file, ty, &ctx));
                        if text(file, parameter).trim_start().starts_with("comptime") {
                            ctx.generic.insert(name.clone());
                        }
                        module.bind(
                            ctx.scope,
                            name,
                            0,
                            ty.map_or(Binding::Unknown, Binding::Typed),
                        );
                    }
                }
                if let Some(ty) = node.child_by_field_name("type") {
                    type_relation(engine, file, module, &ctx, ty, limits);
                }
            }
        } else if kind == "block" {
            ctx.scope = module.scope(ctx.scope);
            ctx.local = true;
        } else if kind == "container_field" {
            if let Some(name) = node
                .child_by_field_name("name")
                .and_then(|node| name_path(file, node))
                .and_then(|path| (path.len() == 1).then(|| path[0].clone()))
                && let Some(index) = symbol(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name,
                    "field",
                    0,
                    Some(0),
                    true,
                    None,
                    false,
                )
                && let Some(ty) = node.child_by_field_name("type")
            {
                let mut field_ctx = ctx.clone();
                field_ctx.parent = module.symbols[index].id.clone();
                type_relation(engine, file, module, &field_ctx, ty, limits);
            }
        } else if kind == "parameter" {
            if let Some(ty) = node.child_by_field_name("type") {
                type_relation(engine, file, module, &ctx, ty, limits);
            }
        } else if kind == "call_expression" {
            if let Some(function) = node.child_by_field_name("function")
                && let Some(path) = name_path(file, function)
            {
                let arity = children(node)
                    .into_iter()
                    .filter(|child| child.id() != function.id() && child.kind() != "comment")
                    .count();
                relation(
                    engine,
                    file,
                    module,
                    &ctx,
                    path,
                    "calls",
                    arity,
                    node.byte_range(),
                    limits,
                );
            }
        } else if kind == "struct_initializer" {
            if let Some(ty) = children(node)
                .into_iter()
                .find(|child| child.kind() != "initializer_list")
            {
                type_relation(engine, file, module, &ctx, ty, limits);
            }
        } else if kind == "using_namespace_declaration" {
            engine.limitation("zig-usingnamespace: implicit namespace injection is not expanded");
        }
        pending.extend(
            children(node)
                .into_iter()
                .rev()
                .map(|child| (child, ctx.clone())),
        );
    }
}
