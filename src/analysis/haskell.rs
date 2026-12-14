//! Haskell CST modules, declarations, imports and conservative direct applications.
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
struct Import {
    module: String,
    alias: String,
    qualified: bool,
    names: Option<BTreeSet<String>>,
    hiding: bool,
}
#[derive(Clone)]
struct Context {
    module: String,
    prefix: String,
    parent: Option<usize>,
    imports: Vec<Import>,
    locals: BTreeSet<String>,
    functions: BTreeMap<String, String>,
    exports: Option<BTreeSet<String>>,
    method: bool,
}
fn name(file: &SourceFile, node: Node<'_>) -> String {
    text(file, node)
        .trim()
        .trim_matches(['(', ')', '\u{60}'])
        .to_owned()
}
fn qualified(file: &SourceFile, node: Node<'_>) -> Option<(Option<String>, String)> {
    match node.kind() {
        "variable" | "name" | "constructor" | "operator" | "constructor_operator" | "prefix_id" => {
            Some((None, name(file, node)))
        }
        "qualified" => Some((
            // The grammar includes the trailing dot in a qualified module prefix.
            Some(
                name(file, node.child_by_field_name("module")?)
                    .trim_end_matches('.')
                    .into(),
            ),
            name(file, node.child_by_field_name("id")?),
        )),
        "parens" => qualified(file, node.named_child(0)?),
        _ => None,
    }
}
fn names(file: &SourceFile, node: Node<'_>, kinds: &[&str]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        if kinds.contains(&node.kind()) {
            found.insert(name(file, node));
        } else if !matches!(node.kind(), "comment" | "literal" | "string") {
            pending.extend(children(node));
        }
    }
    found
}
fn groups(ctx: &Context, qualifier: Option<&str>, name: &str) -> Vec<Vec<String>> {
    if let Some(qualifier) = qualifier {
        if qualifier == ctx.module {
            return vec![vec![format!("{qualifier}.{name}")]];
        }
        let imported = ctx
            .imports
            .iter()
            .filter(|import| import.alias == qualifier)
            .filter(|import| {
                import
                    .names
                    .as_ref()
                    .is_none_or(|names| names.contains(name) != import.hiding)
            })
            .map(|import| format!("{}.{name}", import.module))
            .collect::<Vec<_>>();
        return vec![imported];
    }
    if ctx.locals.contains(name) && !ctx.functions.contains_key(name) {
        return vec![];
    }
    let mut groups = Vec::new();
    if let Some(local) = ctx.functions.get(name) {
        groups.push(vec![local.clone()]);
    }
    groups.push(vec![format!("{}.{name}", ctx.module)]);
    let imported = ctx
        .imports
        .iter()
        .filter(|import| !import.qualified)
        .filter(|import| {
            import
                .names
                .as_ref()
                .is_none_or(|names| names.contains(name) != import.hiding)
        })
        .map(|import| format!("{}.{name}", import.module))
        .collect::<Vec<_>>();
    if !imported.is_empty() {
        groups.push(imported);
    }
    groups
}
fn relation(
    file: &SourceFile,
    node: Node<'_>,
    draft: &mut Draft,
    ctx: &Context,
    kind: &'static str,
) {
    if let Some((qualifier, name)) = qualified(file, node) {
        draft.relation(
            ctx.parent,
            groups(ctx, qualifier.as_deref(), &name),
            kind,
            node.byte_range(),
        );
    }
}
fn types(file: &SourceFile, node: Node<'_>, draft: &mut Draft, ctx: &Context) {
    if matches!(node.kind(), "name" | "qualified") {
        relation(file, node, draft, ctx, "uses-type");
        return;
    }
    if matches!(node.kind(), "variable" | "literal" | "comment") {
        return;
    }
    for child in children(node) {
        types(file, child, draft, ctx);
    }
}
fn import(file: &SourceFile, node: Node<'_>) -> Option<Import> {
    let module = name(file, node.child_by_field_name("module")?);
    let alias = node
        .child_by_field_name("alias")
        .map(|node| name(file, node))
        .unwrap_or_else(|| module.clone());
    let raw = text(file, node);
    Some(Import {
        module,
        alias,
        qualified: raw.split_whitespace().any(|word| word == "qualified"),
        names: node.child_by_field_name("names").map(|node| {
            names(
                file,
                node,
                &[
                    "variable",
                    "name",
                    "constructor",
                    "operator",
                    "constructor_operator",
                ],
            )
        }),
        hiding: raw.split_whitespace().any(|word| word == "hiding"),
    })
}
fn local_names(file: &SourceFile, node: Node<'_>, ctx: &mut Context) {
    for child in children(node) {
        if matches!(child.kind(), "function" | "bind" | "signature")
            && let Some(n) = child.child_by_field_name("name")
        {
            let n = name(file, n);
            ctx.functions
                .insert(n.clone(), format!("{}.{}", ctx.prefix, n));
        }
    }
}
fn function(file: &SourceFile, node: Node<'_>, draft: &mut Draft, ctx: &mut Context) {
    let Some(declared) = node.child_by_field_name("name") else {
        types(file, node, draft, ctx);
        return;
    };
    let declared = name(file, declared);
    let qualified = format!("{}.{}", ctx.prefix, declared);
    let kind = if ctx.method {
        "method"
    } else if node.kind() == "bind"
        && declared != "main"
        && !node
            .child_by_field_name("expression")
            .is_some_and(|n| n.kind() == "lambda")
    {
        "constant"
    } else {
        "function"
    };
    let private = ctx.prefix == ctx.module
        && ctx
            .exports
            .as_ref()
            .is_some_and(|names| !names.contains(&declared));
    let Some(index) = draft.declare(
        file,
        ctx.parent,
        node,
        &declared,
        qualified.clone(),
        kind,
        private,
        true,
    ) else {
        return;
    };
    let doc = shared::comment(file, node);
    if !doc.is_empty() {
        draft.declarations[index].documentation = doc;
    }
    let mut child = ctx.clone();
    child.parent = Some(index);
    child.prefix = qualified;
    if let Some(patterns) = node.child_by_field_name("patterns") {
        child.locals.extend(names(file, patterns, &["variable"]));
    }
    if let Some(binds) = node.child_by_field_name("binds") {
        local_names(file, binds, &mut child);
        visit(file, binds, draft, &mut child);
    }
    let mut cursor = node.walk();
    for matched in node.children_by_field_name("match", &mut cursor) {
        visit(file, matched, draft, &mut child);
    }
    if let Some(expression) = node.child_by_field_name("expression") {
        visit(file, expression, draft, &mut child);
    }
}
fn visit(file: &SourceFile, node: Node<'_>, draft: &mut Draft, ctx: &mut Context) {
    match node.kind() {
        "header" | "import" => return,
        "function" | "bind" if node.child_by_field_name("name").is_some() => {
            function(file, node, draft, ctx);
            return;
        }
        "signature"
            if node.child_by_field_name("name").is_some()
                || node.child_by_field_name("names").is_some() =>
        {
            let mut identifiers = Vec::new();
            if let Some(n) = node.child_by_field_name("name") {
                identifiers.push(n);
            }
            if let Some(list) = node.child_by_field_name("names") {
                identifiers.extend(children(list));
            }
            for n in identifiers {
                let n = name(file, n);
                let kind = if ctx.method { "method" } else { "function" };
                let private = ctx.prefix == ctx.module
                    && ctx
                        .exports
                        .as_ref()
                        .is_some_and(|names| !names.contains(&n));
                if let Some(index) = draft.declare(
                    file,
                    ctx.parent,
                    node,
                    &n,
                    format!("{}.{}", ctx.prefix, n),
                    kind,
                    private,
                    true,
                ) {
                    draft.declarations[index].signature = super::clip_text(text(file, node), 2048);
                    let mut child = ctx.clone();
                    child.parent = Some(index);
                    if let Some(ty) = node.child_by_field_name("type") {
                        types(file, ty, draft, &child);
                    }
                }
            }
            return;
        }
        "data_type" | "newtype" | "type_synonym" | "class" => {
            let Some(n) = node.child_by_field_name("name") else {
                return;
            };
            let declared = name(file, n);
            let kind = match node.kind() {
                "data_type" => "enum",
                "newtype" => "struct",
                "class" => "trait",
                _ => "type",
            };
            let qualified = format!("{}.{}", ctx.module, declared);
            let private = ctx
                .exports
                .as_ref()
                .is_some_and(|names| !names.contains(&declared));
            let Some(index) = draft.declare(
                file,
                ctx.parent,
                node,
                &declared,
                qualified.clone(),
                kind,
                private,
                true,
            ) else {
                return;
            };
            draft.declarations[index].documentation = shared::comment(file, node);
            let mut child = ctx.clone();
            child.parent = Some(index);
            if node.kind() == "class" {
                child.prefix = qualified;
                child.method = true;
            }
            if let Some(context) = node.child_by_field_name("context") {
                types(file, context, draft, &child);
            }
            for field in ["type", "constructors", "constructor", "declarations"] {
                if let Some(part) = node.child_by_field_name(field) {
                    if field == "type" {
                        types(file, part, draft, &child);
                    } else {
                        visit(file, part, draft, &mut child);
                    }
                }
            }
            return;
        }
        "data_constructor" | "newtype_constructor" | "gadt_constructor" => {
            let root = node.child_by_field_name("constructor").unwrap_or(node);
            let declared = root.child_by_field_name("name").or_else(|| {
                let mut pending = vec![root];
                while let Some(part) = pending.pop() {
                    if matches!(part.kind(), "constructor" | "prefix_id") {
                        return Some(part);
                    }
                    pending.extend(children(part));
                }
                None
            });
            if let Some(n) = declared {
                let declared = name(file, n);
                let private = ctx
                    .exports
                    .as_ref()
                    .is_some_and(|names| !names.contains(&declared));
                if let Some(index) = draft.declare(
                    file,
                    ctx.parent,
                    node,
                    &declared,
                    format!("{}.{}", ctx.module, declared),
                    "constructor",
                    private,
                    true,
                ) {
                    let mut child = ctx.clone();
                    child.parent = Some(index);
                    types(file, root, draft, &child);
                }
            }
            return;
        }
        "instance" => {
            let Some(n) = node.child_by_field_name("name") else {
                return;
            };
            let declared = name(file, n);
            let patterns = node
                .child_by_field_name("patterns")
                .map(|n| text(file, n))
                .unwrap_or("");
            let qualified = format!(
                "{}.instance.{}.{}",
                ctx.module,
                declared,
                patterns.split_whitespace().collect::<Vec<_>>().join("_")
            );
            let Some(index) = draft.declare(
                file,
                ctx.parent,
                node,
                &format!("{declared} {patterns}"),
                qualified.clone(),
                "impl",
                false,
                true,
            ) else {
                return;
            };
            draft.relation(
                Some(index),
                groups(ctx, None, &declared),
                "implements",
                n.byte_range(),
            );
            let mut child = ctx.clone();
            child.parent = Some(index);
            child.prefix = qualified;
            child.method = true;
            if let Some(patterns) = node.child_by_field_name("patterns") {
                types(file, patterns, draft, &child);
            }
            if let Some(declarations) = node.child_by_field_name("declarations") {
                visit(file, declarations, draft, &mut child);
            }
            return;
        }
        "apply" => {
            if node.child_by_field_name("function").is_none() {
                types(file, node, draft, ctx);
                return;
            }
            let mut base = node;
            let mut args = Vec::new();
            while base.kind() == "apply" {
                if let Some(argument) = base.child_by_field_name("argument") {
                    args.push(argument);
                }
                let Some(next) = base.child_by_field_name("function") else {
                    break;
                };
                base = next;
            }
            if qualified(file, base).is_some() {
                relation(file, base, draft, ctx, "calls");
            } else {
                visit(file, base, draft, ctx);
            }
            for argument in args {
                visit(file, argument, draft, ctx);
            }
            return;
        }
        "lambda" => {
            let mut child = ctx.clone();
            if let Some(patterns) = node.child_by_field_name("patterns") {
                child.locals.extend(names(file, patterns, &["variable"]));
            }
            if let Some(expression) = node.child_by_field_name("expression") {
                visit(file, expression, draft, &mut child);
            }
            return;
        }
        "let_in" => {
            let mut child = ctx.clone();
            child.prefix = format!("{}.let{}", ctx.prefix, node.start_byte());
            if let Some(binds) = node.child_by_field_name("binds") {
                local_names(file, binds, &mut child);
                visit(file, binds, draft, &mut child);
            }
            if let Some(expression) = node.child_by_field_name("expression") {
                visit(file, expression, draft, &mut child);
            }
            return;
        }
        "alternative" | "lambda_case" | "lambda_cases" | "list_comprehension" => {
            let mut child = ctx.clone();
            if let Some(patterns) = node
                .child_by_field_name("pattern")
                .or_else(|| node.child_by_field_name("patterns"))
            {
                child.locals.extend(names(file, patterns, &["variable"]));
            }
            for part in children(node) {
                if !matches!(part.kind(), "patterns" | "pattern") {
                    visit(file, part, draft, &mut child);
                }
            }
            return;
        }
        "bind" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                ctx.locals.extend(names(file, pattern, &["variable"]));
            }
            if let Some(expression) = node.child_by_field_name("expression") {
                visit(file, expression, draft, ctx);
            }
            return;
        }
        "infix" => {
            if let Some(operator) = node.child_by_field_name("operator") {
                relation(file, operator, draft, ctx, "calls");
            }
            for field in ["left_operand", "right_operand", "left", "right"] {
                if let Some(part) = node.child_by_field_name(field) {
                    visit(file, part, draft, ctx);
                }
            }
            return;
        }
        "qualified" | "variable" | "constructor" => {
            relation(file, node, draft, ctx, "references");
            return;
        }
        "name" => {
            relation(file, node, draft, ctx, "uses-type");
            return;
        }
        "comment" | "haddock" | "literal" | "quasiquote" | "quote" | "typed_quote" | "splice"
        | "top_splice" | "pragma" => return,
        _ => {}
    }
    for child in children(node) {
        visit(file, child, draft, ctx);
    }
}
fn extract(file: &SourceFile, root: Node<'_>, draft: &mut Draft) {
    let header = children(root).into_iter().find(|n| n.kind() == "header");
    let module = header
        .and_then(|n| n.child_by_field_name("module"))
        .map(|n| name(file, n))
        .unwrap_or_else(|| "Main".into());
    let exports = header
        .and_then(|n| n.child_by_field_name("exports"))
        .map(|n| {
            names(
                file,
                n,
                &[
                    "variable",
                    "name",
                    "constructor",
                    "operator",
                    "constructor_operator",
                ],
            )
        });
    let parent = header.and_then(|node| {
        draft.declare(
            file,
            None,
            node,
            &module,
            module.clone(),
            "module",
            false,
            true,
        )
    });
    let mut ctx = Context {
        module: module.clone(),
        prefix: module,
        parent,
        imports: vec![],
        locals: BTreeSet::new(),
        functions: BTreeMap::new(),
        exports,
        method: false,
    };
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        if node.kind() == "import"
            && let Some(import) = import(file, node)
        {
            draft.relation(
                parent,
                vec![vec![import.module.clone()]],
                "imports",
                node.byte_range(),
            );
            if ctx.imports.len() < 1024 {
                ctx.imports.push(import);
            } else {
                draft.limited = true;
            }
        } else if matches!(node.kind(), "haskell" | "declarations" | "imports") {
            pending.extend(children(node));
        }
    }
    visit(file, root, draft, &mut ctx);
}
pub(super) fn normalize(path: &str, source: &str) -> String {
    if !path.ends_with(".lhs") {
        return source.into();
    }
    let latex = source.contains("\\begin{code}");
    let mut inside = false;
    let mut out = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let marker = line.trim();
        if latex && (marker == "\\begin{code}" || marker == "\\end{code}") {
            inside = marker == "\\begin{code}";
            for byte in line.bytes() {
                out.push(if byte == b'\n' {
                    '\n'
                } else if byte == b'\r' {
                    '\r'
                } else {
                    ' '
                });
            }
        } else if latex && inside {
            out.push_str(line);
        } else if !latex && line.starts_with('>') {
            out.push(' ');
            out.push_str(&line[1..]);
        } else {
            for byte in line.bytes() {
                out.push(if byte == b'\n' {
                    '\n'
                } else if byte == b'\r' {
                    '\r'
                } else {
                    ' '
                });
            }
        }
    }
    out
}
pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    shared::run(
        engine,
        focus,
        "haskell",
        "Haskell",
        tree_sitter_haskell::LANGUAGE.into(),
        extract,
        "haskell-syntax-only: explicit modules/imports, declarations, type signatures and direct named applications are candidates; typeclass dispatch, higher-order values, inferred types, Template Haskell, CPP and compiler extension semantics are not executed or inferred",
    )
}
pub(crate) fn dependency_paths(path: &str, source: &str, known: &BTreeSet<String>) -> Vec<String> {
    let parsed = normalize(path, source);
    let Ok(tree) = parse_tree(&parsed, tree_sitter_haskell::LANGUAGE.into(), "Haskell") else {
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
        if node.kind() == "import"
            && let Some(module) = node.child_by_field_name("module")
        {
            let stem = name(&file, module).replace('.', "/");
            for path in known
                .iter()
                .filter(|p| crate::language::language_id(p) == Some("haskell"))
            {
                let base = path
                    .rsplit_once('.')
                    .map_or(path.as_str(), |(base, _)| base);
                if base == stem || base.ends_with(&format!("/{stem}")) {
                    result.insert(path.clone());
                    if result.len() >= 128 {
                        break;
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
    result.into_iter().collect()
}
