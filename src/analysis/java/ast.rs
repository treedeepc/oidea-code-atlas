//! AST extraction; names in comments, strings and text blocks never become declarations.
use super::*;
use java_lang::{Ident, ast::*};

pub(super) fn extract(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    unit: &CompilationUnit,
    module: &mut Module,
    pending_limit: usize,
    byte_limit: usize,
) {
    module.package_name = unit
        .package()
        .map(|package| parse::path_name(&package.name))
        .unwrap_or_default();
    module.imports = unit
        .imports
        .iter()
        .map(|import| {
            let (name, member, wildcard, is_module) = match import {
                ImportDecl::SingleType { path, .. } => (parse::path_name(path), None, false, false),
                ImportDecl::TypeOnDemand { path, .. } => {
                    (parse::path_name(path), None, true, false)
                }
                ImportDecl::SingleStatic { path, member, .. } => {
                    // java-lang keeps the member as the last path segment as well.
                    let name = path
                        .segments
                        .iter()
                        .take(path.segments.len().saturating_sub(1))
                        .map(|segment| segment.ident.to_string())
                        .collect::<Vec<_>>()
                        .join(".");
                    (name, Some(member.to_string()), false, false)
                }
                ImportDecl::StaticOnDemand { path, .. } => {
                    (parse::path_name(path), Some("*".into()), true, false)
                }
                ImportDecl::Module { name, .. } => (parse::path_name(name), None, false, true),
            };
            Import {
                name,
                member,
                wildcard,
                module: is_module,
                span: import.span(),
            }
        })
        .collect();
    let current = module.id.clone();
    let mut visitor = Extract {
        engine,
        file,
        module,
        current,
        owner: String::new(),
        scopes: vec![BTreeMap::new()],
        generics: vec![],
        pending_limit,
        byte_limit,
        work: 0,
    };
    match &unit.kind {
        CompilationUnitKind::Ordinary {
            package,
            type_decls,
        } => {
            if let Some(package) = package {
                for annotation in &package.annotations {
                    visitor.annotation(annotation);
                }
            }
            for decl in type_decls {
                visitor.type_decl(decl);
            }
        }
        CompilationUnitKind::Compact(class) => {
            let name = file
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&file.path)
                .trim_end_matches(".java");
            let span = class.span();
            if let Some(id) =
                visitor.begin_type(name, "class", span, &[], &[], None, vec![], span.end())
            {
                for member in &class.members {
                    visitor.class_member(member);
                }
                visitor.end_type(id);
            }
        }
        CompilationUnitKind::Modular(module) => {
            let name = parse::path_name(&module.name);
            let parent = visitor.module.id.clone();
            if let Some(id) = visitor.symbol(
                &name,
                "module",
                &name,
                &parent,
                module.span(),
                &[],
                &module.doc_comment,
                module.brace_span.0.start(),
            ) {
                let before = std::mem::replace(&mut visitor.current, id);
                for directive in &module.directives {
                    match directive {
                        ModuleDirective::Uses { ty, .. } => visitor.ty(ty, "uses-type"),
                        ModuleDirective::Provides { ty, impls, .. } => {
                            visitor.ty(ty, "uses-type");
                            for ty in impls {
                                visitor.ty(ty, "uses-type");
                            }
                        }
                        _ => {}
                    }
                }
                visitor.current = before;
            }
        }
    }
}

struct Extract<'e, 'i, 'f> {
    engine: &'e mut Engine<'i>,
    file: &'f SourceFile,
    module: &'e mut Module,
    current: String,
    owner: String,
    scopes: Vec<BTreeMap<String, Option<String>>>,
    generics: Vec<BTreeSet<String>>,
    pending_limit: usize,
    byte_limit: usize,
    work: usize,
}

fn type_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Reference(ReferenceType::ClassOrInterfaceType(ty)) => {
            Some(parse::path_name(&ty.path))
        }
        Type::Reference(ReferenceType::TypeVar(name)) => Some(name.to_string()),
        _ => None,
    }
}
fn canonical_type(ty: &Type) -> String {
    match ty {
        Type::Primitive(ty) => ty.kind.as_str().into(),
        Type::Void(_) => "void".into(),
        Type::Reference(ReferenceType::ClassOrInterfaceType(ty)) => parse::path_name(&ty.path),
        Type::Reference(ReferenceType::TypeVar(name)) => name.to_string(),
        Type::Reference(ReferenceType::Array(ty)) => format!(
            "{}{}",
            canonical_type(&ty.elem_type),
            "[]".repeat(ty.dims.len())
        ),
    }
}
fn param(param: &FormalParameter) -> (&Type, Option<&Ident>, &[Modifier], bool) {
    match param {
        FormalParameter::Normal {
            ty,
            name,
            modifiers,
        } => (ty, name.as_ref(), modifiers, false),
        FormalParameter::VarArgs {
            ty,
            name,
            modifiers,
            ..
        } => (ty, name.as_ref(), modifiers, true),
    }
}
fn visibility(modifiers: &[Modifier]) -> &'static str {
    if modifiers
        .iter()
        .any(|value| matches!(value, Modifier::Public(_)))
    {
        "public"
    } else if modifiers
        .iter()
        .any(|value| matches!(value, Modifier::Protected(_)))
    {
        "protected"
    } else if modifiers
        .iter()
        .any(|value| matches!(value, Modifier::Private(_)))
    {
        "private"
    } else {
        "package"
    }
}
fn is_static(modifiers: &[Modifier]) -> bool {
    modifiers
        .iter()
        .any(|value| matches!(value, Modifier::Static(_)))
}
impl Extract<'_, '_, '_> {
    fn tick(&mut self) -> bool {
        self.work += 1;
        if self.work > 180_000 {
            self.module.limited = true;
            self.engine
                .limitation("java-pending-limit: AST traversal exceeded the bounded work window");
            false
        } else {
            true
        }
    }
    // Keep AST declaration fields explicit together with their original source evidence.
    #[allow(clippy::too_many_arguments)]
    fn symbol(
        &mut self,
        name: &str,
        kind: &str,
        qualified: &str,
        parent: &str,
        span: Span,
        modifiers: &[Modifier],
        docs: &[Comment],
        signature_end: usize,
    ) -> Option<String> {
        if !self.tick() || self.file.text.get(span.range()).is_none() {
            return None;
        }
        let id = stable_id(
            "java-symbol",
            &format!(
                "{}\0{}\0{kind}\0{qualified}",
                self.module.package.id, self.file.path
            ),
        );
        let start = docs
            .last()
            .map_or(span.start(), |comment| comment.span.end())
            .min(span.end());
        let signature = self
            .file
            .text
            .get(start..signature_end.min(span.end()).max(start))
            .unwrap_or("")
            .trim()
            .to_owned();
        let documentation = docs
            .iter()
            .filter_map(|comment| self.file.text.get(comment.span.range()))
            .collect::<Vec<_>>()
            .join("\n");
        let retained = self.engine.add_node(GraphNode {
            id: id.clone(),
            name: name.into(),
            qualified_name: qualified.into(),
            kind: kind.into(),
            parent_id: Some(parent.into()),
            package_id: self.module.package.id.clone(),
            source: Some(self.engine.anchor(
                self.file,
                &self.module.package,
                qualified,
                kind,
                span.range(),
            )),
            visibility: visibility(modifiers).into(),
            conditions: if is_static(modifiers) || kind == "constant" {
                vec!["static".into()]
            } else {
                vec![]
            },
            signature,
            documentation,
            entry_point: kind == "method" && name == "main",
            summary: format!("Java {kind}; declared source structure"),
            ..Default::default()
        });
        if retained.is_none() {
            self.module.structure_limited = true;
        }
        retained
    }
    fn push(&mut self, target: Reference, kind: &'static str, span: Span) {
        if self.engine.is_batch_context(&self.file.path)
            || self.module.limited
            || self.owner.is_empty()
        {
            return;
        }
        let range = span.range();
        if self.file.text.get(range.clone()).is_none()
            || !self.engine.accepts_relation_at(
                &self.current,
                kind,
                &self.file.path,
                &self.file.range(range),
            )
        {
            return;
        }
        let text_bytes = match &target {
            Reference::Type(name) => name.len(),
            Reference::Method { receiver, name, .. } | Reference::Field { receiver, name } => {
                name.len()
                    + match receiver {
                        Receiver::Typed(value)
                        | Receiver::Name(value)
                        | Receiver::ThisField(value) => value.len(),
                        _ => 0,
                    }
            }
        };
        let bytes = self.current.len() + self.owner.len() + text_bytes + 192;
        if self.module.relations.len() >= self.pending_limit
            || self.module.pending_bytes.saturating_add(bytes) > self.byte_limit
        {
            self.module.limited = true;
            self.engine.limitation(format!(
                "java-pending-limit: {}; relationship queue exceeded its bounded count/byte window",
                self.file.path
            ));
            return;
        }
        self.module.pending_bytes += bytes;
        self.module.relations.push(Relation {
            from: self.current.clone(),
            owner: self.owner.clone(),
            target,
            kind,
            span,
        });
    }
    fn generic(&self, name: &str) -> bool {
        self.generics
            .iter()
            .rev()
            .any(|names| names.contains(name.split('.').next().unwrap_or(name)))
    }
    fn path(&mut self, path: &Path, kind: &'static str) {
        let name = parse::path_name(path);
        if !self.generic(&name) {
            self.push(Reference::Type(name), kind, path.span);
        }
        for segment in &path.segments {
            if let Some(args) = &segment.args {
                self.type_args(args);
            }
        }
    }
    fn type_args(&mut self, args: &TypeArguments) {
        for arg in &args.args {
            match arg {
                TypeArgument::Type(ty) => self.ty(ty, "uses-type"),
                TypeArgument::Wildcard(wildcard) => {
                    for annotation in &wildcard.annotations {
                        self.annotation(annotation);
                    }
                    if let Some(WildcardBound::Extends(ty) | WildcardBound::Super(ty)) =
                        &wildcard.bound
                    {
                        self.ty(ty, "uses-type");
                    }
                }
            }
        }
    }
    fn ty(&mut self, ty: &Type, kind: &'static str) {
        if !self.tick() {
            return;
        }
        match ty {
            Type::Reference(ReferenceType::ClassOrInterfaceType(ty)) => {
                self.path(&ty.path, kind);
                for annotation in &ty.annotations_prefix {
                    self.annotation(annotation);
                }
            }
            Type::Reference(ReferenceType::Array(ty)) => self.ty(&ty.elem_type, kind),
            Type::Reference(ReferenceType::TypeVar(name)) if !self.generic(name.as_ref()) => {
                self.push(Reference::Type(name.to_string()), kind, name.span());
            }
            _ => {}
        }
    }
    fn modifiers(&mut self, modifiers: &[Modifier]) {
        for modifier in modifiers {
            if let Modifier::Annotation(annotation) = modifier {
                self.annotation(annotation);
            }
        }
    }
    fn annotation(&mut self, annotation: &Annotation) {
        self.path(annotation.path(), "uses-type");
        match annotation {
            Annotation::SingleElement { value, .. } => self.element(value),
            Annotation::Normal { pairs, .. } => {
                for pair in pairs {
                    self.element(&pair.value);
                }
            }
            _ => {}
        }
    }
    fn element(&mut self, value: &ElementValue) {
        match value {
            ElementValue::Expr(expr) => self.expr(expr),
            ElementValue::Array { values, .. } => {
                for value in values {
                    self.element(value);
                }
            }
            ElementValue::Annotation(annotation) => self.annotation(annotation),
        }
    }
    fn type_parameters(&mut self, parameters: Option<&TypeParameters>) {
        self.generics.push(
            parameters
                .map(|params| {
                    params
                        .params
                        .iter()
                        .map(|param| param.name.to_string())
                        .collect()
                })
                .unwrap_or_default(),
        );
        if let Some(parameters) = parameters {
            for param in &parameters.params {
                for annotation in &param.annotations {
                    self.annotation(annotation);
                }
                if let Some(bound) = &param.bound {
                    self.path(&bound.first, "uses-type");
                    for path in &bound.additional {
                        self.path(path, "uses-type");
                    }
                }
            }
        }
    }
    // Keep AST declaration fields explicit together with their original source evidence.
    #[allow(clippy::too_many_arguments)]
    fn begin_type(
        &mut self,
        name: &str,
        kind: &str,
        span: Span,
        modifiers: &[Modifier],
        docs: &[Comment],
        parameters: Option<&TypeParameters>,
        supers: Vec<String>,
        signature_end: usize,
    ) -> Option<(String, String)> {
        let qualified = if let Some(parent) = self.module.types.get(&self.owner) {
            format!("{}.{}", parent.qualified, name)
        } else if self.module.package_name.is_empty() {
            name.into()
        } else {
            format!("{}.{}", self.module.package_name, name)
        };
        let parent = self.current.clone();
        let id = self.symbol(
            name,
            kind,
            &qualified,
            &parent,
            span,
            modifiers,
            docs,
            signature_end,
        )?;
        let outer = (!self.owner.is_empty()).then(|| self.owner.clone());
        self.module.types.insert(
            id.clone(),
            TypeInfo {
                id: id.clone(),
                name: name.into(),
                qualified,
                outer,
                supers,
                superclass: None,
                methods: BTreeMap::new(),
                fields: BTreeMap::new(),
            },
        );
        let previous = (
            std::mem::replace(&mut self.current, id.clone()),
            std::mem::replace(&mut self.owner, id),
        );
        self.type_parameters(parameters);
        self.modifiers(modifiers);
        Some(previous)
    }
    fn end_type(&mut self, previous: (String, String)) {
        self.generics.pop();
        self.current = previous.0;
        self.owner = previous.1;
    }
    fn type_decl(&mut self, decl: &TypeDecl) {
        match decl {
            TypeDecl::Class(class) => self.class(class),
            TypeDecl::Interface(interface) => self.interface(interface),
            TypeDecl::Enum(enumeration) => self.enumeration(enumeration),
            TypeDecl::Record(record) => self.record(record),
            TypeDecl::AnnotationType(annotation) => self.annotation_type(annotation),
            TypeDecl::Empty(_) => {}
        }
    }
    fn class(&mut self, class: &ClassDecl) {
        let supers = class
            .extends_clause
            .iter()
            .map(|clause| &clause.supertype)
            .chain(
                class
                    .implements_clause
                    .iter()
                    .flat_map(|clause| &clause.supertypes),
            )
            .filter_map(type_name)
            .collect();
        let Some(previous) = self.begin_type(
            class.name.as_ref(),
            "class",
            class.span(),
            &class.modifiers,
            &class.doc_comment,
            class.type_params.as_ref(),
            supers,
            class.body.brace_span.0.start(),
        ) else {
            return;
        };
        self.module
            .types
            .get_mut(&self.owner)
            .expect("class")
            .superclass = class
            .extends_clause
            .as_ref()
            .and_then(|clause| type_name(&clause.supertype));
        if let Some(clause) = &class.extends_clause {
            self.ty(&clause.supertype, "extends");
        }
        if let Some(clause) = &class.implements_clause {
            for ty in &clause.supertypes {
                self.ty(ty, "implements");
            }
        }
        if let Some(clause) = &class.permits_clause {
            for ty in &clause.types {
                self.ty(ty, "uses-type");
            }
        }
        for member in &class.body.declarations {
            self.class_member(member);
        }
        self.end_type(previous);
    }
    fn interface(&mut self, interface: &InterfaceDecl) {
        let supers = interface
            .extends_clause
            .iter()
            .flat_map(|clause| &clause.supertypes)
            .filter_map(type_name)
            .collect();
        let Some(previous) = self.begin_type(
            interface.name.as_ref(),
            "interface",
            interface.span(),
            &interface.modifiers,
            &interface.doc_comment,
            interface.type_params.as_ref(),
            supers,
            interface.body.brace_span.0.start(),
        ) else {
            return;
        };
        if let Some(clause) = &interface.extends_clause {
            for ty in &clause.supertypes {
                self.ty(ty, "extends");
            }
        }
        if let Some(clause) = &interface.permits_clause {
            for ty in &clause.types {
                self.ty(ty, "uses-type");
            }
        }
        for member in &interface.body.members {
            match member {
                InterfaceMemberDecl::Field(field) => self.field(field),
                InterfaceMemberDecl::Method(method) => self.method(method),
                InterfaceMemberDecl::Class(class) => self.class(class),
                InterfaceMemberDecl::Interface(interface) => self.interface(interface),
                InterfaceMemberDecl::Enum(enumeration) => self.enumeration(enumeration),
                InterfaceMemberDecl::Record(record) => self.record(record),
                InterfaceMemberDecl::AnnotationInterface(annotation) => {
                    self.annotation_type(annotation)
                }
                InterfaceMemberDecl::Empty(_) => {}
            }
        }
        self.end_type(previous);
    }
    fn enumeration(&mut self, enumeration: &EnumDecl) {
        let supers = enumeration
            .implements_clause
            .iter()
            .flat_map(|clause| &clause.supertypes)
            .filter_map(type_name)
            .collect();
        let Some(previous) = self.begin_type(
            enumeration.name.as_ref(),
            "enum",
            enumeration.span(),
            &enumeration.modifiers,
            &enumeration.doc_comment,
            None,
            supers,
            enumeration.body.brace_span.0.start(),
        ) else {
            return;
        };
        if let Some(clause) = &enumeration.implements_clause {
            for ty in &clause.supertypes {
                self.ty(ty, "implements");
            }
        }
        for value in &enumeration.body.constants {
            let parent = self.owner.clone();
            let name = value.name.to_string();
            let qualified = format!("{}::{name}", self.module.types[&parent].qualified);
            let span = value
                .name
                .span()
                .join(value.paren_span.map_or(value.name.span(), |pair| pair.1));
            if let Some(id) = self.symbol(
                &name,
                "constant",
                &qualified,
                &parent,
                span,
                &[],
                &[],
                span.end(),
            ) {
                self.module
                    .types
                    .get_mut(&parent)
                    .expect("enum type")
                    .fields
                    .insert(
                        name,
                        Field {
                            id: id.clone(),
                            ty: None,
                            owner: parent.clone(),
                            is_static: true,
                        },
                    );
                let before = std::mem::replace(&mut self.current, id);
                for annotation in &value.annotations {
                    self.annotation(annotation);
                }
                for arg in &value.args {
                    self.expr(arg);
                }
                if value.body.is_some() {
                    self.engine.limitation("java-anonymous-class: enum constant-specific and anonymous class bodies are not expanded into enclosing-type members");
                }
                self.current = before;
            }
        }
        for member in &enumeration.body.members {
            self.class_member(member);
        }
        self.end_type(previous);
    }
    fn record(&mut self, record: &RecordDecl) {
        let supers = record
            .implements_clause
            .iter()
            .flat_map(|clause| &clause.supertypes)
            .filter_map(type_name)
            .collect();
        let Some(previous) = self.begin_type(
            record.name.as_ref(),
            "record",
            record.span(),
            &record.modifiers,
            &record.doc_comment,
            record.type_params.as_ref(),
            supers,
            record.body.brace_span.0.start(),
        ) else {
            return;
        };
        if let Some(clause) = &record.implements_clause {
            for ty in &clause.supertypes {
                self.ty(ty, "implements");
            }
        }
        let mut signature = Vec::new();
        for component in &record.components.components {
            let (name, ty, annotations, varargs) = match component {
                RecordComponent::Normal {
                    name,
                    ty,
                    annotations,
                } => (name, ty, annotations, false),
                RecordComponent::VarArgs {
                    name,
                    ty,
                    annotations,
                    ..
                } => (name, ty, annotations, true),
            };
            signature.push(format!(
                "{}{}",
                canonical_type(ty),
                if varargs { "..." } else { "" }
            ));
            self.named_field(
                name,
                ty,
                ty.span().join(name.span()),
                &[],
                &[],
                None,
                "field",
            );
            for annotation in annotations {
                self.annotation(annotation);
            }
        }
        for member in &record.body.members {
            match member {
                RecordBodyDecl::Field(field) => self.field(field),
                RecordBodyDecl::Method(method) => self.method(method),
                RecordBodyDecl::Constructor(constructor) => self.constructor(constructor),
                RecordBodyDecl::StaticInit(init) => self.block(&init.block),
                RecordBodyDecl::InstanceInit(init) => self.block(&init.block),
                RecordBodyDecl::Class(class) => self.class(class),
                RecordBodyDecl::Interface(interface) => self.interface(interface),
                RecordBodyDecl::Enum(enumeration) => self.enumeration(enumeration),
                RecordBodyDecl::Record(record) => self.record(record),
                RecordBodyDecl::CompactConstructor(constructor) => {
                    let parent = self.owner.clone();
                    let qualified = format!(
                        "{}::<init>({})",
                        self.module.types[&parent].qualified,
                        signature.join(",")
                    );
                    let span = constructor.name.span().join(constructor.body.brace_span.1);
                    if let Some(id) = self.symbol(
                        constructor.name.as_ref(),
                        "constructor",
                        &qualified,
                        &parent,
                        span,
                        &constructor.modifiers,
                        &constructor.doc_comment,
                        constructor.body.brace_span.0.start(),
                    ) {
                        super::super::jvm::register_member(
                            self.engine,
                            &id,
                            signature.len(),
                            signature.last().is_some_and(|ty| ty.ends_with("...")),
                        );
                        self.module
                            .types
                            .get_mut(&parent)
                            .expect("record")
                            .methods
                            .entry("<init>".into())
                            .or_default()
                            .push(Method {
                                id: id.clone(),
                                arity: signature.len(),
                                varargs: signature.last().is_some_and(|ty| ty.ends_with("...")),
                                is_static: false,
                            });
                        let before = std::mem::replace(&mut self.current, id);
                        self.scopes.push(BTreeMap::new());
                        for component in &record.components.components {
                            let (name, ty) = match component {
                                RecordComponent::Normal { name, ty, .. }
                                | RecordComponent::VarArgs { name, ty, .. } => (name, ty),
                            };
                            self.bind(name, type_name(ty));
                        }
                        self.constructor_body(&constructor.body);
                        self.scopes.pop();
                        self.current = before;
                    }
                }
                RecordBodyDecl::Empty(_) => {}
            }
        }
        self.end_type(previous);
    }
    fn annotation_type(&mut self, annotation: &AnnotationInterfaceDecl) {
        let Some(previous) = self.begin_type(
            annotation.name.as_ref(),
            "annotation",
            annotation.span(),
            &annotation.modifiers,
            &annotation.doc_comment,
            None,
            vec![],
            annotation.body.brace_span.0.start(),
        ) else {
            return;
        };
        for member in &annotation.body.members {
            match member {
                AnnotationInterfaceMember::Element(element) => {
                    let parent = self.owner.clone();
                    let name = element.name.to_string();
                    let qualified = format!("{}::{name}()", self.module.types[&parent].qualified);
                    let span = element.ty.span().join(element.semi_span);
                    if let Some(id) = self.symbol(
                        &name,
                        "method",
                        &qualified,
                        &parent,
                        span,
                        &element.modifiers,
                        &[],
                        span.end(),
                    ) {
                        super::super::jvm::register_member(self.engine, &id, 0, false);
                        self.module
                            .types
                            .get_mut(&parent)
                            .expect("annotation")
                            .methods
                            .entry(name)
                            .or_default()
                            .push(Method {
                                id: id.clone(),
                                arity: 0,
                                varargs: false,
                                is_static: false,
                            });
                        let before = std::mem::replace(&mut self.current, id);
                        self.ty(&element.ty, "uses-type");
                        if let Some((_, value)) = &element.default_value {
                            self.element(value);
                        }
                        self.current = before;
                    }
                }
                AnnotationInterfaceMember::Field(field) => self.field(field),
                AnnotationInterfaceMember::Class(class) => self.class(class),
                AnnotationInterfaceMember::Interface(interface) => self.interface(interface),
                AnnotationInterfaceMember::Enum(enumeration) => self.enumeration(enumeration),
                AnnotationInterfaceMember::Record(record) => self.record(record),
                AnnotationInterfaceMember::AnnotationInterface(annotation) => {
                    self.annotation_type(annotation)
                }
                AnnotationInterfaceMember::Empty(_) => {}
            }
        }
        self.end_type(previous);
    }
    fn class_member(&mut self, member: &ClassBodyDecl) {
        match member {
            ClassBodyDecl::Field(field) => self.field(field),
            ClassBodyDecl::Method(method) => self.method(method),
            ClassBodyDecl::Constructor(constructor) => self.constructor(constructor),
            ClassBodyDecl::StaticInit(init) => self.block(&init.block),
            ClassBodyDecl::InstanceInit(init) => self.block(&init.block),
            ClassBodyDecl::Class(class) => self.class(class),
            ClassBodyDecl::Interface(interface) => self.interface(interface),
            ClassBodyDecl::Enum(enumeration) => self.enumeration(enumeration),
            ClassBodyDecl::Record(record) => self.record(record),
            ClassBodyDecl::AnnotationType(annotation) => self.annotation_type(annotation),
            ClassBodyDecl::Empty(_) => {}
        }
    }
    fn field(&mut self, field: &FieldDecl) {
        let constant = is_static(&field.modifiers)
            && field
                .modifiers
                .iter()
                .any(|modifier| matches!(modifier, Modifier::Final(_)));
        for variable in &field.declarators {
            if let Some(name) = &variable.name {
                self.named_field(
                    name,
                    &field.ty,
                    field.span(),
                    &field.modifiers,
                    &field.doc_comment,
                    variable.initializer.as_ref(),
                    if constant { "constant" } else { "field" },
                );
            }
        }
    }
    // Keep AST declaration fields explicit together with their original source evidence.
    #[allow(clippy::too_many_arguments)]
    fn named_field(
        &mut self,
        name: &Ident,
        ty: &Type,
        span: Span,
        modifiers: &[Modifier],
        docs: &[Comment],
        initializer: Option<&Expr>,
        kind: &str,
    ) {
        let parent = self.owner.clone();
        let qualified = format!("{}::{}", self.module.types[&parent].qualified, name);
        if let Some(id) = self.symbol(
            name.as_ref(),
            kind,
            &qualified,
            &parent,
            span,
            modifiers,
            docs,
            span.end(),
        ) {
            let field_type = type_name(ty).filter(|ty| !self.generic(ty));
            self.module
                .types
                .get_mut(&parent)
                .expect("owner")
                .fields
                .insert(
                    name.to_string(),
                    Field {
                        id: id.clone(),
                        ty: field_type,
                        owner: parent.clone(),
                        is_static: is_static(modifiers),
                    },
                );
            let before = std::mem::replace(&mut self.current, id);
            self.modifiers(modifiers);
            self.ty(ty, "uses-type");
            if let Some(initializer) = initializer {
                self.expr(initializer);
            }
            self.current = before;
        }
    }
    fn method(&mut self, method: &MethodDecl) {
        self.callable(
            &method.name,
            &method.params,
            method.span(),
            &method.modifiers,
            &method.doc_comment,
            method.type_params.as_ref(),
            false,
            method
                .body
                .as_ref()
                .map_or(method.span().end(), |body| body.brace_span.0.start()),
            |visitor| {
                if let MethodReturnType::Type(ty) = &method.return_type {
                    visitor.ty(ty, "uses-type");
                }
                if let Some(throws) = &method.throws_clause {
                    for ty in &throws.types {
                        visitor.ty(ty, "uses-type");
                    }
                }
                if let Some(body) = &method.body {
                    visitor.block(body);
                }
            },
        );
    }
    fn constructor(&mut self, constructor: &ConstructorDecl) {
        self.callable(
            &constructor.name,
            &constructor.params,
            constructor.span(),
            &constructor.modifiers,
            &constructor.doc_comment,
            constructor.type_params.as_ref(),
            true,
            constructor.body.brace_span.0.start(),
            |visitor| {
                if let Some(throws) = &constructor.throws_clause {
                    for ty in &throws.types {
                        visitor.ty(ty, "uses-type");
                    }
                }
                visitor.constructor_body(&constructor.body);
            },
        );
    }
    // Keep AST declaration fields explicit together with their original source evidence.
    #[allow(clippy::too_many_arguments)]
    fn callable<F: FnOnce(&mut Self)>(
        &mut self,
        name: &Ident,
        params: &[FormalParameter],
        span: Span,
        modifiers: &[Modifier],
        docs: &[Comment],
        type_params: Option<&TypeParameters>,
        constructor: bool,
        signature_end: usize,
        body: F,
    ) {
        let parent = self.owner.clone();
        let key = if constructor {
            "<init>".into()
        } else {
            name.to_string()
        };
        let signature = params
            .iter()
            .map(|parameter| {
                let (ty, _, _, varargs) = param(parameter);
                format!("{}{}", canonical_type(ty), if varargs { "..." } else { "" })
            })
            .collect::<Vec<_>>()
            .join(",");
        let qualified = format!(
            "{}::{key}({signature})",
            self.module.types[&parent].qualified
        );
        let kind = if constructor { "constructor" } else { "method" };
        let Some(id) = self.symbol(
            name.as_ref(),
            kind,
            &qualified,
            &parent,
            span,
            modifiers,
            docs,
            signature_end,
        ) else {
            return;
        };
        super::super::jvm::register_member(
            self.engine,
            &id,
            params.len(),
            params.last().is_some_and(|parameter| param(parameter).3),
        );
        self.module
            .types
            .get_mut(&parent)
            .expect("owner")
            .methods
            .entry(key)
            .or_default()
            .push(Method {
                id: id.clone(),
                arity: params.len(),
                varargs: params.last().is_some_and(|parameter| param(parameter).3),
                is_static: is_static(modifiers),
            });
        let previous = std::mem::replace(&mut self.current, id);
        let old_scopes = std::mem::replace(&mut self.scopes, vec![BTreeMap::new()]);
        self.type_parameters(type_params);
        self.modifiers(modifiers);
        for parameter in params {
            let (ty, name, modifiers, _) = param(parameter);
            self.ty(ty, "uses-type");
            self.modifiers(modifiers);
            if let Some(name) = name {
                self.bind(name, type_name(ty));
            }
        }
        body(self);
        self.generics.pop();
        self.scopes = old_scopes;
        self.current = previous;
    }
    fn constructor_body(&mut self, body: &ConstructorBody) {
        if let Some(call) = &body.explicit_constructor_call {
            let (receiver, args, span) = match call {
                ExplicitConstructorCall::This {
                    args,
                    this_span,
                    paren_span,
                    ..
                } => (Receiver::This, args, this_span.join(paren_span.1)),
                ExplicitConstructorCall::Super {
                    args,
                    super_span,
                    paren_span,
                    ..
                } => (Receiver::Super, args, super_span.join(paren_span.1)),
                ExplicitConstructorCall::SuperFromExpr {
                    args,
                    super_span,
                    paren_span,
                    target,
                    ..
                } => {
                    self.expr(target);
                    (Receiver::Unknown, args, super_span.join(paren_span.1))
                }
            };
            self.push(
                Reference::Method {
                    receiver,
                    name: "<init>".into(),
                    arity: Some(args.len()),
                    constructor: true,
                },
                "calls",
                span,
            );
            for arg in args {
                self.expr(arg);
            }
        }
        for statement in &body.stmts {
            self.stmt(statement);
        }
    }
    fn bind(&mut self, name: &Ident, ty: Option<String>) {
        let ty = ty.filter(|ty| !self.generic(ty));
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        }
    }
    fn lookup(&self, name: &str) -> Option<&Option<String>> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }
    fn receiver(&self, expr: &Expr) -> Receiver {
        match expr {
            Expr::This(_) => Receiver::This,
            Expr::Super(_) => Receiver::Super,
            Expr::Paren { expr, .. } => self.receiver(expr),
            Expr::Ident(name) => {
                let name = name.to_string();
                match self.lookup(&name) {
                    Some(Some(ty)) => Receiver::Typed(ty.clone()),
                    Some(None) => Receiver::Unknown,
                    None => Receiver::Name(name),
                }
            }
            Expr::NewClass(new) if new.body.is_none() => {
                Receiver::Typed(parse::path_name(&new.class_type))
            }
            Expr::Cast(cast) => type_name(&cast.target_type)
                .map(Receiver::Typed)
                .unwrap_or(Receiver::Unknown),
            Expr::FieldAccess(field) if matches!(field.target.as_ref(), Expr::This(_)) => {
                Receiver::ThisField(field.field.to_string())
            }
            Expr::FieldAccess(_) => {
                fn dotted(expr: &Expr) -> Option<Vec<String>> {
                    match expr {
                        Expr::Ident(name) => Some(vec![name.to_string()]),
                        Expr::FieldAccess(field) => {
                            let mut path = dotted(&field.target)?;
                            path.push(field.field.to_string());
                            Some(path)
                        }
                        _ => None,
                    }
                }
                dotted(expr)
                    .filter(|parts| {
                        parts
                            .first()
                            .is_some_and(|first| self.lookup(first).is_none())
                    })
                    .map(|parts| Receiver::Name(parts.join(".")))
                    .unwrap_or(Receiver::Unknown)
            }
            _ => Receiver::Unknown,
        }
    }
    fn local(&mut self, local: &LocalVarDeclStmt) {
        self.modifiers(&local.modifiers);
        let ty = match &local.ty {
            LocalVarType::Type(ty) => {
                self.ty(ty, "uses-type");
                type_name(ty)
            }
            LocalVarType::Var(_) => None,
        };
        for variable in &local.declarators {
            let inferred = ty.clone().or_else(|| {
                variable.initializer.as_ref().and_then(|expr| {
                    if let Expr::NewClass(new) = expr {
                        Some(parse::path_name(&new.class_type))
                    } else {
                        None
                    }
                })
            });
            if let Some(name) = &variable.name {
                self.bind(name, inferred);
            }
            if let Some(expr) = &variable.initializer {
                self.expr(expr);
            }
        }
    }
    fn block(&mut self, block: &Block) {
        if !self.tick() {
            return;
        }
        self.scopes.push(BTreeMap::new());
        for statement in &block.stmts {
            self.stmt(statement);
        }
        self.scopes.pop();
    }
    fn stmt(&mut self, statement: &Stmt) {
        if !self.tick() {
            return;
        }
        match statement {
            Stmt::Block(block) => self.block(block),
            Stmt::Labeled(statement) => self.stmt(&statement.stmt),
            Stmt::Expr(statement) => self.expr(&statement.expr),
            Stmt::LocalVarDecl(local) => self.local(local),
            Stmt::If(statement) => {
                self.scopes.push(BTreeMap::new());
                self.expr(&statement.cond);
                self.stmt(&statement.then_stmt);
                self.scopes.pop();
                if let Some((_, statement)) = &statement.else_clause {
                    self.scopes.push(BTreeMap::new());
                    self.stmt(statement);
                    self.scopes.pop();
                }
            }
            Stmt::Assert(statement) => {
                self.expr(&statement.cond);
                if let Some((_, expr)) = &statement.detail {
                    self.expr(expr);
                }
            }
            Stmt::Switch(statement) => {
                self.expr(&statement.selector);
                for case in &statement.cases {
                    self.scopes.push(BTreeMap::new());
                    for label in &case.labels {
                        self.switch_case(label);
                    }
                    for statement in &case.stmts {
                        self.stmt(statement);
                    }
                    self.scopes.pop();
                }
            }
            Stmt::While(statement) => {
                self.scopes.push(BTreeMap::new());
                self.expr(&statement.cond);
                self.stmt(&statement.body);
                self.scopes.pop();
            }
            Stmt::DoWhile(statement) => {
                self.scopes.push(BTreeMap::new());
                self.stmt(&statement.body);
                self.expr(&statement.cond);
                self.scopes.pop();
            }
            Stmt::For(statement) => {
                self.scopes.push(BTreeMap::new());
                match &statement.init {
                    ForInit::Exprs(expressions) => {
                        for expr in expressions {
                            self.expr(expr);
                        }
                    }
                    ForInit::LocalVarDecl(local) => self.local(local),
                }
                if let Some(expr) = &statement.cond {
                    self.expr(expr);
                }
                for expr in &statement.update {
                    self.expr(expr);
                }
                self.stmt(&statement.body);
                self.scopes.pop();
            }
            Stmt::EnhancedFor(statement) => {
                self.expr(&statement.iterable);
                self.scopes.push(BTreeMap::new());
                self.local(&statement.var_decl);
                self.stmt(&statement.body);
                self.scopes.pop();
            }
            Stmt::Return(statement) => {
                if let Some(expr) = &statement.value {
                    self.expr(expr);
                }
            }
            Stmt::Throw(statement) => self.expr(&statement.expr),
            Stmt::Synchronized(statement) => {
                self.expr(&statement.lock);
                self.block(&statement.body);
            }
            Stmt::Try(statement) => {
                let (block, catches, finally, resources) = match statement {
                    TryStmt::Basic {
                        block,
                        catches,
                        finally_block,
                        ..
                    } => (block, catches, finally_block, None),
                    TryStmt::TryWithResources {
                        block,
                        catches,
                        finally_block,
                        resources,
                        ..
                    } => (block, catches, finally_block, Some(resources)),
                };
                self.scopes.push(BTreeMap::new());
                if let Some(resources) = resources {
                    for resource in resources {
                        if let TryResource::Decl(local) = resource {
                            self.local(local);
                        }
                    }
                }
                self.block(block);
                self.scopes.pop();
                for catch in catches {
                    self.scopes.push(BTreeMap::new());
                    for ty in &catch.param.ty.types {
                        self.ty(ty, "uses-type");
                    }
                    if let Some(name) = &catch.param.name {
                        self.bind(
                            name,
                            if catch.param.ty.types.len() == 1 {
                                type_name(&catch.param.ty.types[0])
                            } else {
                                None
                            },
                        );
                    }
                    self.block(&catch.block);
                    self.scopes.pop();
                }
                if let Some((_, block)) = finally {
                    self.block(block);
                }
            }
            Stmt::Yield(statement) => self.expr(&statement.value),
            Stmt::ClassDecl(_) => {
                self.engine.limitation("java-local-class: local and anonymous class bodies are not merged into enclosing class declarations");
            }
            Stmt::Empty(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
        }
    }
    fn pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::TypePattern(pattern) => {
                self.ty(&pattern.ty, "uses-type");
                if let Some(name) = &pattern.name {
                    self.bind(name, type_name(&pattern.ty));
                }
            }
            Pattern::RecordPattern(pattern) => {
                self.ty(&pattern.record_type, "uses-type");
                for child in &pattern.components {
                    self.pattern(child);
                }
            }
            Pattern::Unnamed(_) => {}
        }
    }
    fn switch_case(&mut self, case: &SwitchCase) {
        match case {
            SwitchCase::CaseValues { values, .. } => {
                for expr in values {
                    self.expr(expr);
                }
            }
            SwitchCase::CasePattern { pattern, guard, .. } => {
                self.pattern(pattern);
                if let Some(guard) = guard.as_ref() {
                    self.expr(&guard.expr);
                }
            }
            _ => {}
        }
    }
    fn expr(&mut self, expr: &Expr) {
        if !self.tick() || self.module.limited || self.engine.is_batch_context(&self.file.path) {
            return;
        }
        match expr {
            Expr::Ident(name) => {
                if self.lookup(name.as_ref()).is_none() {
                    self.push(
                        Reference::Field {
                            receiver: Receiver::ImplicitThis,
                            name: name.to_string(),
                        },
                        "references",
                        name.span(),
                    );
                }
            }
            Expr::Paren { expr, .. } => self.expr(expr),
            Expr::ClassLit { type_expr, .. } => self.ty(type_expr, "uses-type"),
            Expr::FieldAccess(field) => {
                self.push(
                    Reference::Field {
                        receiver: self.receiver(&field.target),
                        name: field.field.to_string(),
                    },
                    "references",
                    field.span(),
                );
                self.expr(&field.target);
            }
            Expr::MethodCall(call) => {
                let receiver = call
                    .receiver
                    .as_ref()
                    .map_or(Receiver::ImplicitThis, |expr| self.receiver(expr));
                self.push(
                    Reference::Method {
                        receiver,
                        name: call.method.to_string(),
                        arity: Some(call.args.len()),
                        constructor: false,
                    },
                    "calls",
                    call.span(),
                );
                if let Some(receiver) = &call.receiver {
                    self.expr(receiver);
                }
                if let Some(args) = &call.type_args {
                    self.type_args(args);
                }
                for arg in &call.args {
                    self.expr(arg);
                }
            }
            Expr::ArrayAccess(access) => {
                self.expr(&access.array);
                self.expr(&access.index);
            }
            Expr::MethodRef(reference) => {
                let receiver = match &reference.target {
                    MethodRefTarget::Type(path) => {
                        let name = parse::path_name(path);
                        if self.lookup(&name).is_some() {
                            self.lookup(&name)
                                .and_then(|ty| ty.clone())
                                .map(Receiver::Typed)
                                .unwrap_or(Receiver::Unknown)
                        } else {
                            Receiver::Name(name)
                        }
                    }
                    MethodRefTarget::Expr(expr) => {
                        self.expr(expr);
                        self.receiver(expr)
                    }
                    MethodRefTarget::Super(_) => Receiver::Super,
                    _ => Receiver::Unknown,
                };
                self.push(
                    Reference::Method {
                        receiver,
                        name: reference.method_name.to_string(),
                        arity: None,
                        constructor: reference.method_name.to_string() == "new",
                    },
                    "references",
                    reference.span(),
                );
            }
            Expr::ArrayNew(array) => {
                self.ty(&array.elem_type, "uses-type");
                for dim in &array.dim_exprs {
                    self.expr(&dim.expr);
                }
                if let Some(init) = &array.initializer {
                    for expr in &init.elements {
                        self.expr(expr);
                    }
                }
            }
            Expr::Cast(cast) => {
                self.ty(&cast.target_type, "uses-type");
                self.expr(&cast.expr);
            }
            Expr::Binary(binary) => {
                self.expr(&binary.left);
                self.expr(&binary.right);
            }
            Expr::Unary(unary) => self.expr(&unary.expr),
            Expr::Instanceof(test) => {
                self.expr(&test.expr);
                match &test.pattern {
                    InstanceofPattern::Type(ty) => self.ty(ty, "uses-type"),
                    InstanceofPattern::Pattern(pattern) => self.pattern(pattern),
                }
            }
            Expr::Assign(assign) => {
                match &assign.target {
                    AssignTarget::Ident(name) => {
                        if self.lookup(name.as_ref()).is_none() {
                            self.push(
                                Reference::Field {
                                    receiver: Receiver::ImplicitThis,
                                    name: name.to_string(),
                                },
                                "references",
                                name.span(),
                            );
                        }
                    }
                    AssignTarget::FieldAccess(field) => {
                        self.push(
                            Reference::Field {
                                receiver: self.receiver(&field.target),
                                name: field.field.to_string(),
                            },
                            "references",
                            field.span(),
                        );
                        self.expr(&field.target);
                    }
                    AssignTarget::ArrayAccess(array) => {
                        self.expr(&array.array);
                        self.expr(&array.index);
                    }
                }
                self.expr(&assign.value);
            }
            Expr::Conditional(conditional) => {
                self.expr(&conditional.cond);
                self.expr(&conditional.then_expr);
                self.expr(&conditional.else_expr);
            }
            Expr::Lambda(lambda) => {
                self.scopes.push(BTreeMap::new());
                match &lambda.params {
                    LambdaParams::List { params, .. } => {
                        for param in params {
                            self.ty(&param.ty, "uses-type");
                            if let LambdaParamName::Named(name) = &param.name {
                                self.bind(name, type_name(&param.ty));
                            }
                        }
                    }
                    LambdaParams::IdentList { idents, .. } => {
                        for ident in idents {
                            if let LambdaParamName::Named(name) = ident {
                                self.bind(name, None);
                            }
                        }
                    }
                    LambdaParams::Single(LambdaParamName::Named(name)) => self.bind(name, None),
                    _ => {}
                }
                match &lambda.body {
                    LambdaBody::Expr(expr) => self.expr(expr),
                    LambdaBody::Block(block) => self.block(block),
                }
                self.scopes.pop();
            }
            Expr::Switch(switch) => {
                self.expr(&switch.selector);
                for arm in &switch.cases {
                    self.scopes.push(BTreeMap::new());
                    match arm {
                        SwitchArm::Expr(case, _, expr) | SwitchArm::Throw(case, _, expr) => {
                            self.switch_case(case);
                            self.expr(expr);
                        }
                        SwitchArm::Block(case, _, block) => {
                            self.switch_case(case);
                            self.block(block);
                        }
                        SwitchArm::Colon(case, statements) => {
                            self.switch_case(case);
                            for statement in statements {
                                self.stmt(statement);
                            }
                        }
                    }
                    self.scopes.pop();
                }
            }
            Expr::NewClass(new) => {
                self.path(&new.class_type, "uses-type");
                self.push(
                    Reference::Method {
                        receiver: Receiver::Typed(parse::path_name(&new.class_type)),
                        name: "<init>".into(),
                        arity: Some(new.args.len()),
                        constructor: true,
                    },
                    "calls",
                    new.span(),
                );
                if let Some(args) = &new.type_args {
                    self.type_args(args);
                }
                for expr in &new.args {
                    self.expr(expr);
                }
                if new.body.is_some() {
                    self.engine.limitation("java-anonymous-class: anonymous class bodies are not expanded into enclosing-type members");
                }
            }
            Expr::ArrayInit(array) => {
                for expr in &array.elements {
                    self.expr(expr);
                }
            }
            Expr::Literal(_) | Expr::This(_) | Expr::Super(_) => {}
        }
    }
}
