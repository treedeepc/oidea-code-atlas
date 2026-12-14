use super::*;
fn delimiter(node: Node<'_>) -> Option<usize> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|child| matches!(child.kind(), ":" | "::" | ":="))
        .map(|child| child.start_byte())
}
fn declared_names(file: &SourceFile, node: Node<'_>) -> Vec<String> {
    let end = delimiter(node).unwrap_or(node.end_byte());
    children(node)
        .into_iter()
        .filter(|child| child.end_byte() <= end)
        .filter_map(|child| name_path(file, child))
        .filter(|path| path.len() == 1)
        .map(|path| path[0].clone())
        .collect()
}
fn call_path(file: &SourceFile, node: Node<'_>) -> Option<(Vec<String>, Range<usize>)> {
    let mut path = name_path(file, node.child_by_field_name("function")?)?;
    let mut current = node;
    for _ in 0..16 {
        let Some(parent) = current.parent().filter(|p| p.kind() == "member_expression") else {
            break;
        };
        let parts = children(parent);
        if parts.len() != 2 || parts[1].id() != current.id() {
            break;
        }
        let mut prefix = name_path(file, parts[0])?;
        prefix.extend(path);
        path = prefix;
        current = parent;
    }
    Some((path, current.byte_range()))
}
fn declaration_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "struct_declaration" => "struct",
        "union_declaration" => "union",
        "enum_declaration" => "enum",
        "bit_field_declaration" => "struct",
        "procedure_declaration" => "function",
        "overloaded_procedure_declaration" => "function",
        "const_declaration" | "const_type_declaration" => "constant",
        "var_declaration" | "variable_declaration" => "variable",
        _ => return None,
    }
    .into()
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
    for node in children(tree.root_node()) {
        if node.kind() == "package_declaration" {
            if let Some(name) = children(node).into_iter().find_map(|n| name_path(file, n)) {
                module.namespace = name.join(".");
            }
        }
    }
    let mut pending = vec![(tree.root_node(), root)];
    while let Some((node, mut ctx)) = pending.pop() {
        if module.structure_limited {
            break;
        }
        let kind = node.kind();
        if matches!(
            kind,
            "comment" | "line_comment" | "block_comment" | "string" | "character"
        ) {
            continue;
        }
        if kind == "import_declaration" {
            if let Some(specifier) =
                direct(node, "string").and_then(|n| string_literal(&file.text, n))
            {
                let alias = node
                    .child_by_field_name("alias")
                    .map(|n| text(file, n).to_owned())
                    .unwrap_or_else(|| {
                        specifier
                            .rsplit('/')
                            .next()
                            .unwrap_or(&specifier)
                            .rsplit(':')
                            .next()
                            .unwrap_or(&specifier)
                            .into()
                    });
                import(
                    engine,
                    module,
                    &ctx,
                    alias,
                    import_paths(&file.path, &specifier, known, Dialect::Odin),
                    node.byte_range(),
                );
            }
            continue;
        }
        if kind == "overloaded_procedure_declaration" {
            for name in declared_names(file, node) {
                module.bind(ctx.scope, name, 0, Binding::Unknown);
            }
            engine.limitation("odin-overload-set: procedure groups remain unresolved without compiler overload selection");
            continue;
        }
        if let Some(graph_kind) = declaration_kind(kind) {
            let names = declared_names(file, node);
            let procedure = direct(node, "procedure");
            let parameters = procedure.and_then(|n| direct(n, "parameters"));
            let params = parameters.map(children).unwrap_or_default();
            let mut minimum = 0usize;
            let mut maximum = Some(0usize);
            for parameter in &params {
                let count = declared_names(file, *parameter).len().max(1);
                if parameter.kind() != "default_parameter" && !text(file, *parameter).contains('=')
                {
                    minimum += count
                }
                maximum = maximum.map(|max| max + count);
                if text(file, *parameter).contains("..") {
                    maximum = None
                }
            }
            let public = !direct(node, "attributes")
                .is_some_and(|attributes| text(file, attributes).contains("private"));
            let split = delimiter(node).unwrap_or(node.end_byte());
            let value = children(node)
                .into_iter()
                .find(|child| child.start_byte() > split && child.kind() != "type");
            let alias = if graph_kind == "constant" {
                value.and_then(|value| name_path(file, value))
            } else {
                None
            };
            for name in names {
                let is_callable = graph_kind == "function";
                if ctx.local && !is_callable {
                    let ty = direct(node, "type")
                        .and_then(|node| name_path(file, node))
                        .map(|parts| parts.join("."));
                    module.bind(
                        ctx.scope,
                        name,
                        node.start_byte(),
                        ty.map_or(Binding::Unknown, Binding::Typed),
                    );
                    continue;
                }
                if let Some(index) = symbol(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name,
                    graph_kind,
                    minimum,
                    maximum,
                    public,
                    alias.clone(),
                    false,
                ) {
                    let item = &module.symbols[index];
                    let id = item.id.clone();
                    let qname = item.qualified.clone();
                    if is_callable {
                        ctx.parent = id.clone();
                        ctx.callable = Some(id);
                        ctx.local = true;
                        ctx.scope = module.scope(ctx.scope);
                        for parameter in &params {
                            let names = declared_names(file, *parameter);
                            let ty =
                                direct(*parameter, "type").and_then(|node| name_path(file, node));
                            if text(file, *parameter).contains('$') {
                                ctx.generic.extend(names.iter().cloned());
                            }
                            for name in names {
                                module.bind(
                                    ctx.scope,
                                    name,
                                    0,
                                    ty.as_ref().map_or(Binding::Unknown, |parts| {
                                        Binding::Typed(parts.join("."))
                                    }),
                                );
                            }
                        }
                    } else if matches!(graph_kind, "struct" | "union" | "enum") {
                        ctx.parent = id;
                        ctx.prefix = qname;
                        ctx.scope = module.scope(ctx.scope);
                        if let Some(poly) = direct(node, "polymorphic_parameters") {
                            for child in children(poly) {
                                if let Some(path) = name_path(file, child) {
                                    ctx.generic.extend(path);
                                }
                            }
                        }
                    } else if let Some(value) = value {
                        let mut value_ctx = ctx.clone();
                        value_ctx.parent = id;
                        type_relation(engine, file, module, &value_ctx, value, limits);
                    }
                }
            }
        } else if kind == "block" {
            ctx.scope = module.scope(ctx.scope);
            ctx.local = true;
        } else if kind == "field" {
            for name in declared_names(file, node) {
                if let Some(index) = symbol(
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
                ) {
                    let mut field_ctx = ctx.clone();
                    field_ctx.parent = module.symbols[index].id.clone();
                    if let Some(ty) = direct(node, "type") {
                        type_relation(engine, file, module, &field_ctx, ty, limits);
                    }
                }
            }
        } else if kind == "assignment_statement" {
            let mut cursor = node.walk();
            let operator = node
                .children(&mut cursor)
                .find(|child| matches!(child.kind(), ":=" | "=" | "+=" | "-=" | "*=" | "/="));
            if let Some(operator) = operator {
                for name in children(node)
                    .into_iter()
                    .filter(|child| child.end_byte() <= operator.start_byte())
                    .filter_map(|child| name_path(file, child))
                    .filter(|path| path.len() == 1)
                {
                    let mut scope = ctx.scope;
                    if operator.kind() != ":=" {
                        while !module.scopes[scope].bindings.contains_key(&name[0]) {
                            let Some(parent) = module.scopes[scope].parent else {
                                break;
                            };
                            scope = parent;
                        }
                    }
                    module.bind(scope, name[0].clone(), node.start_byte(), Binding::Unknown);
                }
            }
        } else if kind == "call_expression" {
            if let Some((function, span)) = call_path(file, node) {
                let mut cursor = node.walk();
                let arity = node.children_by_field_name("argument", &mut cursor).count();
                relation(
                    engine, file, module, &ctx, function, "calls", arity, span, limits,
                );
            }
        } else if kind == "type" {
            type_relation(engine, file, module, &ctx, node, limits);
            continue;
        } else if kind == "procedure" && ctx.callable.is_none() {
            // Procedure values do not inherit a named function's identity.
            continue;
        } else if kind == "selector_call_expression" {
            engine.limitation("odin-selector-call: selector-call rewriting and implicit receiver binding are not inferred");
            continue;
        }
        pending.extend(
            children(node)
                .into_iter()
                .rev()
                .map(|child| (child, ctx.clone())),
        );
    }
}
