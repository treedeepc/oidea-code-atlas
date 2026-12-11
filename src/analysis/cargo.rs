use super::{
    CargoGraphMode, Engine,
    source::{absolute_path, directory, glob_matches, join_relative, under_root},
};
use crate::model::{PackageIdentity, stable_id};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use toml::Value as Toml;

#[derive(Clone, Debug)]
pub(super) struct Target {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub conditions: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Package {
    pub identity: PackageIdentity,
    pub manifest: Option<String>,
    pub external: bool,
    pub targets: Vec<Target>,
}

#[derive(Clone, Debug)]
pub(super) struct Dependency {
    pub from: String,
    pub to: String,
    pub alias: String,
    pub kind: String,
    pub confidence: String,
    pub evidence: String,
    pub conditions: Vec<String>,
    pub manifest: Option<String>,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub packages: Vec<Package>,
    pub dependencies: Vec<Dependency>,
}

// 包身份仍从原始清单/锁文件/metadata建立；这里只决定本次按需图的边界。
fn input_package_owners(engine: &Engine<'_>, catalog: &Catalog) -> BTreeSet<String> {
    let mut owners = BTreeSet::new();
    for path in engine.files.keys().filter(|path| path.ends_with(".rs")) {
        // 显式Cargo目标可位于包目录之外，必须先保留它的原始所属包。
        owners.extend(
            catalog
                .packages
                .iter()
                .filter(|package| {
                    !package.external && package.targets.iter().any(|target| &target.path == path)
                })
                .map(|package| package.identity.id.clone()),
        );
        let owner = catalog
            .packages
            .iter()
            .filter(|package| !package.external)
            .filter(|package| {
                package.manifest.as_ref().is_some_and(|manifest| {
                    let dir = directory(manifest);
                    dir.is_empty() || path.starts_with(&format!("{dir}/"))
                })
            })
            .max_by_key(|package| package.manifest.as_ref().map_or(0, String::len))
            .or_else(|| catalog.packages.iter().find(|package| !package.external));
        if let Some(owner) = owner {
            owners.insert(owner.identity.id.clone());
        }
    }
    owners
}

/// 锁文件完整文本与精确身份匹配均已完成；不把直接依赖的依赖继续扩展成整仓包图。
pub(super) fn restrict_to_input_dependencies(engine: &mut Engine<'_>, catalog: &mut Catalog) {
    let owners = input_package_owners(engine, catalog);
    let mut retained = owners.clone();
    for dependency in &catalog.dependencies {
        if owners.contains(&dependency.from) {
            retained.insert(dependency.to.clone());
        }
    }
    catalog.dependencies.retain(|dependency| {
        owners.contains(&dependency.from) && retained.contains(&dependency.to)
    });
    catalog
        .packages
        .retain(|package| retained.contains(&package.identity.id));
    for package in &mut catalog.packages {
        if !owners.contains(&package.identity.id) {
            // 直接依赖保留真实包边界；未输入该包源码时不为其启动目标/模块扫描。
            package.targets.clear();
        }
    }
    engine.graph.coverage.truncated = true;
    engine.limitation("on-demand-dependencies: 只展示已读源码所属包及其直接声明、解析或锁记录依赖；未展开锁文件传递依赖，缺失不证明不存在。");
}

pub(super) fn build_catalog(engine: &mut Engine<'_>) -> Result<Catalog, String> {
    let mut manifests = BTreeMap::new();
    let mut locks = Vec::new();
    for file in engine.files.values() {
        if !file.path.ends_with("Cargo.toml") && !file.path.ends_with("Cargo.lock") {
            continue;
        }
        match toml::from_str::<Toml>(&file.text) {
            Ok(value) => {
                engine.analyzed.insert(file.path.clone());
                if file.path.ends_with("Cargo.toml") {
                    manifests.insert(file.path.clone(), value);
                } else {
                    locks.push((file.path.clone(), value));
                }
            }
            Err(error) => engine
                .graph
                .coverage
                .errors
                .push(format!("cargo-parse: {}: {error}", file.path)),
        }
    }
    let lock_packages = lock_identities(engine, &locks);
    if engine.external.is_none()
        && let Some(metadata) = &engine.input.cargo_metadata
    {
        if metadata.len() > 8 * 1024 * 1024 {
            engine.graph.coverage.truncated = true;
            engine.graph.coverage.errors.push(
                "metadata-size-limit: Cargo metadata exceeds 8 MiB; using declared manifests"
                    .into(),
            );
            return Ok(manifest_catalog(engine, &manifests, lock_packages, &locks));
        }
        match serde_json::from_str::<Json>(metadata) {
            Ok(value) if value.get("packages").is_some_and(Json::is_array) => {
                match metadata_catalog(engine, &value, &lock_packages) {
                    Ok(catalog) if !catalog.packages.is_empty() => return Ok(catalog),
                    Ok(_) => engine.limitation(
                        "metadata-empty: metadata supplied no packages; using declared manifests",
                    ),
                    Err(error) => engine.graph.coverage.errors.push(error),
                }
            }
            Ok(_) => engine
                .graph
                .coverage
                .errors
                .push("cargo-metadata: missing packages array; using declared manifests".into()),
            Err(error) => engine
                .graph
                .coverage
                .errors
                .push(format!("cargo-metadata: {error}; using declared manifests")),
        }
    }
    engine.limitation("declared-dependencies: Cargo metadata unavailable; manifests and lockfile do not prove active dependency resolution, enabled features or target selection");
    Ok(manifest_catalog(engine, &manifests, lock_packages, &locks))
}

fn lock_identities(engine: &Engine<'_>, locks: &[(String, Toml)]) -> Vec<PackageIdentity> {
    let mut output = BTreeMap::new();
    for (path, lock) in locks {
        for package in lock
            .get("package")
            .and_then(Toml::as_array)
            .into_iter()
            .flatten()
        {
            let name = tstr(package, "name");
            let version = tstr(package, "version");
            if name.is_empty() {
                continue;
            }
            let source = package
                .get("source")
                .and_then(Toml::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("lock-path-unresolved:{}:{}", directory(path), name));
            let identity = PackageIdentity {
                id: stable_id("lock-package", &format!("{name}\0{version}\0{source}")),
                name: name.into(),
                version: version.into(),
                source,
                checksum: package
                    .get("checksum")
                    .and_then(Toml::as_str)
                    .map(str::to_owned),
                manifest_path: String::new(),
                workspace: false,
                resolved: false,
                features: Vec::new(),
            };
            output.insert(identity.id.clone(), identity);
        }
    }
    let _ = engine;
    output.into_values().collect()
}

fn metadata_catalog(
    engine: &mut Engine<'_>,
    metadata: &Json,
    locks: &[PackageIdentity],
) -> Result<Catalog, String> {
    let members: BTreeSet<_> = metadata
        .get("workspace_members")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .collect();
    let mut catalog = Catalog::default();
    let mut feature_map = BTreeMap::new();
    if let Some(nodes) = metadata.pointer("/resolve/nodes").and_then(Json::as_array) {
        for node in nodes {
            feature_map.insert(jstr(node, "id").to_owned(), jstrings(node.get("features")));
        }
    } else {
        engine.limitation("metadata-no-resolve: metadata has no resolve graph; declared dependencies remain partial");
    }
    let mut seen = BTreeSet::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let id = jstr(package, "id");
        let name = jstr(package, "name");
        if id.is_empty() || name.is_empty() || !seen.insert(id.to_owned()) {
            return Err(
                "cargo-metadata: invalid or duplicate package identity; falling back to manifests"
                    .into(),
            );
        }
        let manifest_path = jstr(package, "manifest_path");
        if manifest_path.is_empty() || jstr(package, "version").is_empty() {
            return Err(
                "cargo-metadata: package lacks manifest path or version; falling back to manifests"
                    .into(),
            );
        }
        let relative = under_root(&engine.input.root, manifest_path);
        let source = package
            .get("source")
            .and_then(Json::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("path+file://{}", directory(manifest_path)));
        let version = jstr(package, "version");
        let checksum = locks
            .iter()
            .find(|locked| {
                locked.name == name && locked.version == version && locked.source == source
            })
            .and_then(|locked| locked.checksum.clone());
        let identity = PackageIdentity {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            source,
            checksum,
            manifest_path: manifest_path.into(),
            workspace: members.contains(id),
            resolved: true,
            features: feature_map.get(id).cloned().unwrap_or_default(),
        };
        let mut targets = Vec::new();
        for target in package
            .get("targets")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(path) = under_root(&engine.input.root, jstr(target, "src_path")) {
                let kinds = jstrings(target.get("kind"));
                let conditions = jstrings(target.get("required-features"))
                    .into_iter()
                    .map(|feature| format!("required-feature={feature}"))
                    .collect();
                targets.push(Target {
                    name: jstr(target, "name").into(),
                    kind: kinds.first().cloned().unwrap_or_else(|| "unknown".into()),
                    path,
                    conditions,
                });
            }
        }
        catalog.packages.push(Package {
            identity,
            manifest: relative.clone(),
            external: relative.is_none(),
            targets,
        });
    }
    let identities: BTreeSet<_> = catalog
        .packages
        .iter()
        .map(|p| p.identity.id.clone())
        .collect();
    let demand_owners = (engine.cargo_graph == CargoGraphMode::Demand)
        .then(|| input_package_owners(engine, &catalog));
    let mut resolved = BTreeMap::<(String, String), BTreeSet<String>>::new();
    for node in metadata
        .pointer("/resolve/nodes")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let from = jstr(node, "id");
        if !identities.contains(from)
            || demand_owners
                .as_ref()
                .is_some_and(|owners| !owners.contains(from))
        {
            continue;
        }
        if node.get("deps").and_then(Json::as_array).is_none() {
            engine
                .limitation("metadata-legacy-resolve: resolve nodes lack dependency-kind details");
        }
        for dep in node
            .get("deps")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let to = jstr(dep, "pkg");
            if !identities.contains(to) {
                engine.graph.coverage.errors.push(format!(
                    "cargo-metadata: dependency {to} has no package record"
                ));
                continue;
            }
            let alias = jstr(dep, "name");
            resolved
                .entry((from.into(), alias.replace('-', "_")))
                .or_default()
                .insert(to.into());
            let kinds = dep.get("dep_kinds").and_then(Json::as_array);
            let fallback = vec![Json::Null];
            for kind in kinds.unwrap_or(&fallback) {
                let dependency_kind = kind.get("kind").and_then(Json::as_str).unwrap_or("normal");
                let target = kind.get("target").and_then(Json::as_str).unwrap_or("");
                let mut conditions = vec![format!("dependency-kind={dependency_kind}")];
                if !target.is_empty() {
                    conditions.push(format!("target={target}"));
                }
                let features = feature_map.get(to).cloned().unwrap_or_default();
                conditions.extend(
                    features
                        .iter()
                        .map(|feature| format!("resolved-feature={feature}")),
                );
                catalog.dependencies.push(Dependency {
                    from: from.into(), to: to.into(), alias: alias.into(),
                    kind: "resolves-dependency".into(), confidence: "confirmed".into(),
                    evidence: format!("Cargo metadata resolve: alias={alias}; kind={dependency_kind}; target={target}; resolved features={}",
                        features.join(",")),
                    conditions, manifest: catalog.packages.iter().find(|p| p.identity.id == from).and_then(|p| p.manifest.clone()),
                });
            }
        }
    }
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let from = jstr(package, "id");
        if demand_owners
            .as_ref()
            .is_some_and(|owners| !owners.contains(from))
        {
            continue;
        }
        for dependency in package
            .get("dependencies")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let name = jstr(dependency, "name");
            let alias = dependency
                .get("rename")
                .and_then(Json::as_str)
                .unwrap_or(name);
            let requirement = jstr(dependency, "req");
            let kind = dependency
                .get("kind")
                .and_then(Json::as_str)
                .unwrap_or("normal");
            let target = dependency
                .get("target")
                .and_then(Json::as_str)
                .unwrap_or("");
            let source = dependency
                .get("source")
                .and_then(Json::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    dependency
                        .get("path")
                        .and_then(Json::as_str)
                        .map(|path| format!("path+file://{path}"))
                })
                .unwrap_or_else(|| "declared-registry:unspecified".into());
            let features = jstrings(dependency.get("features"));
            let optional = dependency
                .get("optional")
                .and_then(Json::as_bool)
                .unwrap_or(false);
            let defaults = dependency
                .get("uses_default_features")
                .and_then(Json::as_bool)
                .unwrap_or(true);
            let mut conditions = vec![
                format!("dependency-kind={kind}"),
                format!("optional={optional}"),
                format!("default-features={defaults}"),
            ];
            if !target.is_empty() {
                conditions.push(format!("target={target}"));
            }
            conditions.extend(
                features
                    .iter()
                    .map(|feature| format!("requested-feature={feature}")),
            );
            let ids = resolved
                .get(&(from.into(), alias.replace('-', "_")))
                .cloned()
                .unwrap_or_default();
            let ids = if ids.is_empty() {
                let identity = declared_identity(from, name, requirement, &source, &features);
                let id = identity.id.clone();
                if !catalog.packages.iter().any(|p| p.identity.id == id) {
                    catalog.packages.push(Package {
                        identity,
                        manifest: None,
                        external: true,
                        targets: vec![],
                    });
                }
                BTreeSet::from([id])
            } else {
                ids
            };
            for to in ids {
                catalog.dependencies.push(Dependency {
                    from: from.into(), to, alias: alias.into(), kind: "declares-dependency".into(),
                    confidence: "candidate".into(), conditions: conditions.clone(),
                    manifest: catalog.packages.iter().find(|p| p.identity.id == from).and_then(|p| p.manifest.clone()),
                    evidence: format!("Cargo metadata declaration: name={name}; alias={alias}; requirement={requirement}; source={source}; kind={kind}; target={target}; optional={optional}; default-features={defaults}; features={}",
                        features.join(",")),
                });
            }
        }
    }
    if let Some(package) = catalog
        .packages
        .iter()
        .find(|p| p.manifest.as_deref() == Some("Cargo.toml"))
    {
        engine.graph.project.name = package.identity.name.clone();
    }
    Ok(catalog)
}

fn manifest_catalog(
    engine: &mut Engine<'_>,
    manifests: &BTreeMap<String, Toml>,
    locks: Vec<PackageIdentity>,
    lockfiles: &[(String, Toml)],
) -> Catalog {
    let root = manifests.get("Cargo.toml");
    let workspace = root.and_then(|m| m.get("workspace"));
    let member_patterns = tstrings(workspace.and_then(|w| w.get("members")));
    let excluded_patterns = tstrings(workspace.and_then(|w| w.get("exclude")));
    let inherited = workspace.and_then(|w| w.get("package"));
    let mut catalog = Catalog::default();
    for (manifest, value) in manifests {
        if engine.external.is_some() && manifest != "Cargo.toml" {
            continue;
        }
        let Some(package) = value.get("package") else {
            continue;
        };
        let name = tstr(package, "name");
        if name.is_empty() {
            engine
                .graph
                .coverage
                .errors
                .push(format!("cargo-package: {manifest} has no package name"));
            continue;
        }
        let version = match package.get("version") {
            Some(Toml::String(value)) => value.clone(),
            Some(Toml::Table(value))
                if value.get("workspace").and_then(Toml::as_bool) == Some(true) =>
            {
                inherited
                    .and_then(|p| p.get("version"))
                    .and_then(Toml::as_str)
                    .unwrap_or("")
                    .into()
            }
            _ => String::new(),
        };
        let dir = directory(manifest);
        let member = manifest == "Cargo.toml"
            || (member_patterns.iter().any(|p| glob_matches(p, dir))
                && !excluded_patterns.iter().any(|p| glob_matches(p, dir)));
        let source = format!(
            "path+file://{}",
            if dir.is_empty() {
                engine.input.root.trim_end_matches('/').to_owned()
            } else {
                absolute_path(&engine.input.root, dir)
            }
        );
        let identity = engine.external.clone().unwrap_or_else(|| PackageIdentity {
            id: stable_id("declared-package", &format!("{name}\0{version}\0{source}")),
            name: name.into(),
            version,
            source,
            checksum: None,
            manifest_path: absolute_path(&engine.input.root, manifest),
            workspace: member,
            resolved: false,
            features: vec![],
        });
        let targets = manifest_targets(engine, manifest, value, name);
        catalog.packages.push(Package {
            identity,
            manifest: Some(manifest.clone()),
            external: engine.external.is_some(),
            targets,
        });
    }
    if catalog.packages.is_empty() {
        let identity = engine.external.clone().unwrap_or_else(|| PackageIdentity {
            id: stable_id("source-package", &engine.input.root),
            name: engine.graph.project.name.clone(),
            source: format!("path+file://{}", engine.input.root.trim_end_matches('/')),
            manifest_path: absolute_path(&engine.input.root, "Cargo.toml"),
            workspace: true,
            ..Default::default()
        });
        let empty = Toml::Table(Default::default());
        let targets = manifest_targets(engine, "Cargo.toml", &empty, &identity.name);
        engine
            .limitation("no-package-manifest: source grouped under an unresolved project package");
        catalog.packages.push(Package {
            identity,
            manifest: engine
                .files
                .contains_key("Cargo.toml")
                .then(|| "Cargo.toml".into()),
            external: engine.external.is_some(),
            targets,
        });
    }
    let mut local_lock_ids = BTreeMap::new();
    if engine.external.is_none() {
        for identity in locks {
            // 仅在同一工作区锁文件范围内，用唯一成员记录关联本地包；不能全局按包名合并来源。
            let local = lockfiles.iter().find_map(|(path, _)| {
                let dir = directory(path);
                if identity.source != format!("lock-path-unresolved:{dir}:{}", identity.name) {
                    return None;
                }
                let root_manifest = if dir.is_empty() {
                    "Cargo.toml".into()
                } else {
                    format!("{dir}/Cargo.toml")
                };
                let matches: Vec<_> = catalog
                    .packages
                    .iter()
                    .filter(|p| {
                        p.identity.name == identity.name
                            && p.identity.version == identity.version
                            && (p.manifest.as_deref() == Some(&root_manifest)
                                || (dir.is_empty() && p.identity.workspace && p.manifest.is_some()))
                    })
                    .collect();
                (matches.len() == 1).then(|| matches[0].identity.id.clone())
            });
            if let Some(local) = local {
                local_lock_ids.insert(identity.id, local);
                continue;
            }
            if !catalog
                .packages
                .iter()
                .any(|p| p.identity.id == identity.id)
            {
                catalog.packages.push(Package {
                    identity,
                    manifest: None,
                    external: true,
                    targets: vec![],
                });
            }
        }
    }
    let local: Vec<_> = catalog
        .packages
        .iter()
        .filter(|p| p.manifest.is_some())
        .cloned()
        .collect();
    for package in local {
        let manifest = package.manifest.as_deref().unwrap_or("Cargo.toml");
        let Some(value) = manifests.get(manifest) else {
            continue;
        };
        let mut sections = Vec::new();
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(table) = value.get(key).and_then(Toml::as_table) {
                sections.push((key, "", table));
            }
        }
        if let Some(targets) = value.get("target").and_then(Toml::as_table) {
            for (target, details) in targets {
                for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(table) = details.get(key).and_then(Toml::as_table) {
                        sections.push((key, target.as_str(), table));
                    }
                }
            }
        }
        for (kind_key, target, table) in sections {
            let kind = match kind_key {
                "dev-dependencies" => "dev",
                "build-dependencies" => "build",
                _ => "normal",
            };
            for (alias, raw) in table {
                let mut spec = raw.clone();
                let mut base = directory(manifest);
                if raw.get("workspace").and_then(Toml::as_bool) == Some(true) {
                    if let Some(shared) = workspace
                        .and_then(|w| w.get("dependencies"))
                        .and_then(|d| d.get(alias))
                    {
                        spec = match shared {
                            Toml::String(version) => Toml::Table(toml::Table::from_iter([(
                                "version".into(),
                                Toml::String(version.clone()),
                            )])),
                            value => value.clone(),
                        };
                        base = "";
                        if let (Some(shared), Some(local)) = (spec.as_table_mut(), raw.as_table()) {
                            for (key, value) in local {
                                if key == "features" {
                                    let mut features = tstrings(shared.get("features"));
                                    features.extend(tstrings(Some(value)));
                                    features.sort();
                                    features.dedup();
                                    shared.insert(
                                        key.clone(),
                                        Toml::Array(
                                            features.into_iter().map(Toml::String).collect(),
                                        ),
                                    );
                                } else if key != "workspace" {
                                    shared.insert(key.clone(), value.clone());
                                }
                            }
                        }
                    } else {
                        engine.graph.coverage.errors.push(format!(
                            "workspace-dependency: {manifest}: unresolved inherited {alias}"
                        ));
                    }
                }
                let name = spec.get("package").and_then(Toml::as_str).unwrap_or(alias);
                let requirement = spec.as_str().unwrap_or_else(|| tstr(&spec, "version"));
                let features = tstrings(spec.get("features"));
                let optional = spec
                    .get("optional")
                    .and_then(Toml::as_bool)
                    .unwrap_or(false);
                let defaults = spec
                    .get("default-features")
                    .and_then(Toml::as_bool)
                    .unwrap_or(true);
                let dep_path = spec.get("path").and_then(Toml::as_str);
                let normalized_path = dep_path.and_then(|path| join_relative(base, path));
                let source = if let Some(path) = dep_path {
                    normalized_path
                        .as_ref()
                        .map(|p| format!("path+file://{}", absolute_path(&engine.input.root, p)))
                        .unwrap_or_else(|| format!("declared-path:{base}/{path}"))
                } else if let Some(git) = spec.get("git").and_then(Toml::as_str) {
                    format!(
                        "declared-git:{git};rev={};tag={};branch={}",
                        tstr(&spec, "rev"),
                        tstr(&spec, "tag"),
                        tstr(&spec, "branch")
                    )
                } else {
                    format!(
                        "declared-registry:{}",
                        spec.get("registry")
                            .and_then(Toml::as_str)
                            .unwrap_or("default")
                    )
                };
                let local_target = normalized_path.as_ref().and_then(|path| {
                    catalog
                        .packages
                        .iter()
                        .find(|p| {
                            p.manifest.as_deref()
                                == Some(
                                    if path.is_empty() {
                                        "Cargo.toml".to_owned()
                                    } else {
                                        format!("{path}/Cargo.toml")
                                    }
                                    .as_str(),
                                )
                        })
                        .map(|p| p.identity.id.clone())
                });
                let to = local_target.unwrap_or_else(|| {
                    let identity = declared_identity(
                        &package.identity.id,
                        name,
                        requirement,
                        &source,
                        &features,
                    );
                    let id = identity.id.clone();
                    if !catalog.packages.iter().any(|p| p.identity.id == id) {
                        catalog.packages.push(Package {
                            identity,
                            manifest: None,
                            external: true,
                            targets: vec![],
                        });
                    }
                    id
                });
                let mut conditions = vec![
                    format!("dependency-kind={kind}"),
                    format!("optional={optional}"),
                    format!("default-features={defaults}"),
                ];
                if !target.is_empty() {
                    conditions.push(format!("target={target}"));
                }
                conditions.extend(
                    features
                        .iter()
                        .map(|feature| format!("requested-feature={feature}")),
                );
                catalog.dependencies.push(Dependency {
                    from: package.identity.id.clone(), to, alias: alias.clone(),
                    kind: "declares-dependency".into(), confidence: "candidate".into(),
                    manifest: Some(manifest.into()), conditions,
                    evidence: format!("Cargo manifest declaration only: name={name}; alias={alias}; requirement={requirement}; source={source}; kind={kind}; target={target}; optional={optional}; default-features={defaults}; features={}",
                        features.join(",")),
                });
            }
        }
    }
    if engine.external.is_none() {
        append_lock_dependencies(engine, lockfiles, &local_lock_ids, &mut catalog);
        associate_declared_lock_targets(&mut catalog);
    }
    if let Some(package) = catalog
        .packages
        .iter()
        .find(|p| p.manifest.as_deref() == Some("Cargo.toml"))
    {
        engine.graph.project.name = package.identity.name.clone();
    }
    catalog
}

/// 锁文件的依赖列表提供包到包的记录，不能据此声称当前 feature/target 已被求值。
fn append_lock_dependencies(
    engine: &mut Engine<'_>,
    locks: &[(String, Toml)],
    local_ids: &BTreeMap<String, String>,
    catalog: &mut Catalog,
) {
    let demand_owners = (engine.cargo_graph == CargoGraphMode::Demand)
        .then(|| input_package_owners(engine, catalog));
    for (path, lock) in locks {
        let records = lock
            .get("package")
            .and_then(Toml::as_array)
            .cloned()
            .unwrap_or_default();
        let identities = lock_identities(engine, &[(path.clone(), lock.clone())]);
        for record in &records {
            let name = tstr(record, "name");
            let version = tstr(record, "version");
            let source = record
                .get("source")
                .and_then(Toml::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("lock-path-unresolved:{}:{name}", directory(path)));
            let old_id = stable_id("lock-package", &format!("{name}\0{version}\0{source}"));
            let from = local_ids.get(&old_id).unwrap_or(&old_id);
            if !catalog.packages.iter().any(|p| &p.identity.id == from)
                || demand_owners
                    .as_ref()
                    .is_some_and(|owners| !owners.contains(from))
            {
                continue;
            }
            for raw in tstrings(record.get("dependencies")) {
                let (head, source) = match raw.split_once(" (") {
                    Some((head, source)) => (head, source.strip_suffix(')')),
                    None => (raw.as_str(), None),
                };
                let fields: Vec<_> = head.split_whitespace().collect();
                if fields.is_empty() || fields.len() > 2 {
                    continue;
                }
                let candidates: Vec<_> = identities
                    .iter()
                    .filter(|identity| {
                        identity.name == fields[0]
                            && fields
                                .get(1)
                                .is_none_or(|version| identity.version == *version)
                            && source.is_none_or(|source| identity.source == source)
                    })
                    .collect();
                if candidates.len() != 1 {
                    engine.limitation(format!(
                        "lock-dependency-unresolved: {path}: {name}@{version} -> {raw}: {} matching identities; no source was guessed",
                        candidates.len()));
                    continue;
                }
                let identity = candidates[0];
                let to = local_ids.get(&identity.id).unwrap_or(&identity.id);
                if from == to || !catalog.packages.iter().any(|p| &p.identity.id == to) {
                    continue;
                }
                catalog.dependencies.push(Dependency {
                    from: from.clone(), to: to.clone(), alias: identity.name.clone(),
                    kind: "locks-dependency".into(), confidence: "candidate".into(),
                    conditions: vec!["resolution=lockfile".into(), "activation=unknown".into()],
                    manifest: Some(path.clone()),
                    evidence: format!("Cargo.lock recorded dependency: {path}: {name}@{version} -> {raw}; package source={}; current target/features are not resolved", identity.source),
                });
            }
        }
    }
}

/// 声明只关联其自身锁记录中的唯一兼容条目；同名多来源/多版本不能被全局猜中。
fn associate_declared_lock_targets(catalog: &mut Catalog) {
    let replacements: Vec<_> = catalog
        .dependencies
        .iter()
        .enumerate()
        .filter(|(_, dependency)| dependency.kind == "declares-dependency")
        .filter_map(|(index, declaration)| {
            let spec = &catalog
                .packages
                .iter()
                .find(|p| p.identity.id == declaration.to)?
                .identity;
            if !spec.id.starts_with("dependency-spec-") {
                return None;
            }
            let mut candidates: Vec<_> = catalog
                .dependencies
                .iter()
                .filter(|locked| {
                    locked.kind == "locks-dependency" && locked.from == declaration.from
                })
                .filter_map(|locked| catalog.packages.iter().find(|p| p.identity.id == locked.to))
                .filter(|package| {
                    let identity = &package.identity;
                    identity.name == spec.name
                        && conservative_version_match(&spec.version, &identity.version)
                        && compatible_declared_source(&spec.source, &identity.source)
                })
                .map(|package| package.identity.id.clone())
                .collect();
            candidates.sort();
            candidates.dedup();
            (candidates.len() == 1).then(|| (index, candidates.remove(0)))
        })
        .collect();
    for (index, to) in replacements {
        let declaration = &mut catalog.dependencies[index];
        declaration.to = to;
        declaration
            .conditions
            .push("declaration-match=unique-owner-lock-entry".into());
        declaration.conditions.push("activation=unknown".into());
        declaration.evidence.push_str("; target matches a unique compatible entry in this package's Cargo.lock dependencies, not active metadata resolution");
    }
    let used: BTreeSet<_> = catalog
        .dependencies
        .iter()
        .flat_map(|edge| [&edge.from, &edge.to])
        .cloned()
        .collect();
    catalog.packages.retain(|package| {
        !package.identity.id.starts_with("dependency-spec-") || used.contains(&package.identity.id)
    });
}

/// 来源约束不明就保留声明节点；不能把变更了 branch/tag/rev 的新声明绑定到旧锁包。
fn compatible_declared_source(declared: &str, locked: &str) -> bool {
    if declared == "declared-registry:default" {
        return locked.starts_with("registry+") || locked.starts_with("sparse+");
    }
    // 自定义 registry 名称到索引 URL 的映射在当前输入中不可见。
    if declared.starts_with("declared-registry:") {
        return false;
    }
    let Some(declared) = declared.strip_prefix("declared-git:") else {
        return false;
    };
    let Some(locked) = locked.strip_prefix("git+") else {
        return false;
    };
    let mut fields = declared.split(';');
    let url = fields.next().unwrap_or("");
    let declared_selectors: BTreeMap<_, _> = fields
        .filter_map(|field| field.split_once('='))
        .filter(|(_, value)| !value.is_empty())
        .collect();
    let locked = locked.split('#').next().unwrap_or("");
    let (locked_url, query) = locked.split_once('?').unwrap_or((locked, ""));
    let locked_selectors: BTreeMap<_, _> = query
        .split('&')
        .filter_map(|field| field.split_once('='))
        .collect();
    // 不自行解码或归一化 Git ref；编码/格式不能精确匹配时宁可保留未解析声明。
    url == locked_url && declared_selectors == locked_selectors
}

// 仅接受明确数值前缀的保守子集；复杂比较、预发布范围或其它写法保留声明节点，不实现第二套 semver 求解器。
fn conservative_version_match(requirement: &str, version: &str) -> bool {
    let requirement = requirement.trim();
    if requirement == "*" {
        return !version.contains('-');
    }
    let exact = requirement.starts_with('=');
    let requirement = requirement.trim_start_matches(['^', '~', '=']).trim();
    if requirement == version {
        return true;
    }
    if exact || requirement.is_empty() || version.contains('-') {
        return false;
    }
    let wanted: Vec<_> = requirement.split('.').collect();
    let actual: Vec<_> = version.split('.').collect();
    wanted.len() <= 3
        && wanted
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        && actual.len() == 3
        && actual.iter().zip(&wanted).all(|(a, b)| a == b)
}

fn declared_identity(
    owner: &str,
    name: &str,
    version: &str,
    source: &str,
    features: &[String],
) -> PackageIdentity {
    PackageIdentity {
        id: stable_id(
            "dependency-spec",
            &format!("{owner}\0{name}\0{version}\0{source}"),
        ),
        name: name.into(),
        version: version.into(),
        source: source.into(),
        features: features.to_vec(),
        ..Default::default()
    }
}

fn manifest_targets(engine: &Engine<'_>, manifest: &str, value: &Toml, name: &str) -> Vec<Target> {
    let dir = directory(manifest);
    let files = &engine.files;
    let mut targets = BTreeMap::<(String, String), Target>::new();
    let mut add = |name: String, kind: &str, path: &str, features: Vec<String>| {
        if let Some(path) = join_relative(dir, path) {
            targets.insert(
                (kind.into(), path.clone()),
                Target {
                    name,
                    kind: kind.into(),
                    path,
                    conditions: features
                        .into_iter()
                        .map(|f| format!("required-feature={f}"))
                        .collect(),
                },
            );
        }
    };
    if let Some(lib) = value.get("lib") {
        let kind = if lib.get("proc-macro").and_then(Toml::as_bool) == Some(true) {
            "proc-macro"
        } else {
            "lib"
        };
        add(
            lib.get("name")
                .and_then(Toml::as_str)
                .unwrap_or(name)
                .replace('-', "_"),
            kind,
            lib.get("path")
                .and_then(Toml::as_str)
                .unwrap_or("src/lib.rs"),
            tstrings(lib.get("required-features")),
        );
    } else if join_relative(dir, "src/lib.rs").is_some_and(|p| files.contains_key(&p)) {
        add(name.replace('-', "_"), "lib", "src/lib.rs", vec![]);
    }
    let package = value.get("package");
    for (kind, switch, folder) in [
        ("bin", "autobins", "src/bin"),
        ("example", "autoexamples", "examples"),
        ("test", "autotests", "tests"),
        ("bench", "autobenches", "benches"),
    ] {
        if package.and_then(|p| p.get(switch)).and_then(Toml::as_bool) != Some(false) {
            if kind == "bin"
                && join_relative(dir, "src/main.rs").is_some_and(|p| files.contains_key(&p))
            {
                add(name.into(), kind, "src/main.rs", vec![]);
            }
            let prefix = join_relative(dir, folder).unwrap_or_default() + "/";
            for path in files
                .keys()
                .filter(|p| p.starts_with(&prefix) && p.ends_with(".rs"))
            {
                let rest = &path[prefix.len()..];
                let auto_name = if !rest.contains('/') {
                    Some(rest.trim_end_matches(".rs"))
                } else {
                    rest.strip_suffix("/main.rs").filter(|p| !p.contains('/'))
                };
                if let Some(auto_name) = auto_name {
                    add(auto_name.into(), kind, &format!("{folder}/{rest}"), vec![]);
                }
            }
        }
        for target in value
            .get(kind)
            .and_then(Toml::as_array)
            .into_iter()
            .flatten()
        {
            let target_name = target.get("name").and_then(Toml::as_str).unwrap_or(name);
            let fallback = if kind == "bin" && target_name == name {
                "src/main.rs".into()
            } else {
                format!("{folder}/{target_name}.rs")
            };
            add(
                target_name.into(),
                kind,
                target
                    .get("path")
                    .and_then(Toml::as_str)
                    .unwrap_or(&fallback),
                tstrings(target.get("required-features")),
            );
        }
    }
    let build = package.and_then(|p| p.get("build"));
    if build.and_then(Toml::as_bool) != Some(false) {
        let path = build.and_then(Toml::as_str).unwrap_or("build.rs");
        if build.and_then(Toml::as_str).is_some()
            || join_relative(dir, path).is_some_and(|p| files.contains_key(&p))
        {
            add("build-script".into(), "custom-build", path, vec![]);
        }
    }
    targets.into_values().collect()
}

fn jstr<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or("")
}
fn jstrings(value: Option<&Json>) -> Vec<String> {
    value
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect()
}
fn tstr<'a>(value: &'a Toml, key: &str) -> &'a str {
    value.get(key).and_then(Toml::as_str).unwrap_or("")
}
fn tstrings(value: Option<&Toml>) -> Vec<String> {
    value
        .and_then(Toml::as_array)
        .into_iter()
        .flatten()
        .filter_map(Toml::as_str)
        .map(str::to_owned)
        .collect()
}
