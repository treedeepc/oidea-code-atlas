//! Shared CST walk for Dart, Swift and Scala. Every relation is an unambiguous
//! supplied-source candidate; no compiler, build file or runtime code is executed.
use crate::analysis::{Engine, php::common::*, polyglot::parse_tree, source::SourceFile};
use std::collections::BTreeSet;
use tree_sitter::{Node, Tree};

fn field<'a>(node: Node<'a>, name: &str) -> Option<Node<'a>> {
    node.child_by_field_name(name)
}
fn child<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    children(node).into_iter().find(|n| n.kind() == kind)
}
fn name(file: &SourceFile, node: Node<'_>) -> String {
    compact(text(file, node))
        .trim_matches(char::from(96))
        .to_string()
}
fn simple(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "identifier" | "simple_identifier" | "type_identifier" | "operator_identifier"
    )
}
fn typelike(node: Node<'_>, flavor: Flavor) -> bool {
    match flavor {
        Flavor::Dart => node.kind() == "type",
        Flavor::Swift => matches!(
            node.kind(),
            "user_type"
                | "optional_type"
                | "array_type"
                | "dictionary_type"
                | "type_identifier"
                | "function_type"
                | "protocol_composition_type"
                | "existential_type"
                | "opaque_type"
        ),
        Flavor::Scala => {
            node.kind().ends_with("_type")
                || matches!(node.kind(), "type_identifier" | "stable_type_identifier")
        }
        _ => false,
    }
}
fn type_name(
    file: &SourceFile,
    node: Node<'_>,
    flavor: Flavor,
    scopes: &[Scope],
    scope: usize,
) -> Option<String> {
    let value = if flavor == Flavor::Scala && node.kind() == "generic_type" {
        field(node, "type").map_or(text(file, node), |n| text(file, n))
    } else {
        text(file, node)
    };
    let value = value
        .trim_start_matches("any ")
        .trim_start_matches("some ")
        .trim_end_matches('!');
    scoped_type(scopes, scope, value)
}
fn type_node(node: Node<'_>, flavor: Flavor) -> Option<Node<'_>> {
    field(node, "type")
        .filter(|n| typelike(*n, flavor))
        .or_else(|| children(node).into_iter().find(|n| typelike(*n, flavor)))
        .or_else(|| {
            child(node, "type_annotation")
                .and_then(|a| children(a).into_iter().find(|n| typelike(*n, flavor)))
        })
}
fn header_keyword(file: &SourceFile, node: Node<'_>, keyword: &str) -> bool {
    let end = field(node, "body").map_or(node.end_byte(), |n| n.start_byte());
    file.text[node.start_byte()..end]
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == keyword)
}
fn parameters(node: Node<'_>, flavor: Flavor) -> Vec<Node<'_>> {
    let mut result = Vec::new();
    let mut pending = vec![node];
    while let Some(n) = pending.pop() {
        if matches!(
            n.kind(),
            "parameter" | "class_parameter" | "formal_parameter"
        ) {
            result.push(n);
            continue;
        }
        let allowed = if n == node {
            true
        } else {
            match flavor {
                Flavor::Dart => matches!(
                    n.kind(),
                    "formal_parameter_list" | "optional_formal_parameters"
                ),
                Flavor::Swift => false,
                Flavor::Scala => matches!(n.kind(), "parameters" | "class_parameters"),
                _ => false,
            }
        };
        if allowed {
            pending.extend(children(n).into_iter().rev());
        }
    }
    result
}
fn parameter_name(node: Node<'_>) -> Option<Node<'_>> {
    field(node, "name")
        .filter(|n| simple(*n))
        .or_else(|| children(node).into_iter().find(|n| simple(*n)))
        .or_else(|| {
            children(node)
                .into_iter()
                .find(|n| matches!(n.kind(), "constructor_param" | "super_formal_parameter"))
                .and_then(|n| children(n).into_iter().find(|n| simple(*n)))
        })
}
fn parameter_arity(file: &SourceFile, node: Node<'_>, flavor: Flavor) -> (usize, Option<usize>) {
    let params = parameters(node, flavor);
    let max = params.len();
    if flavor == Flavor::Scala
        && children(node)
            .into_iter()
            .filter(|n| n.kind() == "parameters")
            .count()
            > 1
    {
        return (usize::MAX, Some(usize::MAX));
    }
    let mut min = max;
    let mut variadic = false;
    for p in params {
        let optional = field(p, "default_value").is_some()
            || p.next_sibling().is_some_and(|n| n.kind() == "=")
            || (flavor == Flavor::Dart
                && p.parent()
                    .is_some_and(|n| n.kind() == "optional_formal_parameters")
                && !text(file, p).trim_start().starts_with("required "));
        if optional {
            min = min.saturating_sub(1);
        }
        if text(file, p).contains("...")
            || type_node(p, flavor).is_some_and(|n| n.kind() == "repeated_parameter_type")
        {
            variadic = true;
            min = min.saturating_sub(1);
        }
    }
    (min, (!variadic).then_some(max))
}
fn generics(file: &SourceFile, node: Node<'_>, scopes: &mut [Scope], scope: usize) {
    for list in children(node)
        .into_iter()
        .filter(|n| n.kind() == "type_parameters")
    {
        for n in children(list) {
            if let Some(n) = field(n, "name")
                .filter(|n| simple(*n))
                .or_else(|| simple(n).then_some(n))
            {
                scopes[scope].generics.insert(name(file, n));
            } else if let Some(n) = children(n).into_iter().find(|n| simple(*n)) {
                scopes[scope].generics.insert(name(file, n));
            }
        }
    }
}
fn declaration_kind(file: &SourceFile, node: Node<'_>, flavor: Flavor) -> Option<&'static str> {
    match flavor {
        Flavor::Dart => match node.kind() {
            "class_declaration" | "extension_type_declaration" => Some("class"),
            "mixin_declaration" => Some("mixin"),
            "enum_declaration" => Some("enum"),
            "extension_declaration" => Some("extension"),
            _ => None,
        },
        Flavor::Swift => match node.kind() {
            "protocol_declaration" => Some("interface"),
            "class_declaration" => Some(
                match field(node, "declaration_kind")
                    .map(|n| text(file, n))
                    .unwrap_or("class")
                {
                    "struct" => "struct",
                    "enum" => "enum",
                    "extension" => "extension",
                    _ => "class",
                },
            ),
            _ => None,
        },
        Flavor::Scala => match node.kind() {
            "class_definition" => Some("class"),
            "trait_definition" => Some("trait"),
            "object_definition" | "package_object" => Some("object"),
            "enum_definition" => Some("enum"),
            _ => None,
        },
        _ => None,
    }
}
fn function_signature(node: Node<'_>, flavor: Flavor) -> Option<Node<'_>> {
    match flavor {
        Flavor::Dart => {
            if matches!(
                node.kind(),
                "function_declaration"
                    | "external_function_declaration"
                    | "local_function_declaration"
                    | "method_declaration"
                    | "declaration"
            ) {
                let mut pending = vec![node];
                while let Some(n) = pending.pop() {
                    if matches!(
                        n.kind(),
                        "function_signature"
                            | "constructor_signature"
                            | "constant_constructor_signature"
                            | "factory_constructor_signature"
                            | "getter_signature"
                            | "setter_signature"
                            | "operator_signature"
                    ) {
                        return Some(n);
                    }
                    pending.extend(children(n).into_iter().filter(|n| {
                        matches!(
                            n.kind(),
                            "method_signature"
                                | "function_signature"
                                | "constructor_signature"
                                | "constant_constructor_signature"
                                | "factory_constructor_signature"
                                | "getter_signature"
                                | "setter_signature"
                                | "operator_signature"
                        )
                    }));
                }
            }
            None
        }
        Flavor::Swift => matches!(
            node.kind(),
            "function_declaration" | "protocol_function_declaration" | "init_declaration"
        )
        .then_some(node),
        Flavor::Scala => {
            matches!(node.kind(), "function_definition" | "function_declaration").then_some(node)
        }
        _ => None,
    }
}
fn argument_count(node: Option<Node<'_>>, flavor: Flavor) -> Option<usize> {
    let Some(node) = node else { return Some(0) };
    if matches!(node.kind(), "block" | "case_block" | "colon_argument") {
        return None;
    }
    let nodes = children(node);
    if nodes
        .iter()
        .any(|n| matches!(n.kind(), "vararg" | "spread_element" | "lambda_literal"))
    {
        return None;
    }
    Some(if flavor == Flavor::Swift {
        nodes
            .iter()
            .filter(|n| n.kind() == "value_argument")
            .count()
    } else {
        nodes.len()
    })
}
fn call_parts(node: Node<'_>, flavor: Flavor) -> (Option<Node<'_>>, Option<Node<'_>>) {
    if flavor == Flavor::Swift {
        let function = children(node)
            .into_iter()
            .find(|n| n.kind() != "call_suffix");
        let arguments = child(node, "call_suffix").and_then(|n| child(n, "value_arguments"));
        (function, arguments)
    } else {
        (field(node, "function"), field(node, "arguments"))
    }
}
fn member_parts(node: Node<'_>, flavor: Flavor) -> Option<(Node<'_>, Node<'_>)> {
    match flavor {
        Flavor::Dart
            if matches!(
                node.kind(),
                "member_expression" | "null_aware_member_expression"
            ) =>
        {
            Some((field(node, "object")?, field(node, "property")?))
        }
        Flavor::Swift if node.kind() == "navigation_expression" => Some((
            field(node, "target")?,
            field(node, "suffix")
                .and_then(|s| field(s, "suffix"))
                .filter(|n| simple(*n))?,
        )),
        Flavor::Scala if node.kind() == "field_expression" => {
            Some((field(node, "value")?, field(node, "field")?))
        }
        _ => None,
    }
}
fn construction_type(
    file: &SourceFile,
    node: Node<'_>,
    flavor: Flavor,
    scopes: &[Scope],
    ctx: &Context,
) -> Option<String> {
    let explicit = match flavor {
        Flavor::Dart if matches!(node.kind(), "new_expression" | "const_object_expression") => {
            field(node, "type")
        }
        Flavor::Scala if node.kind() == "instance_expression" => {
            children(node).into_iter().find(|n| typelike(*n, flavor))
        }
        Flavor::Swift if node.kind() == "constructor_expression" => field(node, "constructed_type"),
        _ => None,
    };
    if let Some(ty) = explicit {
        return type_name(file, ty, flavor, scopes, ctx.scope);
    }
    if matches!(flavor, Flavor::Dart | Flavor::Swift) && node.kind() == "call_expression" {
        let (function, _) = call_parts(node, flavor);
        let function = function?;
        if simple(function) && binding(scopes, ctx.scope, &name(file, function)).is_none() {
            return Some(format!("@construction:{}", name(file, function)));
        }
    }
    None
}
fn receiver(
    file: &SourceFile,
    node: Node<'_>,
    module: &Module,
    scopes: &[Scope],
    ctx: &Context,
) -> Receiver {
    let raw = text(file, node);
    if matches!(raw, "this" | "self") {
        return Receiver::This;
    }
    if matches!(raw, "super") {
        return Receiver::Parent;
    }
    if simple(node) {
        let value = name(file, node);
        if generic(scopes, ctx.scope, &value) {
            return Receiver::Unknown;
        }
        return match binding(scopes, ctx.scope, &value) {
            Some(Some(ty)) => Receiver::Typed(ty.clone()),
            Some(None) => Receiver::Unknown,
            None => Receiver::Named(value),
        };
    }
    if let Some((object, member)) = member_parts(node, module.flavor) {
        if matches!(text(file, object), "this" | "self") {
            return Receiver::Field(name(file, member));
        }
        let value = compact(raw);
        let first = value.split('.').next().unwrap_or(&value);
        if binding(scopes, ctx.scope, first).is_none()
            && value
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        {
            return Receiver::Named(value);
        }
    }
    if let Some(ty) = construction_type(file, node, module.flavor, scopes, ctx) {
        return Receiver::Typed(ty);
    }
    Receiver::Unknown
}
fn type_edges(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    scopes: &[Scope],
    ctx: &Context,
    node: Node<'_>,
) {
    if let Some(ty) = type_name(file, node, module.flavor, scopes, ctx.scope) {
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
    while let Some(n) = pending.pop() {
        if n.kind() == "type_arguments" {
            for arg in children(n) {
                type_edges(engine, file, module, budget, scopes, ctx, arg);
            }
        } else {
            pending.extend(children(n));
        }
    }
}
pub(in crate::analysis) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    tree: &Tree,
    module: &mut Module,
    budget: &mut Budget,
) {
    let mut scopes = vec![Scope::default()];
    let context = initial_context(module, file.text.len());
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
    let flavor = module.flavor;
    if node.kind().contains("comment")
        || matches!(
            node.kind(),
            "string"
                | "string_literal"
                | "line_string_literal"
                | "multi_line_string_literal"
                | "raw_string_literal"
                | "character_literal"
        )
    {
        return;
    }
    if matches!(
        node.kind(),
        "lambda_literal"
            | "lambda_expression"
            | "function_expression"
            | "anonymous_function"
            | "extension_definition"
    ) {
        module.unknown += 1;
        return;
    }
    if flavor == Flavor::Scala && node.kind() == "package_clause" {
        if let (Some(value), Some(body)) = (field(node, "name"), field(node, "body")) {
            if let Some(id) = declare(
                engine,
                file,
                module,
                &ctx,
                node,
                name(file, value),
                "namespace",
                "",
                0,
                Some(0),
                false,
                false,
                None,
            ) {
                ctx.parent = module.symbols[id].id.clone();
                ctx.namespace = module.symbols[id].qualified.clone();
                ctx.owner = None;
                ctx.callable = None;
                ctx.namespace_range = node.byte_range();
                ctx.scope = new_scope(scopes, ctx.scope);
                walk(engine, file, module, budget, scopes, body, ctx);
            }
        }
        return;
    }
    if let Some(kind) = declaration_kind(file, node, flavor) {
        let Some(n) = field(node, "name") else {
            module.unknown += 1;
            return;
        };
        let value = name(file, n);
        let signature = child(node, "type_parameters").map_or("", |n| text(file, n));
        let Some(id) = declare(
            engine,
            file,
            module,
            &ctx,
            node,
            value,
            kind,
            signature,
            0,
            Some(0),
            kind == "object",
            false,
            None,
        ) else {
            return;
        };
        if kind == "extension" {
            module.symbols[id]
                .qualified
                .push_str(&format!(".extension@{}", node.start_byte()));
            module.unknown += 1;
        }
        ctx.parent = module.symbols[id].id.clone();
        ctx.owner = Some(id);
        ctx.callable = None;
        ctx.scope = new_scope(scopes, ctx.scope);
        generics(file, node, scopes, ctx.scope);
        let mut bases = Vec::new();
        match flavor {
            Flavor::Dart => {
                if let Some(base) = field(node, "superclass") {
                    if let Some(ty) = field(base, "type") {
                        bases.push((ty, false));
                    }
                    if let Some(mixins) = child(base, "mixins") {
                        bases.extend(children(mixins).into_iter().map(|n| (n, false)));
                    }
                }
                if let Some(list) = field(node, "interfaces").or_else(|| child(node, "interfaces"))
                {
                    bases.extend(children(list).into_iter().map(|n| (n, true)));
                }
                if let Some(list) = child(node, "mixins") {
                    bases.extend(children(list).into_iter().map(|n| (n, false)));
                }
            }
            Flavor::Swift => bases.extend(
                children(node)
                    .into_iter()
                    .filter(|n| n.kind() == "inheritance_specifier")
                    .filter_map(|n| field(n, "inherits_from"))
                    .map(|n| (n, false)),
            ),
            Flavor::Scala => {
                if let Some(base) = field(node, "extend") {
                    bases.extend(
                        children(base)
                            .into_iter()
                            .filter(|n| typelike(*n, flavor))
                            .map(|n| (n, false)),
                    );
                }
            }
            _ => {}
        }
        for (base, implements) in bases {
            if let Some(ty) = type_name(file, base, flavor, scopes, ctx.scope) {
                module.symbols[id].supers.push(ty.clone());
                if implements {
                    enqueue(
                        engine,
                        file,
                        module,
                        budget,
                        &ctx,
                        Target::Type(ty),
                        "implements",
                        base.byte_range(),
                    );
                } else {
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
        if flavor == Flavor::Scala && kind == "class" {
            let params = field(node, "class_parameters");
            let (min, max) = params.map_or((0, Some(0)), |p| parameter_arity(file, p, flavor));
            declare(
                engine,
                file,
                module,
                &ctx,
                params.unwrap_or(n),
                module.symbols[id].name.clone(),
                "constructor",
                params.map_or("", |p| text(file, p)),
                min,
                max,
                false,
                false,
                None,
            );
            if let Some(params) = params {
                bind_parameters(engine, file, module, budget, scopes, &ctx, params);
            }
        }
        if let Some(body) = field(node, "body") {
            register_fields(file, body, module, scopes, &ctx);
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    if let Some(signature) = function_signature(node, flavor) {
        let constructor =
            signature.kind().contains("constructor_signature") || node.kind() == "init_declaration";
        let n = if constructor && flavor == Flavor::Swift {
            None
        } else {
            field(signature, "name")
                .filter(|n| simple(*n))
                .or_else(|| children(signature).into_iter().find(|n| simple(*n)))
        };
        let value = if constructor && flavor == Flavor::Swift {
            "init".into()
        } else if constructor && flavor == Flavor::Dart {
            children(signature)
                .into_iter()
                .filter(|n| simple(*n))
                .map(|n| name(file, n))
                .collect::<Vec<_>>()
                .join(".")
        } else if let Some(n) = n {
            name(file, n)
        } else {
            module.unknown += 1;
            return;
        };
        let kind = if constructor {
            "constructor"
        } else if signature.kind().contains("getter") || signature.kind().contains("setter") {
            "property"
        } else if ctx.owner.is_some() && ctx.callable.is_none() {
            "method"
        } else {
            "function"
        };
        let (min, max) = parameter_arity(file, signature, flavor);
        let end = field(node, "body")
            .or_else(|| child(node, "function_body"))
            .map_or(signature.end_byte(), |body| body.start_byte());
        let sig = file
            .text
            .get(signature.start_byte()..end)
            .unwrap_or(text(file, signature));
        let is_static = header_keyword(file, node, "static")
            || (flavor == Flavor::Swift && header_keyword(file, node, "class"))
            || ctx
                .owner
                .is_some_and(|owner| module.symbols[owner].kind == "object");
        let Some(id) = declare(
            engine, file, module, &ctx, node, value, kind, sig, min, max, is_static, false, None,
        ) else {
            return;
        };
        ctx.parent = module.symbols[id].id.clone();
        ctx.callable = Some(id);
        ctx.scope = new_scope(scopes, ctx.scope);
        generics(file, signature, scopes, ctx.scope);
        bind_parameters(engine, file, module, budget, scopes, &ctx, signature);
        if let Some(returns) = field(signature, "return_type").or_else(|| {
            (flavor == Flavor::Swift)
                .then(|| {
                    children(signature)
                        .into_iter()
                        .find(|n| typelike(*n, flavor))
                })
                .flatten()
        }) {
            type_edges(engine, file, module, budget, scopes, &ctx, returns);
        }
        if let Some(body) = field(node, "body").or_else(|| child(node, "function_body")) {
            walk(engine, file, module, budget, scopes, body, ctx);
        }
        return;
    }
    if matches!(
        node.kind(),
        "import_specification" | "import_declaration" | "part_directive"
    ) {
        imports(engine, file, module, budget, &ctx, node);
        return;
    }
    if is_variable(node, flavor) {
        variables(engine, file, module, budget, scopes, node, &ctx);
        return;
    }
    if matches!(
        node.kind(),
        "type_alias" | "typealias_declaration" | "type_definition"
    ) {
        let n = field(node, "name").or_else(|| {
            children(node)
                .into_iter()
                .find(|n| matches!(n.kind(), "type_identifier" | "identifier"))
        });
        if let Some(n) = n
            && let Some(id) = declare(
                engine,
                file,
                module,
                &ctx,
                node,
                name(file, n),
                "type-alias",
                "",
                0,
                Some(0),
                false,
                false,
                None,
            )
        {
            ctx.parent = module.symbols[id].id.clone();
            if let Some(ty) = field(node, "value")
                .or_else(|| field(node, "type"))
                .or_else(|| {
                    children(node)
                        .into_iter()
                        .find(|item| typelike(*item, flavor) && *item != n)
                })
            {
                type_edges(engine, file, module, budget, scopes, &ctx, ty);
            }
        }
        return;
    }
    if matches!(
        node.kind(),
        "enum_constant" | "enum_entry" | "simple_enum_case" | "full_enum_case"
    ) {
        if let Some(n) = field(node, "name") {
            declare(
                engine,
                file,
                module,
                &ctx,
                node,
                name(file, n),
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
    if node.kind() == "call_expression" {
        let (function, args) = call_parts(node, flavor);
        if let Some(function) = function {
            let arity = if flavor == Flavor::Swift
                && child(node, "call_suffix")
                    .is_some_and(|n| children(n).iter().any(|n| n.kind() == "lambda_literal"))
            {
                None
            } else {
                argument_count(args, flavor)
            };
            if simple(function) {
                let value = name(file, function);
                if binding(scopes, ctx.scope, &value).is_none()
                    && !generic(scopes, ctx.scope, &value)
                {
                    let target = if flavor == Flavor::Scala {
                        Target::Call {
                            receiver: Receiver::Current,
                            name: value,
                            arity,
                            constructor: false,
                            static_only: false,
                        }
                    } else {
                        Target::Apply { name: value, arity }
                    };
                    enqueue(
                        engine,
                        file,
                        module,
                        budget,
                        &ctx,
                        target,
                        "calls",
                        node.byte_range(),
                    );
                } else {
                    module.unknown += 1;
                }
            } else if let Some((object, member)) = member_parts(function, flavor) {
                let receiver = receiver(file, object, module, scopes, &ctx);
                let static_only = matches!(receiver, Receiver::Named(_));
                enqueue(
                    engine,
                    file,
                    module,
                    budget,
                    &ctx,
                    Target::Call {
                        receiver,
                        name: name(file, member),
                        arity,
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
    if matches!(
        node.kind(),
        "new_expression"
            | "const_object_expression"
            | "instance_expression"
            | "constructor_expression"
    ) {
        if let Some(ty) = construction_type(file, node, flavor, scopes, &ctx) {
            let arguments = field(node, "arguments").or_else(|| {
                child(node, "constructor_suffix").and_then(|n| child(n, "value_arguments"))
            });
            enqueue(
                engine,
                file,
                module,
                budget,
                &ctx,
                Target::Call {
                    receiver: Receiver::Named(ty.clone()),
                    name: field(node, "constructor").map_or(String::new(), |n| name(file, n)),
                    arity: argument_count(arguments, flavor),
                    constructor: true,
                    static_only: false,
                },
                "calls",
                node.byte_range(),
            );
            enqueue(
                engine,
                file,
                module,
                budget,
                &ctx,
                Target::Type(ty),
                "uses-type",
                node.byte_range(),
            );
        }
    }
    if matches!(node.kind(), "assignment" | "assignment_expression") {
        if let Some(left) = field(node, "left").or_else(|| field(node, "target")) {
            let raw = name(file, left);
            if raw.chars().all(|c| c.is_alphanumeric() || c == '_')
                && binding(scopes, ctx.scope, &raw).is_none()
            {
                scopes[ctx.scope].bindings.insert(raw, None);
            }
        }
    }
    if matches!(
        node.kind(),
        "block"
            | "statements"
            | "for_statement"
            | "for_in_statement"
            | "catch_clause"
            | "for_expression"
    ) {
        ctx.scope = new_scope(scopes, ctx.scope);
    }
    if matches!(node.kind(), "for_statement" | "for_in_statement") {
        if let Some(item) = field(node, "item").or_else(|| field(node, "left")) {
            for n in pattern_names(item) {
                scopes[ctx.scope].bindings.insert(name(file, n), None);
            }
        }
    }
    let mut active = ctx;
    for n in children(node) {
        if flavor == Flavor::Scala && n.kind() == "package_clause" && field(n, "body").is_none() {
            if let Some(value) = field(n, "name")
                && let Some(id) = declare(
                    engine,
                    file,
                    module,
                    &active,
                    n,
                    name(file, value),
                    "namespace",
                    "",
                    0,
                    Some(0),
                    false,
                    false,
                    None,
                )
            {
                active.namespace = module.symbols[id].qualified.clone();
                active.parent = module.symbols[id].id.clone();
                active.namespace_range = n.start_byte()..file.text.len();
                active.scope = new_scope(scopes, active.scope);
            }
        } else {
            walk(engine, file, module, budget, scopes, n, active.clone());
        }
    }
}
fn bind_parameters(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    scopes: &mut [Scope],
    ctx: &Context,
    signature: Node<'_>,
) {
    for p in parameters(signature, module.flavor) {
        if let Some(n) = parameter_name(p) {
            let ty = type_node(p, module.flavor);
            let value = ty.and_then(|t| type_name(file, t, module.flavor, scopes, ctx.scope));
            scopes[ctx.scope].bindings.insert(name(file, n), value);
            if let Some(ty) = ty {
                type_edges(engine, file, module, budget, scopes, ctx, ty);
            }
        }
    }
}
fn is_variable(node: Node<'_>, flavor: Flavor) -> bool {
    match flavor {
        Flavor::Dart => {
            matches!(
                node.kind(),
                "top_level_variable_declaration" | "initialized_variable_definition"
            ) || (node.kind() == "declaration" && function_signature(node, flavor).is_none())
        }
        Flavor::Swift => matches!(
            node.kind(),
            "property_declaration" | "protocol_property_declaration"
        ),
        Flavor::Scala => matches!(
            node.kind(),
            "val_definition" | "var_definition" | "val_declaration" | "var_declaration"
        ),
        _ => false,
    }
}
fn pattern_names(node: Node<'_>) -> Vec<Node<'_>> {
    if simple(node) {
        return vec![node];
    }
    let mut result = Vec::new();
    let mut pending = vec![node];
    while let Some(n) = pending.pop() {
        if let Some(value) = field(n, "bound_identifier").filter(|n| simple(*n)) {
            result.push(value);
            continue;
        }
        for value in children(n) {
            if simple(value) {
                result.push(value);
            } else if matches!(value.kind(), "pattern" | "tuple_pattern" | "identifiers") {
                pending.push(value);
            }
        }
    }
    result
}
fn variable_items(node: Node<'_>, flavor: Flavor) -> Vec<(Node<'_>, Option<Node<'_>>)> {
    if flavor == Flavor::Dart {
        let mut result = Vec::new();
        let mut pending = vec![node];
        while let Some(n) = pending.pop() {
            if matches!(
                n.kind(),
                "initialized_identifier"
                    | "static_final_declaration"
                    | "initialized_variable_definition"
            ) && let Some(value) = field(n, "name")
            {
                result.push((value, field(n, "value")));
                pending.extend(
                    children(n)
                        .into_iter()
                        .filter(|n| n.kind() == "initialized_identifier"),
                );
                continue;
            }
            if n.kind() == "identifier_list" {
                result.extend(children(n).into_iter().map(|n| (n, None)));
                continue;
            }
            pending.extend(children(n).into_iter().filter(|n| {
                matches!(
                    n.kind(),
                    "initialized_identifier_list"
                        | "static_final_declaration_list"
                        | "initialized_identifier"
                        | "static_final_declaration"
                        | "identifier_list"
                )
            }));
        }
        result
    } else {
        field(node, "name")
            .or_else(|| field(node, "pattern"))
            .map_or(Vec::new(), |p| {
                pattern_names(p)
                    .into_iter()
                    .map(|n| (n, field(node, "value")))
                    .collect()
            })
    }
}
fn register_fields(
    file: &SourceFile,
    body: Node<'_>,
    module: &Module,
    scopes: &mut [Scope],
    ctx: &Context,
) {
    let mut items = children(body);
    if module.flavor == Flavor::Dart {
        items = items.into_iter().flat_map(children).collect();
    }
    for node in items.into_iter().filter(|n| is_variable(*n, module.flavor)) {
        let ty = type_node(node, module.flavor)
            .and_then(|n| type_name(file, n, module.flavor, scopes, ctx.scope));
        for (n, _) in variable_items(node, module.flavor) {
            scopes[ctx.scope].bindings.insert(name(file, n), ty.clone());
        }
    }
}
fn variables(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    scopes: &mut Vec<Scope>,
    node: Node<'_>,
    ctx: &Context,
) {
    let type_node = type_node(node, module.flavor);
    let declared = type_node.and_then(|n| type_name(file, n, module.flavor, scopes, ctx.scope));
    for (n, value) in variable_items(node, module.flavor) {
        let inferred =
            value.and_then(|value| construction_type(file, value, module.flavor, scopes, ctx));
        let ty = declared.clone().or(inferred);
        let mut var_ctx = ctx.clone();
        if ctx.callable.is_none() {
            let kind = if ctx.owner.is_some() {
                if module.flavor == Flavor::Dart {
                    "field"
                } else {
                    "property"
                }
            } else {
                "variable"
            };
            if let Some(id) = declare(
                engine,
                file,
                module,
                ctx,
                node,
                name(file, n),
                kind,
                "",
                0,
                Some(0),
                header_keyword(file, node, "static"),
                false,
                ty.clone(),
            ) {
                var_ctx.parent = module.symbols[id].id.clone();
            }
        }
        if let Some(ty) = type_node {
            type_edges(engine, file, module, budget, scopes, &var_ctx, ty);
        }
        if let Some(value) = value {
            walk(engine, file, module, budget, scopes, value, var_ctx);
        }
        scopes[ctx.scope].bindings.insert(name(file, n), ty);
    }
}
fn literal(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let raw = text(file, node).trim();
    if raw.len() < 2 {
        return None;
    }
    let quote = raw.chars().next()?;
    if !matches!(quote, '\'' | '"') || !raw.ends_with(quote) {
        return None;
    }
    let raw = &raw[1..raw.len() - 1];
    (!raw.contains(['$', '\\', '\n', '\r'])).then(|| raw.to_string())
}
fn dart_specifier(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let uri = field(node, "uri")?;
    let mut pending = vec![uri];
    let mut values = Vec::new();
    while let Some(n) = pending.pop() {
        if n.kind() == "string_literal" {
            if let Some(value) = literal(file, n) {
                values.push(value);
            } else {
                return None;
            }
        } else {
            pending.extend(children(n));
        }
    }
    (values.len() == 1).then(|| values.remove(0))
}
fn dart_path(
    path: &str,
    specifier: &str,
    known: &BTreeSet<String>,
    package: Option<&crate::model::PackageIdentity>,
) -> Option<String> {
    if let Some(value) = specifier.strip_prefix("package:") {
        let (name, relative) = value.split_once('/')?;
        let package = package?;
        if package.name != name {
            return None;
        }
        let dir = package
            .manifest_path
            .rsplit_once('/')
            .map_or("", |(d, _)| d);
        let candidate = if dir.is_empty() {
            format!("lib/{relative}")
        } else {
            format!("{dir}/lib/{relative}")
        };
        return known.contains(&candidate).then_some(candidate);
    }
    relative_include(path, specifier, known)
}
fn push_import(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    ctx: &Context,
    import: Import,
) {
    if module.imports.len() >= engine.input.config.max_nodes {
        module.limited = true;
        return;
    }
    enqueue(
        engine,
        file,
        module,
        budget,
        ctx,
        Target::Import(import.clone()),
        "imports",
        import.span.clone(),
    );
    module.imports.push(import);
}
fn imports(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    budget: &mut Budget,
    ctx: &Context,
    node: Node<'_>,
) {
    let mut import_ctx = ctx.clone();
    import_ctx.parent = module.id.clone();
    import_ctx.owner = None;
    if module.flavor == Flavor::Dart {
        if children(node).iter().any(|n| n.kind() == "combinator") {
            module.unknown += 1;
            return;
        }
        let Some(specifier) = dart_specifier(file, node) else {
            module.unknown += 1;
            return;
        };
        let known = engine.files.keys().cloned().collect();
        if let Some(path) = dart_path(&file.path, &specifier, &known, Some(&module.package)) {
            let alias = field(node, "alias").map(|n| name(file, n));
            if node.kind() != "part_directive" {
                push_import(
                    engine,
                    file,
                    module,
                    budget,
                    &import_ctx,
                    Import {
                        name: path.replace('/', "."),
                        alias,
                        kind: ImportKind::Namespace,
                        scope: ctx.namespace_range.clone(),
                        global: false,
                        span: node.byte_range(),
                    },
                );
            }
            enqueue(
                engine,
                file,
                module,
                budget,
                &import_ctx,
                Target::File(path),
                "imports",
                node.byte_range(),
            );
        }
        return;
    }
    let flavor = module.flavor;
    let mut add = |name: String, alias: Option<String>, kind: ImportKind| {
        push_import(
            engine,
            file,
            module,
            budget,
            &import_ctx,
            Import {
                name,
                alias,
                kind,
                scope: ctx.namespace_range.clone(),
                global: false,
                span: node.byte_range(),
            },
        )
    };
    match flavor {
        Flavor::Swift => {
            if let Some(value) = child(node, "identifier") {
                let value = name(file, value);
                add(value, None, ImportKind::Namespace);
            }
        }
        Flavor::Scala => {
            let mut cursor = node.walk();
            let path = node
                .children_by_field_name("path", &mut cursor)
                .filter(|n| n.is_named())
                .map(|n| name(file, n))
                .collect::<Vec<_>>()
                .join(".");
            if path.is_empty() {
                return;
            }
            let selectors = child(node, "namespace_selectors");
            if child(node, "namespace_wildcard").is_some() {
                add(path.clone(), None, ImportKind::Namespace);
                add(path, None, ImportKind::Static);
            } else if let Some(selectors) = selectors {
                for selector in children(selectors) {
                    if selector.kind() == "namespace_wildcard" {
                        add(path.clone(), None, ImportKind::Namespace);
                        add(path.clone(), None, ImportKind::Static);
                    } else if simple(selector) {
                        let value = name(file, selector);
                        add(qualify(&path, &value), Some(value), ImportKind::Type);
                    } else if matches!(
                        selector.kind(),
                        "as_renamed_identifier" | "arrow_renamed_identifier"
                    ) {
                        if let (Some(original), Some(alias)) =
                            (field(selector, "name"), field(selector, "alias"))
                            && simple(alias)
                        {
                            add(
                                qualify(&path, &name(file, original)),
                                Some(name(file, alias)),
                                ImportKind::Type,
                            );
                        }
                    }
                }
            } else if let Some(rename) = child(node, "as_renamed_identifier") {
                if let (Some(original), Some(alias)) =
                    (field(rename, "name"), field(rename, "alias"))
                    && simple(alias)
                {
                    add(
                        qualify(&path, &name(file, original)),
                        Some(name(file, alias)),
                        ImportKind::Type,
                    );
                }
            } else {
                let alias = path.rsplit('.').next().unwrap_or(&path).to_string();
                add(path, Some(alias), ImportKind::Type);
            }
        }
        _ => {}
    }
}
pub(in crate::analysis) fn dependencies(
    path: &str,
    source: &str,
    known: &BTreeSet<String>,
    flavor: Flavor,
) -> Vec<String> {
    let Ok(tree) = parse_tree(source, flavor.grammar(), flavor.label()) else {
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
    let mut result = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut namespaces = BTreeSet::new();
    while let Some(node) = pending.pop() {
        if flavor == Flavor::Dart
            && matches!(node.kind(), "import_specification" | "part_directive")
            && let Some(specifier) = dart_specifier(&file, node)
        {
            if let Some(path) = dart_path(path, &specifier, known, None) {
                result.insert(path);
            } else if let Some((_, relative)) = specifier
                .strip_prefix("package:")
                .and_then(|v| v.split_once('/'))
            {
                for candidate in known
                    .iter()
                    .filter(|p| {
                        p.as_str() == format!("lib/{relative}")
                            || p.ends_with(&format!("/lib/{relative}"))
                    })
                    .take(32)
                {
                    result.insert(candidate.clone());
                }
            }
        }
        if simple(node) && names.len() < 4096 {
            names.insert(name(&file, node));
        }
        if node.kind() == "import_declaration" && namespaces.len() < 128 {
            namespaces.insert(
                text(&file, node)
                    .trim_start_matches("import")
                    .trim()
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .to_string(),
            );
        }
        pending.extend(children(node));
    }
    if flavor != Flavor::Dart {
        let directory = path.rsplit_once('/').map_or("", |(d, _)| d);
        let target = path
            .split_once("Sources/")
            .and_then(|(_, rest)| rest.split_once('/'))
            .map(|(target, _)| target);
        for candidate in known
            .iter()
            .filter(|p| p.as_str() != path && flavor.accepts(p))
        {
            let same_dir = candidate.rsplit_once('/').map_or("", |(d, _)| d) == directory;
            let same_target = target.is_some_and(|t| candidate.contains(&format!("Sources/{t}/")));
            let named = candidate
                .rsplit('/')
                .next()
                .and_then(|n| n.rsplit_once('.'))
                .is_some_and(|(stem, _)| names.contains(stem));
            let imported = namespaces.iter().any(|ns| {
                candidate.contains(&format!("Sources/{ns}/"))
                    || candidate.split('/').any(|part| part == ns)
            });
            if same_dir || same_target || named || imported {
                result.insert(candidate.clone());
            }
        }
    }
    result.remove(path);
    result.into_iter().take(128).collect()
}
