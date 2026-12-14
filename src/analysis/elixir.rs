//! Elixir CST modules, function clauses, aliases/imports and arity-aware candidates.
pub(super) mod shared;
use super::{Engine, Focus, polyglot::parse_tree, script::ScriptAnalysis, source::SourceFile};
use shared::{Draft, children, text};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;
#[derive(Clone, Default)]
struct Context {
    module: String,
    parent: Option<usize>,
    aliases: BTreeMap<String, String>,
    imports: Vec<String>,
    lexical: String,
}
fn target<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    node.child_by_field_name("target")
        .map(|n| text(file, n))
        .unwrap_or("")
}
fn arguments(node: Node<'_>) -> Vec<Node<'_>> {
    children(node)
        .into_iter()
        .find(|n| n.kind() == "arguments")
        .map(children)
        .unwrap_or_default()
}
fn module_name(file: &SourceFile, node: Node<'_>, ctx: &Context) -> Option<String> {
    if node.kind() != "alias" {
        return None;
    }
    let raw = text(file, node).trim_start_matches("Elixir.");
    let (root, tail) = raw.split_once('.').unwrap_or((raw, ""));
    Some(if let Some(alias) = ctx.aliases.get(root) {
        if tail.is_empty() {
            alias.clone()
        } else {
            format!("{alias}.{tail}")
        }
    } else {
        raw.into()
    })
}
fn keyword<'a>(file: &SourceFile, args: &[Node<'a>], key: &str) -> Option<Node<'a>> {
    for item in args.iter().filter(|n| n.kind() == "keywords") {
        for pair in children(*item) {
            if pair
                .child_by_field_name("key")
                .is_some_and(|n| text(file, n).trim().trim_end_matches(':') == key)
            {
                return pair.child_by_field_name("value");
            }
        }
    }
    None
}
fn body<'a>(file: &SourceFile, node: Node<'a>) -> Vec<Node<'a>> {
    let mut out: Vec<_> = children(node)
        .into_iter()
        .filter(|n| n.kind() == "do_block")
        .collect();
    if let Some(value) = keyword(file, &arguments(node), "do") {
        out.push(value);
    }
    out
}
fn head(node: Node<'_>) -> Node<'_> {
    if node.kind() == "binary_operator"
        && let Some(left) = node.child_by_field_name("left")
    {
        head(left)
    } else {
        node
    }
}
fn arity(node: Node<'_>) -> usize {
    arguments(node).len()
}
fn documented(file: &SourceFile, node: Node<'_>) -> String {
    if let Some(previous) = node.prev_named_sibling()
        && previous.kind() == "unary_operator"
        && let Some(value) = previous.child_by_field_name("operand")
        && value.kind() == "call"
        && target(file, value) == "doc"
        && let Some(argument) = arguments(value).first()
        && argument.kind() == "string"
    {
        return super::clip_text(text(file, *argument).trim_matches('"').trim(), 4096);
    }
    shared::comment(file, node)
}
fn call_groups(file: &SourceFile, node: Node<'_>, ctx: &Context, extra: usize) -> Vec<Vec<String>> {
    let Some(callee) = node.child_by_field_name("target") else {
        return vec![];
    };
    let count = arity(node) + extra;
    if callee.kind() == "identifier" {
        let name = text(file, callee);
        let mut groups = Vec::new();
        if !ctx.module.is_empty() {
            groups.push(vec![format!("{}.{name}/{count}", ctx.module)]);
        }
        let imported = ctx
            .imports
            .iter()
            .map(|module| format!("@public:{module}.{name}/{count}"))
            .collect::<Vec<_>>();
        if !imported.is_empty() {
            groups.push(imported);
        }
        groups
    } else if callee.kind() == "dot" {
        let (Some(left), Some(right)) = (
            callee.child_by_field_name("left"),
            callee.child_by_field_name("right"),
        ) else {
            return vec![];
        };
        if right.kind() != "identifier" {
            return vec![];
        }
        module_name(file, left, ctx)
            .map(|module| {
                vec![vec![format!(
                    "@public:{module}.{}/{count}",
                    text(file, right)
                )]]
            })
            .unwrap_or_default()
    } else {
        vec![]
    }
}
fn type_refs(file: &SourceFile, node: Node<'_>, draft: &mut Draft, ctx: &Context) {
    if node.kind() == "alias" {
        if let Some(name) = module_name(file, node, ctx) {
            draft.relation(ctx.parent, vec![vec![name]], "uses-type", node.byte_range());
        }
        return;
    }
    if matches!(node.kind(), "string" | "charlist" | "sigil" | "comment") {
        return;
    }
    for child in children(node) {
        type_refs(file, child, draft, ctx);
    }
}
fn visit(file: &SourceFile, node: Node<'_>, draft: &mut Draft, ctx: &mut Context) {
    if matches!(
        node.kind(),
        "string" | "charlist" | "sigil" | "comment" | "quoted_atom"
    ) {
        return;
    }
    if node.kind() == "call" {
        let name = target(file, node);
        let args = arguments(node);
        match name {
            "quote" | "unquote" | "unquote_splicing" => return,
            "defmodule" | "defprotocol" => {
                let Some(raw) = args.first().and_then(|arg| module_name(file, *arg, ctx)) else {
                    return;
                };
                let raw_text = args.first().map(|n| text(file, *n)).unwrap_or("");
                let qualified = if ctx.module.is_empty() || raw_text.starts_with("Elixir.") {
                    raw
                } else {
                    format!("{}.{}", ctx.module, raw)
                };
                let kind = if name == "defprotocol" {
                    "trait"
                } else {
                    "module"
                };
                let Some(index) = draft.declare(
                    file,
                    ctx.parent,
                    node,
                    qualified.rsplit('.').next().unwrap_or(&qualified),
                    qualified.clone(),
                    kind,
                    false,
                    true,
                ) else {
                    return;
                };
                draft.declarations[index].documentation = documented(file, node);
                let mut child = Context {
                    module: qualified.clone(),
                    parent: Some(index),
                    aliases: ctx.aliases.clone(),
                    imports: vec![],
                    lexical: qualified,
                };
                for item in body(file, node) {
                    visit(file, item, draft, &mut child);
                }
                return;
            }
            "defimpl" => {
                let Some(protocol) = args.first().and_then(|n| module_name(file, *n, ctx)) else {
                    return;
                };
                let for_type = keyword(file, &args, "for")
                    .and_then(|n| module_name(file, n, ctx))
                    .unwrap_or_default();
                let qualified = format!("{protocol}.impl.{for_type}");
                let Some(index) = draft.declare(
                    file,
                    ctx.parent,
                    node,
                    &format!("{protocol} for {for_type}"),
                    qualified.clone(),
                    "impl",
                    false,
                    true,
                ) else {
                    return;
                };
                draft.relation(
                    Some(index),
                    vec![vec![protocol]],
                    "implements",
                    node.byte_range(),
                );
                if !for_type.is_empty() {
                    draft.relation(
                        Some(index),
                        vec![vec![for_type]],
                        "uses-type",
                        node.byte_range(),
                    );
                }
                let mut child = ctx.clone();
                child.module = qualified.clone();
                child.lexical = qualified;
                child.parent = Some(index);
                for item in body(file, node) {
                    visit(file, item, draft, &mut child);
                }
                return;
            }
            "def" | "defp" | "defmacro" | "defmacrop" | "defguard" | "defguardp"
            | "defdelegate" => {
                let Some(head_node) = args.first().copied().map(head) else {
                    return;
                };
                let function = if head_node.kind() == "call" {
                    target(file, head_node)
                } else if head_node.kind() == "identifier" {
                    text(file, head_node)
                } else {
                    return;
                };
                if function.contains('.') || ctx.module.is_empty() {
                    return;
                }
                let count = if head_node.kind() == "call" {
                    arity(head_node)
                } else {
                    0
                };
                let qualified = format!("{}.{function}/{count}", ctx.module);
                let kind = if matches!(name, "defmacro" | "defmacrop" | "defguard" | "defguardp") {
                    "macro"
                } else {
                    "function"
                };
                let private = matches!(name, "defp" | "defmacrop" | "defguardp");
                let Some(index) = draft.declare(
                    file, ctx.parent, node, function, qualified, kind, private, true,
                ) else {
                    return;
                };
                draft.declarations[index].documentation = documented(file, node);
                let defaults = arguments(head_node)
                    .iter()
                    .filter(|n| {
                        n.kind() == "binary_operator"
                            && n.child_by_field_name("operator")
                                .is_some_and(|op| text(file, op) == "\\\\")
                    })
                    .count();
                for arity in count.saturating_sub(defaults)..count {
                    draft.declarations[index]
                        .aliases
                        .push(format!("{}.{function}/{arity}", ctx.module));
                }
                if kind == "macro" {
                    return;
                }
                let mut child = ctx.clone();
                child.parent = Some(index);
                child.lexical = format!("{}.{}", ctx.lexical, function);
                for item in body(file, node) {
                    visit(file, item, draft, &mut child);
                }
                if name == "defdelegate"
                    && let Some(module) =
                        keyword(file, &args, "to").and_then(|n| module_name(file, n, ctx))
                {
                    draft.relation(
                        Some(index),
                        vec![vec![format!("@public:{module}.{function}/{count}")]],
                        "calls",
                        node.byte_range(),
                    );
                }
                return;
            }
            "alias" | "import" | "require" | "use" => {
                if let Some(module) = args.first().and_then(|arg| module_name(file, *arg, ctx)) {
                    draft.relation(
                        ctx.parent,
                        vec![vec![module.clone()]],
                        "imports",
                        node.byte_range(),
                    );
                    if name == "alias" {
                        let alias = keyword(file, &args, "as")
                            .and_then(|n| module_name(file, n, ctx))
                            .unwrap_or_else(|| module.rsplit('.').next().unwrap_or(&module).into());
                        if ctx.aliases.len() < 1024 {
                            ctx.aliases.insert(alias, module);
                        }
                    } else if name == "import" {
                        // Only unrestricted static imports are resolved here; only/except lists need compiler semantics.
                        if args.len() == 1 && ctx.imports.len() < 1024 {
                            ctx.imports.push(module);
                        }
                    }
                }
                return;
            }
            "defstruct" => {
                let qualified = format!("{}.__struct__", ctx.module);
                let label = ctx.module.rsplit('.').next().unwrap_or("struct");
                let _ = draft.declare(
                    file, ctx.parent, node, label, qualified, "struct", false, true,
                );
                return;
            }
            _ => {}
        }
        draft.relation(
            ctx.parent,
            call_groups(file, node, ctx, 0),
            "calls",
            node.byte_range(),
        );
        for argument in args {
            visit(file, argument, draft, ctx);
        }
        for part in body(file, node) {
            visit(file, part, draft, ctx);
        }
        return;
    }
    if node.kind() == "binary_operator"
        && node
            .child_by_field_name("operator")
            .is_some_and(|op| text(file, op) == "|>")
    {
        if let Some(left) = node.child_by_field_name("left") {
            visit(file, left, draft, ctx);
        }
        if let Some(right) = node.child_by_field_name("right") {
            if right.kind() == "call" {
                draft.relation(
                    ctx.parent,
                    call_groups(file, right, ctx, 1),
                    "calls",
                    right.byte_range(),
                );
                for argument in arguments(right) {
                    visit(file, argument, draft, ctx);
                }
            } else {
                visit(file, right, draft, ctx);
            }
        }
        return;
    }
    if node.kind() == "unary_operator"
        && node
            .child_by_field_name("operator")
            .is_some_and(|op| text(file, op) == "@")
    {
        if let Some(operand) = node.child_by_field_name("operand") {
            if operand.kind() == "call"
                && matches!(target(file, operand), "type" | "typep" | "opaque")
            {
                if let Some(value) = arguments(operand).first() {
                    let head_node = head(*value);
                    let name = if head_node.kind() == "call" {
                        target(file, head_node)
                    } else {
                        text(file, head_node)
                    };
                    if name.len() < 256 && !name.is_empty() {
                        let qualified = format!("{}.type.{name}", ctx.module);
                        let _ = draft.declare(
                            file,
                            ctx.parent,
                            node,
                            name,
                            qualified,
                            "type",
                            target(file, operand) == "typep",
                            true,
                        );
                    }
                }
            }
            type_refs(file, operand, draft, ctx);
        }
        return;
    }
    if node.kind() == "alias" {
        type_refs(file, node, draft, ctx);
        return;
    }
    if node.kind() == "anonymous_function" || node.kind() == "stab_clause" {
        // Do not infer the target of anonymous invocation or pattern-bound receivers.
        for child in children(node) {
            visit(file, child, draft, &mut ctx.clone());
        }
        return;
    }
    for child in children(node) {
        visit(file, child, draft, ctx);
    }
}
fn extract(file: &SourceFile, node: Node<'_>, draft: &mut Draft) {
    visit(file, node, draft, &mut Context::default());
}
pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    shared::run(
        engine,
        focus,
        "elixir",
        "Elixir",
        tree_sitter_elixir::LANGUAGE.into(),
        extract,
        "elixir-syntax-only: module/function clauses, direct aliases, unrestricted imports and statically named calls are candidates; use/quote/macros, runtime module generation, protocol dispatch, anonymous calls, dynamic apply and compiler expansion are not evaluated",
    )
}
fn snake(module: &str) -> String {
    let mut result = String::new();
    let mut previous_lower = false;
    for ch in module.chars() {
        if ch == '.' {
            result.push('/');
            previous_lower = false;
        } else {
            if ch.is_uppercase() && previous_lower {
                result.push('_');
            }
            result.extend(ch.to_lowercase());
            previous_lower = ch.is_lowercase() || ch.is_ascii_digit();
        }
    }
    result
}
pub(crate) fn dependency_paths(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = parse_tree(source, tree_sitter_elixir::LANGUAGE.into(), "Elixir") else {
        return vec![];
    };
    let input = crate::model::InputFile {
        path: path.into(),
        text: source.into(),
        unsaved: false,
    };
    let file = SourceFile::new(path.into(), &input);
    let mut result = BTreeSet::new();
    let mut nodes = vec![tree.root_node()];
    while let Some(node) = nodes.pop() {
        if node.kind() == "alias" {
            let stem = snake(text(&file, node).trim_start_matches("Elixir."));
            for candidate in known
                .iter()
                .filter(|p| crate::language::language_id(p) == Some("elixir"))
            {
                let base = candidate
                    .rsplit_once('.')
                    .map_or(candidate.as_str(), |(base, _)| base);
                if base == stem || base.ends_with(&format!("/{stem}")) {
                    result.insert(candidate.clone());
                    if result.len() >= 128 {
                        break;
                    }
                }
            }
        }
        if result.len() >= 128 {
            break;
        }
        nodes.extend(children(node));
    }
    result.remove(path);
    result.into_iter().collect()
}
