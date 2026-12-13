use super::*;
use tree_sitter::{Node, Tree};

#[derive(Clone)]
struct Context {
    parent: String,
    owner: Option<String>,
    callable: Option<String>,
    scope: usize,
    in_closure: bool,
}
#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    bindings: BTreeMap<String, Option<String>>,
    type_parameters: BTreeSet<String>,
}

fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
fn compact(value: &str) -> String {
    value.chars().filter(|ch| !ch.is_whitespace()).collect()
}
pub(super) fn type_name(value: &str) -> String {
    let value = value
        .split('<')
        .next()
        .unwrap_or(value)
        .trim()
        .trim_end_matches("...")
        .trim_end_matches("[]");
    if value.len() > 512
        || matches!(
            value,
            "" | "def"
                | "void"
                | "boolean"
                | "byte"
                | "short"
                | "int"
                | "long"
                | "float"
                | "double"
                | "char"
        )
    {
        return String::new();
    }
    compact(value)
}
fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
fn modifier(file: &SourceFile, node: Node<'_>, wanted: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| text(file, child) == wanted)
}
fn type_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "class_declaration" => Some("class"),
        "interface_declaration" => Some("interface"),
        "trait_declaration" => Some("trait"),
        "enum_declaration" => Some("enum"),
        "record_declaration" => Some("record"),
        "annotation_type_declaration" => Some("annotation"),
        _ => None,
    }
}
fn binding<'a>(scopes: &'a [Scope], mut scope: usize, name: &str) -> Option<&'a Option<String>> {
    loop {
        if let Some(value) = scopes[scope].bindings.get(name) {
            return Some(value);
        }
        scope = scopes[scope].parent?;
    }
}
fn generic_parameter(scopes: &[Scope], mut scope: usize, name: &str) -> bool {
    let root = name.split('.').next().unwrap_or(name);
    loop {
        if scopes[scope].type_parameters.contains(root) {
            return true;
        }
        let Some(parent) = scopes[scope].parent else {
            return false;
        };
        scope = parent;
    }
}
fn scoped_type(scopes: &[Scope], scope: usize, value: &str) -> String {
    let name = type_name(value);
    if generic_parameter(scopes, scope, &name) {
        String::new()
    } else {
        name
    }
}
fn type_parameters(file: &SourceFile, node: Node<'_>, scopes: &mut [Scope], scope: usize) {
    if let Some(parameters) = node.child_by_field_name("type_parameters") {
        for parameter in children(parameters) {
            if let Some(name) = parameter.child_by_field_name("name") {
                scopes[scope]
                    .type_parameters
                    .insert(text(file, name).into());
            }
        }
    }
}
fn new_scope(scopes: &mut Vec<Scope>, parent: usize) -> usize {
    let index = scopes.len();
    scopes.push(Scope {
        parent: Some(parent),
        bindings: BTreeMap::new(),
        type_parameters: BTreeSet::new(),
    });
    index
}
fn receiver(file: &SourceFile, node: Node<'_>, ctx: &Context, scopes: &[Scope]) -> Receiver {
    let value = text(file, node);
    if value == "this" {
        return Receiver::This;
    }
    if value == "super" {
        return Receiver::Super;
    }
    if node.kind() == "identifier" {
        if generic_parameter(scopes, ctx.scope, value) {
            return Receiver::Unknown;
        }
        return match binding(scopes, ctx.scope, value) {
            Some(Some(ty)) => Receiver::Typed(ty.clone()),
            Some(None) => Receiver::Unknown,
            None => Receiver::Name(value.into()),
        };
    }
    if node.kind() == "field_access"
        && let (Some(object), Some(field)) = (
            node.child_by_field_name("object"),
            node.child_by_field_name("field"),
        )
    {
        if text(file, object) == "this" && field.kind() == "identifier" {
            return Receiver::ThisField(text(file, field).into());
        }
        // A dotted type receiver is only considered after its root has not been shadowed.
        let dotted = compact(value);
        let first = dotted.split('.').next().unwrap_or("");
        if binding(scopes, ctx.scope, first).is_none()
            && !generic_parameter(scopes, ctx.scope, first)
            && dotted
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '_' | '$'))
        {
            return Receiver::Name(dotted);
        }
    }
    Receiver::Unknown
}
fn documentation(file: &SourceFile, node: Node<'_>) -> String {
    let Some(previous) = node.prev_named_sibling() else {
        return String::new();
    };
    if !matches!(
        previous.kind(),
        "groovydoc_comment" | "block_comment" | "line_comment"
    ) {
        return String::new();
    }
    let gap = &file.text[previous.end_byte()..node.start_byte()];
    if !gap.trim().is_empty() || gap.matches('\n').count() > 2 {
        return String::new();
    }
    let raw = text(file, previous)
        .trim()
        .trim_start_matches("/**")
        .trim_start_matches("/*")
        .trim_start_matches("//")
        .trim_end_matches("*/");
    clip_text(
        &raw.lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .collect::<Vec<_>>()
            .join("\n"),
        2048,
    )
}
#[allow(clippy::too_many_arguments)]
fn symbol(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    node: Node<'_>,
    name: &str,
    kind: &str,
    qualified: String,
    parent: &str,
    signature: String,
) -> Option<String> {
    let id = stable_id(
        "groovy-symbol",
        &format!(
            "{}\0{}\0{kind}\0{qualified}",
            module.package.id, module.path
        ),
    );
    let declaration = node
        .parent()
        .filter(|parent| {
            node.kind() == "variable_declarator" && parent.kind() == "field_declaration"
        })
        .unwrap_or(node);
    let visibility = ["public", "protected", "private"]
        .into_iter()
        .find(|wanted| modifier(file, declaration, wanted))
        .unwrap_or("public");
    let is_static = modifier(file, declaration, "static") || node.kind() == "enum_constant";
    let entry_point = kind == "method" && name == "main" && is_static;
    let result = engine.add_node(GraphNode {
        id,
        name: name.into(),
        qualified_name: qualified.clone(),
        kind: kind.into(),
        parent_id: Some(parent.into()),
        package_id: module.package.id.clone(),
        source: Some(engine.anchor(file, &module.package, &qualified, kind, node.byte_range())),
        signature: clip_text(&signature, 2048),
        documentation: documentation(file, declaration),
        visibility: visibility.into(),
        entry_point,
        conditions: if is_static {
            vec!["static".into()]
        } else {
            Vec::new()
        },
        ..Default::default()
    });
    if result.is_none() {
        module.structure_limited = true;
    }
    result
}
#[allow(clippy::too_many_arguments)]
fn relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    module: &mut Module,
    ctx: &Context,
    target: Target,
    kind: &'static str,
    range: Range<usize>,
    limits: (usize, usize),
) {
    if module.limited || engine.is_batch_context(&file.path) {
        return;
    }
    let from = ctx
        .callable
        .as_ref()
        .or(ctx.owner.as_ref())
        .unwrap_or(&module.id)
        .clone();
    if !engine.accepts_relation_at(&from, kind, &file.path, &file.range(range.clone())) {
        return;
    }
    let names = match &target {
        Target::Type(name) => name.len(),
        Target::Call { receiver, name, .. } | Target::Property { receiver, name } => {
            name.len()
                + match receiver {
                    Receiver::Name(value) | Receiver::Typed(value) | Receiver::ThisField(value) => {
                        value.len()
                    }
                    _ => 0,
                }
        }
    };
    let bytes = names + from.len() + module.path.len() + 192;
    if module.relations.len() >= limits.0.min(100_000)
        || module.pending_bytes.saturating_add(bytes) > limits.1.min(16 * 1024 * 1024)
    {
        module.limited = true;
        engine.graph.coverage.truncated = true;
        engine.limitation(format!(
            "groovy-pending-limit: {}; relation candidates exceeded the current bounded window",
            file.path
        ));
        return;
    }
    module.pending_bytes += bytes;
    module.relations.push(Relation {
        from,
        owner: ctx.owner.clone(),
        target,
        kind,
        range,
    });
}
fn arity(node: Option<Node<'_>>) -> Option<usize> {
    let node = node?;
    let children = children(node);
    if children.iter().any(|child| {
        matches!(
            child.kind(),
            "spread_arguments" | "named_argument" | "spread_map_entry"
        )
    }) {
        return None;
    }
    Some(
        children
            .iter()
            .filter(|child| !matches!(child.kind(), "line_comment" | "block_comment"))
            .count(),
    )
}
fn signature(file: &SourceFile, node: Node<'_>) -> String {
    let end = node
        .child_by_field_name("body")
        .map_or(node.end_byte(), |body| body.start_byte());
    file.text
        .get(node.start_byte()..end)
        .unwrap_or("")
        .trim()
        .into()
}

pub(super) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    tree: &Tree,
    module: &mut Module,
    relation_limit: usize,
    byte_limit: usize,
) {
    let limits = (relation_limit, byte_limit);
    let mut scopes = vec![Scope::default()];
    let mut root_ctx = Context {
        parent: module.id.clone(),
        owner: None,
        callable: None,
        scope: 0,
        in_closure: false,
    };
    let roots = children(tree.root_node());
    // Source package identity is available before any declaration irrespective of annotations.
    for node in &roots {
        if node.kind() == "package_declaration"
            && let Some(name) = node.child_by_field_name("name")
        {
            module.package_name = compact(text(file, name));
            let qualified = module.package_name.clone();
            let parent = module.id.clone();
            if let Some(id) = symbol(
                engine,
                file,
                module,
                *node,
                &qualified,
                "module",
                qualified.clone(),
                &parent,
                signature(file, *node),
            ) {
                root_ctx.parent = id;
            }
        }
    }
    let mut pending: Vec<_> = roots
        .into_iter()
        .rev()
        .map(|node| (node, root_ctx.clone()))
        .collect();
    while let Some((node, mut ctx)) = pending.pop() {
        if module.structure_limited {
            break;
        }
        let kind = node.kind();
        if matches!(
            kind,
            "package_declaration" | "line_comment" | "block_comment" | "groovydoc_comment"
        ) {
            continue;
        }
        if kind == "import_declaration" {
            if let Some(name) = node.child_by_field_name("name") {
                let mut name = compact(text(file, name));
                let raw = text(file, node);
                let wildcard =
                    name.ends_with(".*") || raw.trim_end_matches(';').trim_end().ends_with(".*");
                name = name.trim_end_matches(".*").into();
                let is_static = modifier(file, node, "static");
                let alias = node
                    .child_by_field_name("alias")
                    .map(|alias| text(file, alias).into());
                let (name, member) = if is_static && !wildcard {
                    name.rsplit_once('.')
                        .map(|(owner, member)| (owner.to_owned(), Some(member.to_owned())))
                        .unwrap_or((name, None))
                } else {
                    (name, None)
                };
                if module.imports.len() < 128 {
                    module.imports.push(Import {
                        name,
                        member,
                        wildcard,
                        alias: if is_static && wildcard {
                            Some("static".into())
                        } else {
                            alias
                        },
                        range: node.byte_range(),
                    });
                } else {
                    module.limited = true;
                    engine.graph.coverage.truncated = true;
                    engine.limitation("groovy-pending-limit: import declarations exceed 128");
                }
            }
            continue;
        }
        if let Some(graph_kind) = type_kind(kind) {
            let Some(name_node) = node.child_by_field_name("name") else {
                continue;
            };
            let name = text(file, name_node);
            let prefix = ctx
                .owner
                .as_ref()
                .and_then(|id| module.types.get(id))
                .map(|ty| ty.qualified.as_str())
                .unwrap_or(&module.package_name);
            let qualified = if prefix.is_empty() {
                name.into()
            } else {
                format!("{prefix}.{name}")
            };
            let Some(id) = symbol(
                engine,
                file,
                module,
                node,
                name,
                graph_kind,
                qualified.clone(),
                &ctx.parent,
                signature(file, node),
            ) else {
                break;
            };
            ctx.scope = new_scope(&mut scopes, ctx.scope);
            type_parameters(file, node, &mut scopes, ctx.scope);
            let mut supers = Vec::new();
            for clause in children(node).into_iter().filter(|child| {
                matches!(
                    child.kind(),
                    "superclass" | "super_interfaces" | "extends_interfaces"
                )
            }) {
                for ty in children(clause) {
                    let name = scoped_type(&scopes, ctx.scope, text(file, ty));
                    if !name.is_empty() {
                        supers.push(name);
                    }
                }
            }
            module.types.insert(
                id.clone(),
                TypeInfo {
                    id: id.clone(),
                    name: name.into(),
                    qualified,
                    supers,
                    methods: BTreeMap::new(),
                    properties: BTreeMap::new(),
                },
            );
            ctx.owner = Some(id.clone());
            ctx.parent = id;
            ctx.callable = None;
            ctx.in_closure = false;
        } else if matches!(kind, "method_declaration" | "constructor_declaration") {
            let Some(name_node) = node.child_by_field_name("name") else {
                continue;
            };
            let name = text(file, name_node);
            let constructor = kind == "constructor_declaration";
            let params = node
                .child_by_field_name("parameters")
                .map(children)
                .unwrap_or_default();
            let params: Vec<_> = params
                .into_iter()
                .filter(|node| node.kind() == "formal_parameter")
                .collect();
            let types: Vec<_> = params
                .iter()
                .map(|parameter| {
                    parameter
                        .child_by_field_name("type")
                        .map_or("def".into(), |ty| compact(text(file, ty)))
                })
                .collect();
            let varargs = types.last().is_some_and(|ty| ty.ends_with("..."));
            let defaults = params
                .iter()
                .filter(|parameter| parameter.child_by_field_name("default").is_some())
                .count();
            let maximum = (!varargs).then_some(params.len());
            let minimum = params.len().saturating_sub(defaults + usize::from(varargs));
            let owner_name = ctx
                .owner
                .as_ref()
                .and_then(|id| module.types.get(id))
                .map(|ty| ty.qualified.as_str())
                .unwrap_or(&module.path);
            let qualified = format!(
                "{owner_name}::{}({})",
                if constructor { "<init>" } else { name },
                types.join(",")
            );
            let graph_kind = if constructor {
                "constructor"
            } else if ctx.owner.is_some() {
                "method"
            } else {
                "function"
            };
            let Some(id) = symbol(
                engine,
                file,
                module,
                node,
                name,
                graph_kind,
                qualified,
                &ctx.parent,
                signature(file, node),
            ) else {
                break;
            };
            super::super::jvm::register_callable(engine, &id, minimum, params.len(), varargs);
            let method = Method {
                id: id.clone(),
                name: name.into(),
                minimum,
                maximum,
                is_static: modifier(file, node, "static"),
                constructor,
            };
            if let Some(ty) = ctx
                .owner
                .as_ref()
                .and_then(|owner| module.types.get_mut(owner))
            {
                ty.methods
                    .entry(method.name.clone())
                    .or_default()
                    .push(method);
            } else {
                module
                    .functions
                    .entry(method.name.clone())
                    .or_default()
                    .push(method);
            }
            ctx.scope = new_scope(&mut scopes, ctx.scope);
            type_parameters(file, node, &mut scopes, ctx.scope);
            for parameter in &params {
                if let Some(name) = parameter.child_by_field_name("name") {
                    let ty = parameter
                        .child_by_field_name("type")
                        .map(|ty| scoped_type(&scopes, ctx.scope, text(file, ty)))
                        .filter(|name| !name.is_empty());
                    scopes[ctx.scope]
                        .bindings
                        .insert(text(file, name).into(), ty);
                }
            }
            ctx.parent = id.clone();
            ctx.callable = Some(id);
            ctx.in_closure = false;
        } else if matches!(
            kind,
            "block"
                | "closure"
                | "lambda_expression"
                | "for_in_statement"
                | "for_statement"
                | "catch_clause"
        ) {
            ctx.scope = new_scope(&mut scopes, ctx.scope);
            if matches!(kind, "closure" | "lambda_expression") {
                ctx.in_closure = true;
                scopes[ctx.scope].bindings.insert("it".into(), None);
            }
            if kind == "for_in_statement"
                && let Some(variable) = node.child_by_field_name("variable")
            {
                let ty = node
                    .child_by_field_name("type")
                    .map(|ty| scoped_type(&scopes, ctx.scope, text(file, ty)))
                    .filter(|name| !name.is_empty());
                scopes[ctx.scope]
                    .bindings
                    .insert(text(file, variable).into(), ty);
            }
        } else if matches!(kind, "closure_parameter" | "catch_formal_parameter") {
            if let Some(name) = node.child_by_field_name("name") {
                let ty = node
                    .child_by_field_name("type")
                    .map(|ty| scoped_type(&scopes, ctx.scope, text(file, ty)))
                    .filter(|name| !name.is_empty());
                scopes[ctx.scope]
                    .bindings
                    .insert(text(file, name).into(), ty);
            }
        } else if kind == "local_variable_declaration"
            && let Some(name) = node.child_by_field_name("name")
        {
            let ty = node
                .child_by_field_name("type")
                .map(|ty| scoped_type(&scopes, ctx.scope, text(file, ty)))
                .filter(|name| !name.is_empty());
            scopes[ctx.scope]
                .bindings
                .insert(text(file, name).into(), ty);
        }
        if matches!(
            kind,
            "variable_declarator" | "record_component" | "enum_constant"
        ) && let Some(name_node) = node.child_by_field_name("name")
        {
            let name = text(file, name_node);
            let parent = node.parent();
            let field = parent.is_some_and(|parent| parent.kind() == "field_declaration")
                || matches!(kind, "record_component" | "enum_constant");
            let ty_node = node.child_by_field_name("type").or_else(|| {
                parent
                    .filter(|parent| {
                        matches!(
                            parent.kind(),
                            "field_declaration" | "local_variable_declaration"
                        )
                    })
                    .and_then(|parent| parent.child_by_field_name("type"))
            });
            let ty = ty_node
                .map(|node| scoped_type(&scopes, ctx.scope, text(file, node)))
                .filter(|name| !name.is_empty());
            if field && let Some(owner) = ctx.owner.as_ref() {
                let declaration = if kind == "record_component" || kind == "enum_constant" {
                    node
                } else {
                    parent.unwrap()
                };
                let owner_name = &module.types[owner].qualified;
                let qualified = format!("{owner_name}.{name}");
                let graph_kind = if kind == "enum_constant" {
                    "constant"
                } else if modifier(file, declaration, "private") {
                    "field"
                } else {
                    "property"
                };
                if let Some(id) = symbol(
                    engine,
                    file,
                    module,
                    node,
                    name,
                    graph_kind,
                    qualified,
                    &ctx.parent,
                    signature(file, declaration),
                ) {
                    module.types.get_mut(owner).unwrap().properties.insert(
                        name.into(),
                        Property {
                            id: id.clone(),
                            ty: ty.clone(),
                            is_static: modifier(file, declaration, "static")
                                || kind == "enum_constant",
                        },
                    );
                    ctx.callable = Some(id);
                    if let (Some(ty), Some(ty_node)) = (ty.clone(), ty_node) {
                        relation(
                            engine,
                            file,
                            module,
                            &ctx,
                            Target::Type(ty),
                            "uses-type",
                            ty_node.byte_range(),
                            limits,
                        );
                    }
                }
            } else {
                scopes[ctx.scope].bindings.insert(name.into(), ty);
            }
        }
        if matches!(kind, "type_identifier" | "qualified_type" | "generic_type") {
            let nested = node
                .parent()
                .is_some_and(|parent| matches!(parent.kind(), "qualified_type" | "generic_type"));
            if !nested {
                let name = scoped_type(&scopes, ctx.scope, text(file, node));
                if !name.is_empty() {
                    let relation_kind = match node.parent().map(|parent| parent.kind()) {
                        Some("superclass" | "extends_interfaces") => "extends",
                        Some("super_interfaces") => "implements",
                        _ => "uses-type",
                    };
                    relation(
                        engine,
                        file,
                        module,
                        &ctx,
                        Target::Type(name),
                        relation_kind,
                        node.byte_range(),
                        limits,
                    );
                }
            }
        } else if kind == "annotation"
            && let Some(name) = node.child_by_field_name("name")
        {
            relation(
                engine,
                file,
                module,
                &ctx,
                Target::Type(compact(text(file, name))),
                "uses-type",
                name.byte_range(),
                limits,
            );
        } else if kind == "object_creation_expression"
            && let Some(ty) = node.child_by_field_name("type")
        {
            let name = scoped_type(&scopes, ctx.scope, text(file, ty));
            if !name.is_empty() {
                relation(
                    engine,
                    file,
                    module,
                    &ctx,
                    Target::Call {
                        receiver: Receiver::Typed(name),
                        name: "<init>".into(),
                        arity: arity(node.child_by_field_name("arguments")),
                        constructor: true,
                    },
                    "calls",
                    node.byte_range(),
                    limits,
                );
            }
        } else if kind == "method_invocation" || kind == "command_chain" {
            let function = node.child_by_field_name(if kind == "method_invocation" {
                "function"
            } else {
                "receiver"
            });
            if let Some(function) = function {
                let args = if kind == "method_invocation" {
                    arity(node.child_by_field_name("arguments")).map(|count| {
                        count + usize::from(node.child_by_field_name("closure").is_some())
                    })
                } else {
                    let mut cursor = node.walk();
                    let args: Vec<_> = node
                        .children_by_field_name("argument", &mut cursor)
                        .collect();
                    if args.iter().any(|arg| {
                        matches!(
                            arg.kind(),
                            "named_argument" | "spread_arguments" | "spread_map_entry"
                        )
                    }) {
                        None
                    } else {
                        Some(args.len())
                    }
                };
                let call = if function.kind() == "identifier" {
                    let name = text(file, function);
                    if binding(&scopes, ctx.scope, name).is_some() || ctx.in_closure {
                        None
                    } else {
                        Some((
                            if name == "super" {
                                Receiver::Super
                            } else if name == "this" {
                                Receiver::This
                            } else if ctx.owner.is_some() {
                                Receiver::Current
                            } else {
                                Receiver::Script
                            },
                            name.into(),
                            matches!(name, "this" | "super"),
                        ))
                    }
                } else if function.kind() == "field_access" {
                    function
                        .child_by_field_name("object")
                        .zip(function.child_by_field_name("field"))
                        .filter(|(_, name)| name.kind() == "identifier")
                        .map(|(object, name)| {
                            (
                                receiver(file, object, &ctx, &scopes),
                                text(file, name).into(),
                                false,
                            )
                        })
                } else {
                    None
                };
                if let Some((receiver, name, constructor)) = call
                    && !matches!(receiver, Receiver::Unknown)
                {
                    relation(
                        engine,
                        file,
                        module,
                        &ctx,
                        Target::Call {
                            receiver,
                            name,
                            arity: args,
                            constructor,
                        },
                        "calls",
                        node.byte_range(),
                        limits,
                    );
                }
            }
        } else if kind == "field_access" {
            let callee = node.parent().is_some_and(|parent| {
                parent
                    .child_by_field_name("function")
                    .is_some_and(|function| function.id() == node.id())
                    || parent
                        .child_by_field_name("receiver")
                        .is_some_and(|receiver| receiver.id() == node.id())
            });
            if !callee
                && let Some((object, name)) = node
                    .child_by_field_name("object")
                    .zip(node.child_by_field_name("field"))
                && name.kind() == "identifier"
            {
                let receiver = receiver(file, object, &ctx, &scopes);
                if !matches!(receiver, Receiver::Unknown) {
                    relation(
                        engine,
                        file,
                        module,
                        &ctx,
                        Target::Property {
                            receiver,
                            name: text(file, name).into(),
                        },
                        "references",
                        node.byte_range(),
                        limits,
                    );
                }
            }
        }
        for child in children(node).into_iter().rev() {
            pending.push((child, ctx.clone()));
        }
    }
    if module.structure_limited {
        engine.graph.coverage.truncated = true;
        engine.limitation(format!(
            "groovy-structure-limit: {}; declarations exceeded the graph budget",
            file.path
        ));
    }
}
