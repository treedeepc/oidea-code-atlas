//! Kotlin PSI structure and conservative JVM relationship candidates; no Kotlin compiler/build runs.
mod parse;
pub(crate) use parse::dependency_paths;

use super::{
    Engine, Focus,
    java::Catalog,
    jvm::{self, MemberTarget, PendingRelation},
    package_node_id,
    script::ScriptAnalysis,
    source::SourceFile,
};
use crate::{language, model::*};
use ktrs_syntax::{ElementId, SyntaxKind as K, Tree};
use parse::{Header, Parsed};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Clone)]
struct Symbol {
    id: String,
    name: String,
    qualified: String,
    kind: &'static str,
    parent: Option<usize>,
    element: ElementId,
    scope: ElementId,
    scope_end: ElementId,
    receiver: Option<String>,
    receiver_generic: bool,
    min_arity: usize,
    arity: usize,
    varargs: bool,
    supers: Vec<String>,
}
#[derive(Clone)]
struct Binding {
    name: String,
    ty: Option<String>,
    scope: ElementId,
    end: ElementId,
    at: ElementId,
    field_owner: Option<usize>,
}
struct Extension {
    id: String,
    package_id: String,
    min_arity: usize,
    arity: usize,
    varargs: bool,
}
#[derive(Default)]
struct ExtensionBudget {
    count: usize,
    bytes: usize,
}
struct ExtensionCall {
    from: String,
    name: String,
    ty: String,
    arity: usize,
    span: Range<usize>,
    owner: Option<String>,
    static_receiver: bool,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    header: Header,
    symbols: Vec<Symbol>,
    extensions: Vec<ExtensionCall>,
    structure_limited: bool,
    unknown: usize,
}

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| language::is_kotlin_path(path))
        .cloned()
        .collect();
    let mut protection = ScriptAnalysis::default();
    if paths.is_empty() {
        return Ok(protection);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(path))),
            path.clone(),
        )
    });
    let catalog = Catalog::build(engine);
    let mut modules = Vec::new();
    let mut extension_budget = ExtensionBudget::default();
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let id = stable_id("kotlin-file", &format!("{}\0{path}", package.id));
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: "Kotlin PSI syntax tree; static declarations and candidate relationships"
                    .into(),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let mut module = Module {
            path: path.clone(),
            id,
            package,
            header: Header::default(),
            symbols: vec![],
            extensions: vec![],
            structure_limited: false,
            unknown: 0,
        };
        match parse::parse(&file.text, path.ends_with(".kts")) {
            Ok(parsed) => {
                module.header = parse::header(&parsed);
                extract(engine, &file, &parsed, &mut module, &mut extension_budget);
                if !module.structure_limited {
                    engine.analyzed.insert(path.clone());
                }
            }
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("kotlin-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
            }
        }
        if module.structure_limited {
            engine.graph.coverage.truncated = true;
            engine.limitation(format!(
                "kotlin-structure-limit: {path}; required symbols did not fit the graph budget"
            ));
        }
        modules.push(module);
    }
    resolve_extensions(engine, &modules);
    catalog.add_dependencies(engine);
    let unknown: usize = modules.iter().map(|module| module.unknown).sum();
    if unknown > 0 {
        engine.limitation(format!("kotlin-reference-unresolved: {unknown} dynamic or untyped receivers remain unknown; no global simple-name lookup"));
    }
    engine.limitation("kotlin-syntax-only: pinned Kotlin PSI parser; imports, inheritance, types and calls are candidates, not compiler/classpath or runtime resolution; no Gradle/Maven execution, KSP/KAPT, generated declarations or implicit receiver inference");
    engine.limitation("kotlin-resolution: explicit types, same-package/imported declarations and unambiguous arity only; smart casts, operator/infix dispatch, inferred generic return types, delegated properties and platform-specific expect/actual selection remain unknown");
    if let Some(focus) = focus {
        let selected: BTreeSet<_> = modules
            .iter()
            .filter(|module| focus.contains(&module.path))
            .map(|module| module.path.as_str())
            .collect();
        protection.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|source| selected.contains(source.path.as_str()))
                })
                .map(|node| node.id.clone()),
        );
        for edge in &engine.graph.edges {
            if edge
                .source
                .as_ref()
                .is_some_and(|source| selected.contains(source.path.as_str()))
            {
                protection.protected_nodes.insert(edge.from.clone());
                protection.protected_nodes.insert(edge.to.clone());
            }
        }
        loop {
            let before = protection.protected_nodes.len();
            for node in &engine.graph.nodes {
                if protection.protected_nodes.contains(&node.id)
                    && let Some(parent) = &node.parent_id
                {
                    protection.protected_nodes.insert(parent.clone());
                }
            }
            if before == protection.protected_nodes.len() {
                break;
            }
        }
        protection.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|edge| {
                    edge.kind == "contains" && protection.protected_nodes.contains(&edge.to)
                        || edge
                            .source
                            .as_ref()
                            .is_some_and(|source| selected.contains(source.path.as_str()))
                })
                .map(|edge| edge.id.clone()),
        );
        if let Focus::File(path) = focus
            && language::is_kotlin_path(path)
            && modules
                .iter()
                .find(|module| module.path == path)
                .is_none_or(|module| module.structure_limited)
        {
            return Err(format!(
                "file-focus-limit: requested Kotlin file {path} did not fit the graph budget"
            ));
        }
    }
    Ok(protection)
}

fn direct(tree: &Tree, element: ElementId, kind: K) -> Option<ElementId> {
    tree.children(element).find(|id| tree.kind(*id) == kind)
}
fn direct_name(tree: &Tree, element: ElementId) -> Option<String> {
    direct(tree, element, K::IDENTIFIER).map(|id| parse::identifier(tree.text_of(id)))
}
fn type_kind(kind: &str) -> bool {
    matches!(
        kind,
        "class" | "interface" | "object" | "enum" | "annotation"
    )
}
fn nearest_type(symbols: &[Symbol], mut owner: Option<usize>) -> Option<usize> {
    for _ in 0..64 {
        let id = owner?;
        if type_kind(symbols[id].kind) {
            return Some(id);
        }
        owner = symbols[id].parent;
    }
    None
}
fn modifiers(tree: &Tree, element: ElementId) -> Vec<String> {
    direct(tree, element, K::MODIFIER_LIST)
        .map(|id| {
            tree.children(id)
                .filter(|child| tree.is_token(*child) && !tree.kind(*child).is_trivia())
                .map(|child| tree.text_of(child).into())
                .collect()
        })
        .unwrap_or_default()
}
fn type_name(tree: &Tree, id: ElementId) -> Option<String> {
    if tree.kind(id) == K::FUNCTION_TYPE {
        return None;
    }
    let mut parts = Vec::new();
    let mut queue = vec![id];
    while let Some(at) = queue.pop() {
        if tree.kind(at) == K::FUNCTION_TYPE {
            return None;
        }
        if tree.kind(at) == K::REFERENCE_EXPRESSION {
            parts.push(parse::identifier(tree.text_of(at)));
            continue;
        }
        let mut children: Vec<_> = tree
            .children(at)
            .filter(|child| {
                !matches!(
                    tree.kind(*child),
                    K::TYPE_ARGUMENT_LIST | K::ANNOTATION_ENTRY | K::MODIFIER_LIST
                )
            })
            .collect();
        children.reverse();
        queue.extend(children);
    }
    (!parts.is_empty()).then(|| parts.join("."))
}
fn parameter_data(tree: &Tree, element: ElementId) -> (Vec<String>, usize, bool) {
    let Some(list) = direct(tree, element, K::VALUE_PARAMETER_LIST) else {
        return (vec![], 0, false);
    };
    let mut types = Vec::new();
    let mut required = 0;
    let mut varargs = false;
    for parameter in tree
        .children(list)
        .filter(|id| tree.kind(*id) == K::VALUE_PARAMETER)
    {
        let ty = direct(tree, parameter, K::TYPE_REFERENCE)
            .map(|id| tree.text_of(id).split_whitespace().collect::<String>())
            .unwrap_or_else(|| "?".into());
        let variable = modifiers(tree, parameter)
            .iter()
            .any(|value| value == "vararg");
        varargs |= variable;
        if direct(tree, parameter, K::EQ).is_none() && !variable {
            required += 1;
        }
        types.push(ty);
    }
    (types, required, varargs)
}
fn function_receiver(tree: &Tree, element: ElementId) -> Option<String> {
    let name = direct(tree, element, K::IDENTIFIER)?;
    tree.children(element)
        .find(|id| *id < name && tree.kind(*id) == K::TYPE_REFERENCE)
        .and_then(|id| type_name(tree, id))
}
fn source_header(parsed: &Parsed, id: ElementId) -> Range<usize> {
    let tree = &parsed.tree;
    let mut range = parsed.range(id);
    if let Some(body) = tree
        .children(id)
        .find(|child| matches!(tree.kind(*child), K::BLOCK | K::CLASS_BODY | K::EQ))
    {
        range.end = parsed.range(body).start;
    }
    range
}
fn documentation(tree: &Tree, id: ElementId) -> String {
    let doc = tree
        .children(id)
        .find(|child| tree.kind(*child) == K::DOC_COMMENT)
        .or_else(|| {
            let mut previous = tree.prev_sibling(id);
            for _ in 0..4 {
                let at = previous?;
                if tree.kind(at) == K::DOC_COMMENT {
                    return Some(at);
                }
                if !tree.kind(at).is_trivia() {
                    return None;
                }
                previous = tree.prev_sibling(at);
            }
            None
        });
    doc.map(|id| {
        tree.text_of(id)
            .trim()
            .trim_start_matches("/**")
            .trim_end_matches("*/")
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()
    })
    .unwrap_or_default()
}

fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    parsed: &Parsed,
    module: &mut Module,
    extension_budget: &mut ExtensionBudget,
) {
    let tree = &parsed.tree;
    let mut owners: Vec<Option<usize>> = vec![None; tree.len()];
    let mut declarations = BTreeMap::<ElementId, usize>::new();
    let mut type_parameters = BTreeMap::<String, Vec<(ElementId, ElementId)>>::new();
    for element in 0..tree.len() as u32 {
        if tree.kind(element) != K::TYPE_PARAMETER {
            continue;
        }
        if let Some(name) = direct_name(tree, element)
            && let Some(scope) = tree.parent(element).and_then(|parent| tree.parent(parent))
        {
            type_parameters
                .entry(name)
                .or_default()
                .push((scope, tree.subtree_end(scope)));
        }
    }
    for element in 0..tree.len() as u32 {
        let inherited = tree
            .parent(element)
            .and_then(|parent| owners[parent as usize]);
        owners[element as usize] = inherited;
        if tree.is_token(element) {
            continue;
        }
        let lexical = tree.kind(element);
        let parent_kind = tree.parent(element).map(|id| tree.kind(id));
        let mut parent = inherited;
        let mods = modifiers(tree, element);
        let mut constructor = false;
        let kind = match lexical {
            K::CLASS if direct(tree, element, K::INTERFACE_KEYWORD).is_some() => "interface",
            K::CLASS if mods.iter().any(|item| item == "enum") => "enum",
            K::CLASS if mods.iter().any(|item| item == "annotation") => "annotation",
            K::CLASS => "class",
            K::OBJECT_DECLARATION => "object",
            K::FUN => {
                if inherited.is_some_and(|id| type_kind(module.symbols[id].kind)) {
                    "method"
                } else {
                    "function"
                }
            }
            K::PROPERTY
                if matches!(
                    parent_kind,
                    Some(K::CLASS_BODY | K::KT_FILE | K::FILE | K::SCRIPT)
                ) || tree
                    .parent(element)
                    .and_then(|parent| tree.parent(parent))
                    .is_some_and(|parent| tree.kind(parent) == K::SCRIPT) =>
            {
                "property"
            }
            K::TYPEALIAS => "type",
            K::ENUM_ENTRY => "constant",
            K::PRIMARY_CONSTRUCTOR | K::SECONDARY_CONSTRUCTOR => {
                constructor = true;
                "constructor"
            }
            K::VALUE_PARAMETER
                if direct(tree, element, K::VAL_KEYWORD).is_some()
                    || direct(tree, element, K::VAR_KEYWORD).is_some() =>
            {
                parent = nearest_type(&module.symbols, inherited);
                if parent.is_none() {
                    continue;
                }
                "property"
            }
            _ => continue,
        };
        let owner_type = nearest_type(&module.symbols, parent);
        let name = if constructor {
            owner_type.map(|id| module.symbols[id].name.clone())
        } else {
            direct_name(tree, element).or_else(|| {
                (kind == "object").then(|| {
                    if mods.iter().any(|item| item == "companion") {
                        "Companion".into()
                    } else {
                        format!("anonymous@{}", parsed.range(element).start)
                    }
                })
            })
        };
        let Some(name) = name else {
            continue;
        };
        let (parameters, min_arity, varargs) =
            if matches!(kind, "method" | "function" | "constructor") {
                parameter_data(tree, element)
            } else {
                (vec![], 0, false)
            };
        let receiver = (lexical == K::FUN)
            .then(|| function_receiver(tree, element))
            .flatten();
        let receiver_generic = receiver
            .as_ref()
            .is_some_and(|name| is_type_parameter(&type_parameters, name, element));
        let base = parent
            .map(|id| module.symbols[id].qualified.clone())
            .unwrap_or_else(|| module.header.package.clone());
        let qualified = if constructor {
            format!("{base}.<init>({})", parameters.join(","))
        } else if kind == "function" && parent.is_none() {
            format!("{base}::{name}({})", parameters.join(","))
        } else if matches!(kind, "method" | "function") {
            format!("{base}.{name}({})", parameters.join(","))
        } else if base.is_empty() {
            name.clone()
        } else {
            format!("{base}.{name}")
        };
        let qualified = if let Some(receiver) = &receiver {
            format!("{qualified}@{receiver}")
        } else {
            qualified
        };
        let id = stable_id(
            "kotlin-symbol",
            &format!("{}\0{}\0{kind}\0{qualified}", module.package.id, file.path),
        );
        let range = parsed.range(element);
        let header = source_header(parsed, element);
        let parent_id = parent
            .map(|id| module.symbols[id].id.clone())
            .unwrap_or_else(|| module.id.clone());
        let visibility = mods
            .iter()
            .find(|word| {
                matches!(
                    word.as_str(),
                    "private" | "protected" | "internal" | "public"
                )
            })
            .cloned()
            .unwrap_or_else(|| "public".into());
        if engine
            .add_node(GraphNode {
                id: id.clone(),
                name: name.clone(),
                qualified_name: qualified.clone(),
                kind: kind.into(),
                parent_id: Some(parent_id),
                package_id: module.package.id.clone(),
                source: Some(engine.anchor(file, &module.package, &qualified, kind, range)),
                signature: file.text[header].trim().into(),
                documentation: documentation(tree, element),
                visibility,
                entry_point: kind == "function" && name == "main" && parent.is_none(),
                conditions: mods,
                summary: if receiver.is_some() {
                    format!(
                        "Kotlin extension on {}; syntax candidate",
                        receiver.as_deref().unwrap_or("")
                    )
                } else {
                    "Kotlin PSI declaration".into()
                },
                ..Default::default()
            })
            .is_none()
        {
            module.structure_limited = true;
            break;
        }
        if matches!(kind, "method" | "function" | "constructor")
            && receiver.is_none()
            && (kind != "function" || parent.is_none())
        {
            jvm::register_callable(engine, &id, min_arity, parameters.len(), varargs);
        }
        let supers = direct(tree, element, K::SUPER_TYPE_LIST)
            .map(|list| {
                tree.children(list)
                    .filter_map(|entry| {
                        (entry..tree.subtree_end(entry))
                            .find(|id| tree.kind(*id) == K::TYPE_REFERENCE)
                            .and_then(|id| type_name(tree, id))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let index = module.symbols.len();
        let scope = tree.parent(element).unwrap_or(Tree::ROOT);
        module.symbols.push(Symbol {
            id,
            name,
            qualified,
            kind,
            parent,
            element,
            scope,
            scope_end: tree.subtree_end(scope),
            receiver,
            receiver_generic,
            min_arity,
            arity: parameters.len(),
            varargs,
            supers,
        });
        declarations.insert(element, index);
        owners[element as usize] = Some(index);
    }
    if module.structure_limited {
        return;
    }
    let mut bindings = Vec::new();
    for element in 0..tree.len() as u32 {
        if tree.is_token(element)
            || !matches!(
                tree.kind(element),
                K::PROPERTY | K::VALUE_PARAMETER | K::DESTRUCTURING_DECLARATION_ENTRY
            )
        {
            continue;
        }
        let Some(name) = direct_name(tree, element) else {
            continue;
        };
        let owner = owners[element as usize];
        let class_property = declarations
            .get(&element)
            .is_some_and(|id| module.symbols[*id].kind == "property");
        let mut scope = tree.parent(element).unwrap_or(Tree::ROOT);
        if class_property {
            scope = nearest_type(&module.symbols, owner)
                .map(|id| module.symbols[id].element)
                .unwrap_or(Tree::ROOT);
        } else {
            for _ in 0..64 {
                if matches!(
                    tree.kind(scope),
                    K::FUN
                        | K::BLOCK
                        | K::FUNCTION_LITERAL
                        | K::SECONDARY_CONSTRUCTOR
                        | K::PRIMARY_CONSTRUCTOR
                        | K::CLASS
                ) {
                    break;
                }
                let Some(parent) = tree.parent(scope) else {
                    break;
                };
                scope = parent;
            }
            if tree.kind(scope) == K::PRIMARY_CONSTRUCTOR {
                scope = tree.parent(scope).unwrap_or(scope);
            }
        }
        let ty = direct(tree, element, K::TYPE_REFERENCE)
            .and_then(|id| type_name(tree, id))
            .or_else(|| initializer_type(tree, element, &bindings))
            .filter(|name| !is_type_parameter(&type_parameters, name, element));
        bindings.push(Binding {
            name,
            ty,
            scope,
            end: tree.subtree_end(scope),
            at: if class_property || tree.kind(element) == K::VALUE_PARAMETER {
                scope
            } else {
                element
            },
            field_owner: class_property
                .then(|| nearest_type(&module.symbols, owner))
                .flatten(),
        });
    }
    if engine.is_batch_context(&file.path) {
        return;
    }
    for import in &module.header.imports {
        if import.wildcard {
            continue;
        }
        enqueue(
            engine,
            module,
            &module.id,
            vec![vec![import.name.clone()]],
            None,
            "imports",
            import.range.clone(),
        );
        if let Some((namespace, name)) = import.name.rsplit_once('.') {
            enqueue(
                engine,
                module,
                &module.id,
                vec![vec![namespace.into()]],
                Some(MemberTarget {
                    name: name.into(),
                    arity: None,
                    static_only: true,
                    kind: jvm::MemberKind::Any,
                }),
                "imports",
                import.range.clone(),
            );
        }
    }
    for element in 0..tree.len() as u32 {
        if tree.is_token(element) {
            continue;
        }
        let symbol = owners[element as usize];
        let from = symbol
            .map(|id| module.symbols[id].id.clone())
            .unwrap_or_else(|| module.id.clone());
        let owner =
            nearest_type(&module.symbols, symbol).map(|id| module.symbols[id].qualified.clone());
        let span = parsed.range(element);
        match tree.kind(element) {
            K::USER_TYPE => {
                if tree
                    .parent(element)
                    .is_some_and(|parent| tree.kind(parent) == K::USER_TYPE)
                {
                    continue;
                }
                let Some(name) = type_name(tree, element) else {
                    continue;
                };
                if builtin(&name) {
                    continue;
                }
                if is_type_parameter(&type_parameters, &name, element) {
                    continue;
                }
                let mut kind = "uses-type";
                let mut at = tree.parent(element);
                for _ in 0..8 {
                    let Some(parent) = at else {
                        break;
                    };
                    match tree.kind(parent) {
                        K::SUPER_TYPE_CALL_ENTRY => {
                            kind = "extends";
                            break;
                        }
                        K::SUPER_TYPE_ENTRY | K::DELEGATED_SUPER_TYPE_ENTRY => {
                            kind = if symbol
                                .is_some_and(|id| module.symbols[id].kind == "interface")
                            {
                                "extends"
                            } else {
                                "implements"
                            };
                            break;
                        }
                        K::FUN | K::PROPERTY | K::CLASS_BODY | K::BLOCK => break,
                        _ => at = tree.parent(parent),
                    }
                }
                enqueue(
                    engine,
                    module,
                    &from,
                    type_candidates(module, owner.as_deref(), &name),
                    None,
                    kind,
                    span,
                );
            }
            K::CALL_EXPRESSION => {
                let Some(callee) = tree.children(element).find(|id| {
                    !tree.is_token(*id)
                        && !matches!(
                            tree.kind(*id),
                            K::TYPE_ARGUMENT_LIST | K::VALUE_ARGUMENT_LIST | K::LAMBDA_ARGUMENT
                        )
                }) else {
                    continue;
                };
                let Some(name) = expression_name(tree, callee) else {
                    module.unknown += 1;
                    continue;
                };
                if name.contains('.') {
                    module.unknown += 1;
                    continue;
                }
                let arity = direct(tree, element, K::VALUE_ARGUMENT_LIST)
                    .map(|list| {
                        tree.children(list)
                            .filter(|id| tree.kind(*id) == K::VALUE_ARGUMENT)
                            .count()
                    })
                    .unwrap_or(0)
                    + tree
                        .children(element)
                        .filter(|id| tree.kind(*id) == K::LAMBDA_ARGUMENT)
                        .count();
                let receiver = tree
                    .parent(element)
                    .filter(|parent| {
                        matches!(
                            tree.kind(*parent),
                            K::DOT_QUALIFIED_EXPRESSION | K::SAFE_ACCESS_EXPRESSION
                        ) && tree
                            .children(*parent)
                            .filter(|child| !tree.is_token(*child))
                            .last()
                            == Some(element)
                    })
                    .and_then(|parent| {
                        tree.children(parent)
                            .find(|child| !tree.is_token(*child) && *child != element)
                    });
                if let Some(receiver) = receiver {
                    if let Some(ty) =
                        receiver_type(tree, receiver, element, &bindings, module, symbol)
                    {
                        if is_type_parameter(&type_parameters, &ty, element) {
                            module.unknown += 1;
                            continue;
                        }
                        let candidates = type_candidates(module, owner.as_deref(), &ty);
                        enqueue(
                            engine,
                            module,
                            &from,
                            candidates,
                            Some(MemberTarget {
                                name: name.clone(),
                                arity: Some(arity),
                                static_only: receiver_is_static(tree, receiver, element, &bindings),
                                kind: jvm::MemberKind::Callable,
                            }),
                            "calls",
                            span.clone(),
                        );
                        if engine.accepts_relation_at(
                            &from,
                            "calls",
                            &file.path,
                            &file.range(span.clone()),
                        ) {
                            let static_receiver =
                                receiver_is_static(tree, receiver, element, &bindings);
                            let bytes = std::mem::size_of::<ExtensionCall>()
                                + from.len()
                                + name.len()
                                + ty.len()
                                + owner.as_ref().map_or(0, String::len);
                            if extension_budget.count >= engine.input.config.max_edges
                                || extension_budget.bytes.saturating_add(bytes)
                                    > engine.input.config.max_edge_bytes
                            {
                                engine.graph.coverage.truncated = true;
                                engine.limitation("kotlin-pending-limit: extension candidate identities exceeded the global count/byte window");
                            } else {
                                extension_budget.count += 1;
                                extension_budget.bytes += bytes;
                                module.extensions.push(ExtensionCall {
                                    from,
                                    name,
                                    ty,
                                    arity,
                                    span,
                                    owner,
                                    static_receiver,
                                });
                            }
                        }
                    } else {
                        module.unknown += 1;
                    }
                } else if binding(&bindings, &name, element).is_some() {
                    module.unknown += 1;
                } else if let Some(local) = local_function(module, &name, element, arity) {
                    add_relation(
                        engine,
                        file,
                        &module.package,
                        &from,
                        &local,
                        "calls",
                        span,
                        "Kotlin lexical local function candidate",
                    );
                } else {
                    if name.chars().next().is_some_and(char::is_uppercase)
                        || module
                            .symbols
                            .iter()
                            .any(|symbol| type_kind(symbol.kind) && symbol.name == name)
                    {
                        enqueue(
                            engine,
                            module,
                            &from,
                            type_candidates(module, owner.as_deref(), &name),
                            Some(MemberTarget {
                                name: "<init>".into(),
                                arity: Some(arity),
                                static_only: false,
                                kind: jvm::MemberKind::Callable,
                            }),
                            "calls",
                            span.clone(),
                        );
                    }
                    let (mut namespaces, mut actual) = function_candidates(module, &name);
                    let mut static_only = true;
                    if let Some(owner) = &owner {
                        let lexical = module.symbols.iter().any(|symbol| {
                            symbol.name == name
                                && symbol.parent.is_some_and(|parent| {
                                    module.symbols[parent].qualified == *owner
                                })
                        });
                        if lexical {
                            namespaces = vec![vec![owner.clone()]];
                            actual = name.clone();
                            static_only = false;
                        }
                    }
                    enqueue(
                        engine,
                        module,
                        &from,
                        namespaces,
                        Some(MemberTarget {
                            name: actual,
                            arity: Some(arity),
                            static_only,
                            kind: jvm::MemberKind::Callable,
                        }),
                        "calls",
                        span,
                    );
                }
            }
            K::CONSTRUCTOR_DELEGATION_CALL => {
                if let Some(owner_id) = nearest_type(&module.symbols, symbol) {
                    let target = if tree.text_of(element).trim_start().starts_with("super") {
                        module.symbols[owner_id].supers.first().cloned()
                    } else {
                        Some(module.symbols[owner_id].qualified.clone())
                    };
                    if let Some(target) = target {
                        let arity = direct(tree, element, K::VALUE_ARGUMENT_LIST)
                            .map(|list| {
                                tree.children(list)
                                    .filter(|id| tree.kind(*id) == K::VALUE_ARGUMENT)
                                    .count()
                            })
                            .unwrap_or(0);
                        enqueue(
                            engine,
                            module,
                            &from,
                            type_candidates(module, owner.as_deref(), &target),
                            Some(MemberTarget {
                                name: "<init>".into(),
                                arity: Some(arity),
                                static_only: false,
                                kind: jvm::MemberKind::Callable,
                            }),
                            "calls",
                            span,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

fn initializer_type(tree: &Tree, element: ElementId, bindings: &[Binding]) -> Option<String> {
    let eq = direct(tree, element, K::EQ)?;
    let expression = tree
        .children(element)
        .find(|id| *id > eq && !tree.is_token(*id))?;
    match tree.kind(expression) {
        K::CALL_EXPRESSION => tree
            .children(expression)
            .find(|id| tree.kind(*id) == K::REFERENCE_EXPRESSION)
            .map(|id| parse::identifier(tree.text_of(id)))
            .filter(|name| name.chars().next().is_some_and(char::is_uppercase)),
        K::REFERENCE_EXPRESSION => binding(
            bindings,
            &parse::identifier(tree.text_of(expression)),
            element,
        )
        .and_then(|binding| binding.ty.clone()),
        K::STRING_TEMPLATE => Some("String".into()),
        K::INTEGER_CONSTANT => Some("Int".into()),
        _ => None,
    }
}
fn binding<'a>(bindings: &'a [Binding], name: &str, at: ElementId) -> Option<&'a Binding> {
    bindings
        .iter()
        .filter(|binding| {
            binding.name == name && binding.scope <= at && at < binding.end && binding.at <= at
        })
        .max_by_key(|binding| (binding.scope, binding.at))
}
fn expression_name(tree: &Tree, id: ElementId) -> Option<String> {
    match tree.kind(id) {
        K::REFERENCE_EXPRESSION => Some(parse::identifier(tree.text_of(id))),
        K::THIS_EXPRESSION if tree.text_of(id).trim() == "this" => Some("this".into()),
        K::SUPER_EXPRESSION if tree.text_of(id).trim() == "super" => Some("super".into()),
        K::DOT_QUALIFIED_EXPRESSION | K::SAFE_ACCESS_EXPRESSION => {
            let mut parts = Vec::new();
            for child in tree.children(id).filter(|child| !tree.is_token(*child)) {
                parts.push(expression_name(tree, child)?);
            }
            Some(parts.join("."))
        }
        _ => None,
    }
}
fn receiver_type(
    tree: &Tree,
    id: ElementId,
    at: ElementId,
    bindings: &[Binding],
    module: &Module,
    symbol: Option<usize>,
) -> Option<String> {
    if tree.kind(id) == K::STRING_TEMPLATE {
        return Some("String".into());
    }
    let name = expression_name(tree, id)?;
    let owner = nearest_type(&module.symbols, symbol);
    if name == "this" {
        return owner
            .map(|id| module.symbols[id].qualified.clone())
            .or_else(|| symbol.and_then(|id| module.symbols[id].receiver.clone()));
    }
    if name == "super" {
        return owner.and_then(|id| module.symbols[id].supers.first().cloned());
    }
    let mut parts = name.split('.');
    let first = parts.next()?;
    if first == "this" {
        let field = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let owner = owner?;
        return bindings
            .iter()
            .find(|binding| binding.name == field && binding.field_owner == Some(owner))
            .and_then(|binding| binding.ty.clone());
    }
    if let Some(binding) = binding(bindings, first, at) {
        if parts.next().is_some() {
            return None;
        }
        return binding.ty.clone();
    }
    let first = name.split('.').next().unwrap_or("");
    (first.chars().next().is_some_and(char::is_uppercase)
        || name
            .rsplit('.')
            .next()
            .is_some_and(|last| last.chars().next().is_some_and(char::is_uppercase))
        || module
            .symbols
            .iter()
            .any(|symbol| type_kind(symbol.kind) && symbol.name == first)
        || module.header.imports.iter().any(|import| {
            !import.wildcard
                && import
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| import.name.rsplit('.').next().unwrap_or(""))
                    == first
        }))
    .then_some(name)
}
fn receiver_is_static(tree: &Tree, id: ElementId, at: ElementId, bindings: &[Binding]) -> bool {
    let Some(name) = expression_name(tree, id) else {
        return false;
    };
    let first = name.split('.').next().unwrap_or("");
    !matches!(first, "this" | "super") && binding(bindings, first, at).is_none()
}
fn is_type_parameter(
    parameters: &BTreeMap<String, Vec<(ElementId, ElementId)>>,
    name: &str,
    at: ElementId,
) -> bool {
    parameters
        .get(name)
        .is_some_and(|scopes| scopes.iter().any(|(scope, end)| *scope <= at && at < *end))
}
fn local_function(module: &Module, name: &str, at: ElementId, arity: usize) -> Option<String> {
    let choices: Vec<_> = module
        .symbols
        .iter()
        .filter(|symbol| {
            symbol.kind == "function"
                && symbol.parent.is_some()
                && symbol.name == name
                && symbol.min_arity <= arity
                && (symbol.varargs || arity <= symbol.arity)
                && symbol.element <= at
                && symbol.scope <= at
                && at < symbol.scope_end
        })
        .collect();
    (choices.len() == 1).then(|| choices[0].id.clone())
}
fn builtin(name: &str) -> bool {
    matches!(
        name.trim_start_matches("kotlin."),
        "Any"
            | "Nothing"
            | "Unit"
            | "String"
            | "Char"
            | "Boolean"
            | "Byte"
            | "Short"
            | "Int"
            | "Long"
            | "Float"
            | "Double"
            | "Array"
            | "IntArray"
            | "LongArray"
            | "BooleanArray"
            | "CharArray"
            | "ByteArray"
    )
}
fn qualified(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.into()
    } else {
        format!("{namespace}.{name}")
    }
}
fn type_candidates(module: &Module, owner: Option<&str>, name: &str) -> Vec<Vec<String>> {
    let name = name.trim().trim_end_matches('?');
    if name.is_empty() {
        return vec![];
    }
    let (first, rest) = name
        .split_once('.')
        .map_or((name, ""), |(first, rest)| (first, rest));
    let mut imports: Vec<_> = module
        .header
        .imports
        .iter()
        .filter(|import| {
            !import.wildcard
                && import
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| import.name.rsplit('.').next().unwrap_or(""))
                    == first
        })
        .map(|import| {
            if rest.is_empty() {
                import.name.clone()
            } else {
                format!("{}.{rest}", import.name)
            }
        })
        .collect();
    imports.sort();
    imports.dedup();
    if imports.len() > 1 {
        return vec![];
    }
    if !imports.is_empty() {
        return vec![imports];
    }
    let mut groups = Vec::new();
    if name.contains('.') {
        groups.push(vec![name.into()]);
    }
    if let Some(owner) = owner {
        let mut current = Some(owner);
        for _ in 0..4 {
            let Some(at) = current else {
                break;
            };
            groups.push(vec![qualified(at, name)]);
            current = at
                .rsplit_once('.')
                .map(|(outer, _)| outer)
                .filter(|outer| *outer != module.header.package);
        }
    }
    groups.push(vec![qualified(&module.header.package, name)]);
    let wild: Vec<_> = module
        .header
        .imports
        .iter()
        .filter(|import| import.wildcard)
        .map(|import| qualified(&import.name, name))
        .collect();
    if !wild.is_empty() {
        groups.push(wild);
    }
    groups.push(vec![
        format!("kotlin.{name}"),
        format!("kotlin.collections.{name}"),
        format!("java.lang.{name}"),
    ]);
    groups
}
fn function_candidates(module: &Module, name: &str) -> (Vec<Vec<String>>, String) {
    let exact: Vec<_> = module
        .header
        .imports
        .iter()
        .filter(|import| {
            !import.wildcard
                && import
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| import.name.rsplit('.').next().unwrap_or(""))
                    == name
        })
        .collect();
    if !exact.is_empty() {
        if exact.iter().any(|import| import.name != exact[0].name) {
            return (vec![], name.into());
        }
        let actual = exact[0].name.rsplit('.').next().unwrap_or(name).to_string();
        let namespaces = exact
            .iter()
            .filter_map(|import| {
                import
                    .name
                    .rsplit_once('.')
                    .map(|(namespace, _)| namespace.to_string())
            })
            .collect();
        return (vec![namespaces], actual);
    }
    let mut groups = vec![vec![module.header.package.clone()]];
    let wildcard = module
        .header
        .imports
        .iter()
        .filter(|import| import.wildcard)
        .map(|import| import.name.clone())
        .collect::<Vec<_>>();
    if !wildcard.is_empty() {
        groups.push(wildcard);
    }
    (groups, name.into())
}
fn enqueue(
    engine: &mut Engine<'_>,
    module: &Module,
    from: &str,
    type_candidates: Vec<Vec<String>>,
    member: Option<MemberTarget>,
    kind: &'static str,
    span: Range<usize>,
) {
    jvm::enqueue(
        engine,
        PendingRelation {
            from: from.into(),
            path: module.path.clone(),
            package_id: module.package.id.clone(),
            type_candidates,
            member,
            kind,
            span,
        },
    );
}
// Keep source provenance and relation fields explicit at the emission boundary.
#[allow(clippy::too_many_arguments)]
fn add_relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    package: &PackageIdentity,
    from: &str,
    to: &str,
    kind: &str,
    span: Range<usize>,
    evidence: &str,
) {
    if !engine.accepts_relation_at(from, kind, &file.path, &file.range(span.clone())) {
        return;
    }
    engine.add_edge(GraphEdge {
        from: from.into(),
        to: to.into(),
        kind: kind.into(),
        confidence: "candidate".into(),
        evidence: evidence.into(),
        source: Some(engine.relation_anchor(file, package, from, kind, span)),
        ..Default::default()
    });
}
type TypeIndex = BTreeMap<String, Vec<(String, String)>>;
fn receiver_identity(
    module: &Module,
    owner: Option<&str>,
    name: &str,
    types: &TypeIndex,
) -> Option<String> {
    for group in type_candidates(module, owner, name) {
        let mut identities = BTreeSet::new();
        for qualified in group {
            if let Some(available) = types.get(&qualified) {
                let local: Vec<_> = available
                    .iter()
                    .filter(|(_, package)| *package == module.package.id)
                    .collect();
                let selected: Vec<_> = if local.is_empty() {
                    available.iter().collect()
                } else {
                    local
                };
                identities.extend(selected.into_iter().map(|(id, _)| id.clone()));
            } else if let Some(simple) = qualified.strip_prefix("kotlin.")
                && builtin(simple)
            {
                identities.insert(format!("builtin:kotlin.{simple}"));
            } else if qualified == "java.lang.String" {
                identities.insert("builtin:kotlin.String".into());
            }
        }
        if identities.len() > 1 {
            return None;
        }
        if let Some(identity) = identities.into_iter().next() {
            return Some(identity);
        }
    }
    None
}
fn resolve_extensions(engine: &mut Engine<'_>, modules: &[Module]) {
    let mut types = TypeIndex::new();
    let mut member_names = BTreeSet::new();
    let mut inherited = BTreeSet::new();
    let mut objects = BTreeSet::new();
    for node in &engine.graph.nodes {
        if !node
            .source
            .as_ref()
            .is_some_and(|source| language::is_jvm_path(&source.path))
        {
            continue;
        }
        if node.kind == "object" {
            objects.insert(node.id.clone());
        }
        if type_kind(&node.kind) {
            types
                .entry(node.qualified_name.clone())
                .or_default()
                .push((node.id.clone(), node.package_id.clone()));
        }
        if let Some(parent) = &node.parent_id {
            member_names.insert((parent.clone(), node.name.clone()));
        }
    }
    for edge in &engine.graph.edges {
        if matches!(edge.kind.as_str(), "extends" | "implements") {
            inherited.insert(edge.from.clone());
        }
    }
    let mut extensions = BTreeMap::<(String, String, String), Vec<Extension>>::new();
    for module in modules {
        for symbol in &module.symbols {
            if !symbol.supers.is_empty() {
                inherited.insert(symbol.id.clone());
            }
            if symbol.kind != "function" || symbol.parent.is_some() || symbol.receiver_generic {
                continue;
            }
            let Some(receiver) = &symbol.receiver else {
                continue;
            };
            let Some(identity) = receiver_identity(module, None, receiver, &types) else {
                continue;
            };
            extensions
                .entry((module.header.package.clone(), symbol.name.clone(), identity))
                .or_default()
                .push(Extension {
                    id: symbol.id.clone(),
                    package_id: module.package.id.clone(),
                    min_arity: symbol.min_arity,
                    arity: symbol.arity,
                    varargs: symbol.varargs,
                });
        }
    }
    for module in modules {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = engine.files[&module.path].clone();
        for call in &module.extensions {
            let Some(identity) = receiver_identity(module, call.owner.as_deref(), &call.ty, &types)
            else {
                continue;
            };
            if call.static_receiver && !objects.contains(&identity) {
                continue;
            }
            // An inherited member may override extension dispatch; leave that case unknown.
            if member_names.contains(&(identity.clone(), call.name.clone()))
                || inherited.contains(&identity)
            {
                continue;
            }
            let (groups, actual) = function_candidates(module, &call.name);
            let mut selected = None;
            for group in groups {
                let candidates: Vec<_> = group
                    .iter()
                    .filter_map(|namespace| {
                        extensions.get(&(namespace.clone(), actual.clone(), identity.clone()))
                    })
                    .flatten()
                    .filter(|ext| {
                        ext.min_arity <= call.arity && (ext.varargs || call.arity <= ext.arity)
                    })
                    .collect();
                let local: Vec<_> = candidates
                    .iter()
                    .filter(|ext| ext.package_id == module.package.id)
                    .copied()
                    .collect();
                let candidates = if local.is_empty() { candidates } else { local };
                if candidates.len() > 1 {
                    break;
                }
                if candidates.len() == 1 {
                    selected = Some(candidates[0]);
                    break;
                }
            }
            if let Some(extension) = selected {
                add_relation(
                    engine,
                    &file,
                    &module.package,
                    &call.from,
                    &extension.id,
                    "calls",
                    call.span.clone(),
                    "Kotlin extension candidate with matching declaration/caller type identity and lexical import scope",
                );
            }
        }
    }
}
