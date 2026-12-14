use super::*;
use tree_sitter::{Node, Tree};

#[derive(Clone)]
struct Context {
    parent: String,
    namespace: String,
    owner: Option<String>,
    callable: Option<String>,
    scope: usize,
    internal: bool,
    template_names: BTreeSet<String>,
    lambda: bool,
}
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    bindings: BTreeMap<String, Option<String>>,
}
fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
fn compact(value: &str) -> String {
    value.chars().filter(|c| !c.is_whitespace()).collect()
}
fn type_name(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let result = match node.kind() {
        "type_identifier" | "identifier" | "namespace_identifier" => text(file, node).into(),
        "qualified_identifier" => {
            let scope = node
                .child_by_field_name("scope")
                .and_then(|n| type_name(file, n));
            let name = node
                .child_by_field_name("name")
                .and_then(|n| type_name(file, n))?;
            match scope {
                Some(scope) => format!("{scope}::{name}"),
                None if text(file, node).trim_start().starts_with("::") => format!("::{name}"),
                None => name,
            }
        }
        "template_type" | "template_function" | "template_method" | "class_specifier"
        | "struct_specifier" | "enum_specifier" | "union_specifier" => {
            type_name(file, node.child_by_field_name("name")?)?
        }
        "type_descriptor" => type_name(file, node.child_by_field_name("type")?)?,
        _ => return None,
    };
    if result.len() > 512 || result.is_empty() {
        None
    } else {
        Some(result)
    }
}
fn declarator_name(node: Node<'_>) -> Option<Node<'_>> {
    let mut current = node;
    for _ in 0..64 {
        if matches!(
            current.kind(),
            "identifier"
                | "field_identifier"
                | "type_identifier"
                | "qualified_identifier"
                | "destructor_name"
                | "operator_name"
                | "template_function"
                | "template_method"
        ) {
            return Some(current);
        }
        if let Some(child) = current.child_by_field_name("declarator") {
            current = child;
        } else if matches!(
            current.kind(),
            "parenthesized_declarator" | "reference_declarator"
        ) {
            current = current.named_child(0)?;
        } else {
            return None;
        }
    }
    None
}
fn function_declarator(node: Node<'_>) -> Option<Node<'_>> {
    let mut current = node;
    for _ in 0..64 {
        if current.kind() == "function_declarator" {
            let inner = current.child_by_field_name("declarator")?;
            // (*callback)(...) declares a pointer variable, not a function.
            if matches!(
                inner.kind(),
                "parenthesized_declarator"
                    | "pointer_declarator"
                    | "reference_declarator"
                    | "array_declarator"
            ) {
                return None;
            }
            return Some(current);
        }
        if matches!(
            current.kind(),
            "parenthesized_declarator" | "array_declarator"
        ) {
            return None;
        }
        current = current.child_by_field_name("declarator").or_else(|| {
            (current.kind() == "reference_declarator")
                .then(|| current.named_child(0))
                .flatten()
        })?;
    }
    None
}
fn declared_name(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let name = declarator_name(node)?;
    type_name(file, name).or_else(|| {
        matches!(
            name.kind(),
            "field_identifier" | "destructor_name" | "operator_name"
        )
        .then(|| compact(text(file, name)))
    })
}
fn qualified(prefix: &str, name: &str) -> String {
    if name.starts_with("::") {
        return name.trim_start_matches("::").into();
    }
    if prefix.is_empty() {
        name.into()
    } else {
        format!("{prefix}::{name}")
    }
}
fn scope(scopes: &mut Vec<Scope>, parent: usize) -> usize {
    let id = scopes.len();
    scopes.push(Scope {
        parent: Some(parent),
        ..Default::default()
    });
    id
}
fn binding<'a>(scopes: &'a [Scope], mut at: usize, name: &str) -> Option<&'a Option<String>> {
    loop {
        if let Some(value) = scopes[at].bindings.get(name) {
            return Some(value);
        }
        at = scopes[at].parent?;
    }
}
fn storage(file: &SourceFile, node: Node<'_>, wanted: &str) -> bool {
    children(node)
        .into_iter()
        .any(|n| n.kind() == "storage_class_specifier" && text(file, n).trim() == wanted)
}
fn docs(file: &SourceFile, node: Node<'_>) -> String {
    node.prev_named_sibling()
        .filter(|previous| previous.kind() == "comment")
        .filter(|previous| {
            file.text
                .get(previous.end_byte()..node.start_byte())
                .is_some_and(|gap| {
                    gap.chars().all(char::is_whitespace)
                        && gap.bytes().filter(|b| *b == b'\n').count() <= 2
                })
        })
        .map(|previous| super::super::clip_text(text(file, previous), 2048))
        .unwrap_or_default()
}
#[allow(clippy::too_many_arguments)]
fn symbol(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    node: Node<'_>,
    name: String,
    qualified: String,
    kind: &'static str,
    signature: String,
    minimum: usize,
    maximum: Option<usize>,
    definition: bool,
    internal: bool,
    _is_static: bool,
    alias: Option<String>,
    bases: Vec<String>,
) -> Option<String> {
    let ordinal_key = format!("{qualified}\0{kind}\0{signature}");
    let occurrence = module.symbol_occurrences.entry(ordinal_key).or_default();
    let ordinal = *occurrence;
    *occurrence += 1;
    let id = stable_id(
        "native-symbol",
        &format!(
            "{}\0{}\0{qualified}\0{kind}\0{signature}\0{ordinal}",
            module.package.id, file.path
        ),
    );
    let end = node
        .child_by_field_name("body")
        .map_or(node.end_byte(), |body| body.start_byte());
    let display_signature = super::super::clip_text(
        file.text.get(node.start_byte()..end).unwrap_or("").trim(),
        1024,
    );
    if engine
        .add_node(GraphNode {
            id: id.clone(),
            name: name.clone(),
            qualified_name: qualified.clone(),
            kind: kind.into(),
            parent_id: Some(ctx.parent.clone()),
            package_id: module.package.id.clone(),
            source: Some(engine.anchor(file, &module.package, &qualified, kind, node.byte_range())),
            signature: display_signature,
            documentation: docs(file, node),
            visibility: if internal { "file" } else { "declared" }.into(),
            entry_point: name == "main" && kind == "function",
            summary: if definition {
                "C/C++ syntax declaration".into()
            } else {
                "C/C++ declaration; a definition may be supplied separately".into()
            },
            ..Default::default()
        })
        .is_none()
    {
        module.structure_limited = true;
        return None;
    }
    module.symbols.push(Symbol {
        id: id.clone(),
        name,
        qualified,
        kind,
        signature,
        minimum,
        maximum,
        definition,
        internal,
        alias,
        bases,
    });
    Some(id)
}
fn enqueue(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    target: Target,
    kind: &'static str,
    span: Range<usize>,
    limits: (usize, usize),
) {
    if engine.is_batch_context(&file.path) || ctx.lambda {
        return;
    }
    let from = ctx.callable.as_ref().unwrap_or(&ctx.parent).clone();
    if !engine.accepts_relation_at(&from, kind, &file.path, &file.range(span.clone())) {
        return;
    }
    let names = match &target {
        Target::Type(name) | Target::Tag(name) => name.len(),
        Target::Call { name, receiver, .. } => {
            name.len()
                + match receiver {
                    Receiver::Typed(ty) => ty.len(),
                    Receiver::Field { owner, name } => owner.len() + name.len(),
                    _ => 0,
                }
        }
    };
    let bytes =
        192 + names + from.len() + ctx.namespace.len() + ctx.owner.as_ref().map_or(0, String::len);
    if module.relations.len() >= limits.0.min(100_000)
        || module.pending_bytes.saturating_add(bytes) > limits.1.min(16 * 1024 * 1024)
    {
        module.limited = true;
        engine.graph.coverage.truncated = true;
        engine.limitation(
            "native-pending-limit: C/C++ relation candidates exceeded the bounded working window",
        );
        return;
    }
    module.pending_bytes += bytes;
    module.relations.push(Relation {
        from,
        namespace: ctx.namespace.clone(),
        owner: ctx.owner.clone(),
        target,
        kind,
        span,
    });
}
fn emit_type(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    node: Node<'_>,
    kind: &'static str,
    limits: (usize, usize),
) {
    if let Some(name) = type_name(file, node)
        && !ctx.template_names.contains(name.trim_start_matches("::"))
    {
        enqueue(
            engine,
            file,
            module,
            ctx,
            if matches!(
                node.kind(),
                "struct_specifier" | "union_specifier" | "enum_specifier"
            ) {
                Target::Tag(name)
            } else {
                Target::Type(name)
            },
            kind,
            node.byte_range(),
            limits,
        );
    }
    // Template arguments have their own anchors and never stand for inferred instantiations.
    if let Some(arguments) = node.child_by_field_name("arguments") {
        for argument in children(arguments) {
            if matches!(
                argument.kind(),
                "type_descriptor" | "type_identifier" | "qualified_identifier" | "template_type"
            ) {
                emit_type(engine, file, module, ctx, argument, "uses-type", limits);
            }
        }
    }
}
fn parameter_signature(
    file: &SourceFile,
    function: Node<'_>,
    cpp: bool,
) -> (String, usize, Option<usize>) {
    let Some(parameters) = function.child_by_field_name("parameters") else {
        return ("?".into(), 0, None);
    };
    let items = children(parameters);
    let mut minimum = 0;
    let mut maximum = Some(0);
    let mut signature = Vec::new();
    for parameter in items {
        if matches!(
            parameter.kind(),
            "variadic_parameter" | "variadic_parameter_declaration"
        ) {
            maximum = None;
            signature.push("...".into());
            continue;
        }
        if !matches!(
            parameter.kind(),
            "parameter_declaration" | "optional_parameter_declaration"
        ) {
            continue;
        }
        let ty = parameter
            .child_by_field_name("type")
            .map_or("", |n| text(file, n));
        if ty.trim() == "void" && parameter.child_by_field_name("declarator").is_none() {
            continue;
        }
        let mut identity = compact(ty);
        if let Some(declarator) = parameter.child_by_field_name("declarator") {
            let raw = text(file, declarator);
            if let Some(name) = declarator_name(declarator) {
                let relative = name.start_byte().saturating_sub(declarator.start_byte());
                identity.push_str(&compact(&raw[..relative]));
                identity.push_str(&compact(&raw[relative + name.byte_range().len()..]));
            } else {
                identity.push_str(&compact(raw));
            }
        }
        signature.push(identity);
        if parameter.kind() != "optional_parameter_declaration" {
            minimum += 1;
        }
        maximum = maximum.map(|count| count + 1);
    }
    if text(file, parameters).contains("...") {
        maximum = None;
    }
    if !cpp && text(file, parameters).trim() == "()" {
        maximum = None;
    }
    let tail = file
        .text
        .get(parameters.end_byte()..function.end_byte())
        .unwrap_or("");
    (
        format!("({}){}", signature.join(","), compact(tail)),
        minimum,
        maximum,
    )
}
fn receiver(file: &SourceFile, node: Node<'_>, ctx: &Context, scopes: &[Scope]) -> Receiver {
    match node.kind() {
        "this" => ctx.owner.clone().map_or(Receiver::Unknown, Receiver::Typed),
        "identifier" => {
            let name = text(file, node);
            match binding(scopes, ctx.scope, name) {
                Some(Some(ty)) => Receiver::Typed(ty.clone()),
                Some(None) => Receiver::Unknown,
                None => ctx
                    .owner
                    .as_ref()
                    .map_or(Receiver::Unknown, |owner| Receiver::Field {
                        owner: owner.clone(),
                        name: name.into(),
                    }),
            }
        }
        "field_expression" => {
            let argument = node.child_by_field_name("argument");
            let field = node.child_by_field_name("field");
            if let (Some(argument), Some(field), Some(owner)) = (argument, field, &ctx.owner)
                && text(file, argument) == "this"
            {
                return Receiver::Field {
                    owner: owner.clone(),
                    name: text(file, field).into(),
                };
            }
            Receiver::Unknown
        }
        "new_expression" => node
            .child_by_field_name("type")
            .and_then(|n| type_name(file, n))
            .map_or(Receiver::Unknown, Receiver::Typed),
        "parenthesized_expression" => node
            .named_child(0)
            .map_or(Receiver::Unknown, |n| receiver(file, n, ctx, scopes)),
        _ => Receiver::Unknown,
    }
}
fn variable_type(file: &SourceFile, declaration: Node<'_>, declarator: Node<'_>) -> Option<String> {
    if declarator.kind() == "array_declarator" {
        return None;
    }
    if let Some(ty) = declaration
        .child_by_field_name("type")
        .and_then(|n| type_name(file, n))
    {
        return Some(ty);
    }
    let value = declarator.child_by_field_name("value")?;
    if value.kind() == "new_expression" {
        return type_name(file, value.child_by_field_name("type")?);
    }
    if value.kind() == "call_expression" {
        return type_name(file, value.child_by_field_name("function")?);
    }
    None
}

pub(super) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    tree: &Tree,
    module: &mut Module,
    known: &BTreeSet<String>,
    relation_limit: usize,
    byte_limit: usize,
) {
    let limits = (relation_limit, byte_limit);
    let mut scopes = vec![Scope::default()];
    let root = Context {
        parent: module.id.clone(),
        namespace: String::new(),
        owner: None,
        callable: None,
        scope: 0,
        internal: false,
        template_names: BTreeSet::new(),
        lambda: false,
    };
    let mut pending = vec![(tree.root_node(), root)];
    while let Some((node, mut ctx)) = pending.pop() {
        if module.structure_limited {
            break;
        }
        let kind = node.kind();
        if matches!(
            kind,
            "comment" | "string_literal" | "raw_string_literal" | "char_literal"
        ) {
            continue;
        }
        if matches!(kind, "preproc_def" | "preproc_function_def") {
            if let Some(name) = node.child_by_field_name("name") {
                if module.macros.len() < 4096 {
                    module.macros.insert(text(file, name).into());
                } else {
                    module.limited = true;
                    engine.graph.coverage.truncated = true;
                    engine.limitation("native-macro-limit: more than 4096 declared macro names");
                }
            }
            continue;
        }
        if kind == "preproc_include" {
            if let Some(value) = node.child_by_field_name("path") {
                let raw = text(file, value);
                if matches!(value.kind(), "string_literal" | "system_lib_string")
                    && let Some(path) = include_path(
                        &file.path,
                        raw.trim_matches(['"', '<', '>']),
                        raw.starts_with('<'),
                        known,
                    )
                {
                    if module.includes.len() < 128 {
                        module.includes.push(Include {
                            path,
                            span: node.byte_range(),
                        });
                    } else {
                        module.limited = true;
                        engine.graph.coverage.truncated = true;
                        engine.limitation(
                            "native-include-limit: more than 128 supplied include candidates",
                        );
                    }
                }
            }
            continue;
        }
        if kind == "namespace_definition" {
            let raw = node
                .child_by_field_name("name")
                .map(|n| compact(text(file, n)));
            let anonymous = raw.is_none();
            let name = raw.unwrap_or_else(|| format!("anonymous@{}", file.path));
            let prefix = qualified(&ctx.namespace, &name);
            if let Some(id) = symbol(
                engine,
                file,
                module,
                &ctx,
                node,
                name,
                prefix.clone(),
                "module",
                String::new(),
                0,
                Some(0),
                true,
                anonymous,
                false,
                None,
                vec![],
            ) {
                ctx.parent = id;
                ctx.namespace = prefix;
                ctx.scope = scope(&mut scopes, ctx.scope);
                ctx.internal |= anonymous;
            }
        } else if kind == "template_declaration" {
            if let Some(parameters) = node.child_by_field_name("parameters") {
                let mut search = vec![parameters];
                while let Some(parameter) = search.pop() {
                    if let Some(name) = parameter
                        .child_by_field_name("name")
                        .or_else(|| parameter.child_by_field_name("declarator"))
                        .and_then(declarator_name)
                    {
                        ctx.template_names.insert(text(file, name).into());
                    }
                    if matches!(
                        parameter.kind(),
                        "type_parameter_declaration" | "variadic_type_parameter_declaration"
                    ) && let Some(name) = children(parameter)
                        .into_iter()
                        .find(|n| n.kind() == "type_identifier")
                    {
                        ctx.template_names.insert(text(file, name).into());
                    }
                    search.extend(children(parameter));
                }
            }
        } else if matches!(
            kind,
            "class_specifier" | "struct_specifier" | "union_specifier" | "enum_specifier"
        ) {
            let body = node.child_by_field_name("body");
            let standalone = node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "translation_unit" | "declaration_list" | "field_declaration_list"
                ) || (parent.kind() == "declaration"
                    && parent.child_by_field_name("declarator").is_none())
            });
            if body.is_some() || standalone {
                let Some(name_node) = node.child_by_field_name("name") else {
                    // Anonymous records still expose their fields under the surrounding source.
                    pending.extend(
                        children(node)
                            .into_iter()
                            .rev()
                            .map(|child| (child, ctx.clone())),
                    );
                    continue;
                };
                let Some(name) = type_name(file, name_node) else {
                    continue;
                };
                let prefix = ctx.owner.as_deref().unwrap_or(&ctx.namespace);
                let qname = qualified(prefix, &name);
                let graph_kind = match kind {
                    "class_specifier" => "class",
                    "struct_specifier" => "struct",
                    "union_specifier" => "union",
                    _ => "enum",
                };
                let bases: Vec<_> = children(node)
                    .into_iter()
                    .filter(|n| n.kind() == "base_class_clause")
                    .flat_map(children)
                    .filter_map(|base| type_name(file, base))
                    .collect();
                if let Some(id) = symbol(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name.rsplit("::").next().unwrap_or(&name).into(),
                    qname.clone(),
                    graph_kind,
                    String::new(),
                    0,
                    Some(0),
                    body.is_some(),
                    ctx.internal,
                    false,
                    None,
                    bases.clone(),
                ) {
                    ctx.parent = id;
                    ctx.owner = Some(qname);
                    ctx.scope = scope(&mut scopes, ctx.scope);
                    for clause in children(node)
                        .into_iter()
                        .filter(|n| n.kind() == "base_class_clause")
                    {
                        for base in children(clause) {
                            emit_type(engine, file, module, &ctx, base, "extends", limits);
                        }
                    }
                }
            }
        } else if kind == "alias_declaration" || kind == "type_definition" {
            let names: Vec<_> = if kind == "alias_declaration" {
                node.child_by_field_name("name").into_iter().collect()
            } else {
                let mut cursor = node.walk();
                node.children_by_field_name("declarator", &mut cursor)
                    .collect()
            };
            let aliased = node.child_by_field_name("type");
            for name_node in names {
                let Some(name) =
                    declared_name(file, name_node).or_else(|| type_name(file, name_node))
                else {
                    continue;
                };
                let qname = qualified(ctx.owner.as_deref().unwrap_or(&ctx.namespace), &name);
                let alias = aliased.and_then(|n| type_name(file, n));
                if let Some(id) = symbol(
                    engine,
                    file,
                    module,
                    &ctx,
                    node,
                    name,
                    qname,
                    "type",
                    String::new(),
                    0,
                    Some(0),
                    true,
                    ctx.internal,
                    false,
                    alias,
                    vec![],
                ) {
                    let mut alias_ctx = ctx.clone();
                    alias_ctx.parent = id;
                    if let Some(ty) = aliased {
                        emit_type(engine, file, module, &alias_ctx, ty, "uses-type", limits);
                    }
                }
            }
        } else if kind == "function_definition"
            || kind == "declaration"
            || kind == "field_declaration"
        {
            let declarators: Vec<_> = {
                let mut cursor = node.walk();
                node.children_by_field_name("declarator", &mut cursor)
                    .collect()
            };
            let mut function_context = None;
            for declarator in declarators {
                if let Some(function) = function_declarator(declarator) {
                    let Some(name) = function
                        .child_by_field_name("declarator")
                        .and_then(|n| declared_name(file, n))
                    else {
                        continue;
                    };
                    let prefix = ctx.owner.as_deref().unwrap_or(&ctx.namespace);
                    let qname = qualified(prefix, &name);
                    let short = name.rsplit("::").next().unwrap_or(&name).to_owned();
                    let owner = if name.contains("::") {
                        qname.rsplit_once("::").map(|(owner, _)| owner.to_owned())
                    } else {
                        ctx.owner.clone()
                    };
                    let graph_kind = if owner
                        .as_ref()
                        .is_some_and(|owner| owner.rsplit("::").next() == Some(&short))
                    {
                        "constructor"
                    } else if ctx.owner.is_some() {
                        "method"
                    } else {
                        "function"
                    };
                    let (signature, minimum, maximum) =
                        parameter_signature(file, function, module.cpp);
                    let is_static = storage(file, node, "static");
                    let internal = ctx.internal || (is_static && ctx.owner.is_none());
                    if let Some(id) = symbol(
                        engine,
                        file,
                        module,
                        &ctx,
                        node,
                        short,
                        qname.clone(),
                        graph_kind,
                        signature,
                        minimum,
                        maximum,
                        kind == "function_definition",
                        internal,
                        is_static,
                        None,
                        vec![],
                    ) {
                        let mut fctx = ctx.clone();
                        fctx.parent = id.clone();
                        fctx.callable = Some(id);
                        fctx.owner = owner;
                        if name.contains("::") {
                            fctx.namespace = qname
                                .rsplit_once("::")
                                .map_or("", |(owner, _)| owner)
                                .into();
                        }
                        fctx.scope = scope(&mut scopes, ctx.scope);
                        if let Some(ty) = node.child_by_field_name("type") {
                            emit_type(engine, file, module, &fctx, ty, "uses-type", limits);
                        }
                        // Prototype parameters have their own scope too; names cannot leak to siblings.
                        function_context = Some(fctx);
                    }
                } else if let Some(name) = declared_name(file, declarator) {
                    let ty = variable_type(file, node, declarator)
                        .filter(|ty| !ctx.template_names.contains(ty));
                    scopes[ctx.scope].bindings.insert(name.clone(), ty.clone());
                    if ctx.callable.is_none() {
                        let qname =
                            qualified(ctx.owner.as_deref().unwrap_or(&ctx.namespace), &name);
                        let graph_kind = if ctx.owner.is_some() {
                            "field"
                        } else {
                            "variable"
                        };
                        if let Some(owner) = &ctx.owner {
                            module.fields.insert((owner.clone(), name.clone()), ty);
                        }
                        if let Some(id) = symbol(
                            engine,
                            file,
                            module,
                            &ctx,
                            node,
                            name,
                            qname,
                            graph_kind,
                            String::new(),
                            0,
                            Some(0),
                            true,
                            ctx.internal || storage(file, node, "static"),
                            storage(file, node, "static"),
                            None,
                            vec![],
                        ) {
                            let mut variable_ctx = ctx.clone();
                            variable_ctx.parent = id;
                            if let Some(ty) = node.child_by_field_name("type") {
                                emit_type(
                                    engine,
                                    file,
                                    module,
                                    &variable_ctx,
                                    ty,
                                    "uses-type",
                                    limits,
                                );
                            }
                        }
                    } else if let Some(ty) = node.child_by_field_name("type") {
                        emit_type(engine, file, module, &ctx, ty, "uses-type", limits);
                    }
                }
            }
            if let Some(fctx) = function_context {
                ctx = fctx;
            }
        } else if matches!(
            kind,
            "parameter_declaration" | "optional_parameter_declaration"
        ) {
            if let Some(declarator) = node.child_by_field_name("declarator")
                && let Some(name) = declared_name(file, declarator)
            {
                let ty = node
                    .child_by_field_name("type")
                    .and_then(|n| type_name(file, n))
                    .filter(|ty| !ctx.template_names.contains(ty));
                scopes[ctx.scope].bindings.insert(name, ty);
            }
            if let Some(ty) = node.child_by_field_name("type") {
                emit_type(engine, file, module, &ctx, ty, "uses-type", limits);
            }
        } else if kind == "compound_statement" {
            ctx.scope = scope(&mut scopes, ctx.scope);
        } else if kind == "lambda_expression" {
            ctx.lambda = true;
        } else if kind == "call_expression" {
            if let Some(callee) = node.child_by_field_name("function") {
                let args = node.child_by_field_name("arguments");
                let arity = args.map_or(0, |args| {
                    children(args)
                        .into_iter()
                        .filter(|arg| arg.kind() != "comment")
                        .count()
                });
                let target = if callee.kind() == "field_expression" {
                    let argument = callee.child_by_field_name("argument");
                    let field = callee.child_by_field_name("field");
                    argument.zip(field).and_then(|(argument, field)| {
                        let name = type_name(file, field).or_else(|| {
                            (field.kind() == "field_identifier").then(|| text(file, field).into())
                        })?;
                        Some(Target::Call {
                            name,
                            receiver: receiver(file, argument, &ctx, &scopes),
                            arity,
                        })
                    })
                } else if let Some(name) = type_name(file, callee) {
                    let bound =
                        !name.contains("::") && binding(&scopes, ctx.scope, &name).is_some();
                    Some(Target::Call {
                        name,
                        receiver: if bound {
                            Receiver::Unknown
                        } else {
                            Receiver::Direct
                        },
                        arity,
                    })
                } else {
                    None
                };
                if let Some(target) = target {
                    enqueue(
                        engine,
                        file,
                        module,
                        &ctx,
                        target,
                        "calls",
                        node.byte_range(),
                        limits,
                    );
                }
            }
        } else if kind == "new_expression" {
            if let Some(ty) = node.child_by_field_name("type") {
                emit_type(engine, file, module, &ctx, ty, "uses-type", limits);
                if let Some(name) = type_name(file, ty) {
                    let arity = node
                        .child_by_field_name("arguments")
                        .map_or(0, |args| children(args).len());
                    enqueue(
                        engine,
                        file,
                        module,
                        &ctx,
                        Target::Call {
                            name,
                            receiver: Receiver::Direct,
                            arity,
                        },
                        "calls",
                        node.byte_range(),
                        limits,
                    );
                }
            }
        } else if kind == "cast_expression" {
            if let Some(ty) = node.child_by_field_name("type") {
                emit_type(engine, file, module, &ctx, ty, "uses-type", limits);
            }
        }
        pending.extend(
            children(node)
                .into_iter()
                .rev()
                .map(|child| (child, ctx.clone())),
        );
    }
}
