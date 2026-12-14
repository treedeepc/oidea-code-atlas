//! Ruby CST declarations, lexical methods, literal requires and conservative receiver candidates.
use super::{
    Engine, Focus,
    elixir::shared::{self, Draft, children, text},
    polyglot::parse_tree,
    script::ScriptAnalysis,
    source::SourceFile,
};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;
#[derive(Clone)]
struct Context {
    namespace: String,
    parent: Option<usize>,
    singleton: bool,
    in_method: bool,
    private: bool,
    locals: BTreeSet<String>,
    types: BTreeMap<String, String>,
}
fn constant(file: &SourceFile, node: Node<'_>) -> Option<String> {
    match node.kind() {
        "constant" => Some(text(file, node).into()),
        "scope_resolution" => {
            let name = text(file, node.child_by_field_name("name")?);
            Some(if let Some(scope) = node.child_by_field_name("scope") {
                format!("{}::{name}", constant(file, scope)?)
            } else {
                format!("::{name}")
            })
        }
        _ => None,
    }
}
fn type_names(namespace: &str, name: &str) -> Vec<Vec<String>> {
    if let Some(name) = name.strip_prefix("::") {
        return vec![vec![name.into()]];
    }
    let mut groups = Vec::new();
    let mut scope = namespace;
    while !scope.is_empty() {
        groups.push(vec![format!("{scope}::{name}")]);
        scope = scope.rsplit_once("::").map_or("", |(parent, _)| parent);
    }
    groups.push(vec![name.into()]);
    groups
}
fn method_names(ctx: &Context, name: &str) -> Vec<Vec<String>> {
    let owner = if ctx.namespace.is_empty() {
        "Object"
    } else {
        &ctx.namespace
    };
    vec![vec![format!(
        "{owner}{}{name}",
        if ctx.singleton { "." } else { "#" }
    )]]
}
fn method_type(file: &SourceFile, node: Node<'_>) -> Option<String> {
    if node.kind() != "call"
        || node
            .child_by_field_name("method")
            .is_none_or(|method| text(file, method) != "new")
    {
        return None;
    }
    constant(file, node.child_by_field_name("receiver")?)
}
fn bind_names(file: &SourceFile, node: Node<'_>, out: &mut BTreeSet<String>) {
    if matches!(node.kind(), "identifier" | "constant") {
        out.insert(text(file, node).into());
        return;
    }
    if matches!(
        node.kind(),
        "scope_resolution" | "call" | "instance_variable" | "class_variable"
    ) {
        return;
    }
    for child in children(node) {
        bind_names(file, child, out);
    }
}
fn bindings(file: &SourceFile, node: Node<'_>, ctx: &mut Context) {
    if matches!(
        node.kind(),
        "method" | "singleton_method" | "class" | "module" | "lambda" | "block" | "do_block"
    ) {
        return;
    }
    if matches!(node.kind(), "assignment" | "operator_assignment") {
        if let Some(left) = node.child_by_field_name("left") {
            let mut names = BTreeSet::new();
            bind_names(file, left, &mut names);
            for name in names {
                if ctx.locals.contains(&name) {
                    ctx.types.remove(&name);
                } else if left.kind() == "identifier"
                    && let Some(ty) = node
                        .child_by_field_name("right")
                        .and_then(|n| method_type(file, n))
                {
                    ctx.types.insert(name.clone(), ty);
                }
                ctx.locals.insert(name);
            }
        }
    }
    for child in children(node) {
        bindings(file, child, ctx);
    }
}
fn literal(file: &SourceFile, node: Node<'_>) -> Option<String> {
    if node.kind() != "string" || children(node).iter().any(|n| n.kind() == "interpolation") {
        return None;
    }
    let raw = text(file, node);
    let quote = raw.chars().next()?;
    if !matches!(quote, '\'' | '"') || !raw.ends_with(quote) || raw.len() < 2 {
        return None;
    }
    let value = &raw[1..raw.len() - 1];
    (!value.contains('\\')).then(|| value.to_owned())
}
fn required_paths(path: &str, name: &str, relative: bool) -> Vec<String> {
    let name = if name.ends_with(".rb") {
        name.into()
    } else {
        format!("{name}.rb")
    };
    let directory = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let roots: Vec<&str> = if relative {
        vec![directory]
    } else {
        vec!["", "lib"]
    };
    roots
        .into_iter()
        .filter_map(|root| shared::join(root, &name))
        .collect()
}
fn visit(file: &SourceFile, node: Node<'_>, draft: &mut Draft, ctx: &mut Context) {
    match node.kind() {
        "class" | "module" => {
            let Some(name) = node
                .child_by_field_name("name")
                .and_then(|n| constant(file, n))
            else {
                return;
            };
            let qualified = if name.starts_with("::") {
                name.trim_start_matches("::").into()
            } else if ctx.namespace.is_empty() {
                name.clone()
            } else {
                format!("{}::{name}", ctx.namespace)
            };
            let kind = if node.kind() == "class" {
                "class"
            } else {
                "module"
            };
            let Some(index) = draft.declare(
                file,
                ctx.parent,
                node,
                name.rsplit("::").next().unwrap_or(&name),
                qualified.clone(),
                kind,
                false,
                true,
            ) else {
                return;
            };
            draft.declarations[index].documentation = shared::comment(file, node);
            if let Some(base) = node
                .child_by_field_name("superclass")
                .and_then(|n| n.named_child(0))
                .and_then(|n| constant(file, n))
            {
                draft.relation(
                    Some(index),
                    type_names(&ctx.namespace, &base),
                    "extends",
                    node.child_by_field_name("superclass").unwrap().byte_range(),
                );
            }
            let mut child = Context {
                namespace: qualified,
                parent: Some(index),
                singleton: true,
                in_method: false,
                private: false,
                locals: BTreeSet::new(),
                types: BTreeMap::new(),
            };
            if let Some(body) = node.child_by_field_name("body") {
                bindings(file, body, &mut child);
                visit(file, body, draft, &mut child);
            }
            return;
        }
        "singleton_class" => {
            return;
        }
        "method" | "singleton_method" => {
            let Some(name) = node.child_by_field_name("name") else {
                return;
            };
            let name = text(file, name).to_owned();
            let singleton = node.kind() == "singleton_method";
            let namespace = if singleton {
                match node.child_by_field_name("object") {
                    Some(object) if text(file, object) == "self" => ctx.namespace.clone(),
                    Some(object) => match constant(file, object) {
                        Some(value) => value.trim_start_matches("::").to_owned(),
                        None => return,
                    },
                    None => return,
                }
            } else {
                ctx.namespace.clone()
            };
            let owner = if namespace.is_empty() {
                "Object"
            } else {
                &namespace
            };
            let kind = if name == "initialize" && !singleton {
                "constructor"
            } else if namespace.is_empty() {
                "function"
            } else {
                "method"
            };
            let qualified = format!("{owner}{}{name}", if singleton { "." } else { "#" });
            let Some(index) = draft.declare(
                file,
                ctx.parent,
                node,
                &name,
                qualified,
                kind,
                ctx.private,
                false,
            ) else {
                return;
            };
            draft.declarations[index].documentation = shared::comment(file, node);
            let mut child = Context {
                namespace,
                parent: Some(index),
                singleton,
                in_method: true,
                private: ctx.private,
                locals: BTreeSet::new(),
                types: BTreeMap::new(),
            };
            if let Some(params) = node.child_by_field_name("parameters") {
                for param in children(params) {
                    let name = param.child_by_field_name("name").unwrap_or(param);
                    bind_names(file, name, &mut child.locals);
                }
            }
            if let Some(body) = node.child_by_field_name("body") {
                bindings(file, body, &mut child);
                visit(file, body, draft, &mut child);
            }
            return;
        }
        "call" => {
            let method = node
                .child_by_field_name("method")
                .map(|n| text(file, n))
                .unwrap_or("");
            let receiver = node.child_by_field_name("receiver");
            let args = node.child_by_field_name("arguments");
            if receiver.is_none() && matches!(method, "require" | "require_relative") {
                if let Some(value) = args
                    .and_then(|n| n.named_child(0))
                    .and_then(|n| literal(file, n))
                {
                    let paths = required_paths(&file.path, &value, method == "require_relative");
                    for path in paths {
                        draft
                            .visible_files
                            .get_or_insert_with(BTreeSet::new)
                            .insert(path.clone());
                        draft.file_import(path, node.byte_range());
                    }
                }
                return;
            }
            if receiver.is_none()
                && !ctx.in_method
                && matches!(method, "private" | "protected" | "public")
            {
                if args.is_none() {
                    ctx.private = method != "public";
                }
                return;
            }
            if receiver.is_none() && matches!(method, "include" | "extend") {
                if let Some(args) = args {
                    for arg in children(args) {
                        if let Some(name) = constant(file, arg) {
                            draft.relation(
                                ctx.parent,
                                type_names(&ctx.namespace, &name),
                                "uses-type",
                                arg.byte_range(),
                            );
                        }
                    }
                }
                return;
            }
            if matches!(
                method,
                "eval" | "class_eval" | "module_eval" | "define_method" | "send" | "public_send"
            ) {
                return;
            }
            let mut groups = Vec::new();
            if let Some(receiver) = receiver {
                if text(file, receiver) == "self" {
                    groups = method_names(ctx, method);
                } else if let Some(ty) = constant(file, receiver) {
                    if !ctx.locals.contains(ty.split("::").next().unwrap_or("")) {
                        for group in type_names(&ctx.namespace, &ty) {
                            if method == "new" {
                                groups.push(
                                    group.iter().map(|q| format!("{q}#initialize")).collect(),
                                );
                                groups.push(group);
                            } else {
                                groups.push(
                                    group.into_iter().map(|q| format!("{q}.{method}")).collect(),
                                );
                            }
                        }
                    }
                } else if receiver.kind() == "identifier"
                    && let Some(ty) = ctx.types.get(text(file, receiver))
                {
                    groups = type_names(&ctx.namespace, ty)
                        .into_iter()
                        .map(|group| group.into_iter().map(|q| format!("{q}#{method}")).collect())
                        .collect();
                }
            } else if !method.is_empty() {
                groups = method_names(ctx, method);
            }
            draft.relation(ctx.parent, groups, "calls", node.byte_range());
            if let Some(args) = args {
                for arg in children(args) {
                    visit(file, arg, draft, ctx);
                }
            }
            if let Some(block) = node.child_by_field_name("block") {
                visit(file, block, draft, ctx);
            }
            return;
        }
        "block" | "do_block" | "lambda" => {
            let mut child = ctx.clone();
            if let Some(params) = node.child_by_field_name("parameters") {
                bind_names(file, params, &mut child.locals);
            }
            if let Some(body) = node.child_by_field_name("body") {
                bindings(file, body, &mut child);
                visit(file, body, draft, &mut child);
            }
            return;
        }
        "assignment" | "operator_assignment" => {
            if let Some(right) = node.child_by_field_name("right") {
                visit(file, right, draft, ctx);
            }
            return;
        }
        "identifier" => {
            let name = text(file, node);
            if !ctx.locals.contains(name) {
                draft.relation(
                    ctx.parent,
                    method_names(ctx, name),
                    "calls",
                    node.byte_range(),
                );
            }
            return;
        }
        "constant" | "scope_resolution" => {
            if let Some(name) = constant(file, node) {
                draft.relation(
                    ctx.parent,
                    type_names(&ctx.namespace, &name),
                    "uses-type",
                    node.byte_range(),
                );
            }
            return;
        }
        "comment" | "string_content" | "heredoc_content" | "regex_content" | "symbol"
        | "simple_symbol" | "subshell" => return,
        _ => {}
    }
    for child in children(node) {
        visit(file, child, draft, ctx);
    }
}
fn extract(file: &SourceFile, node: Node<'_>, draft: &mut Draft) {
    draft.visible_files = Some(BTreeSet::new());
    let mut ctx = Context {
        namespace: String::new(),
        parent: None,
        singleton: false,
        in_method: false,
        private: false,
        locals: BTreeSet::new(),
        types: BTreeMap::new(),
    };
    bindings(file, node, &mut ctx);
    visit(file, node, draft, &mut ctx);
}
pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    shared::run(
        engine,
        focus,
        "ruby",
        "Ruby",
        tree_sitter_ruby::LANGUAGE.into(),
        extract,
        "ruby-syntax-only: literal require paths and uniquely attributable lexical/constant receivers are candidates; autoload/load-path changes, mixin dispatch, monkey patching, eval/send, DSL declarations and metaprogramming are not executed or inferred",
    )
}
pub(crate) fn dependency_paths(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(source, tree_sitter_ruby::LANGUAGE.into(), "Ruby") else {
        return vec![];
    };
    let input = crate::model::InputFile {
        path: path.into(),
        text: source.into(),
        unsaved: false,
    };
    let file = SourceFile::new(path.into(), &input);
    let mut result = BTreeSet::new();
    let mut pending = vec![tree.root_node()];
    while let Some(node) = pending.pop() {
        if node.kind() == "call" && node.child_by_field_name("receiver").is_none() {
            let name = node
                .child_by_field_name("method")
                .map(|n| text(&file, n))
                .unwrap_or("");
            if matches!(name, "require" | "require_relative")
                && let Some(value) = node
                    .child_by_field_name("arguments")
                    .and_then(|n| n.named_child(0))
                    .and_then(|n| literal(&file, n))
            {
                for candidate in required_paths(path, &value, name == "require_relative") {
                    if known.contains(&candidate) {
                        result.insert(candidate);
                    }
                }
            }
        }
        if result.len() >= 128 {
            break;
        }
        pending.extend(children(node));
    }
    result.remove(path);
    result.into_iter().take(128).collect()
}
