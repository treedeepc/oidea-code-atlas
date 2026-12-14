//! Shared bounded CST runtime and static package identities for supported source languages.
//! Configuration is evidence only: build tools, package installers and project code never run.
use super::{
    Engine, clip_text, package_node_id,
    source::{SourceFile, directory},
};
use crate::model::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{ControlFlow, Range},
};
use tree_sitter::{Language, ParseOptions, ParseState, Parser, Tree};

mod manifests;

const MAX_SYNTAX_NODES: usize = 200_000;
const MAX_SYNTAX_DEPTH: usize = 160;
const MAX_PARSE_POLLS: usize = 16_000;
const MAX_MANIFEST_DEPENDENCIES: usize = 2_048;

pub(super) fn parse_tree(text: &str, grammar: Language, label: &str) -> Result<Tree, String> {
    let mut parser = Parser::new();
    parser
        .set_language(&grammar)
        .map_err(|error| format!("{label} grammar unavailable: {error}"))?;
    let mut polls = 0usize;
    let mut progress = |_state: &ParseState| {
        polls += 1;
        if polls > MAX_PARSE_POLLS {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let bytes = text.as_bytes();
    let tree = parser
        .parse_with_options(
            &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
            None,
            Some(ParseOptions::new().progress_callback(&mut progress)),
        )
        .ok_or_else(|| format!("parse-progress-limit: bounded {label} parser work exceeded"))?;
    let mut cursor = tree.walk();
    let (mut count, mut depth) = (0usize, 0usize);
    loop {
        count += 1;
        if count > MAX_SYNTAX_NODES {
            return Err(format!(
                "syntax-node-limit: {label} exceeds {MAX_SYNTAX_NODES} CST nodes"
            ));
        }
        if depth > MAX_SYNTAX_DEPTH {
            return Err(format!(
                "syntax-depth-limit: {label} exceeds {MAX_SYNTAX_DEPTH} nesting levels"
            ));
        }
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            let point = node.start_position();
            return Err(format!(
                "invalid {label} syntax at line {} byte column {} ({})",
                point.row + 1,
                point.column + 1,
                node.kind()
            ));
        }
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                drop(cursor);
                return Ok(tree);
            }
            depth = depth.saturating_sub(1);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn add_relation(
    engine: &mut Engine<'_>,
    file: &SourceFile,
    package: &PackageIdentity,
    from: &str,
    to: &str,
    kind: &str,
    span: Range<usize>,
    note: &str,
) -> bool {
    if engine.is_batch_context(&file.path)
        || !engine.accepts_relation_at(from, kind, &file.path, &file.range(span.clone()))
    {
        return true;
    }
    engine.add_edge(GraphEdge {
        from: from.into(),
        to: to.into(),
        kind: kind.into(),
        confidence: "candidate".into(),
        evidence: note.into(),
        source: Some(engine.relation_anchor(file, package, from, kind, span)),
        ..Default::default()
    })
}

#[derive(Default)]
struct Manifest {
    name: String,
    version: String,
    dependencies: Vec<Dependency>,
    dynamic: bool,
}
struct Dependency {
    name: String,
    version: String,
    scope: String,
    range: Range<usize>,
    project: bool,
}
impl Manifest {
    fn dependency(
        &mut self,
        name: &str,
        version: &str,
        scope: &str,
        range: Range<usize>,
        project: bool,
    ) -> Result<(), String> {
        if self.dependencies.len() >= MAX_MANIFEST_DEPENDENCIES {
            return Err("manifest-dependency-limit: too many dependency declarations".into());
        }
        if !name.is_empty() {
            self.dependencies.push(Dependency {
                name: clip_text(name, 512),
                version: clip_text(version, 512),
                scope: clip_text(scope, 256),
                range,
                project,
            });
        }
        Ok(())
    }
}
struct DeclaredDependency {
    owner: String,
    package: PackageIdentity,
    path: String,
    range: Range<usize>,
    scope: String,
}
pub(super) struct Catalog {
    packages: Vec<PackageIdentity>,
    dependencies: Vec<DeclaredDependency>,
}
fn family(language: &str) -> &str {
    if matches!(language, "c" | "cpp" | "c++" | "native" | "objc") {
        "native"
    } else {
        language
    }
}
impl Catalog {
    pub(super) fn build(engine: &mut Engine<'_>, language: &str) -> Self {
        let family = family(language);
        if let Some(external) = &engine.external {
            return Self {
                packages: vec![external.clone()],
                dependencies: vec![],
            };
        }
        let files: Vec<_> = engine
            .files
            .values()
            .filter(|file| crate::language::manifest_family(&file.path) == Some(family))
            .cloned()
            .collect();
        let mut parsed = BTreeMap::new();
        let mut roots = BTreeMap::<String, Vec<String>>::new();
        for file in &files {
            let value = match parse_manifest(&file.path, &file.text) {
                Ok(value) => {
                    engine.analyzed.insert(file.path.clone());
                    value
                }
                Err(error) => {
                    engine
                        .graph
                        .coverage
                        .errors
                        .push(format!("{family}-config-parse: {}: {error}", file.path));
                    engine.graph.coverage.truncated = true;
                    Manifest::default()
                }
            };
            if value.dynamic {
                engine.limitation(format!("{family}-build-static: conditional declarations, build expressions, environment markers and generated configuration are recorded without evaluation"));
            }
            parsed.insert(file.path.clone(), value);
            if crate::language::is_package_manifest(&file.path) {
                roots
                    .entry(manifest_root(&file.path).into())
                    .or_default()
                    .push(file.path.clone());
            }
        }
        let mut packages = Vec::new();
        for (root, mut paths) in roots {
            paths.sort_by_key(|path| (manifest_priority(path), path.clone()));
            let selected = &paths[0];
            let value = &parsed[selected];
            let fallback = if selected.ends_with(".csproj") || selected.ends_with(".vcxproj") {
                selected
                    .rsplit('/')
                    .next()
                    .unwrap_or(selected)
                    .rsplit_once('.')
                    .map_or("", |(name, _)| name)
            } else if root.is_empty() {
                &engine.workspace_name
            } else {
                root.rsplit('/').next().unwrap_or(&root)
            };
            packages.push(PackageIdentity {
                id: stable_id(
                    "polyglot-package",
                    &format!("{}\0{family}\0{selected}", engine.graph.project.id),
                ),
                name: clip_text(
                    if value.name.is_empty() {
                        fallback
                    } else {
                        &value.name
                    },
                    512,
                ),
                version: if value.version.is_empty() {
                    "unversioned".into()
                } else {
                    clip_text(&value.version, 512)
                },
                source: format!("{family}-workspace:{root}"),
                manifest_path: selected.clone(),
                workspace: true,
                resolved: false,
                ..Default::default()
            });
            if paths
                .iter()
                .filter(|path| manifest_priority(path) == manifest_priority(selected))
                .count()
                > 1
            {
                engine.limitation(format!("{family}-build-selection: multiple project manifests in {root:?}; {selected} supplies directory ownership"));
            }
        }
        if packages
            .iter()
            .all(|package| !manifest_root(&package.manifest_path).is_empty())
        {
            packages.push(PackageIdentity {
                id: stable_id(
                    "polyglot-workspace",
                    &format!("{}\0{family}", engine.graph.project.id),
                ),
                name: engine.workspace_name.clone(),
                version: "unversioned".into(),
                source: format!("{family}-workspace:."),
                workspace: true,
                ..Default::default()
            });
        }
        packages.sort_by(|a, b| {
            manifest_root(&b.manifest_path)
                .len()
                .cmp(&manifest_root(&a.manifest_path).len())
                .then(a.id.cmp(&b.id))
        });
        let mut catalog = Self {
            packages,
            dependencies: vec![],
        };
        let mut seen = BTreeSet::new();
        let mut pending_bytes = 0usize;
        for file in &files {
            let owner = catalog.owner(&file.path).clone();
            catalog.add_package(engine, &owner);
            if file.path != owner.manifest_path {
                engine.add_node(GraphNode {
                    id: stable_id("polyglot-config", &format!("{}\0{}", engine.graph.project.id, file.path)),
                    name: file.path.rsplit('/').next().unwrap_or(&file.path).into(),
                    qualified_name: file.path.clone(), kind: "configuration".into(),
                    package_id: owner.id.clone(), parent_id: Some(package_node_id(&owner.id)),
                    source: Some(engine.anchor(file, &owner, &file.path, "configuration", 0..file.text.len())),
                    summary: "Supplied build configuration; no build, installation or dependency resolution is executed".into(),
                    ..Default::default()
                });
            }
            for dependency in &parsed[&file.path].dependencies {
                if !seen.insert((
                    owner.id.clone(),
                    dependency.name.clone(),
                    dependency.version.clone(),
                    dependency.scope.clone(),
                )) {
                    continue;
                }
                let local = dependency
                    .project
                    .then(|| join_relative(directory(&file.path), &dependency.name))
                    .flatten()
                    .and_then(|path| {
                        let exact = catalog
                            .packages
                            .iter()
                            .find(|package| package.manifest_path == path);
                        if exact.is_some() {
                            return exact;
                        }
                        let mut directories = catalog.packages.iter().filter(|package| {
                            !package.manifest_path.is_empty()
                                && manifest_root(&package.manifest_path) == path
                        });
                        let candidate = directories.next();
                        if directories.next().is_none() {
                            candidate
                        } else {
                            None
                        }
                    })
                    .cloned();
                if local.as_ref().is_some_and(|package| package.id == owner.id) {
                    continue;
                }
                let package = local.unwrap_or_else(|| PackageIdentity {
                    id: stable_id(
                        "polyglot-declared",
                        &format!(
                            "{}\0{}\0{}\0{}",
                            owner.id, dependency.name, dependency.version, dependency.scope
                        ),
                    ),
                    name: dependency.name.clone(),
                    version: if dependency.version.is_empty() {
                        "unspecified".into()
                    } else {
                        dependency.version.clone()
                    },
                    source: format!("{family}-declared:{}", dependency.name),
                    resolved: false,
                    ..Default::default()
                });
                let bytes = std::mem::size_of::<DeclaredDependency>()
                    + owner.id.len()
                    + file.path.len()
                    + package.id.len()
                    + package.name.len()
                    + package.version.len()
                    + package.source.len()
                    + dependency.scope.len();
                if catalog.dependencies.len() >= engine.input.config.max_edges
                    || pending_bytes.saturating_add(bytes) > engine.input.config.max_edge_bytes
                {
                    engine.graph.coverage.truncated = true;
                    engine.limitation("polyglot-pending-limit: static dependency declarations exceed the relation count/byte window");
                    break;
                }
                pending_bytes += bytes;
                catalog.dependencies.push(DeclaredDependency {
                    owner: owner.id.clone(),
                    package,
                    path: file.path.clone(),
                    range: dependency.range.clone(),
                    scope: dependency.scope.clone(),
                });
            }
        }
        catalog
    }

    pub(super) fn owner(&self, path: &str) -> &PackageIdentity {
        self.packages
            .iter()
            .find(|package| {
                let root = manifest_root(&package.manifest_path);
                root.is_empty()
                    || path == package.manifest_path
                    || path.starts_with(&format!("{root}/"))
            })
            .unwrap_or_else(|| {
                self.packages
                    .last()
                    .expect("catalog always has a fallback package")
            })
    }

    pub(super) fn add_package(&self, engine: &mut Engine<'_>, package: &PackageIdentity) {
        let external = !package.workspace || engine.external.is_some();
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
                    "Declared dependency; installed version and runtime resolution are unknown"
                } else {
                    "Source package with static manifest identity; no project code is executed"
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

    pub(super) fn add_dependencies(&self, engine: &mut Engine<'_>) {
        for dependency in &self.dependencies {
            if !engine
                .node_ids
                .contains(&package_node_id(&dependency.owner))
            {
                continue;
            }
            self.add_package(engine, &dependency.package);
            let owner = self
                .packages
                .iter()
                .find(|package| package.id == dependency.owner)
                .expect("dependency owner");
            let source = engine.files.get(&dependency.path).map(|file| {
                engine.relation_anchor(
                    file,
                    owner,
                    &dependency.package.name,
                    "declares-dependency",
                    dependency.range.clone(),
                )
            });
            engine.add_edge(GraphEdge {
                from: package_node_id(&dependency.owner), to: package_node_id(&dependency.package.id),
                kind: "declares-dependency".into(), confidence: "candidate".into(),
                evidence: "Static dependency declaration; conditions, installed artifacts and transitive resolution are not evaluated".into(),
                source, conditions: if dependency.scope.is_empty() { vec![] } else { vec![format!("scope: {}", dependency.scope)] },
                ..Default::default()
            });
        }
    }
}

fn manifest_root(path: &str) -> &str {
    let root = directory(path);
    if path.ends_with("/project.pbxproj") && root.ends_with(".xcodeproj") {
        directory(root)
    } else {
        root
    }
}
fn manifest_priority(path: &str) -> u8 {
    match path.rsplit('/').next().unwrap_or(path) {
        "pyproject.toml" | "go.mod" | "composer.json" | "CMakeLists.txt" | "pubspec.yaml"
        | "Package.swift" | "mix.exs" | "build.sbt" | "Gemfile" | "build.zig.zon" | "ols.json" => 0,
        name if name.ends_with(".csproj")
            || name.ends_with(".vcxproj")
            || name.ends_with(".cabal")
            || name.ends_with(".podspec") =>
        {
            0
        }
        "setup.cfg" | "meson.build" | "stack.yaml" | "project.pbxproj" => 1,
        "Pipfile" | "Makefile" | "makefile" | "cabal.project" | "build.zig" | "Podfile" => 2,
        _ => 3,
    }
}
pub(super) fn join_relative(base: &str, target: &str) -> Option<String> {
    let target = target.replace('\\', "/");
    if target.starts_with('/') || target.contains(':') || target.contains('\0') {
        return None;
    }
    let mut parts: Vec<_> = base
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            value => parts.push(value.into()),
        }
    }
    Some(parts.join("/"))
}
fn parse_manifest(path: &str, text: &str) -> Result<Manifest, String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "pyproject.toml" | "Pipfile" => parse_python_toml(text),
        "requirements.txt" => parse_requirements(text),
        "setup.cfg" => parse_setup_cfg(text),
        "go.mod" => parse_go_mod(text),
        "composer.json" | "vcpkg.json" => parse_json_manifest(name, text),
        "CMakeLists.txt" | "meson.build" => parse_native_build(name, text),
        "conanfile.txt" => parse_conan(text),
        name if name.ends_with(".csproj")
            || name.ends_with(".vcxproj")
            || name.ends_with(".props")
            || name.ends_with(".targets")
            || name == "packages.config" =>
        {
            parse_msbuild(text)
        }
        _ => manifests::parse(path, text),
    }
}
fn parse_python_toml(text: &str) -> Result<Manifest, String> {
    let value: toml::Value = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut out = Manifest::default();
    let project = value.get("project");
    let poetry = value.get("tool").and_then(|tool| tool.get("poetry"));
    for source in [project, poetry].into_iter().flatten() {
        if out.name.is_empty() {
            out.name = source
                .get("name")
                .and_then(toml::Value::as_str)
                .unwrap_or("")
                .into();
        }
        if out.version.is_empty() {
            out.version = source
                .get("version")
                .and_then(toml::Value::as_str)
                .unwrap_or("")
                .into();
        }
    }
    if let Some(project) = project {
        if let Some(dependencies) = project.get("dependencies").and_then(toml::Value::as_array) {
            for dependency in dependencies {
                if let Some(requirement) = dependency.as_str() {
                    requirement_dependency(&mut out, requirement, "dependencies", 0..text.len())?;
                }
            }
        }
        if let Some(groups) = project
            .get("optional-dependencies")
            .and_then(toml::Value::as_table)
        {
            for (group, dependencies) in groups {
                if let Some(dependencies) = dependencies.as_array() {
                    for dependency in dependencies {
                        if let Some(requirement) = dependency.as_str() {
                            requirement_dependency(
                                &mut out,
                                requirement,
                                &format!("optional:{group}"),
                                0..text.len(),
                            )?;
                        }
                    }
                }
            }
        }
        out.dynamic |= project.get("dynamic").is_some();
    }
    if let Some(groups) = value
        .get("dependency-groups")
        .and_then(toml::Value::as_table)
    {
        for (group, dependencies) in groups {
            if let Some(dependencies) = dependencies.as_array() {
                for dependency in dependencies {
                    if let Some(requirement) = dependency.as_str() {
                        requirement_dependency(
                            &mut out,
                            requirement,
                            &format!("group:{group}"),
                            0..text.len(),
                        )?;
                    } else {
                        out.dynamic = true;
                    }
                }
            }
        }
    }
    for (source, key, scope) in [
        (poetry, "dependencies", "dependencies"),
        (poetry, "dev-dependencies", "dev"),
        (Some(&value), "packages", "dependencies"),
        (Some(&value), "dev-packages", "dev"),
    ] {
        if let Some(table) = source
            .and_then(|source| source.get(key))
            .and_then(toml::Value::as_table)
        {
            for (name, version) in table {
                if name == "python" {
                    continue;
                }
                let version = version
                    .as_str()
                    .or_else(|| version.get("version").and_then(toml::Value::as_str))
                    .unwrap_or("");
                out.dependency(name, version, scope, 0..text.len(), false)?;
            }
        }
    }
    Ok(out)
}
fn requirement_dependency(
    out: &mut Manifest,
    requirement: &str,
    scope: &str,
    range: Range<usize>,
) -> Result<(), String> {
    let requirement = requirement.trim();
    if requirement.is_empty() || requirement.starts_with('#') {
        return Ok(());
    }
    if requirement.starts_with('-') || requirement.contains("://") || requirement.starts_with('.') {
        out.dynamic = true;
        return Ok(());
    }
    let end = requirement
        .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | '-' | '.'))
        .unwrap_or(requirement.len());
    if end == 0 {
        out.dynamic = true;
        return Ok(());
    }
    out.dynamic |= requirement.contains(';');
    out.dependency(
        &requirement[..end],
        requirement[end..].trim(),
        scope,
        range,
        false,
    )
}
fn parse_requirements(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest::default();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let range = offset..offset + line.len();
        offset += line.len();
        requirement_dependency(
            &mut out,
            line.split(" #").next().unwrap_or(line),
            "requirements",
            range,
        )?;
    }
    Ok(out)
}
fn parse_setup_cfg(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest::default();
    let mut section = "";
    let mut dependencies = false;
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        let range = offset..offset + raw.len();
        offset += raw.len();
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            dependencies = false;
            continue;
        }
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if section == "metadata" {
            if let Some((key, value)) = line.split_once('=') {
                match key.trim() {
                    "name" => out.name = value.trim().into(),
                    "version" => out.version = value.trim().into(),
                    _ => {}
                }
            }
        } else if section == "options" {
            if let Some((key, value)) = line.split_once('=') {
                if !raw.starts_with(char::is_whitespace) || key.trim() == "install_requires" {
                    dependencies = key.trim() == "install_requires";
                    if dependencies {
                        requirement_dependency(&mut out, value, "install_requires", range.clone())?;
                    }
                    continue;
                }
            }
            if dependencies && raw.starts_with(char::is_whitespace) {
                requirement_dependency(&mut out, line, "install_requires", range)?;
            }
        } else if section == "options.extras_require" {
            out.dynamic = true;
        }
    }
    Ok(out)
}
fn parse_go_mod(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest::default();
    let mut block = false;
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let range = offset..offset + raw.len();
        offset += raw.len();
        let line = raw.split("//").next().unwrap_or(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line == ")" {
            block = false;
            continue;
        }
        let parts: Vec<_> = line.split_whitespace().collect();
        match parts.first().copied() {
            Some("module") => {
                let name = parts
                    .get(1)
                    .ok_or("module declaration is missing its module path")?
                    .trim_matches('"');
                if name.is_empty() {
                    return Err("module declaration is missing its module path".into());
                }
                out.name = name.into();
            }
            Some("require") if parts.get(1) == Some(&"(") => block = true,
            Some("require") => {
                if let Some(name) = parts.get(1) {
                    out.dependency(
                        name.trim_matches('"'),
                        parts.get(2).unwrap_or(&""),
                        "require",
                        range,
                        false,
                    )?;
                }
            }
            Some("replace" | "exclude" | "retract") => out.dynamic = true,
            Some(name) if block => {
                out.dependency(
                    name.trim_matches('"'),
                    parts.get(1).unwrap_or(&""),
                    "require",
                    range,
                    false,
                )?;
            }
            _ => {}
        }
    }
    if block {
        return Err("unterminated require block".into());
    }
    Ok(out)
}
fn parse_json_manifest(kind: &str, text: &str) -> Result<Manifest, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if !value.is_object() {
        return Err("expected a manifest object".into());
    }
    let mut out = Manifest {
        name: value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .into(),
        version: value
            .get("version")
            .or_else(|| value.get("version-string"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .into(),
        ..Default::default()
    };
    if kind == "composer.json" {
        for scope in ["require", "require-dev"] {
            if let Some(dependencies) = value.get(scope).and_then(serde_json::Value::as_object) {
                for (name, version) in dependencies {
                    out.dependency(
                        name,
                        version.as_str().unwrap_or(""),
                        scope,
                        0..text.len(),
                        false,
                    )?;
                }
            }
        }
        out.dynamic = value.get("repositories").is_some() || value.get("scripts").is_some();
    } else if let Some(dependencies) = value
        .get("dependencies")
        .and_then(serde_json::Value::as_array)
    {
        for dependency in dependencies {
            let name = dependency
                .as_str()
                .or_else(|| dependency.get("name").and_then(serde_json::Value::as_str))
                .unwrap_or("");
            let version = dependency
                .get("version>=")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            out.dependency(name, version, "vcpkg", 0..text.len(), false)?;
            out.dynamic |=
                dependency.get("platform").is_some() || dependency.get("features").is_some();
        }
    }
    Ok(out)
}
fn parse_msbuild(text: &str) -> Result<Manifest, String> {
    let document = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 20_000,
            entity_resolver: None,
        },
    )
    .map_err(|error| error.to_string())?;
    let mut out = Manifest::default();
    for node in document.descendants().filter(roxmltree::Node::is_element) {
        let name = node.tag_name().name();
        let value = node.text().unwrap_or("").trim();
        out.dynamic |= node.attribute("Condition").is_some();
        match name {
            "AssemblyName" | "PackageId" if out.name.is_empty() => out.name = value.into(),
            "Version" | "PackageVersion"
                if node
                    .parent()
                    .is_some_and(|parent| parent.tag_name().name() == "PropertyGroup")
                    && out.version.is_empty() =>
            {
                out.version = value.into()
            }
            "PackageReference" | "PackageVersion" => {
                if let Some(package) = node
                    .attribute("Include")
                    .or_else(|| node.attribute("Update"))
                {
                    let version = node
                        .attribute("Version")
                        .or_else(|| {
                            node.children()
                                .find(|child| child.has_tag_name("Version"))
                                .and_then(|child| child.text())
                        })
                        .unwrap_or("");
                    out.dependency(package, version, "PackageReference", node.range(), false)?;
                    out.dynamic |= package.contains("$(") || version.contains("$(");
                }
            }
            "ProjectReference" => {
                if let Some(path) = node.attribute("Include") {
                    out.dependency(path, "", "ProjectReference", node.range(), true)?;
                }
            }
            "package" => {
                if let Some(id) = node.attribute("id") {
                    out.dependency(
                        id,
                        node.attribute("version").unwrap_or(""),
                        "packages.config",
                        node.range(),
                        false,
                    )?;
                }
            }
            _ => {}
        }
    }
    if out.name.contains("$(") {
        out.name.clear();
        out.dynamic = true;
    }
    if out.version.contains("$(") {
        out.version.clear();
        out.dynamic = true;
    }
    Ok(out)
}

#[derive(Clone)]
struct BuildToken {
    text: String,
    literal: bool,
    range: Range<usize>,
}
/// Bounded configuration lexer: comments and quoted strings cannot manufacture command names.
fn build_tokens(text: &str) -> Result<Vec<BuildToken>, String> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if tokens.len() >= 50_000 {
            return Err("build-token-limit: native configuration exceeds 50000 tokens".into());
        }
        if bytes[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let comment = bytes[at] == b'#';
        if comment {
            at += 1;
        }
        if bytes.get(at) == Some(&b'[') {
            let mut mark = at + 1;
            while bytes.get(mark) == Some(&b'=') {
                mark += 1;
            }
            if bytes.get(mark) == Some(&b'[') {
                let closer = format!("]{}]", "=".repeat(mark - at - 1));
                let end = text[mark + 1..]
                    .find(&closer)
                    .map(|offset| mark + 1 + offset + closer.len())
                    .ok_or("unterminated bracket argument")?;
                if !comment {
                    tokens.push(BuildToken {
                        text: String::new(),
                        literal: true,
                        range: at..end,
                    });
                }
                at = end;
                continue;
            }
        }
        if comment {
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
            continue;
        }
        let start = at;
        if matches!(bytes[at], b'\'' | b'"') {
            let quote = bytes[at];
            at += 1;
            let value_start = at;
            let mut escaped = false;
            while at < bytes.len() {
                if bytes[at] == quote && !escaped {
                    break;
                }
                escaped = bytes[at] == b'\\' && !escaped;
                if bytes[at] != b'\\' {
                    escaped = false;
                }
                at += 1;
            }
            if at == bytes.len() {
                return Err("unterminated quoted build argument".into());
            }
            tokens.push(BuildToken {
                text: text[value_start..at].into(),
                literal: true,
                range: start..at + 1,
            });
            at += 1;
        } else if matches!(bytes[at], b'(' | b')' | b',' | b':') {
            at += 1;
            tokens.push(BuildToken {
                text: text[start..at].into(),
                literal: false,
                range: start..at,
            });
        } else {
            while at < bytes.len()
                && !bytes[at].is_ascii_whitespace()
                && !matches!(bytes[at], b'(' | b')' | b',' | b':' | b'#' | b'\'' | b'"')
            {
                at += 1;
            }
            tokens.push(BuildToken {
                text: text[start..at].into(),
                literal: false,
                range: start..at,
            });
        }
    }
    Ok(tokens)
}
fn parse_native_build(kind: &str, text: &str) -> Result<Manifest, String> {
    let tokens = build_tokens(text)?;
    let mut out = Manifest {
        dynamic: true,
        ..Default::default()
    };
    for (index, token) in tokens.iter().enumerate() {
        let command = token.text.to_ascii_lowercase();
        if token.literal
            || !matches!(command.as_str(), "project" | "find_package" | "dependency")
            || tokens.get(index + 1).is_none_or(|next| next.text != "(")
        {
            continue;
        }
        let Some(name) = tokens.get(index + 2) else {
            continue;
        };
        if name.text.is_empty() || name.text.contains(['$', '<', '>', '(', ')']) {
            continue;
        }
        if kind == "meson.build" && !name.literal {
            continue;
        }
        let end = tokens[index + 3..]
            .iter()
            .position(|part| part.text == ")" && !part.literal)
            .map(|offset| index + 3 + offset)
            .ok_or("unterminated native build command")?;
        let args = &tokens[index + 3..end];
        let version = if command == "find_package" {
            args.first()
                .filter(|arg| arg.text.as_bytes().first().is_some_and(u8::is_ascii_digit))
                .map(|arg| arg.text.as_str())
                .unwrap_or("")
        } else {
            args.iter()
                .position(|arg| !arg.literal && arg.text.eq_ignore_ascii_case("VERSION"))
                .and_then(|at| {
                    args.get(at + 1)
                        .filter(|arg| arg.text != ":")
                        .or_else(|| args.get(at + 2))
                })
                .map(|arg| arg.text.as_str())
                .unwrap_or("")
        };
        if command == "project" {
            if out.name.is_empty() {
                out.name = name.text.clone();
                out.version = version.into();
            }
        } else {
            out.dependency(
                &name.text,
                version,
                &command,
                token.range.start..tokens[end].range.end,
                false,
            )?;
        }
    }
    Ok(out)
}
fn parse_conan(text: &str) -> Result<Manifest, String> {
    let mut out = Manifest::default();
    let mut requires = false;
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.split('#').next().unwrap_or(raw).trim();
        let range = offset..offset + raw.len();
        offset += raw.len();
        if line.starts_with('[') {
            requires = line == "[requires]" || line == "[tool_requires]";
            continue;
        }
        if requires && !line.is_empty() && !line.starts_with('#') {
            let (name, version) = line.split_once('/').unwrap_or((line, ""));
            out.dependency(name, version, "conan", range, false)?;
        }
    }
    Ok(out)
}
