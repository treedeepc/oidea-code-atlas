use super::super::{Engine, clip_text, source::SourceFile};
use super::{Binding, Export, Import, Module, Relation, parse_source};
use crate::model::*;
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::{ScopeFlags, ScopeId};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

const MAX_AST_NODES: usize = 250_000;
const MAX_MODULE_SPECIFIERS: usize = 128;

fn literal(value: &StringLiteral<'_>) -> Option<String> {
    value.value.as_str().map(str::to_owned)
}
fn property_name(key: &PropertyKey<'_>) -> Option<String> {
    if let PropertyKey::PrivateIdentifier(name) = key {
        return Some(format!("#{}", name.name));
    }
    key.static_name()?
        .into_cow_str()
        .map(|name| name.into_owned())
}
fn expression_path(value: &Expression<'_>) -> Option<Vec<String>> {
    match value {
        Expression::Identifier(id) => Some(vec![id.name.to_string()]),
        Expression::ThisExpression(_) => Some(vec!["this".into()]),
        Expression::StaticMemberExpression(member) => {
            let mut path = expression_path(&member.object)?;
            if path.len() >= 16 {
                return None;
            }
            path.push(member.property.name.to_string());
            Some(path)
        }
        Expression::PrivateFieldExpression(member) => {
            let mut path = expression_path(&member.object)?;
            path.push(format!("#{}", member.field.name));
            Some(path)
        }
        Expression::ComputedMemberExpression(member) => {
            let Expression::StringLiteral(key) = &member.expression else {
                return None;
            };
            let mut path = expression_path(&member.object)?;
            if path.len() >= 16 {
                return None;
            }
            path.push(literal(key)?);
            Some(path)
        }
        Expression::ParenthesizedExpression(value) => expression_path(&value.expression),
        Expression::TSAsExpression(value) => expression_path(&value.expression),
        Expression::TSSatisfiesExpression(value) => expression_path(&value.expression),
        Expression::TSNonNullExpression(value) => expression_path(&value.expression),
        Expression::TSTypeAssertion(value) => expression_path(&value.expression),
        _ => None,
    }
}
fn type_path(value: &TSTypeName<'_>) -> Vec<String> {
    match value {
        TSTypeName::IdentifierReference(id) => vec![id.name.to_string()],
        TSTypeName::ThisExpression(_) => vec!["this".into()],
        TSTypeName::QualifiedName(value) => {
            let mut path = type_path(&value.left);
            path.push(value.right.name.to_string());
            path
        }
    }
}
fn jsx_path(value: &JSXElementName<'_>) -> Option<Vec<String>> {
    match value {
        JSXElementName::IdentifierReference(id) => Some(vec![id.name.to_string()]),
        JSXElementName::MemberExpression(value) => {
            fn object(value: &JSXMemberExpressionObject<'_>) -> Option<Vec<String>> {
                match value {
                    JSXMemberExpressionObject::IdentifierReference(id) => {
                        Some(vec![id.name.to_string()])
                    }
                    JSXMemberExpressionObject::ThisExpression(_) => Some(vec!["this".into()]),
                    JSXMemberExpressionObject::MemberExpression(value) => {
                        let mut p = object(&value.object)?;
                        p.push(value.property.name.to_string());
                        Some(p)
                    }
                }
            }
            let mut p = object(&value.object)?;
            p.push(value.property.name.to_string());
            Some(p)
        }
        _ => None, // DOM tags, namespaced SVG and fragments are not imported components.
    }
}
fn require_module(value: &Expression<'_>) -> Option<String> {
    let Expression::CallExpression(call) = value else {
        return None;
    };
    if expression_path(&call.callee).as_deref() != Some(&["require".to_owned()])
        || call.arguments.len() != 1
    {
        return None;
    }
    let Argument::StringLiteral(lit) = &call.arguments[0] else {
        return None;
    };
    literal(lit)
}
fn specifier(kind: AstKind<'_>) -> Option<String> {
    match kind {
        AstKind::ImportDeclaration(value) => literal(&value.source),
        AstKind::ExportFromDeclaration(value) => literal(&value.source),
        AstKind::ExportAllDeclaration(value) => literal(&value.source),
        AstKind::ImportExpression(value) => {
            if let Expression::StringLiteral(lit) = &value.source {
                literal(lit)
            } else {
                None
            }
        }
        AstKind::CallExpression(value)
            if expression_path(&value.callee).as_deref() == Some(&["require".to_owned()])
                && value.arguments.len() == 1 =>
        {
            if let Argument::StringLiteral(lit) = &value.arguments[0] {
                literal(lit)
            } else {
                None
            }
        }
        _ => None,
    }
}
#[derive(Default)]
struct Specifiers {
    values: BTreeSet<String>,
    nodes: usize,
}
impl<'a> Visit<'a> for Specifiers {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.nodes += 1;
        if self.values.len() < MAX_MODULE_SPECIFIERS
            && let Some(value) = specifier(kind)
        {
            self.values.insert(value);
        }
    }
    fn visit_statement(&mut self, value: &Statement<'a>) {
        if self.nodes < MAX_AST_NODES && self.values.len() < MAX_MODULE_SPECIFIERS {
            walk::walk_statement(self, value);
        }
    }
    fn visit_expression(&mut self, value: &Expression<'a>) {
        if self.nodes < MAX_AST_NODES && self.values.len() < MAX_MODULE_SPECIFIERS {
            walk::walk_expression(self, value);
        }
    }
}

/// Bounded static module discovery; the same AST parser is used by host admission and graph analysis.
pub(crate) fn module_specifiers(path: &str, text: &str) -> Vec<String> {
    let Some((ty, source)) = parse_source(path, text) else {
        return vec![];
    };
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, &source, ty).parse();
    if ret.fatal_error {
        return vec![];
    }
    let mut visitor = Specifiers::default();
    visitor.visit_program(&ret.program);
    visitor.values.into_iter().collect()
}

#[derive(Clone, Copy, Default)]
enum ExportMode {
    #[default]
    None,
    Named,
    Default,
}
struct Frame {
    owner: String,
    class: Option<String>,
    export: ExportMode,
}
struct Extractor<'e, 'i> {
    engine: &'e mut Engine<'i>,
    file: &'e SourceFile,
    module: Module,
    owner: String,
    class: Option<String>,
    export: ExportMode,
    frames: Vec<Frame>,
    scope_stack: Vec<usize>,
    assigned: BTreeMap<u32, String>,
    binding_ids: BTreeMap<u32, String>,
    names: BTreeMap<String, String>,
    comments: Vec<Span>,
    nodes: usize,
    max_relations: usize,
    max_relation_bytes: usize,
}
pub(super) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    package: &PackageIdentity,
    id: String,
    program: &Program<'_>,
    max_relations: usize,
    max_relation_bytes: usize,
) -> Module {
    let mut visitor = Extractor {
        engine,
        file,
        module: Module {
            path: file.path.clone(),
            id: id.clone(),
            package: package.clone(),
            bindings: BTreeMap::new(),
            scopes: vec![0],
            exports: BTreeMap::new(),
            stars: vec![],
            imports: vec![],
            relations: vec![],
            members: BTreeMap::new(),
            component_ids: BTreeSet::new(),
            template_aliases: BTreeMap::new(),
            pending_bytes: 0,
            limited: false,
            structure_limited: false,
        },
        owner: id,
        class: None,
        export: ExportMode::None,
        frames: vec![],
        scope_stack: vec![0],
        assigned: BTreeMap::new(),
        binding_ids: BTreeMap::new(),
        names: BTreeMap::new(),
        comments: program
            .comments
            .iter()
            .map(|comment| comment.span)
            .collect(),
        nodes: 0,
        max_relations,
        max_relation_bytes,
    };
    visitor.visit_program(program);
    visitor.module
}
impl Extractor<'_, '_> {
    fn scope(&self) -> usize {
        *self.scope_stack.last().unwrap_or(&0)
    }
    fn documentation(&self, span: Span) -> String {
        let index = self
            .comments
            .partition_point(|comment| comment.end <= span.start);
        if index == 0 {
            return String::new();
        }
        let comment = self.comments[index - 1];
        let between = &self.file.text[comment.end as usize..span.start as usize];
        let before = between.trim();
        if !before.is_empty()
            && !matches!(
                before,
                "export" | "export default" | "const" | "let" | "export const" | "export let"
            )
        {
            return String::new();
        }
        let raw = &self.file.text[comment.start as usize..comment.end as usize];
        let clean = raw
            .trim_start_matches('/')
            .trim_start_matches('*')
            .trim_end_matches("*/")
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .collect::<Vec<_>>()
            .join("\n");
        clip_text(clean.trim(), 4096)
    }
    fn symbol(
        &mut self,
        name: &str,
        kind: &str,
        span: Span,
        binding: Option<Span>,
    ) -> Option<String> {
        if self.nodes > MAX_AST_NODES {
            self.module.limited = true;
            return None;
        }
        let parent = self.owner.clone();
        let qualified = format!(
            "{}::{}",
            self.names
                .get(&parent)
                .cloned()
                .unwrap_or_else(|| self.module.path.clone()),
            name
        );
        let id = stable_id(
            "script-symbol",
            &format!(
                "{}\0{}\0{}\0{name}\0{kind}\0{}",
                self.module.package.id,
                self.file.path,
                self.scope(),
                span.start
            ),
        );
        let range = span.start as usize..span.end as usize;
        if range.end > self.file.text.len()
            || !self.file.text.is_char_boundary(range.start)
            || !self.file.text.is_char_boundary(range.end)
        {
            return None;
        }
        let exported = parent == self.module.id && !matches!(self.export, ExportMode::None);
        let raw = &self.file.text[range.clone()];
        let signature = clip_text(raw.lines().next().unwrap_or(raw).trim(), 2048);
        let inserted = self.engine.add_node(GraphNode {
            id: id.clone(),
            name: name.into(),
            qualified_name: qualified.clone(),
            kind: kind.into(),
            parent_id: Some(parent.clone()),
            package_id: self.module.package.id.clone(),
            source: Some(self.engine.anchor(
                self.file,
                &self.module.package,
                &qualified,
                kind,
                range,
            )),
            visibility: if exported { "export" } else { "local" }.into(),
            signature,
            documentation: self.documentation(span),
            entry_point: exported && matches!(name, "default" | "App" | "main"),
            summary: format!("{kind}; syntax-derived declaration"),
            ..Default::default()
        });
        let Some(inserted) = inserted else {
            self.module.structure_limited = true;
            self.module.limited = true;
            return None;
        };
        self.names.insert(id.clone(), qualified);
        if let Some(binding) = binding {
            self.module
                .bindings
                .insert((self.scope(), name.into()), Binding::Local(id.clone()));
            self.binding_ids.insert(binding.start, id.clone());
        }
        if exported {
            let export_name = if matches!(self.export, ExportMode::Default) {
                "default"
            } else {
                name
            };
            self.module
                .exports
                .insert(export_name.into(), Export::Direct(id));
        }
        Some(inserted)
    }
    fn relation(&mut self, path: Vec<String>, kind: &'static str, span: Span) {
        if path.is_empty() || self.engine.is_batch_context(&self.file.path) {
            return;
        }
        let source_range = self.file.range(span.start as usize..span.end as usize);
        if !self
            .engine
            .accepts_relation_at(&self.owner, kind, &self.file.path, &source_range)
        {
            return;
        }
        let estimated = path.iter().map(String::len).sum::<usize>() + self.owner.len() + 192;
        if self.module.relations.len() >= self.max_relations
            || self.module.pending_bytes.saturating_add(estimated) > self.max_relation_bytes
        {
            self.module.limited = true;
            self.engine.limitation(
                "script-pending-limit: candidate relation queue exceeded its working window",
            );
            return;
        }
        self.module.pending_bytes += estimated;
        self.module.relations.push(Relation {
            from: self.owner.clone(),
            path,
            scope: self.scope(),
            class: self.class.clone(),
            kind,
            span,
        });
    }
    fn import(&mut self, module: String, span: Span) {
        if self.module.imports.len() < MAX_MODULE_SPECIFIERS {
            if !self.module.imports.iter().any(|item| item.module == module) {
                self.module.imports.push(Import { module, span });
            }
        } else {
            self.module.limited = true;
        }
    }
    fn react_reference(&self, callee: &Expression<'_>, names: &[&str]) -> bool {
        let Some(path) = expression_path(callee) else {
            return false;
        };
        let Some(first) = path.first() else {
            return false;
        };
        match self.module.lookup(self.scope(), first) {
            Some(Binding::Import { module, name }) if module == "react" => {
                (path.len() == 1 && names.contains(&name.as_str()))
                    || (path.len() == 2
                        && matches!(name.as_str(), "default" | "*")
                        && names.contains(&path[1].as_str()))
            }
            _ => false,
        }
    }
    fn react_wrapper(&self, value: &Expression<'_>) -> bool {
        matches!(value,Expression::CallExpression(call) if self.react_reference(&call.callee,&["memo","forwardRef"]))
    }
    fn object_method(&mut self, name: &str, span: Span, function_span: Span, lexical_this: bool) {
        let parent = self.owner.clone();
        if let Some(id) = self.symbol(name, "method", span, None) {
            self.module
                .members
                .insert((parent.clone(), name.into()), id.clone());
            self.assigned.insert(function_span.start, id.clone());
            self.owner = id;
            if !lexical_this {
                self.class = Some(parent);
            }
        }
    }
    fn mark_component(&mut self) {
        if self
            .names
            .get(&self.owner)
            .and_then(|name| name.rsplit("::").next())
            .is_some_and(|name| {
                name == "default" || name.chars().next().is_some_and(char::is_uppercase)
            })
        {
            self.module.component_ids.insert(self.owner.clone());
        }
    }
    fn commonjs_assignment(&mut self, value: &AssignmentExpression<'_>) {
        let left = match &value.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                let Some(mut path) = expression_path(&member.object) else {
                    return;
                };
                path.push(member.property.name.to_string());
                path
            }
            _ => return,
        };
        if self.owner != self.module.id {
            return;
        }
        let exported = match left
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["module", "exports"] => Some("default".to_string()),
            ["exports", name] => Some((*name).into()),
            ["module", "exports", name] => Some((*name).into()),
            _ => None,
        };
        let Some(exported) = exported else {
            return;
        };
        if let Expression::Identifier(id) = &value.right {
            self.module
                .exports
                .insert(exported, Export::Local(id.name.to_string()));
        } else if value.right.is_function() {
            if let Some(id) = self.symbol(&exported, "function", value.span, None) {
                self.assigned.insert(value.right.span().start, id.clone());
                self.module
                    .exports
                    .insert(exported, Export::Direct(id.clone()));
                self.owner = id;
            }
        } else if exported == "default"
            && let Expression::ObjectExpression(object) = &value.right
        {
            for property in &object.properties {
                if let ObjectPropertyKind::ObjectProperty(property) = property
                    && let (Some(key), Expression::Identifier(id)) =
                        (property_name(&property.key), &property.value)
                {
                    self.module
                        .exports
                        .insert(key.to_string(), Export::Local(id.name.to_string()));
                }
            }
        }
    }
}
impl<'a> Visit<'a> for Extractor<'_, '_> {
    fn enter_scope(&mut self, _flags: ScopeFlags, _id: &Cell<Option<ScopeId>>) {
        let index = self.module.scopes.len();
        self.module.scopes.push(self.scope());
        self.scope_stack.push(index);
    }
    fn leave_scope(&mut self) {
        self.scope_stack.pop();
    }
    fn visit_statement(&mut self, value: &Statement<'a>) {
        if self.nodes < MAX_AST_NODES {
            walk::walk_statement(self, value);
        } else {
            self.module.limited = true;
        }
    }
    fn visit_expression(&mut self, value: &Expression<'a>) {
        if self.nodes < MAX_AST_NODES {
            walk::walk_expression(self, value);
        } else {
            self.module.limited = true;
        }
    }
    fn visit_ts_type(&mut self, value: &TSType<'a>) {
        if self.nodes < MAX_AST_NODES {
            walk::walk_ts_type(self, value);
        } else {
            self.module.limited = true;
        }
    }
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.nodes += 1;
        self.frames.push(Frame {
            owner: self.owner.clone(),
            class: self.class.clone(),
            export: self.export,
        });
        if self.nodes > MAX_AST_NODES {
            self.module.limited = true;
            return;
        }
        match kind {
            AstKind::ExportDeclaration(_) => self.export = ExportMode::Named,
            AstKind::ExportDefaultDeclaration(value) => {
                self.export = ExportMode::Default;
                if let ExportDefaultDeclarationKind::Identifier(id) = &value.declaration {
                    self.module
                        .exports
                        .insert("default".into(), Export::Local(id.name.to_string()));
                } else if let ExportDefaultDeclarationKind::CallExpression(call) =
                    &value.declaration
                    && self.react_reference(&call.callee, &["memo", "forwardRef"])
                    && let Some(id) = self.symbol("default", "function", value.span, None)
                {
                    self.assigned.insert(call.span.start, id.clone());
                    self.module.component_ids.insert(id.clone());
                    self.owner = id;
                }
            }
            AstKind::ExportNamedDeclaration(value) => {
                for binding in &value.specifiers {
                    self.module.exports.insert(
                        binding.exported.name().to_string(),
                        Export::Local(binding.local.name().to_string()),
                    );
                }
            }
            AstKind::ExportFromDeclaration(value) => {
                if let Some(module) = literal(&value.source) {
                    self.import(module.clone(), value.span);
                    for binding in &value.specifiers {
                        self.module.exports.insert(
                            binding.exported.name().to_string(),
                            Export::From {
                                module: module.clone(),
                                name: binding.local.name().to_string(),
                            },
                        );
                    }
                }
            }
            AstKind::ExportAllDeclaration(value) => {
                if let Some(module) = literal(&value.source) {
                    self.import(module.clone(), value.span);
                    if value.exported.is_none() {
                        self.module.stars.push(module);
                    }
                    // Namespace re-exports remain an import edge, rather than guessing member exports.
                }
            }
            AstKind::ImportDeclaration(value) => {
                if let Some(module) = literal(&value.source) {
                    self.import(module.clone(), value.span);
                    for binding in value.specifiers.iter().flatten() {
                        let (local, name) = match binding {
                            ImportDeclarationSpecifier::ImportSpecifier(value) => (
                                value.local.name.to_string(),
                                value.imported.name().to_string(),
                            ),
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(value) => {
                                (value.local.name.to_string(), "default".into())
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(value) => {
                                (value.local.name.to_string(), "*".into())
                            }
                        };
                        self.module.bindings.insert(
                            (self.scope(), local),
                            Binding::Import {
                                module: module.clone(),
                                name,
                            },
                        );
                    }
                }
            }
            AstKind::VariableDeclarator(value) => {
                if let Some(module) = value.init.as_ref().and_then(require_module) {
                    self.import(module.clone(), value.span);
                    match &value.id {
                        BindingPattern::BindingIdentifier(id) => {
                            self.module.bindings.insert(
                                (self.scope(), id.name.to_string()),
                                Binding::Import {
                                    module,
                                    name: "*".into(),
                                },
                            );
                        }
                        BindingPattern::ObjectPattern(object) => {
                            for property in &object.properties {
                                if let (Some(key), Some(local)) = (
                                    property_name(&property.key),
                                    property.value.get_binding_identifier(),
                                ) {
                                    self.module.bindings.insert(
                                        (self.scope(), local.name.to_string()),
                                        Binding::Import {
                                            module: module.clone(),
                                            name: key.to_string(),
                                        },
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                } else if let Some(binding) = value.id.get_binding_identifier() {
                    let wrapper = value
                        .init
                        .as_ref()
                        .is_some_and(|init| self.react_wrapper(init));
                    let callable =
                        value.init.as_ref().is_some_and(Expression::is_function) || wrapper;
                    let class = value
                        .init
                        .as_ref()
                        .is_some_and(|value| matches!(value, Expression::ClassExpression(_)));
                    if self.owner == self.module.id || callable || class {
                        let kind = if callable {
                            "function"
                        } else if class {
                            "class"
                        } else {
                            "constant"
                        };
                        if let Some(id) =
                            self.symbol(&binding.name, kind, value.span, Some(binding.span))
                        {
                            if let Some(init) = &value.init {
                                self.assigned.insert(init.span().start, id.clone());
                            }
                            if wrapper {
                                self.module.component_ids.insert(id.clone());
                            }
                            self.owner = id;
                        }
                    }
                }
            }
            AstKind::Function(value) => {
                if let Some(id) = self.assigned.get(&value.span.start).cloned() {
                    if let Some(binding) = &value.id {
                        self.binding_ids.insert(binding.span.start, id.clone());
                    }
                    self.owner = id;
                } else if let Some(binding) = &value.id {
                    if let Some(id) =
                        self.symbol(&binding.name, "function", value.span, Some(binding.span))
                    {
                        self.owner = id;
                    }
                } else if matches!(self.export, ExportMode::Default)
                    && self.owner == self.module.id
                    && let Some(id) = self.symbol("default", "function", value.span, None)
                {
                    self.owner = id;
                }
            }
            AstKind::ArrowFunctionExpression(value) => {
                if let Some(id) = self.assigned.get(&value.span.start).cloned() {
                    self.owner = id;
                } else if matches!(self.export, ExportMode::Default)
                    && self.owner == self.module.id
                    && let Some(id) = self.symbol("default", "function", value.span, None)
                {
                    self.owner = id;
                }
            }
            AstKind::Class(value) => {
                let name = value
                    .id
                    .as_ref()
                    .map(|id| id.name.to_string())
                    .unwrap_or_else(|| "default".into());
                let id = self.assigned.get(&value.span.start).cloned().or_else(|| {
                    self.symbol(
                        &name,
                        "class",
                        value.span,
                        value.id.as_ref().map(|id| id.span),
                    )
                });
                if let Some(id) = id {
                    self.owner = id.clone();
                    self.class = Some(id.clone());
                    if let Some(heritage) = &value.heritage
                        && let Some(path) = expression_path(&heritage.expression)
                    {
                        if self
                            .react_reference(&heritage.expression, &["Component", "PureComponent"])
                        {
                            self.module.component_ids.insert(id);
                        }
                        self.relation(path, "extends", heritage.expression.span());
                    }
                }
            }
            AstKind::ObjectMethodProperty(value) => {
                if let Some(name) = property_name(&value.key) {
                    self.object_method(&name, value.span, value.value.span, false);
                }
            }
            AstKind::ObjectProperty(value) => {
                if let Some(name) = property_name(&value.key) {
                    if self.module.path.ends_with(".vue")
                        && self.owner == self.module.id
                        && matches!(self.export, ExportMode::Default)
                        && name == "components"
                        && let Expression::ObjectExpression(object) = &value.value
                    {
                        for property in &object.properties {
                            if let ObjectPropertyKind::ObjectProperty(property) = property
                                && let (Some(alias), Expression::Identifier(local)) =
                                    (property_name(&property.key), &property.value)
                            {
                                self.module
                                    .template_aliases
                                    .insert(alias, local.name.to_string());
                            }
                        }
                    }

                    if value.value.is_function() {
                        self.object_method(
                            &name,
                            value.span,
                            value.value.span(),
                            matches!(&value.value, Expression::ArrowFunctionExpression(_)),
                        );
                    } else if matches!(&value.value, Expression::ObjectExpression(_)) {
                        let parent = self.owner.clone();
                        if let Some(id) = self.symbol(&name, "constant", value.span, None) {
                            self.module.members.insert((parent, name), id.clone());
                            self.owner = id;
                        }
                    }
                }
            }
            AstKind::MethodDefinition(value) => {
                if let Some(name) = property_name(&value.key)
                    && let Some(id) = self.symbol(&name.to_string(), "method", value.span, None)
                {
                    if let Some(class) = &self.class {
                        self.module
                            .members
                            .insert((class.clone(), name.to_string()), id.clone());
                    }
                    self.assigned.insert(value.value.span.start, id.clone());
                    self.owner = id;
                }
            }
            AstKind::PropertyDefinition(value) => {
                if let (Some(name), Some(init)) = (property_name(&value.key), &value.value)
                    && init.is_function()
                    && let Some(id) = self.symbol(&name.to_string(), "method", value.span, None)
                {
                    if let Some(class) = &self.class {
                        self.module
                            .members
                            .insert((class.clone(), name.to_string()), id.clone());
                    }
                    self.assigned.insert(init.span().start, id.clone());
                    self.owner = id;
                }
            }
            AstKind::TSInterfaceDeclaration(value) => {
                if let Some(id) =
                    self.symbol(&value.id.name, "interface", value.span, Some(value.id.span))
                {
                    self.owner = id;
                }
            }
            AstKind::TSTypeAliasDeclaration(value) => {
                if let Some(id) =
                    self.symbol(&value.id.name, "type", value.span, Some(value.id.span))
                {
                    self.owner = id;
                }
            }
            AstKind::TSEnumDeclaration(value) => {
                if let Some(id) =
                    self.symbol(&value.id.name, "enum", value.span, Some(value.id.span))
                {
                    self.owner = id;
                }
            }
            AstKind::BindingIdentifier(value) => {
                let binding = self
                    .binding_ids
                    .get(&value.span.start)
                    .cloned()
                    .map(Binding::Local)
                    .unwrap_or(Binding::Shadow);
                self.module
                    .bindings
                    .entry((self.scope(), value.name.to_string()))
                    .or_insert(binding);
            }
            AstKind::CallExpression(value) => {
                if let Some(module) = specifier(kind) {
                    self.import(module, value.span);
                }
                if let Some(path) = expression_path(&value.callee) {
                    self.relation(path, "calls", value.span);
                }
            }
            AstKind::NewExpression(value) => {
                if let Some(path) = expression_path(&value.callee) {
                    self.relation(path, "calls", value.span);
                }
            }
            AstKind::ImportExpression(value) => {
                if let Some(module) = specifier(kind) {
                    self.import(module, value.span);
                }
            }
            AstKind::TSTypeReference(value) => {
                self.relation(type_path(&value.type_name), "uses-type", value.span)
            }
            AstKind::TSClassImplements(value) => {
                self.relation(type_path(&value.expression), "implements", value.span)
            }
            AstKind::TSInterfaceHeritage(value) => {
                self.relation(type_path(&value.type_name), "extends", value.span)
            }
            AstKind::JSXOpeningElement(value) => {
                self.mark_component();
                if let Some(path) = jsx_path(&value.name) {
                    self.relation(path, "renders", value.span);
                }
            }
            AstKind::JSXFragment(_) => self.mark_component(),
            AstKind::AssignmentExpression(value) => self.commonjs_assignment(value),
            _ => {}
        }
    }
    fn leave_node(&mut self, _kind: AstKind<'a>) {
        if let Some(frame) = self.frames.pop() {
            self.owner = frame.owner;
            self.class = frame.class;
            self.export = frame.export;
        }
    }
}
