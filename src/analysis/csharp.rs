//! Static C# CST declarations, namespace imports and conservative call candidates.
use super::{
    Engine, Focus, php::common::*, polyglot::parse_tree, script::ScriptAnalysis, source::SourceFile,
};
use std::collections::BTreeSet;
use tree_sitter::{Node, Tree};

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    analyze(engine, focus, Flavor::Csharp, extract)
}
fn type_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "class_declaration" => Some("class"),
        "struct_declaration" => Some("struct"),
        "interface_declaration" => Some("interface"),
        "record_declaration" => Some("record"),
        "enum_declaration" => Some("enum"),
        "delegate_declaration" => Some("delegate"),
        _ => None,
    }
}
fn modifier(file: &SourceFile, node: Node<'_>, value: &str) -> bool {
    children(node)
        .iter()
        .any(|n| n.kind() == "modifier" && text(file, *n) == value)
}
fn name_text(file: &SourceFile, node: Node<'_>) -> String {
    if node.kind() == "generic_name" {
        return children(node)
            .into_iter()
            .find(|n| n.kind() == "identifier")
            .map_or(String::new(), |n| {
                text(file, n).trim_start_matches('@').into()
            });
    }
    compact(text(file, node)).trim_start_matches('@').into()
}
fn arity(arguments: Option<Node<'_>>) -> Option<usize> {
    let Some(arguments) = arguments else {
        return Some(0);
    };
    let args: Vec<_> = children(arguments)
        .into_iter()
        .filter(|n| n.kind() == "argument")
        .collect();
    if args.iter().any(|n| n.child_by_field_name("name").is_some()) {
        return None;
    }
    Some(args.len())
}
fn parameter_arity(file: &SourceFile, parameters: Option<Node<'_>>) -> (usize, Option<usize>) {
    let mut min = 0;
    let mut max = 0;
    let mut variadic = false;
    if let Some(parameters) = parameters {
        for p in children(parameters)
            .into_iter()
            .filter(|n| n.kind() == "parameter")
        {
            let mut cursor = p.walk();
            let optional = p.children(&mut cursor).any(|n| n.kind() == "=");
            let params = children(p)
                .iter()
                .any(|n| n.kind() == "modifier" && text(file, *n) == "params");
            if params {
                variadic = true;
            } else {
                max += 1;
                if !optional {
                    min += 1;
                }
            }
        }
    }
    (min, (!variadic).then_some(max))
}
fn type_parameters(file: &SourceFile, node: Node<'_>, scopes: &mut [Scope], scope: usize) {
    for list in children(node)
        .into_iter()
        .filter(|n| n.kind() == "type_parameter_list")
    {
        for parameter in children(list) {
            if let Some(name) = parameter.child_by_field_name("name").or_else(|| {
                children(parameter)
                    .into_iter()
                    .find(|n| n.kind() == "identifier")
            }) {
                scopes[scope]
                    .generics
                    .insert(text(file, name).trim_start_matches('@').into());
            }
        }
    }
}
fn receiver(file: &SourceFile, node: Node<'_>, ctx: &Context, scopes: &[Scope]) -> Receiver {
    let value = text(file, node);
    if value == "this" {
        return Receiver::This;
    }
    if value == "base" {
        return Receiver::Parent;
    }
    if matches!(node.kind(), "identifier" | "generic_name") {
        let name = name_text(file, node);
        if generic(scopes, ctx.scope, &name) {
            return Receiver::Unknown;
        }
        return match binding(scopes, ctx.scope, &name) {
            Some(Some(ty)) => Receiver::Typed(ty.clone()),
            Some(None) => Receiver::Unknown,
            None => Receiver::Named(name),
        };
    }
    if node.kind() == "member_access_expression" {
        if node
            .child_by_field_name("expression")
            .is_some_and(|n| text(file, n) == "this")
            && let Some(name) = node.child_by_field_name("name")
        {
            return Receiver::Field(name_text(file, name));
        }
        // A dotted name is a static type candidate only if its leading name is not a value binding.
        let value = compact(value);
        let first = value.split('.').next().unwrap_or(&value);
        if binding(scopes, ctx.scope, first).is_none()
            && value
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '@'))
        {
            return Receiver::Named(value);
        }
    }
    if matches!(node.kind(), "qualified_name" | "alias_qualified_name") {
        return scoped_type(scopes, ctx.scope, value).map_or(Receiver::Unknown, Receiver::Named);
    }
    if node.kind() == "object_creation_expression" {
        return node
            .child_by_field_name("type")
            .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)))
            .map_or(Receiver::Unknown, Receiver::Typed);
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
    if matches!(
        node.kind(),
        "comment"
            | "documentation_comment"
            | "string_literal"
            | "verbatim_string_literal"
            | "raw_string_literal"
            | "character_literal"
    ) {
        return;
    }
    if matches!(
        node.kind(),
        "lambda_expression" | "anonymous_method_expression"
    ) {
        module.unknown += 1;
        return;
    }
    if node.kind() == "namespace_declaration" {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let value = compact(text(file, name)).replace("global::", "");
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            value,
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
        ctx.namespace = module.symbols[id].qualified.clone();
        ctx.owner = None;
        ctx.callable = None;
        ctx.namespace_range = node.byte_range();
        ctx.scope = new_scope(scopes, ctx.scope);
        if let Some(body) = node.child_by_field_name("body") {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    if let Some(kind) = type_kind(node.kind()) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let parameters = children(node)
            .into_iter()
            .find(|n| n.kind() == "type_parameter_list");
        let signature = parameters.map_or("", |n| text(file, n));
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            name_text(file, name),
            kind,
            signature,
            0,
            Some(0),
            modifier(file, node, "static"),
            modifier(file, node, "partial"),
            None,
        ) else {
            return;
        };
        ctx.parent = module.symbols[id].id.clone();
        ctx.owner = Some(id);
        ctx.callable = None;
        ctx.scope = new_scope(scopes, ctx.scope);
        type_parameters(file, node, scopes, ctx.scope);
        if let Some(body) = node.child_by_field_name("body") {
            register_fields(file, body, scopes, ctx.scope);
        }
        for base_list in children(node)
            .into_iter()
            .filter(|n| n.kind() == "base_list")
        {
            for base in children(base_list)
                .into_iter()
                .filter(|n| n.kind() != "argument_list")
            {
                let base = if base.kind() == "primary_constructor_base_type" {
                    children(base)
                        .into_iter()
                        .find(|n| n.kind() != "argument_list")
                        .unwrap_or(base)
                } else {
                    base
                };
                if let Some(ty) = scoped_type(scopes, ctx.scope, text(file, base)) {
                    module.symbols[id].supers.push(ty.clone());
                    enqueue(
                        engine,
                        file,
                        module,
                        budget,
                        &ctx,
                        Target::Base(ty),
                        "extends",
                        base.byte_range(),
                    );
                }
            }
        }
        if let Some(parameters) = children(node)
            .into_iter()
            .find(|n| n.kind() == "parameter_list")
        {
            let (minimum, maximum) = parameter_arity(file, Some(parameters));
            let constructor = declare(
                engine,
                file,
                module,
                &ctx,
                parameters,
                module.symbols[id].name.clone(),
                "constructor",
                text(file, parameters),
                minimum,
                maximum,
                false,
                false,
                None,
            );
            for parameter in children(parameters)
                .into_iter()
                .filter(|n| n.kind() == "parameter")
            {
                if let Some(name) = parameter.child_by_field_name("name") {
                    let ty = parameter
                        .child_by_field_name("type")
                        .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                    scopes[ctx.scope]
                        .bindings
                        .insert(name_text(file, name), ty.clone());
                    if kind == "record" {
                        declare(
                            engine,
                            file,
                            module,
                            &ctx,
                            parameter,
                            name_text(file, name),
                            "property",
                            "",
                            0,
                            Some(0),
                            false,
                            false,
                            ty,
                        );
                    }
                    if let Some(type_node) = parameter.child_by_field_name("type") {
                        let mut type_ctx = ctx.clone();
                        if let Some(ctor) = constructor {
                            type_ctx.parent = module.symbols[ctor].id.clone();
                        }
                        types(engine, file, module, budget, scopes, &type_ctx, type_node);
                    }
                }
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    if matches!(
        node.kind(),
        "method_declaration"
            | "constructor_declaration"
            | "local_function_statement"
            | "destructor_declaration"
    ) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let kind = match node.kind() {
            "constructor_declaration" => "constructor",
            "local_function_statement" => "function",
            _ => "method",
        };
        let parameters = node.child_by_field_name("parameters");
        let (min, max) = parameter_arity(file, parameters);
        let generic_signature = children(node)
            .into_iter()
            .find(|n| n.kind() == "type_parameter_list")
            .map_or("", |n| text(file, n));
        let signature = format!(
            "{}{}",
            generic_signature,
            parameters.map_or("", |n| text(file, n))
        );
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            name_text(file, name),
            kind,
            &signature,
            min,
            max,
            modifier(file, node, "static"),
            false,
            None,
        ) else {
            return;
        };
        ctx.parent = module.symbols[id].id.clone();
        ctx.callable = Some(id);
        ctx.scope = new_scope(scopes, ctx.scope);
        type_parameters(file, node, scopes, ctx.scope);
        if let Some(parameters) = parameters {
            for p in children(parameters)
                .into_iter()
                .filter(|n| n.kind() == "parameter")
            {
                if let Some(name) = p.child_by_field_name("name") {
                    let ty = p
                        .child_by_field_name("type")
                        .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                    scopes[ctx.scope].bindings.insert(name_text(file, name), ty);
                    if let Some(type_node) = p.child_by_field_name("type") {
                        types(engine, file, module, budget, scopes, &ctx, type_node);
                    }
                }
            }
        }
        if let Some(returns) = node
            .child_by_field_name("returns")
            .or_else(|| node.child_by_field_name("type"))
        {
            types(engine, file, module, budget, scopes, &ctx, returns);
        }
        if let Some(initializer) = children(node)
            .into_iter()
            .find(|n| n.kind() == "constructor_initializer")
        {
            let recv = if text(file, initializer)
                .trim_start_matches(':')
                .trim_start()
                .starts_with("base")
            {
                Receiver::Parent
            } else {
                Receiver::This
            };
            let args = children(initializer)
                .into_iter()
                .find(|n| n.kind() == "argument_list");
            enqueue(
                engine,
                file,
                module,
                budget,
                &ctx,
                Target::Call {
                    receiver: recv,
                    name: String::new(),
                    arity: arity(args),
                    constructor: true,
                    static_only: false,
                },
                "calls",
                initializer.byte_range(),
            );
        }
        if let Some(body) = node.child_by_field_name("body") {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    match node.kind() {
        "using_directive" => {
            if let Some(import) = import(file, node, ctx.namespace_range.clone()) {
                if module.imports.len() < engine.input.config.max_nodes {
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
                        node.byte_range(),
                    );
                    module.imports.push(import);
                } else {
                    module.limited = true;
                }
            }
            return;
        }
        "property_declaration" | "event_declaration" => {
            if let Some(name) = node.child_by_field_name("name") {
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                if let Some(id) = declare(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name_text(file, name),
                    "property",
                    "",
                    0,
                    Some(0),
                    modifier(file, node, "static"),
                    false,
                    ty,
                ) {
                    ctx.parent = module.symbols[id].id.clone();
                    if let Some(type_node) = node.child_by_field_name("type") {
                        types(engine, file, module, budget, scopes, &ctx, type_node);
                    }
                    if let Some(accessors) = node.child_by_field_name("accessors") {
                        walk(engine, file, module, budget, scopes, accessors, ctx.clone());
                    }
                    if let Some(value) = node.child_by_field_name("value") {
                        walk(engine, file, module, budget, scopes, value, ctx);
                    }
                }
            }
            return;
        }
        "field_declaration" | "event_field_declaration" => {
            for declaration in children(node)
                .into_iter()
                .filter(|n| n.kind() == "variable_declaration")
            {
                let ty = declaration
                    .child_by_field_name("type")
                    .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                for variable in children(declaration)
                    .into_iter()
                    .filter(|n| n.kind() == "variable_declarator")
                {
                    if let Some(name) = variable.child_by_field_name("name")
                        && let Some(id) = declare(
                            engine,
                            file,
                            module,
                            &ctx,
                            node,
                            name_text(file, name),
                            "field",
                            "",
                            0,
                            Some(0),
                            modifier(file, node, "static"),
                            false,
                            ty.clone(),
                        )
                    {
                        let mut field_ctx = ctx.clone();
                        field_ctx.parent = module.symbols[id].id.clone();
                        if let Some(type_node) = declaration.child_by_field_name("type") {
                            types(engine, file, module, budget, scopes, &field_ctx, type_node);
                        }
                        for value in children(variable)
                            .into_iter()
                            .filter(|n| Some(*n) != variable.child_by_field_name("name"))
                        {
                            walk(
                                engine,
                                file,
                                module,
                                budget,
                                scopes,
                                value,
                                field_ctx.clone(),
                            );
                        }
                    }
                }
            }
            return;
        }
        "variable_declaration" => {
            let type_node = node.child_by_field_name("type");
            let declared = type_node.and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
            if let Some(type_node) = type_node {
                types(engine, file, module, budget, scopes, &ctx, type_node);
            }
            for variable in children(node)
                .into_iter()
                .filter(|n| n.kind() == "variable_declarator")
            {
                if let Some(name) = variable.child_by_field_name("name") {
                    let initializer = children(variable).into_iter().find(|n| {
                        Some(*n) != variable.child_by_field_name("name")
                            && n.kind() != "bracketed_argument_list"
                    });
                    let inferred = initializer
                        .filter(|n| n.kind() == "object_creation_expression")
                        .and_then(|n| n.child_by_field_name("type"))
                        .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                    scopes[ctx.scope]
                        .bindings
                        .insert(name_text(file, name), declared.clone().or(inferred));
                    if let Some(initializer) = initializer {
                        walk(
                            engine,
                            file,
                            module,
                            budget,
                            scopes,
                            initializer,
                            ctx.clone(),
                        );
                    }
                }
            }
            return;
        }
        "assignment_expression" => {
            if let (Some(left), Some(right)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) {
                walk(engine, file, module, budget, scopes, right, ctx.clone());
                if left.kind() == "identifier" {
                    let name = name_text(file, left);
                    if binding(scopes, ctx.scope, &name).is_none() {
                        scopes[ctx.scope].bindings.insert(name, None);
                    }
                } else {
                    walk(engine, file, module, budget, scopes, left, ctx);
                }
                return;
            }
        }
        "invocation_expression" => {
            if let Some(function) = node.child_by_field_name("function") {
                let candidate = if matches!(function.kind(), "identifier" | "generic_name") {
                    let name = name_text(file, function);
                    (binding(scopes, ctx.scope, &name).is_none()).then_some((
                        Receiver::Current,
                        name,
                        false,
                    ))
                } else if function.kind() == "member_access_expression" {
                    match (
                        function.child_by_field_name("expression"),
                        function.child_by_field_name("name"),
                    ) {
                        (Some(object), Some(name)) => {
                            let recv = receiver(file, object, &ctx, scopes);
                            let static_only = matches!(recv, Receiver::Named(_));
                            Some((recv, name_text(file, name), static_only))
                        }
                        _ => None,
                    }
                } else if function.kind() == "conditional_access_expression" {
                    let condition = function.child_by_field_name("condition");
                    let member = children(function)
                        .into_iter()
                        .find(|n| n.kind() == "member_binding_expression")
                        .and_then(|n| n.child_by_field_name("name"));
                    match (condition, member) {
                        (Some(object), Some(name)) => Some((
                            receiver(file, object, &ctx, scopes),
                            name_text(file, name),
                            false,
                        )),
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some((receiver, name, static_only)) = candidate {
                    enqueue(
                        engine,
                        file,
                        module,
                        budget,
                        &ctx,
                        Target::Call {
                            receiver,
                            name,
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
        }
        "object_creation_expression" => {
            if let Some(type_node) = node.child_by_field_name("type")
                && let Some(ty) = scoped_type(scopes, ctx.scope, text(file, type_node))
            {
                types(engine, file, module, budget, scopes, &ctx, type_node);
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Call {
                        receiver: Receiver::Named(ty),
                        name: String::new(),
                        arity: arity(node.child_by_field_name("arguments")),
                        constructor: true,
                        static_only: false,
                    },
                    "calls",
                    node.byte_range(),
                );
            }
        }
        "enum_member_declaration" => {
            if let Some(name) = node.child_by_field_name("name") {
                declare(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name_text(file, name),
                    "variant",
                    "",
                    0,
                    Some(0),
                    true,
                    false,
                    None,
                );
            }
        }
        "cast_expression" | "type_of_expression" | "sizeof_expression" | "default_expression" => {
            if let Some(type_node) = node.child_by_field_name("type") {
                types(engine, file, module, budget, scopes, &ctx, type_node);
            }
        }
        "foreach_statement" => {
            ctx.scope = new_scope(scopes, ctx.scope);
            if let Some(name) = node
                .child_by_field_name("left")
                .filter(|n| n.kind() == "identifier")
            {
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                scopes[ctx.scope].bindings.insert(name_text(file, name), ty);
            }
        }
        "catch_declaration" | "declaration_expression" | "declaration_pattern" => {
            if let Some(name) = node.child_by_field_name("name") {
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|n| scoped_type(scopes, ctx.scope, text(file, n)));
                scopes[ctx.scope].bindings.insert(name_text(file, name), ty);
            }
            if let Some(type_node) = node.child_by_field_name("type") {
                types(engine, file, module, budget, scopes, &ctx, type_node);
            }
        }
        "block" | "for_statement" | "catch_clause" => {
            ctx.scope = new_scope(scopes, ctx.scope);
        }
        _ => {}
    }
    let mut active = ctx;
    for child in children(node) {
        if child.kind() == "file_scoped_namespace_declaration" {
            if let Some(name) = child.child_by_field_name("name") {
                let value = compact(text(file, name));
                if let Some(id) = declare(
                    engine,
                    file,
                    module,
                    &active,
                    child,
                    value,
                    "namespace",
                    "",
                    0,
                    Some(0),
                    false,
                    false,
                    None,
                ) {
                    active.parent = module.symbols[id].id.clone();
                    active.namespace = module.symbols[id].qualified.clone();
                    active.namespace_range = child.start_byte()..file.text.len();
                    active.scope = new_scope(scopes, active.scope);
                }
            }
        } else {
            walk(engine, file, module, budget, scopes, child, active.clone());
        }
    }
}
fn register_fields(file: &SourceFile, body: Node<'_>, scopes: &mut [Scope], scope: usize) {
    for member in children(body) {
        if matches!(member.kind(), "property_declaration" | "event_declaration")
            && let Some(name) = member.child_by_field_name("name")
        {
            let ty = member
                .child_by_field_name("type")
                .and_then(|n| scoped_type(scopes, scope, text(file, n)));
            scopes[scope].bindings.insert(name_text(file, name), ty);
        } else if matches!(
            member.kind(),
            "field_declaration" | "event_field_declaration"
        ) {
            for declaration in children(member)
                .into_iter()
                .filter(|n| n.kind() == "variable_declaration")
            {
                let ty = declaration
                    .child_by_field_name("type")
                    .and_then(|n| scoped_type(scopes, scope, text(file, n)));
                for variable in children(declaration)
                    .into_iter()
                    .filter(|n| n.kind() == "variable_declarator")
                {
                    if let Some(name) = variable.child_by_field_name("name") {
                        scopes[scope]
                            .bindings
                            .insert(name_text(file, name), ty.clone());
                    }
                }
            }
        }
    }
}
fn types(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    scopes: &[Scope],
    ctx: &Context,
    node: Node<'_>,
) {
    if let Some(ty) = scoped_type(scopes, ctx.scope, text(file, node)) {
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
    let mut pending = children(node);
    while let Some(child) = pending.pop() {
        if child.kind() == "type_argument_list" {
            for arg in children(child) {
                types(engine, file, module, budget, scopes, ctx, arg);
            }
        } else {
            pending.extend(children(child));
        }
    }
}
fn import(file: &SourceFile, node: Node<'_>, scope: std::ops::Range<usize>) -> Option<Import> {
    let raw = text(file, node).trim();
    let global = raw.starts_with("global");
    let raw = raw
        .strip_prefix("global")
        .unwrap_or(raw)
        .trim_start()
        .strip_prefix("using")?
        .trim_start()
        .trim_end_matches(';')
        .trim();
    let (raw, kind) = if let Some(rest) = raw.strip_prefix("static ") {
        (rest, ImportKind::Static)
    } else {
        (raw, ImportKind::Namespace)
    };
    let (alias, name) = if let Some((alias, name)) = raw.split_once('=') {
        (
            Some(alias.trim().trim_start_matches('@').into()),
            name.trim(),
        )
    } else {
        (None, raw)
    };
    let name = normalized_type(name)?
        .replace("global::", "")
        .replace("::", ".");
    Some(Import {
        name,
        alias,
        kind,
        scope,
        global,
        span: node.byte_range(),
    })
}
pub(crate) fn dependency_paths(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(source, Flavor::Csharp.grammar(), "C#") else {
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
    let mut names = BTreeSet::new();
    let mut namespaces = BTreeSet::new();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if node.kind() == "using_directive"
            && let Some(import) = import(&file, node, 0..source.len())
        {
            if import.kind == ImportKind::Namespace && import.alias.is_none() {
                namespaces.insert(import.name.replace('.', "/"));
            } else if let Some(name) = import.name.rsplit('.').next() {
                names.insert(name.to_string());
            }
        }
        if node.kind() == "identifier" && names.len() < 4096 {
            names.insert(name_text(&file, node));
        }
        pending.extend(children(node));
    }
    let directory = path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut result: Vec<_> = known
        .iter()
        .filter(|candidate| candidate.as_str() != path && Flavor::Csharp.accepts(candidate))
        .filter(|candidate| {
            let candidate_dir = candidate.rsplit_once('/').map_or("", |(d, _)| d);
            candidate_dir == directory
                || namespaces
                    .iter()
                    .any(|ns| candidate_dir == ns || candidate_dir.ends_with(&format!("/{ns}")))
                || candidate
                    .rsplit('/')
                    .next()
                    .and_then(|n| n.rsplit_once('.'))
                    .is_some_and(|(stem, _)| names.contains(stem))
        })
        .cloned()
        .collect();
    result.sort_by_key(|candidate| {
        (
            candidate.rsplit_once('/').map_or("", |(d, _)| d) != directory,
            candidate.clone(),
        )
    });
    result.truncate(128);
    result
}
