//! 原文证据图只复用来源身份和预算准入，不调用语言解析器或依赖遍历。
use super::*;

pub(super) fn build(mut engine: Engine<'_>, catalog: cargo::Catalog) -> Result<Graph, String> {
    engine.add_node(GraphNode {
        id: stable_id("project-node", &engine.graph.project.id),
        name: engine.workspace_name.clone(),
        qualified_name: engine.workspace_name.clone(),
        kind: "project".into(),
        summary: "有限代表源码的原文证据；未进行符号与调用关系分析".into(),
        ..Default::default()
    });
    let web_catalog = engine
        .files
        .keys()
        .any(|path| is_web_path(path))
        .then(|| script::Catalog::build(&mut engine));
    let java_catalog = engine
        .files
        .keys()
        .any(|path| crate::language::is_jvm_path(path))
        .then(|| java::Catalog::build(&mut engine));
    let mut polyglot_catalogs = BTreeMap::new();
    for language in [
        "python", "go", "php", "csharp", "native", "dart", "swift", "elixir", "haskell", "scala",
        "ruby", "odin", "zig",
    ] {
        let present = engine.files.keys().any(|path| {
            if language == "native" {
                crate::language::is_native_path(path) || crate::language::is_objc_path(path)
            } else {
                crate::language::language_id(path) == Some(language)
            }
        });
        if present {
            polyglot_catalogs.insert(language, polyglot::Catalog::build(&mut engine, language));
        }
    }
    let paths: Vec<_> = engine
        .files
        .keys()
        .filter(|path| is_source_path(path))
        .cloned()
        .collect();
    for path in paths {
        let file = engine.files[&path].clone();
        let package = if path.ends_with(".rs") {
            let record = rust_owner(&engine, &catalog, &path);
            engine.add_package(&record);
            if !engine
                .graph
                .packages
                .iter()
                .any(|package| package.id == record.identity.id)
            {
                engine.graph.packages.push(record.identity.clone());
            }
            record.identity
        } else if crate::language::is_markdown(&path) {
            markdown::package(&mut engine)
        } else if crate::language::is_jvm_path(&path) {
            let catalog = java_catalog.as_ref().expect("Java source catalog");
            let package = catalog.owner(&path).clone();
            catalog.add_package(&mut engine, &package);
            package
        } else if crate::language::is_polyglot_path(&path) {
            let language =
                if crate::language::is_native_path(&path) || crate::language::is_objc_path(&path) {
                    "native"
                } else {
                    crate::language::language_id(&path).expect("source language")
                };
            let catalog = &polyglot_catalogs[language];
            let package = catalog.owner(&path).clone();
            catalog.add_package(&mut engine, &package);
            package
        } else {
            let catalog = web_catalog.as_ref().expect("web source catalog");
            let package = catalog.owner(&path).clone();
            catalog.add_package(&mut engine, &package);
            package
        };
        if !engine.node_ids.contains(&package_node_id(&package.id)) {
            continue;
        }
        let source = engine.anchor(&file, &package, &path, "file", 0..file.text.len());
        engine.add_node(GraphNode {
            id: stable_id("source-evidence-file", &format!("{}\0{path}", package.id)),
            name: path.rsplit('/').next().unwrap_or(&path).into(),
            qualified_name: path,
            kind: "file".into(),
            parent_id: Some(package_node_id(&package.id)),
            package_id: package.id,
            source: Some(source),
            source_evidence_only: true,
            summary: "源码取样证据；未进行符号和调用关系分析".into(),
            ..Default::default()
        });
    }
    if !engine.graph.nodes.iter().any(|node| node.kind == "file") {
        return Err(budget_failure(
            "source-evidence-empty: no representative source fits the current graph budget".into(),
            &engine.graph.coverage,
        ));
    }
    engine.graph.coverage.files_analyzed = 0;
    engine.graph.coverage.truncated = true;
    engine.graph.coverage.limitations.retain(|text| {
        !text.starts_with("syntax-only:")
            && !text.starts_with("cfg-selection:")
            && !text.starts_with("on-demand-dependencies:")
    });
    engine.limitation("source-evidence-only: representative source excerpts and supplied manifest identity only; no AST, symbol, import, call or dependency-closure analysis was performed");
    if engine.excerpt_limited.get() {
        engine.limitation("preview-text-limit: representative file excerpts are UTF-8-safe and at most 2048 bytes; whole-file hashes and original source ranges are retained");
    }
    bound_graph(&mut engine.graph, &BTreeSet::new(), &BTreeSet::new(), None)?;
    engine
        .graph
        .packages
        .retain(|package| engine.node_ids.contains(&package_node_id(&package.id)));
    engine.graph.packages.sort_by(|a, b| a.id.cmp(&b.id));
    engine.graph.packages.dedup_by(|a, b| a.id == b.id);
    engine.graph.nodes.sort_by(|a, b| a.id.cmp(&b.id));
    engine.graph.edges.sort_by(|a, b| a.id.cmp(&b.id));
    engine.graph.coverage.limitations.sort();
    engine.graph.coverage.limitations.dedup();
    engine.graph.coverage.errors.sort();
    engine.graph.coverage.errors.dedup();
    Ok(engine.graph)
}

fn rust_owner(engine: &Engine<'_>, catalog: &cargo::Catalog, path: &str) -> cargo::Package {
    let explicit: Vec<_> = catalog
        .packages
        .iter()
        .filter(|package| {
            !package.external && package.targets.iter().any(|target| target.path == path)
        })
        .collect();
    if let [package] = explicit.as_slice() {
        return (*package).clone();
    }
    if let Some(package) = catalog
        .packages
        .iter()
        .filter(|package| !package.external)
        .filter(|package| {
            package.manifest.as_ref().is_some_and(|manifest| {
                let dir = source::directory(manifest);
                dir.is_empty() || path.starts_with(&format!("{dir}/"))
            })
        })
        .max_by_key(|package| package.manifest.as_ref().map_or(0, String::len))
    {
        return package.clone();
    }
    // 缺少唯一清单归属时只声明未解析的项目来源，不猜包版本或语义模块。
    cargo::Package {
        identity: PackageIdentity {
            id: stable_id("source-package", &engine.input.root),
            name: engine.graph.project.name.clone(),
            source: format!("path+file://{}", engine.input.root.trim_end_matches('/')),
            workspace: true,
            ..Default::default()
        },
        manifest: None,
        external: false,
        targets: Vec::new(),
    }
}
