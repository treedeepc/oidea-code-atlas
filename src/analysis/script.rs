//! Bounded AST analysis for JavaScript, TypeScript and JSX / TSX.
mod ast;
mod modules;

use super::{
    Engine, Focus, package_node_id,
    source::{SourceFile, directory},
};
use crate::{language, model::*};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

pub(crate) use ast::module_specifiers;
pub(crate) use modules::resolve_module_path;
pub(super) use modules::style_path_candidates;

#[derive(Default)]
pub(super) struct ScriptAnalysis {
    pub protected_nodes: BTreeSet<String>,
    pub protected_edges: BTreeSet<String>,
}

#[derive(Clone)]
enum Binding {
    Local(String),
    Import { module: String, name: String },
    Shadow,
}
#[derive(Clone)]
enum Export {
    Local(String),
    Direct(String),
    From { module: String, name: String },
}
#[derive(Clone)]
struct Import {
    module: String,
    span: oxc_span::Span,
}
#[derive(Clone)]
struct Relation {
    from: String,
    path: Vec<String>,
    scope: usize,
    class: Option<String>,
    kind: &'static str,
    span: oxc_span::Span,
}
struct Module {
    path: String,
    id: String,
    package: PackageIdentity,
    bindings: BTreeMap<(usize, String), Binding>,
    scopes: Vec<usize>,
    exports: BTreeMap<String, Export>,
    stars: Vec<String>,
    imports: Vec<Import>,
    relations: Vec<Relation>,
    members: BTreeMap<(String, String), String>,
    component_ids: BTreeSet<String>,
    template_aliases: BTreeMap<String, String>,
    pending_bytes: usize,
    limited: bool,
    structure_limited: bool,
}
impl Module {
    fn empty(path: String, id: String, package: PackageIdentity) -> Self {
        Self {
            path,
            id,
            package,
            bindings: BTreeMap::new(),
            scopes: vec![0, 0],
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
        }
    }
    fn lookup(&self, mut scope: usize, name: &str) -> Option<&Binding> {
        loop {
            if let Some(binding) = self.bindings.get(&(scope, name.to_owned())) {
                return Some(binding);
            }
            if scope == 0 {
                return None;
            }
            scope = self.scopes.get(scope).copied().unwrap_or(0);
        }
    }
    fn root_binding(&self, name: &str) -> Option<&Binding> {
        self.lookup(1, name).or_else(|| self.lookup(0, name))
    }
}

pub(super) fn source_type(path: &str) -> Option<SourceType> {
    let ty = SourceType::from_path(path).ok()?;
    // React projects often keep JSX in .js; TypeScript keeps its .ts/.tsx distinction.
    Some(if ty.is_javascript() {
        ty.with_jsx(true)
    } else {
        ty
    })
}

pub(super) fn parse_source<'a>(path: &str, text: &'a str) -> Option<(SourceType, Cow<'a, str>)> {
    if path.ends_with(".vue") {
        let (virtual_path, masked) = super::web::script_source(path, text)?;
        Some((source_type(&virtual_path)?, Cow::Owned(masked)))
    } else {
        Some((source_type(path)?, Cow::Borrowed(text)))
    }
}

pub(super) fn analyze_sources(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
) -> Result<ScriptAnalysis, String> {
    let mut result = ScriptAnalysis::default();
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| language::is_source_path(path) && !path.ends_with(".rs"))
        .cloned()
        .collect();
    if paths.is_empty() {
        return Ok(result);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(path))),
            usize::from(!language::is_entry_path(path)),
            path.clone(),
        )
    });
    let known: BTreeSet<String> = paths.iter().cloned().collect();
    let config_files: Vec<_> = engine
        .files
        .values()
        .filter(|file| {
            matches!(
                file.path.rsplit('/').next(),
                Some("tsconfig.json" | "jsconfig.json")
            )
        })
        .map(|file| (file.path.clone(), file.text.clone()))
        .collect();
    for (path, text) in &config_files {
        match modules::jsonc(text) {
            Ok(value) if value.is_object() && value.get("compilerOptions").is_none_or(serde_json::Value::is_object) => {
                engine.analyzed.insert(path.clone());
            }
            Ok(_) => engine.graph.coverage.errors.push(format!("script-config-parse: {path}: expected an object and optional compilerOptions object")),
            Err(error) => engine
                .graph
                .coverage
                .errors
                .push(format!("script-config-parse: {path}: {error}")),
        }
    }
    let configs = modules::configs(&config_files);
    if configs.iter().any(|config| config.extends) {
        engine.limitation("script-config-extends: inherited tsconfig/jsconfig settings are not loaded; only explicit baseUrl/paths in the nearest supplied config are used");
    }
    let catalog = Catalog::build(engine);
    // Configuration input hashes are persisted in source anchors for incremental resume checks.
    for (path, _) in &config_files {
        let package = catalog.owner(path);
        if !engine.node_ids.contains(&package_node_id(&package.id)) {
            catalog.add_package(engine, package);
        }
        let file = &engine.files[path].clone();
        let retained = engine.add_node(GraphNode {
            id: stable_id("script-config", &format!("{}\0{path}", package.id)),
            name: path.rsplit('/').next().unwrap_or(path).into(),
            qualified_name: path.clone(),
            kind: "configuration".into(),
            parent_id: Some(package_node_id(&package.id)),
            package_id: package.id.clone(),
            source: Some(engine.anchor(file, package, path, "configuration", 0..file.text.len())),
            summary: "Supplied TypeScript / JavaScript module resolution configuration".into(),
            ..Default::default()
        });
        if retained.is_none() {
            engine.limitation(format!("configuration-anchor-limit: {path}; module configuration hash could not be retained within graph budgets"));
        }
    }
    let mut parsed = BTreeMap::new();
    let mut pending_count = 0usize;
    let mut pending_bytes = 0usize;
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        if !engine.node_ids.contains(&package_node_id(&package.id)) {
            catalog.add_package(engine, &package);
        }
        let file_id = stable_id("script-file", &format!("{}\0{}", package.id, path));
        if engine
            .add_node(GraphNode {
                id: file_id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                entry_point: language::is_entry_path(&path),
                summary: format!(
                    "{} module; AST syntax candidates",
                    language::language_id(&path).unwrap_or("javascript")
                ),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let mut scaffold = Module::empty(path.clone(), file_id.clone(), package.clone());
        let vue_component = if path.ends_with(".vue") {
            let name = path
                .rsplit('/')
                .next()
                .unwrap_or(&path)
                .trim_end_matches(".vue");
            let id = stable_id("vue-component", &format!("{}\0{path}", package.id));
            engine
                .add_node(GraphNode {
                    id: id.clone(),
                    name: name.into(),
                    qualified_name: format!("{path}::default"),
                    kind: "component".into(),
                    parent_id: Some(file_id.clone()),
                    package_id: package.id.clone(),
                    source: Some(engine.anchor(
                        &file,
                        &package,
                        "default",
                        "component",
                        0..file.text.len(),
                    )),
                    visibility: "export".into(),
                    summary:
                        "Vue single-file component; template/script semantics are syntax candidates"
                            .into(),
                    ..Default::default()
                })
                .inspect(|id| {
                    scaffold
                        .exports
                        .insert("default".into(), Export::Direct(id.clone()));
                })
        } else {
            None
        };
        let Some((ty, parse_text)) = parse_source(&path, &file.text) else {
            parsed.insert(path, scaffold);
            continue;
        };
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, &parse_text, ty).parse();
        for diagnostic in ret.diagnostics.iter().take(8) {
            engine
                .graph
                .coverage
                .errors
                .push(format!("script-parse: {path}: {diagnostic}"));
        }
        if !ret.diagnostics.is_empty() {
            engine.graph.coverage.truncated = true;
        }
        if ret.fatal_error {
            parsed.insert(path, scaffold);
            continue;
        }
        engine.analyzed.insert(path.clone());
        let mut module = ast::extract(
            engine,
            &file,
            &package,
            file_id,
            &ret.program,
            engine.input.config.max_edges.saturating_sub(pending_count),
            engine
                .input
                .config
                .max_edge_bytes
                .saturating_sub(pending_bytes),
        );
        if let Some(id) = vue_component {
            module
                .exports
                .insert("default".into(), Export::Direct(id.clone()));
            let context_only = engine.is_batch_context(&path);
            for (tag, range) in super::web::component_references(&path, &file.text)
                .into_iter()
                .filter(|_| !context_only)
            {
                let names: BTreeSet<_> = module
                    .bindings
                    .keys()
                    .filter(|(scope, _)| *scope == 1)
                    .map(|(_, name)| name.clone())
                    .chain(module.template_aliases.keys().cloned())
                    .collect();
                let binding_name = if names.contains(&tag) {
                    Some(tag.clone())
                } else {
                    let normalized = tag.replace('-', "").to_ascii_lowercase();
                    let choices: Vec<_> = names
                        .iter()
                        .filter(|name| name.replace('-', "").to_ascii_lowercase() == normalized)
                        .cloned()
                        .collect();
                    (choices.len() == 1).then(|| choices[0].clone())
                };
                let local = binding_name
                    .map(|name| module.template_aliases.get(&name).cloned().unwrap_or(name))
                    .filter(|name| module.root_binding(name).is_some());
                if let Some(local) = local {
                    let source_range = file.range(range.clone());
                    if !engine.accepts_relation_at(&id, "renders", &path, &source_range) {
                        continue;
                    }
                    let estimated = id.len() + local.len() + 192;
                    if pending_count + module.relations.len() >= engine.input.config.max_edges
                        || pending_bytes + module.pending_bytes + estimated
                            > engine.input.config.max_edge_bytes
                    {
                        module.limited = true;
                        engine.limitation("script-pending-limit: template relation queue exceeded its working window");
                        break;
                    }
                    module.pending_bytes += estimated;
                    module.relations.push(Relation {
                        from: id.clone(),
                        path: vec![local],
                        scope: 1,
                        class: None,
                        kind: "renders",
                        span: oxc_span::Span::new(range.start as u32, range.end as u32),
                    });
                }
            }
        }
        pending_count += module.relations.len();
        pending_bytes += module.pending_bytes;
        if module.limited {
            engine.graph.coverage.truncated = true;
            engine.limitation("script-syntax-limit: bounded AST/pending relationship collection stopped; omitted symbols and relationships remain unknown");
        }
        parsed.insert(path, module);
    }
    // JSX ownership is determined from AST nodes, never from angle brackets in comments/strings.
    let component_ids: BTreeSet<_> = parsed
        .values()
        .flat_map(|module| module.component_ids.iter().cloned())
        .collect();
    for node in &mut engine.graph.nodes {
        if component_ids.contains(&node.id) && matches!(node.kind.as_str(), "function" | "class") {
            node.kind = "component".into();
            node.summary =
                "React/JSX component candidate; component usage is derived from JSX syntax".into();
            if let Some(source) = &mut node.source {
                source.kind = "component".into();
            }
        }
    }
    for package in &catalog.packages {
        if package.manifest_path.is_empty() {
            continue;
        }
        if !engine.node_ids.contains(&package_node_id(&package.id)) {
            catalog.add_package(engine, package);
        }
        if !engine.node_ids.contains(&package_node_id(&package.id)) {
            engine.limitation(format!("configuration-anchor-limit: {}; package manifest hash could not be retained within graph budgets",package.manifest_path));
        }
    }
    let resolver = Resolver {
        modules: &parsed,
        known: &known,
        configs: &configs,
        export_steps: std::cell::Cell::new(65_536),
        export_limited: std::cell::Cell::new(false),
    };
    let mut unresolved_imports = 0usize;
    let mut unresolved_relations = 0usize;
    for module in parsed.values() {
        if engine.is_batch_context(&module.path) {
            continue;
        }
        let file = &engine.files[&module.path].clone();
        for import in &module.imports {
            let target = resolver
                .module(&module.path, &import.module)
                .and_then(|path| parsed.get(&path).map(|module| module.id.clone()))
                .or_else(|| catalog.external(engine, &module.package, &import.module));
            if let Some(to) = target {
                add_relation(
                    engine,
                    file,
                    &module.package,
                    (&module.id, &to),
                    "imports",
                    import.span,
                    format!(
                        "static module import {:?}; resolution is a syntax candidate",
                        import.module
                    ),
                );
            } else {
                unresolved_imports += 1;
            }
        }
        for name in module.exports.keys() {
            if let Some(to) = resolver.export(&module.path, name, &mut BTreeSet::new(), 0) {
                add_relation(
                    engine,
                    file,
                    &module.package,
                    (&module.id, &to),
                    "exports",
                    oxc_span::Span::new(0, 0),
                    format!("explicit exported binding {name}; export/re-export syntax"),
                );
            }
        }
        for relation in &module.relations {
            let target = resolver.reference(module, relation).or_else(|| {
                resolver
                    .external_import(module, relation)
                    .and_then(|specifier| catalog.external(engine, &module.package, &specifier))
            });
            if let Some(to) = target {
                if to != relation.from || relation.kind == "calls" {
                    add_relation(
                        engine,
                        file,
                        &module.package,
                        (&relation.from, &to),
                        relation.kind,
                        relation.span,
                        format!(
                            "AST {} candidate: {}; no runtime dispatch or compiler type checking",
                            relation.kind,
                            relation.path.join(".")
                        ),
                    );
                }
            } else {
                unresolved_relations += 1;
            }
        }
    }
    if resolver.export_limited.get() {
        engine.limitation("script-export-resolution-limit: recursive re-export traversal reached its depth/work budget; unresolved targets remain unknown");
    }
    if unresolved_imports > 0 {
        engine.limitation(format!("script-import-unresolved: {unresolved_imports} module imports could not be linked within supplied files/configuration; unresolved imports do not prove missing code"));
    }
    if unresolved_relations > 0 {
        engine.limitation(format!("script-reference-unresolved: {unresolved_relations} call/type/JSX references are dynamic, shadowed, external or outside supplied exports; no global leaf-name guessing"));
    }
    engine.limitation("script-syntax-only: import/export, call, type and JSX relationships are candidates; runtime dispatch, bundler plugins, conditional package exports and compiler type checking are not executed");
    engine.limitation("script-dependencies: package.json versions are declared ranges; package-manager lockfile resolution and node_modules source are not loaded");
    if let Some(focus) = focus {
        let selected: BTreeSet<_> = known
            .iter()
            .filter(|path| focus.contains(path))
            .cloned()
            .collect();
        if !selected.is_empty() {
            result.protected_nodes.extend(
                engine
                    .graph
                    .nodes
                    .iter()
                    .filter(|node| {
                        node.source
                            .as_ref()
                            .is_some_and(|source| selected.contains(&source.path))
                    })
                    .map(|node| node.id.clone()),
            );
            loop {
                let before = result.protected_nodes.len();
                for node in &engine.graph.nodes {
                    if result.protected_nodes.contains(&node.id)
                        && let Some(parent) = &node.parent_id
                    {
                        result.protected_nodes.insert(parent.clone());
                    }
                }
                if result.protected_nodes.len() == before {
                    break;
                }
            }
            // Protect only structural edges here. Relation budgets remain bounded; unknowns are reported.
            result.protected_edges.extend(
                engine
                    .graph
                    .edges
                    .iter()
                    .filter(|edge| {
                        edge.kind == "contains" && result.protected_nodes.contains(&edge.to)
                    })
                    .map(|edge| edge.id.clone()),
            );
            let retained: BTreeSet<_> = engine
                .graph
                .nodes
                .iter()
                .filter(|node| node.kind == "file")
                .filter_map(|node| node.source.as_ref())
                .map(|source| source.path.clone())
                .collect();
            if let Focus::File(path) = focus {
                if !retained.contains(path)
                    || parsed
                        .get(path)
                        .is_some_and(|module| module.structure_limited)
                {
                    return Err(format!(
                        "file-focus-limit: requested script file {path} did not fit the graph budget"
                    ));
                }
            } else if selected.iter().any(|path| !retained.contains(path)) {
                engine.graph.coverage.truncated = true;
            }
        }
    }
    Ok(result)
}

fn add_relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    package: &PackageIdentity,
    endpoints: (&str, &str),
    kind: &str,
    span: oxc_span::Span,
    evidence: String,
) {
    let (from, to) = endpoints;
    let range = span.start as usize..span.end as usize;
    if range.end > file.text.len()
        || !file.text.is_char_boundary(range.start)
        || !file.text.is_char_boundary(range.end)
    {
        return;
    }
    engine.add_edge(GraphEdge {
        from: from.into(),
        to: to.into(),
        kind: kind.into(),
        confidence: "candidate".into(),
        evidence,
        source: Some(engine.relation_anchor(file, package, from, kind, range)),
        ..Default::default()
    });
}

pub(super) struct Catalog {
    packages: Vec<PackageIdentity>,
    dependencies: BTreeMap<(String, String), PackageIdentity>,
}
impl Catalog {
    pub(super) fn build(engine: &mut Engine<'_>) -> Self {
        let mut packages = Vec::new();
        let mut dependencies = BTreeMap::new();
        let manifests: Vec<_> = engine
            .files
            .values()
            .filter(|file| file.path.rsplit('/').next() == Some("package.json"))
            .cloned()
            .collect();
        for file in manifests {
            let value = match serde_json::from_str::<serde_json::Value>(&file.text) {
                Ok(value) if value.is_object() => value,
                Ok(_) => {
                    engine.graph.coverage.errors.push(format!(
                        "package-parse: {}: expected a JSON object",
                        file.path
                    ));
                    engine.limitation(format!(
                        "configuration-anchor-limit: {}; invalid package manifest was not admitted",
                        file.path
                    ));
                    continue;
                }
                Err(error) => {
                    engine
                        .graph
                        .coverage
                        .errors
                        .push(format!("package-parse: {}: {error}", file.path));
                    engine.limitation(format!(
                        "configuration-anchor-limit: {}; invalid package manifest was not admitted",
                        file.path
                    ));
                    continue;
                }
            };
            engine.analyzed.insert(file.path.clone());
            let root = directory(&file.path);
            let name = value["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| {
                    if root.is_empty() {
                        &engine.workspace_name
                    } else {
                        root
                    }
                });
            let version = value["version"].as_str().unwrap_or("unversioned");
            let identity = PackageIdentity {
                id: stable_id(
                    "npm-package",
                    &format!("{}\0{}", engine.graph.project.id, file.path),
                ),
                name: name.into(),
                version: version.into(),
                source: format!("npm-workspace:{root}"),
                manifest_path: file.path.clone(),
                workspace: true,
                resolved: false,
                ..Default::default()
            };
            for section in [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ] {
                if let Some(values) = value[section].as_object() {
                    for (name, version) in values {
                        let Some(version) = version.as_str() else {
                            continue;
                        };
                        dependencies
                            .entry((identity.id.clone(), name.clone()))
                            .or_insert_with(|| PackageIdentity {
                                id: stable_id(
                                    "npm-declared",
                                    &format!("{}\0{name}\0{version}", identity.id),
                                ),
                                name: name.clone(),
                                version: version.into(),
                                source: format!("npm-declared:{name}"),
                                resolved: false,
                                ..Default::default()
                            });
                    }
                }
            }
            packages.push(identity);
        }
        if packages
            .iter()
            .all(|package| !directory(&package.manifest_path).is_empty())
        {
            packages.push(PackageIdentity {
                id: stable_id("script-workspace", &engine.graph.project.id),
                name: engine.workspace_name.clone(),
                version: "unversioned".into(),
                source: "javascript-workspace:.".into(),
                workspace: true,
                ..Default::default()
            });
        }
        packages.sort_by(|a, b| {
            b.manifest_path
                .len()
                .cmp(&a.manifest_path.len())
                .then(a.id.cmp(&b.id))
        });
        Self {
            packages,
            dependencies,
        }
    }
    pub(super) fn owner(&self, path: &str) -> &PackageIdentity {
        self.packages
            .iter()
            .find(|package| {
                let dir = directory(&package.manifest_path);
                dir.is_empty() || path.starts_with(&format!("{dir}/"))
            })
            .expect("script root owner")
    }
    pub(super) fn add_package(&self, engine: &mut Engine<'_>, package: &PackageIdentity) {
        let external = !package.workspace;
        let source = engine
            .files
            .get(&package.manifest_path)
            .map(|file| engine.anchor(file, package, &package.name, "package", 0..file.text.len()));
        if engine
            .add_node(GraphNode {
                id: package_node_id(&package.id),
                name: package.name.clone(),
                qualified_name: format!("{}@{}", package.name, package.version),
                kind: "package".into(),
                parent_id: (!external).then(|| stable_id("project-node", &engine.graph.project.id)),
                package_id: package.id.clone(),
                source,
                external,
                summary: if external {
                    "Declared npm package; installed version and exports are not resolved"
                } else {
                    "JavaScript / TypeScript workspace package"
                }
                .into(),
                ..Default::default()
            })
            .is_some()
            && !engine
                .graph
                .packages
                .iter()
                .any(|existing| existing.id == package.id)
        {
            engine.graph.packages.push(package.clone());
        }
    }
    fn external(
        &self,
        engine: &mut Engine<'_>,
        owner: &PackageIdentity,
        specifier: &str,
    ) -> Option<String> {
        if specifier.starts_with("@/")
            || specifier.starts_with("~/")
            || specifier.starts_with('.')
            || specifier.starts_with('/')
            || specifier.starts_with('#')
            || specifier.contains('\\')
            || specifier.contains('\0')
        {
            return None;
        }
        let name = if specifier.starts_with('@') {
            specifier.split('/').take(2).collect::<Vec<_>>().join("/")
        } else {
            specifier.split('/').next()?.into()
        };
        let package = self
            .dependencies
            .get(&(owner.id.clone(), name.clone()))
            .cloned()
            .unwrap_or_else(|| PackageIdentity {
                id: stable_id("npm-import", &format!("{}\0{name}", owner.id)),
                name: name.clone(),
                version: "unresolved".into(),
                source: format!("npm-import-unresolved:{name}"),
                ..Default::default()
            });
        self.add_package(engine, &package);
        let id = package_node_id(&package.id);
        engine.add_edge(GraphEdge {
            from: package_node_id(&owner.id),
            to: id.clone(),
            kind: "declares-dependency".into(),
            confidence: "candidate".into(),
            evidence: if self.dependencies.contains_key(&(owner.id.clone(), name)) {
                "package.json declared dependency; installed resolution unknown"
            } else {
                "static package import; no matching package.json declaration supplied"
            }
            .into(),
            ..Default::default()
        });
        engine.node_ids.contains(&id).then_some(id)
    }
}

struct Resolver<'a> {
    modules: &'a BTreeMap<String, Module>,
    known: &'a BTreeSet<String>,
    configs: &'a [modules::Config],
    // A path-local cycle guard does not bound repeated diamond-shaped export paths.
    export_steps: std::cell::Cell<usize>,
    export_limited: std::cell::Cell<bool>,
}
impl Resolver<'_> {
    fn module(&self, importer: &str, specifier: &str) -> Option<String> {
        modules::resolve(importer, specifier, self.known, self.configs)
    }
    fn export(
        &self,
        path: &str,
        name: &str,
        seen: &mut BTreeSet<(String, String)>,
        depth: usize,
    ) -> Option<String> {
        let mut remaining = 4096;
        let mut limited = false;
        let target = self.export_inner(path, name, seen, depth, &mut remaining, &mut limited);
        if limited {
            self.export_limited.set(true);
            // An unexplored branch might export another binding: never guess a unique target.
            None
        } else {
            target
        }
    }
    fn export_inner(
        &self,
        path: &str,
        name: &str,
        seen: &mut BTreeSet<(String, String)>,
        depth: usize,
        remaining: &mut usize,
        limited: &mut bool,
    ) -> Option<String> {
        if *limited {
            return None;
        }
        let module = self.modules.get(path)?;
        let key = (path.to_owned(), name.to_owned());
        if seen.contains(&key) {
            return None;
        }
        if depth > 32 || *remaining == 0 || self.export_steps.get() == 0 {
            *limited = true;
            return None;
        }
        *remaining -= 1;
        self.export_steps.set(self.export_steps.get() - 1);
        seen.insert(key.clone());
        let target = match module.exports.get(name) {
            Some(Export::Direct(id)) => Some(id.clone()),
            Some(Export::Local(local)) => match module.root_binding(local) {
                Some(Binding::Local(id)) => Some(id.clone()),
                Some(Binding::Import {
                    module: specifier,
                    name,
                }) => self.module(path, specifier).and_then(|path| {
                    self.export_inner(&path, name, seen, depth + 1, remaining, limited)
                }),
                _ => None,
            },
            Some(Export::From {
                module: specifier,
                name,
            }) => self.module(path, specifier).and_then(|path| {
                self.export_inner(&path, name, seen, depth + 1, remaining, limited)
            }),
            None if name != "default" => {
                let mut choices = BTreeSet::new();
                for specifier in &module.stars {
                    if let Some(target) = self.module(path, specifier).and_then(|path| {
                        self.export_inner(&path, name, seen, depth + 1, remaining, limited)
                    }) {
                        choices.insert(target);
                    }
                    if *limited {
                        break;
                    }
                }
                (choices.len() == 1)
                    .then(|| choices.into_iter().next())
                    .flatten()
            }
            _ => None,
        };
        seen.remove(&key);
        target
    }
    fn reference(&self, module: &Module, relation: &Relation) -> Option<String> {
        let first = relation.path.first()?;
        if first == "this" && relation.path.len() == 2 {
            return module
                .members
                .get(&(relation.class.clone()?, relation.path[1].clone()))
                .cloned();
        }
        match module.lookup(relation.scope, first)? {
            Binding::Local(id) if relation.path.len() == 1 => Some(id.clone()),
            Binding::Local(id) if relation.path.len() == 2 => module
                .members
                .get(&(id.clone(), relation.path[1].clone()))
                .cloned(),
            Binding::Import {
                module: specifier,
                name,
            } => {
                let target_path = self.module(&module.path, specifier)?;
                if name == "*" && relation.path.len() == 2 {
                    self.export(&target_path, &relation.path[1], &mut BTreeSet::new(), 0)
                } else if relation.path.len() == 1 && name != "*" {
                    self.export(&target_path, name, &mut BTreeSet::new(), 0)
                } else if relation.path.len() == 2 && name != "*" {
                    let owner = self.export(&target_path, name, &mut BTreeSet::new(), 0)?;
                    self.modules
                        .get(&target_path)?
                        .members
                        .get(&(owner, relation.path[1].clone()))
                        .cloned()
                } else {
                    None
                }
            }
            _ => None,
        }
    }
    fn external_import(&self, module: &Module, relation: &Relation) -> Option<String> {
        let first = relation.path.first()?;
        match module.lookup(relation.scope, first)? {
            Binding::Import {
                module: specifier, ..
            } if self.module(&module.path, specifier).is_none() && !specifier.starts_with('.') => {
                Some(specifier.clone())
            }
            _ => None,
        }
    }
}
