use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_directory, analyze_external, analyze_file},
    model::{
        AnalysisConfig, Graph, GraphNode, InputFile, PackageIdentity, ProjectInput, content_hash,
    },
};
use serde_json::json;
use std::collections::BTreeSet;

fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/project/demo".into(),
        project_id: "project-1".into(),
        files,
        // 旧压力夹具保留原预算，避免提高默认值后不再覆盖截断路径。
        config: AnalysisConfig {
            max_files: 800,
            max_file_bytes: 512 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
            max_nodes: 6000,
            max_edges: 96000,
            max_node_bytes: 5 * 1024 * 1024 / 2,
            max_edge_bytes: 1024 * 1024,
            max_graph_bytes: 4 * 1024 * 1024,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn manifest() -> InputFile {
    file(
        "Cargo.toml",
        "[package]\nname=\"demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )
}
fn node<'a>(graph: &'a Graph, name: &str, kind: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|node| node.name == name && node.kind == kind)
        .unwrap_or_else(|| panic!("missing {kind} {name}"))
}
fn edge_names(graph: &Graph, kind: &str) -> Vec<(String, String)> {
    graph
        .edges
        .iter()
        .filter(|edge| edge.kind == kind)
        .map(|edge| {
            let from = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.from)
                .unwrap()
                .name
                .clone();
            let to = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.to)
                .unwrap()
                .name
                .clone();
            (from, to)
        })
        .collect()
}
fn byte_at_utf16(text: &str, line: u32, character: u32) -> usize {
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n').nth(line as usize - 1).unwrap().0 + 1
    };
    let mut units = 0;
    for (offset, ch) in text[start..].char_indices() {
        if units == character {
            return start + offset;
        }
        units += ch.len_utf16() as u32;
    }
    assert_eq!(units, character);
    text.len()
}
fn assert_anchor_exact(graph: &Graph, path: &str, text: &str) {
    for anchor in graph
        .nodes
        .iter()
        .filter_map(|node| node.source.as_ref())
        .chain(graph.edges.iter().filter_map(|edge| edge.source.as_ref()))
        .filter(|anchor| anchor.path == path)
    {
        let start = byte_at_utf16(text, anchor.range.start.line, anchor.range.start.character);
        let end = byte_at_utf16(text, anchor.range.end.line, anchor.range.end.character);
        assert_eq!(
            anchor.excerpt,
            text[start..end],
            "{} {}",
            anchor.kind,
            anchor.symbol
        );
        assert_eq!(anchor.content_hash, content_hash(text));
        assert_eq!(anchor.snapshot_id, graph.snapshot_id);
    }
}

#[test]
fn discovers_workspace_targets_modules_generics_and_declared_cross_crate_calls() {
    let graph = analyze(&input(vec![
        file("Cargo.toml", "[workspace]\nmembers=[\"crates/*\"]\n[workspace.package]\nversion=\"2.3.4\"\n[workspace.dependencies]\nutil={path=\"crates/util\",features=[\"base\"]}\n"),
        file("crates/app/Cargo.toml", "[package]\nname=\"app\"\nversion.workspace=true\n[dependencies]\nutil={workspace=true,features=[\"extra\"]}\n"),
        file("crates/util/Cargo.toml", "[package]\nname=\"util\"\nversion=\"1.0.0\"\n"),
        file("crates/app/src/lib.rs", "pub mod nested;\npub trait Read<T> { fn read(&self, value: T); }\npub struct Boxed<T>(T);\nimpl<T> Read<T> for Boxed<T> { fn read(&self, value: T) { util::helper(); } }\npub fn run(){ nested::work(); }\n"),
        file("crates/app/src/nested.rs", "/// 完成内部工作\npub fn work() {}\n"),
        file("crates/util/src/lib.rs", "pub fn helper() {}\n"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert!(
        graph
            .packages
            .iter()
            .any(|p| p.name == "app" && p.version == "2.3.4" && p.workspace)
    );
    assert!(
        graph
            .packages
            .iter()
            .any(|p| p.name == "util" && p.workspace)
    );
    assert_eq!(
        node(&graph, "work", "function").documentation,
        "完成内部工作"
    );
    assert!(node(&graph, "Boxed", "struct").signature.contains("T"));
    assert!(edge_names(&graph, "calls").contains(&("run".into(), "work".into())));
    assert!(edge_names(&graph, "calls").contains(&("read".into(), "helper".into())));
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == "implements")
            .count(),
        1
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == "calls" || e.kind == "implements")
            .all(|e| e.confidence == "candidate")
    );
    let dependency = graph
        .edges
        .iter()
        .find(|e| e.kind == "declares-dependency")
        .unwrap();
    assert!(
        dependency
            .conditions
            .contains(&"requested-feature=base".into())
    );
    assert!(
        dependency
            .conditions
            .contains(&"requested-feature=extra".into())
    );
    assert!(!graph.edges.iter().any(|e| e.kind == "resolves-dependency"));
}

#[test]
fn metadata_preserves_ids_sources_dependency_kinds_targets_and_features() {
    let app_id = "path+file:///project/demo#demo@0.1.0";
    let registry_id = "registry+https://example.invalid/index#shared@1.0.0";
    let git_id = "git+https://example.invalid/shared?rev=abc#shared@1.0.0";
    let metadata = json!({
        "workspace_members":[app_id],
        "packages":[
            {"id":app_id,"name":"demo","version":"0.1.0","source":null,
             "manifest_path":"/project/demo/Cargo.toml",
             "targets":[{"name":"demo","kind":["lib"],"src_path":"/project/demo/src/lib.rs","required-features":["read"]}],
             "dependencies":[
                {"name":"shared","rename":"reg","req":"^1","kind":null,"source":"registry+https://example.invalid/index","features":["serde"],"optional":false,"uses_default_features":false,"target":null},
                {"name":"shared","rename":"git_dep","req":"*","kind":"build","source":"git+https://example.invalid/shared?rev=abc","features":[],"target":"cfg(unix)","optional":false,"uses_default_features":true}
             ]},
            {"id":registry_id,"name":"shared","version":"1.0.0","source":"registry+https://example.invalid/index",
             "manifest_path":"/cache/registry/shared-1.0.0/Cargo.toml","targets":[],"dependencies":[]},
            {"id":git_id,"name":"shared","version":"1.0.0","source":"git+https://example.invalid/shared?rev=abc",
             "manifest_path":"/cache/git/shared/Cargo.toml","targets":[],"dependencies":[]}
        ],
        "resolve":{"nodes":[
            {"id":app_id,"features":["read"],"deps":[
                {"name":"reg","pkg":registry_id,"dep_kinds":[{"kind":null,"target":null},{"kind":"dev","target":null}]},
                {"name":"git_dep","pkg":git_id,"dep_kinds":[{"kind":"build","target":"cfg(unix)"}]}
            ]},
            {"id":registry_id,"features":["serde"],"deps":[]},
            {"id":git_id,"features":[],"deps":[]}
        ]}
    });
    let mut input = input(vec![
        manifest(),
        file("src/lib.rs", "pub fn read() {}"),
        file(
            "Cargo.lock",
            "[[package]]\nname=\"shared\"\nversion=\"1.0.0\"\nsource=\"registry+https://example.invalid/index\"\nchecksum=\"checksum-registry\"\n",
        ),
    ]);
    input.cargo_metadata = Some(metadata.to_string());
    let graph = analyze(&input).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let same_name: Vec<_> = graph
        .packages
        .iter()
        .filter(|p| p.name == "shared")
        .collect();
    assert_eq!(same_name.len(), 2);
    assert_ne!(same_name[0].source, same_name[1].source);
    assert!(same_name.iter().all(|p| p.resolved));
    let registry = same_name.iter().find(|p| p.id == registry_id).unwrap();
    assert_eq!(registry.checksum.as_deref(), Some("checksum-registry"));
    assert_eq!(registry.features, vec!["serde"]);
    let edges: Vec<_> = graph
        .edges
        .iter()
        .filter(|e| e.kind == "resolves-dependency")
        .collect();
    assert_eq!(edges.len(), 3);
    assert!(edges.iter().all(|e| e.confidence == "confirmed"));
    assert!(
        edges
            .iter()
            .any(|e| e.conditions.contains(&"dependency-kind=dev".into()))
    );
    assert!(
        edges
            .iter()
            .any(|e| e.conditions.contains(&"dependency-kind=build".into())
                && e.conditions.contains(&"target=cfg(unix)".into()))
    );
    assert!(
        graph
            .nodes
            .iter()
            .any(|n| n.kind == "target" && n.conditions.contains(&"required-feature=read".into()))
    );
}

#[test]
fn unicode_bom_shebang_and_crlf_anchors_round_trip_exactly() {
    let text = "\u{feff}#!/usr/bin/env rust-script\r\nconst 文字: &str = \"😀\"; pub fn 好() { let _ = \"🧭\"; called(); }\r\nfn called() {}\r\n";
    let mut source = file("src/main.rs", text);
    source.unsaved = true;
    let graph = analyze(&input(vec![manifest(), source])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_anchor_exact(&graph, "src/main.rs", text);
    let function = node(&graph, "好", "function");
    let anchor = function.source.as_ref().unwrap();
    assert!(anchor.unsaved);
    assert_eq!(anchor.range.start.line, 1);
    let before = text
        .split('\n')
        .nth(1)
        .unwrap()
        .split("pub fn 好")
        .next()
        .unwrap();
    assert_eq!(
        anchor.range.start.character as usize,
        before.encode_utf16().count()
    );
    let call = graph.edges.iter().find(|e| e.kind == "calls").unwrap();
    assert_eq!(call.source.as_ref().unwrap().excerpt, "called()");
    assert!(!anchor.analysis_config.contains("/project"));
}

#[test]
fn cfg_macros_and_ambiguous_names_do_not_become_confirmed_dispatch() {
    let text = r#"
#[cfg(feature="a")] fn choose() {}
#[cfg(not(feature="a"))] fn choose() {}
macro_rules! inert { ($tokens:tt) => {} }
pub fn caller() {
    stringify!(choose());
    choose();
}
struct Type;
impl Type { fn ping(&self) {} fn run(&self) { self.ping(); } }
"#;
    let graph = analyze(&input(vec![manifest(), file("src/lib.rs", text)])).unwrap();
    let calls: Vec<_> = graph.edges.iter().filter(|e| e.kind == "calls").collect();
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|e| e.confidence == "candidate"));
    assert_eq!(
        calls
            .iter()
            .filter(|e| e.evidence.contains("ambiguous=true"))
            .count(),
        2
    );
    assert!(
        graph
            .nodes
            .iter()
            .filter(|n| n.name == "choose")
            .all(|n| !n.conditions.is_empty())
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("macro-not-expanded:"))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("cfg-not-evaluated:"))
    );
    assert_eq!(node(&graph, "inert", "macro").kind, "macro");
}

#[test]
fn local_bindings_dynamic_receivers_and_generic_dispatch_remain_unknown() {
    let graph = analyze(&input(vec![
        manifest(),
        file(
            "src/lib.rs",
            r#"
fn work() {}
struct A;
impl A { fn work(&self) {} }
fn parameter(work: fn()) { work(); }
fn local() { let work = || {}; work(); }
fn dynamic(value: &A) { value.work(); }
fn generic<T: Fn()>(value: T) { value(); }
fn real() { crate::work(); }
"#,
        ),
    ]))
    .unwrap();
    assert_eq!(
        edge_names(&graph, "calls"),
        vec![("real".into(), "work".into())]
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("shadowed-call-unresolved:"))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("method-receiver-unresolved:"))
    );
}

#[test]
fn nested_functions_and_aliases_are_candidates_in_their_lexical_scope() {
    let graph = analyze(&input(vec![
        manifest(),
        file(
            "src/lib.rs",
            r#"
mod helpers { pub fn original() {} }
use helpers::original as renamed;
fn outer() {
    fn inner() { crate::helpers::original(); }
    inner();
    renamed();
}
"#,
        ),
    ]))
    .unwrap();
    let calls = edge_names(&graph, "calls");
    assert!(calls.contains(&("outer".into(), "inner".into())));
    assert!(calls.contains(&("outer".into(), "original".into())));
    assert!(calls.contains(&("inner".into(), "original".into())));
}

#[test]
fn external_analysis_keeps_authoritative_package_and_absolute_paths() {
    let package = PackageIdentity {
        id: "registry+https://example.invalid/index#demo@9.1.0".into(),
        name: "demo".into(),
        version: "9.1.0".into(),
        source: "registry+https://example.invalid/index".into(),
        checksum: Some("actual-checksum".into()),
        manifest_path: "/cache/demo-9.1.0/Cargo.toml".into(),
        workspace: false,
        resolved: true,
        features: vec!["read".into()],
    };
    let mut input = input(vec![manifest(), file("src/lib.rs", "pub fn library() {}")]);
    input.root = "/cache/demo-9.1.0".into();
    let graph = analyze_external(&input, &package).unwrap();
    assert_eq!(graph.project.id, "project-1");
    assert!(
        graph
            .nodes
            .iter()
            .all(|n| n.external && n.kind != "project")
    );
    for anchor in graph.nodes.iter().filter_map(|n| n.source.as_ref()) {
        assert_eq!(anchor.package, package);
        assert!(anchor.path.starts_with("/cache/demo-9.1.0/"));
        assert_eq!(anchor.project_id, "project-1");
    }
    assert_eq!(graph.packages.len(), 1);
    assert_eq!(graph.packages[0], package);
}

#[test]
fn input_file_byte_and_node_limits_are_explicit_and_no_edges_dangle() {
    let mut input = input(vec![
        manifest(),
        file("src/lib.rs", "mod next; fn a(){} fn b(){}"),
        file("src/next.rs", "fn next(){}"),
        file(".atlas/snapshot.rs", "fn saved(){}"),
        file("target/out.rs", "fn generated(){}"),
        file("node_modules/package.rs", "fn dependency(){}"),
        file(".git/old.rs", "fn old(){}"),
    ]);
    input.config.max_files = 2;
    input.config.max_nodes = 4;
    let graph = analyze(&input).unwrap();
    assert_eq!(graph.coverage.files_discovered, 3);
    assert!(graph.coverage.truncated);
    assert!(graph.nodes.len() <= 4);
    assert_eq!(graph.coverage.files_analyzed, 2);
    let ids: BTreeSet<_> = graph.nodes.iter().map(|n| &n.id).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|e| ids.contains(&e.from) && ids.contains(&e.to))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("input-limit:"))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("node-limit:"))
    );
    input.config = AnalysisConfig {
        max_file_bytes: 10,
        ..Default::default()
    };
    let graph = analyze(&input).unwrap();
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|s| s.starts_with("file-size-limit:"))
    );
}

#[test]
fn syntax_errors_preserve_file_and_other_valid_structures() {
    let broken = "pub fn broken( {";
    let graph = analyze(&input(vec![
        manifest(),
        file("src/lib.rs", "mod broken; pub fn good() {}"),
        file("src/broken.rs", broken),
    ]))
    .unwrap();
    assert_eq!(node(&graph, "good", "function").name, "good");
    let file = node(&graph, "broken.rs", "file");
    assert_eq!(file.source.as_ref().unwrap().excerpt, broken);
    assert!(file.summary.contains("语法解析失败"));
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("rust-parse: src/broken.rs:"))
    );
    assert_eq!(graph.coverage.files_discovered, 3);
    assert_eq!(graph.coverage.files_analyzed, 2);
}

#[test]
fn snapshot_is_order_independent_dirty_aware_and_excludes_atlas() {
    let mut input = input(vec![
        manifest(),
        file("src/lib.rs", "pub fn a() {}"),
        file(".atlas/note.rs", "old"),
    ]);
    let first = analyze(&input).unwrap();
    input.files.reverse();
    input
        .files
        .iter_mut()
        .find(|f| f.path == ".atlas/note.rs")
        .unwrap()
        .text = "new".into();
    let reordered = analyze(&input).unwrap();
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&reordered).unwrap()
    );
    input
        .files
        .iter_mut()
        .find(|f| f.path == "src/lib.rs")
        .unwrap()
        .unsaved = true;
    let dirty = analyze(&input).unwrap();
    assert_ne!(first.snapshot_id, dirty.snapshot_id);
    input.config.features.push("new-feature".into());
    assert_ne!(dirty.snapshot_id, analyze(&input).unwrap().snapshot_id);
}

#[test]
fn rejects_conflicting_normalized_input_and_reports_outside_paths() {
    let mut input = input(vec![
        manifest(),
        file("src/lib.rs", "fn a(){}"),
        file("src/./lib.rs", "fn b(){}"),
    ]);
    assert!(analyze(&input).unwrap_err().starts_with("duplicate-input:"));
    input.files.pop();
    input.files.push(file("../outside.rs", "fn outside(){}"));
    input.files.push(file("/absolute.rs", "fn absolute(){}"));
    let graph = analyze(&input).unwrap();
    assert_eq!(
        graph
            .coverage
            .errors
            .iter()
            .filter(|e| e.starts_with("invalid-path:"))
            .count(),
        2
    );
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.name == "outside" || n.name == "absolute")
    );
}

#[test]
fn explicit_module_paths_and_missing_modules_keep_coverage_honest() {
    let graph = analyze(&input(vec![
        manifest(),
        file(
            "src/lib.rs",
            "#[path=\"custom.rs\"] mod custom;\nmod missing;\nmod nested { pub mod child; }\n",
        ),
        file("src/custom.rs", "pub fn custom_function(){}"),
        file("src/nested/child.rs", "pub fn child_function(){}"),
    ]))
    .unwrap();
    node(&graph, "custom_function", "function");
    node(&graph, "child_function", "function");
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.contains("mod missing"))
    );
    assert!(
        !graph
            .coverage
            .limitations
            .iter()
            .any(|e| e.starts_with("unlinked-files:"))
    );
}

#[test]
fn lockfile_does_not_merge_same_version_from_different_sources_or_claim_resolution() {
    let graph = analyze(&input(vec![
        manifest(),
        file("src/lib.rs", ""),
        file(
            "Cargo.lock",
            r#"
[[package]]
name="same"
version="1.0.0"
source="registry+https://one.invalid/index"
checksum="one"
[[package]]
name="same"
version="1.0.0"
source="git+https://two.invalid/repo#rev"
"#,
        ),
    ]))
    .unwrap();
    let packages: Vec<_> = graph.packages.iter().filter(|p| p.name == "same").collect();
    assert_eq!(packages.len(), 2);
    assert_ne!(packages[0].id, packages[1].id);
    assert!(packages.iter().all(|p| !p.resolved));
    assert!(!graph.edges.iter().any(|e| e.kind == "resolves-dependency"));
}

#[test]
fn full_symbol_identity_separates_modules_impls_and_cfg_definitions() {
    let graph = analyze(&input(vec![
        manifest(),
        file(
            "src/lib.rs",
            r#"
mod one { fn read(){} }
mod two { fn read(){} }
trait A { fn read(&self); }
trait B { fn read(&self); }
struct S;
impl A for S { fn read(&self) {} }
impl B for S { fn read(&self) {} }
impl S { fn read(&self) {} }
#[cfg(feature="a")] fn choose() {}
#[cfg(not(feature="a"))] fn choose() {}
"#,
        ),
    ]))
    .unwrap();
    let symbols: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.name == "read" || n.name == "choose")
        .filter_map(|n| n.source.as_ref())
        .map(|s| &s.symbol)
        .collect();
    assert_eq!(symbols.len(), 9);
    assert_eq!(symbols.iter().copied().collect::<BTreeSet<_>>().len(), 9);
}

#[test]
fn graph_and_preview_budgets_are_utf8_safe_and_preserve_full_hashes() {
    let documentation = format!("/// {}", "文😀".repeat(700));
    let text: String = (0..600)
        .map(|index| format!("{documentation}\npub fn f_{index}() {{}}\n"))
        .collect();
    let mut input = input(vec![manifest(), file("src/lib.rs", &text)]);
    input.config.max_file_bytes = 8 * 1024 * 1024;
    let graph = analyze(&input).unwrap();
    assert!(graph.coverage.truncated);
    assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
    assert!(serde_json::to_vec_pretty(&graph).unwrap().len() <= 8 * 1024 * 1024);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("graph-byte-limit:"))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.starts_with("preview-text-limit:"))
    );
    let expected_hash = content_hash(&text);
    for node in &graph.nodes {
        assert!(node.signature.len() <= 2048);
        assert!(node.documentation.len() <= 4096);
        if let Some(anchor) = &node.source {
            assert!(anchor.excerpt.len() <= 2048);
            if anchor.path == "src/lib.rs" {
                assert_eq!(anchor.content_hash, expected_hash);
            }
        }
    }
    let file = node(&graph, "lib.rs", "file").source.as_ref().unwrap();
    assert_eq!(
        byte_at_utf16(&text, file.range.end.line, file.range.end.character),
        text.len()
    );
    let ids: BTreeSet<_> = graph.nodes.iter().map(|n| &n.id).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|e| ids.contains(&e.from) && ids.contains(&e.to))
    );
    assert!(
        graph
            .nodes
            .iter()
            .filter_map(|n| n.parent_id.as_ref())
            .all(|p| ids.contains(p))
    );
}

#[test]
fn inherited_string_dependency_retains_child_features_and_requirement() {
    let graph = analyze(&input(vec![
        file("Cargo.toml", "[workspace]\nmembers=[\"member\"]\n[workspace.dependencies]\nshared=\"1.2\"\n"),
        file("member/Cargo.toml", "[package]\nname=\"member\"\nversion=\"1.0\"\n[dependencies]\nshared={workspace=true,features=[\"json\"],optional=true,default-features=false}\n"),
        file("member/src/lib.rs", "pub fn f(){}"),
    ])).unwrap();
    let edge = graph
        .edges
        .iter()
        .find(|e| e.kind == "declares-dependency")
        .unwrap();
    assert!(edge.evidence.contains("requirement=1.2"));
    assert!(edge.conditions.contains(&"requested-feature=json".into()));
    assert!(edge.conditions.contains(&"optional=true".into()));
    assert!(edge.conditions.contains(&"default-features=false".into()));
}

#[test]
fn external_dependencies_start_at_users_and_keep_the_lock_chain() {
    let graph = analyze(&input(vec![
        file(
            "Cargo.toml",
            r#"
[package]
name = "demo"
version = "0.1.0"
[dependencies]
codec = { package = "real-codec", version = "1" }
"#,
        ),
        file(
            "Cargo.lock",
            r#"
version = 4
[[package]]
name = "demo"
version = "0.1.0"
dependencies = ["real-codec"]
[[package]]
name = "real-codec"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
dependencies = ["middle"]
[[package]]
name = "middle"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
dependencies = ["cfg-if"]
[[package]]
name = "cfg-if"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#,
        ),
        file(
            "src/lib.rs",
            r#"
use codec as wire;
use codec::decode as decode;
use codec::Value;
fn caller(_value: Value) { decode(); wire::encode(); }
fn direct() { codec::decode(); }
fn local_value(codec: fn()) { codec(); }
fn local_closure() { let codec = || {}; codec(); }
fn transitive_not_declared() { cfg_if::unknown(); }
mod local { pub fn decode() {} }
mod shadow_module {
    mod codec { pub fn decode() {} }
    fn local_module() { codec::decode(); }
}
mod shadow_import {
    use crate::local as codec;
    fn local_alias() { codec::decode(); }
}
"#,
        ),
    ]))
    .unwrap();
    let package = node(&graph, "real-codec", "package");
    let package_identity = graph
        .packages
        .iter()
        .find(|p| p.id == package.package_id)
        .unwrap();
    assert_eq!(package_identity.version, "1.2.3");
    assert_eq!(
        graph.packages.iter().filter(|p| p.name == "demo").count(),
        1,
        "workspace lock record must reuse the local package"
    );
    assert!(
        graph
            .nodes
            .iter()
            .filter(|n| n.external && n.kind == "package")
            .all(|n| n.parent_id.is_none())
    );
    assert!(!graph
        .edges
        .iter()
        .any(|e| e.kind == "contains" && graph.nodes.iter().any(|n| n.id == e.to && n.external)));
    let locked = edge_names(&graph, "locks-dependency");
    for (from, to) in [
        ("demo", "real-codec"),
        ("real-codec", "middle"),
        ("middle", "cfg-if"),
    ] {
        assert!(
            locked.contains(&(from.into(), to.into())),
            "missing lock chain {from} -> {to}"
        );
    }
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == "locks-dependency")
            .all(|e| e.confidence == "candidate"
                && e.conditions.contains(&"activation=unknown".into()))
    );
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.kind == "declares-dependency" && e.to == package.id)
    );
    for name in ["caller", "direct"] {
        let from = node(&graph, name, "function");
        assert!(graph.edges.iter().any(|e| {
            e.from == from.id
                && e.to == package.id
                && e.kind == "calls"
                && e.confidence == "candidate"
                && e.conditions
                    .contains(&"target-scope=external-package".into())
        }));
    }
    let caller = node(&graph, "caller", "function");
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.from == caller.id && e.to == package.id && e.kind == "uses-type")
    );
    for name in [
        "local_value",
        "local_closure",
        "local_module",
        "local_alias",
        "transitive_not_declared",
    ] {
        let from = node(&graph, name, "function");
        assert!(
            !graph
                .edges
                .iter()
                .any(|e| e.from == from.id && e.to == package.id && e.kind == "calls"),
            "local binding or undeclared transitive dependency misidentified: {name}"
        );
    }
    let cfg = node(&graph, "cfg-if", "package");
    assert!(
        !graph
            .edges
            .iter()
            .any(|e| e.kind == "calls" && e.to == cfg.id)
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind != "contains")
            .all(|e| graph.nodes.iter().find(|n| n.id == e.from).unwrap().kind != "project")
    );
}

#[test]
fn lock_dependency_selectors_preserve_ambiguity_and_full_sources() {
    let graph = analyze(&input(vec![
        file(
            "Cargo.toml",
            r#"
[package]
name="demo"
version="0.1.0"
[dependencies]
same="1"
ambiguous="1"
"#,
        ),
        file(
            "src/lib.rs",
            "fn caller() { same::decode(); ambiguous::decode(); }",
        ),
        file(
            "Cargo.lock",
            r#"
version = 4
[[package]]
name="demo"
version="0.1.0"
dependencies=["same 1.0.0 (registry+https://one.invalid/index)", "ambiguous"]
[[package]]
name="same"
version="1.0.0"
source="registry+https://one.invalid/index"
[[package]]
name="same"
version="1.0.0"
source="git+https://two.invalid/same#commit"
[[package]]
name="ambiguous"
version="1.0.0"
source="registry+https://one.invalid/index"
[[package]]
name="ambiguous"
version="1.0.0"
source="git+https://two.invalid/ambiguous#commit"
"#,
        ),
    ]))
    .unwrap();
    let same: Vec<_> = graph.packages.iter().filter(|p| p.name == "same").collect();
    assert_eq!(same.len(), 2);
    let owner = node(&graph, "demo", "package");
    let locked: Vec<_> = graph
        .edges
        .iter()
        .filter(|e| e.kind == "locks-dependency" && e.from == owner.id)
        .collect();
    assert_eq!(locked.len(), 1);
    let actual = graph.nodes.iter().find(|n| n.id == locked[0].to).unwrap();
    let identity = graph
        .packages
        .iter()
        .find(|p| p.id == actual.package_id)
        .unwrap();
    assert_eq!(identity.source, "registry+https://one.invalid/index");
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.contains("lock-dependency-unresolved") && s.contains("ambiguous"))
    );
    let ambiguous_declaration = graph
        .packages
        .iter()
        .find(|p| p.name == "ambiguous" && p.source.starts_with("declared-registry:"))
        .unwrap();
    assert!(graph.edges.iter().filter(|e| e.kind == "calls").any(|e| {
        graph
            .nodes
            .iter()
            .find(|n| n.id == e.to)
            .unwrap()
            .package_id
            == ambiguous_declaration.id
    }));
    assert!(!graph.edges.iter().any(|e| e.kind == "resolves-dependency"));
}

#[test]
fn local_and_imported_function_calls_keep_actual_function_origins() {
    let graph = analyze(&input(vec![
        manifest(),
        file(
            "src/lib.rs",
            r#"
mod other;
use other::work as renamed;
fn helper() {}
fn run() { helper(); renamed(); other::work(); }
"#,
        ),
        file("src/other.rs", "pub fn work() {}"),
    ]))
    .unwrap();
    let run = node(&graph, "run", "function");
    for name in ["helper", "work"] {
        let to = node(&graph, name, "function");
        assert!(graph.edges.iter().any(|edge| edge.kind == "calls"
            && edge.from == run.id
            && edge.to == to.id
            && edge.confidence == "candidate"));
    }
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == "calls" && e.from == run.id)
            .count(),
        3
    );
}

#[test]
fn relation_budgets_reserve_late_files_and_callers_without_growing_the_graph() {
    let mut root = String::from("mod first;\n");
    let mut files = vec![manifest()];
    let argument = "学习".repeat(75);
    let mut noisy = String::from("fn sink(_value: &str) {}\nfn noisy() {\n");
    for _ in 0..2400 {
        noisy.push_str(&format!("sink(\"{argument}\");\n"));
    }
    noisy.push_str("}\nfn last_in_file() { sink(\"late\"); }\n");
    noisy.push_str("trait Bound {}\nstruct Value;\nimpl Bound for Value {}\nuse self::sink as imported_sink;\nfn typed(_value: Value) {}\n");
    files.push(file("src/first.rs", &noisy));
    for index in 0..8 {
        root.push_str(&format!("mod later_{index};\n"));
        files.push(file(
            &format!("src/later_{index}.rs"),
            &format!("fn target_{index}() {{}}\nfn caller_{index}() {{ target_{index}(); }}"),
        ));
    }
    files.push(file("src/lib.rs", &root));
    let mut input = input(files);
    input.config.max_file_bytes = 2 * 1024 * 1024;
    // 候选池为关系输出预算的四倍；固定 2 MiB 候选压力，持续覆盖公平回收路径。
    input.config.max_edge_bytes = 512 * 1024;
    let graph = analyze(&input).unwrap();
    for name in
        std::iter::once("last_in_file".to_owned()).chain((0..8).map(|i| format!("caller_{i}")))
    {
        let source = node(&graph, &name, "function");
        assert!(
            graph
                .edges
                .iter()
                .any(|e| e.from == source.id && e.kind == "calls"),
            "later file/caller lost its only call: {name}"
        );
    }
    for kind in ["implements", "uses-type", "references"] {
        assert!(
            graph.edges.iter().any(|edge| edge.kind == kind
                && edge
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == "src/first.rs")),
            "late relation category lost its reserved pending share: {kind}"
        );
    }
    assert!(graph.coverage.truncated);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.contains("pending-relation-byte-limit"))
    );
    assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
    assert!(serde_json::to_string_pretty(&graph).unwrap().len() <= 8 * 1024 * 1024);
    let noisy_hash = content_hash(&noisy);
    for source in graph.edges.iter().filter_map(|e| e.source.as_ref()) {
        assert!(source.excerpt.len() <= 256);
        if source.path == "src/first.rs" {
            assert_eq!(source.content_hash, noisy_hash);
        }
    }
}

#[test]
fn relation_categories_keep_space_after_dense_calls() {
    let mut source = String::from("fn sink() {}\nfn noisy() {\n");
    for _ in 0..1800 {
        source.push_str("sink();\n");
    }
    source.push_str(
        r#"}
trait Bound {}
struct Value;
impl Bound for Value {}
use self::sink as imported_sink;
fn typed(_value: Value) { imported_sink(); }
"#,
    );
    let graph = analyze(&input(vec![manifest(), file("src/lib.rs", &source)])).unwrap();
    for kind in ["calls", "implements", "uses-type", "references"] {
        assert!(
            graph.edges.iter().any(|edge| edge.kind == kind),
            "dense calls consumed the entire budget before {kind}"
        );
    }
    assert!(
        graph.coverage.truncated,
        "fixture must exercise the graph relationship budget"
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.contains("graph-byte-limit"))
    );
    assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
}

#[test]
fn changed_git_selectors_and_unknown_registry_mappings_keep_declared_identities() {
    let graph = analyze(&input(vec![
        file("Cargo.toml", r#"
[package]
name = "demo"
version = "0.1.0"
[dependencies]
by_branch = { git = "https://example.invalid/pkg", version = "1", branch = "new" }
by_tag = { git = "https://example.invalid/pkg", version = "1", tag = "new" }
by_rev = { git = "https://example.invalid/pkg", version = "1", rev = "new" }
matching = { git = "https://example.invalid/pkg", version = "1", branch = "same" }
private = { version = "1", registry = "private-index" }
"#),
        file("Cargo.lock", r#"
version = 4
[[package]]
name = "demo"
version = "0.1.0"
dependencies = ["by_branch", "by_tag", "by_rev", "matching", "private"]
[[package]]
name = "by_branch"
version = "1.0.0"
source = "git+https://example.invalid/pkg?branch=old#abcdef"
[[package]]
name = "by_tag"
version = "1.0.0"
source = "git+https://example.invalid/pkg?tag=old#abcdef"
[[package]]
name = "by_rev"
version = "1.0.0"
source = "git+https://example.invalid/pkg?rev=old#abcdef"
[[package]]
name = "matching"
version = "1.0.0"
source = "git+https://example.invalid/pkg?branch=same#abcdef"
[[package]]
name = "private"
version = "1.0.0"
source = "registry+https://unknown.invalid/index"
"#),
        file("src/lib.rs", "fn run(){ by_branch::read(); by_tag::read(); by_rev::read(); matching::read(); private::read(); }"),
    ])).unwrap();
    for name in ["by_branch", "by_tag", "by_rev", "private"] {
        let declaration = graph
            .edges
            .iter()
            .find(|edge| {
                edge.kind == "declares-dependency"
                    && graph
                        .nodes
                        .iter()
                        .any(|node| node.id == edge.to && node.name == name)
            })
            .unwrap();
        let target = graph
            .nodes
            .iter()
            .find(|node| node.id == declaration.to)
            .unwrap();
        let identity = graph
            .packages
            .iter()
            .find(|package| package.id == target.package_id)
            .unwrap();
        assert!(
            identity.source.starts_with("declared-"),
            "unverified source selector must not inherit locked source: {name}"
        );
    }
    let matching: Vec<_> = graph
        .packages
        .iter()
        .filter(|p| p.name == "matching")
        .collect();
    assert_eq!(matching.len(), 1);
    assert_eq!(
        matching[0].source,
        "git+https://example.invalid/pkg?branch=same#abcdef"
    );
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "locks-dependency")
            .count(),
        5,
        "keeping unresolved declarations must not remove the recorded lock chain"
    );
}

// 文件分析必须先给选中文件及真实归属分配预算；前面的无关源码不能挤掉入口。
fn file_priority_fixture(unlinked: bool, heavy: bool) -> ProjectInput {
    let mut modules = String::new();
    let mut files = vec![manifest()];
    for number in 0..8 {
        modules.push_str(&format!("mod bulk{number};\n"));
        let body = if heavy {
            (0..110)
                .map(|index| {
                    format!(
                        "/// {}\npub fn filler_{number}_{index}() {{}}\n",
                        "x".repeat(3000)
                    )
                })
                .collect::<String>()
        } else {
            format!("pub fn filler_{number}_0() {{}}\n")
        };
        files.push(file(&format!("src/bulk{number}.rs"), &body));
    }
    if !unlinked {
        modules.push_str("pub mod caller;\npub mod center;\npub mod callee;\n");
    }
    files.push(file("src/lib.rs", &modules));
    files.push(file(
        "src/caller.rs",
        "pub fn begin() { crate::center::entry(); }\n",
    ));
    files.push(file("src/center.rs", "pub struct Center;\nimpl Center { pub fn local(&self) { local_helper(); } }\npub fn entry() { local_helper(); crate::callee::work(); }\nfn local_helper() {}\n"));
    files.push(file("src/callee.rs", "pub fn work() {}\n"));
    input(files)
}

fn assert_parent_edges(graph: &Graph, nodes: &[&GraphNode]) {
    for node in nodes {
        if let Some(parent) = &node.parent_id {
            assert!(
                graph.nodes.iter().any(|candidate| &candidate.id == parent),
                "missing parent for {}",
                node.name
            );
            assert!(
                graph.edges.iter().any(|edge| edge.kind == "contains"
                    && &edge.from == parent
                    && edge.to == node.id),
                "missing contains for {}",
                node.name
            );
        }
    }
}

#[test]
fn file_priority_preserves_real_modules_symbols_and_direct_calls_under_node_bytes() {
    let project = file_priority_fixture(false, true);
    let ordinary = analyze(&project).unwrap();
    assert!(ordinary.coverage.truncated);
    assert!(
        ordinary.nodes.iter().any(|node| node.kind == "file"
            && node
                .source
                .as_ref()
                .is_some_and(|source| source.path == "src/center.rs")),
        "全局骨架优先应保留较晚文件入口"
    );
    assert!(!ordinary.nodes.iter().any(|node| {
        node.kind == "function"
            && node
                .source
                .as_ref()
                .is_some_and(|source| source.path == "src/center.rs")
    }));
    let graph = analyze_file(&project, "src/center.rs").unwrap();
    let baseline = analyze(&file_priority_fixture(false, false)).unwrap();
    let center: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            node.source
                .as_ref()
                .is_some_and(|source| source.path == "src/center.rs")
        })
        .collect();
    assert_eq!(center.len(), 6);
    assert_parent_edges(&graph, &center);
    for node in &center {
        let expected = baseline
            .nodes
            .iter()
            .find(|candidate| candidate.id == node.id)
            .expect("focus changed target/module identity");
        let source = node.source.as_ref().unwrap();
        let expected_source = expected.source.as_ref().unwrap();
        assert_eq!(source.package.id, expected_source.package.id);
        assert_eq!(source.symbol, expected_source.symbol);
        assert_eq!(source.range, expected_source.range);
        assert_eq!(source.content_hash, expected_source.content_hash);
        assert_eq!(source.analysis_config, expected_source.analysis_config);
        assert_eq!(source.snapshot_id, graph.snapshot_id);
    }
    let calls = edge_names(&graph, "calls");
    assert!(
        calls.contains(&("begin".into(), "entry".into())),
        "{calls:?}"
    );
    assert!(
        calls.contains(&("entry".into(), "work".into())),
        "{calls:?}"
    );
    assert!(
        calls.contains(&("entry".into(), "local_helper".into())),
        "{calls:?}"
    );
    assert!(
        calls.contains(&("local".into(), "local_helper".into())),
        "{calls:?}"
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls")
            .all(|edge| edge.confidence == "candidate")
    );
    assert!(graph.coverage.truncated);
    assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
    assert!(serde_json::to_vec_pretty(&graph).unwrap().len() <= 8 * 1024 * 1024);
}

#[test]
fn file_priority_preserves_unlinked_identity_and_all_real_target_contexts() {
    let unlinked = analyze_file(&file_priority_fixture(true, true), "src/center.rs").unwrap();
    let baseline = analyze(&file_priority_fixture(true, false)).unwrap();
    let selected = node(&unlinked, "center.rs", "file");
    assert!(
        selected
            .conditions
            .contains(&"module-linkage=unknown".into())
    );
    assert!(baseline.nodes.iter().any(|node| node.id == selected.id));
    assert_parent_edges(&unlinked, &[selected]);

    let mut project = file_priority_fixture(false, true);
    project.files.retain(|file| file.path != "Cargo.toml");
    project.files.push(file("Cargo.toml", "[package]\nname=\"demo\"\nversion=\"0.1.0\"\nautobins=false\n[[bin]]\nname=\"tool\"\npath=\"src/second.rs\"\n"));
    project
        .files
        .push(file("src/second.rs", "pub mod center;\npub mod callee;\n"));
    let graph = analyze_file(&project, "src/center.rs").unwrap();
    let contexts: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            node.kind == "file"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == "src/center.rs")
        })
        .collect();
    assert_eq!(contexts.len(), 2);
    assert_ne!(contexts[0].id, contexts[1].id);
    assert_parent_edges(&graph, &contexts);
}

#[test]
fn file_priority_rejects_missing_excluded_oversized_or_unfittable_targets() {
    let mut project = input(vec![manifest(), file("src/lib.rs", "pub fn wanted() {}\n")]);
    assert!(analyze_file(&project, "src/missing.rs").is_err());
    assert!(analyze_file(&project, "../elsewhere.rs").is_err());
    project.config.exclude = vec!["src/lib.rs".into()];
    assert!(analyze_file(&project, "src/lib.rs").is_err());
    project.config.exclude.clear();
    project.config.max_file_bytes = 4;
    assert!(analyze_file(&project, "src/lib.rs").is_err());
    project.config.max_file_bytes = 512 * 1024;
    project.config.max_nodes = 3;
    let error = analyze_file(&project, "src/lib.rs").unwrap_err();
    assert!(error.starts_with("file-focus-limit:"), "{error}");
}

#[test]
fn file_priority_source_edges_precede_large_manifest_dependency_graph() {
    let dependencies = (0..1200)
        .map(|index| format!("dep_{index}=\"1\"\n"))
        .collect::<String>();
    let project = input(vec![
        file(
            "Cargo.toml",
            &format!("[package]\nname=\"demo\"\nversion=\"0.1.0\"\n[dependencies]\n{dependencies}"),
        ),
        file(
            "src/lib.rs",
            "pub struct Center;\nimpl Center { pub fn begin(&self) { helper(); } }\nfn helper() {}\n",
        ),
    ]);
    for graph in [
        analyze(&project).unwrap(),
        analyze_file(&project, "src/lib.rs").unwrap(),
    ] {
        let selected: Vec<_> = graph
            .nodes
            .iter()
            .filter(|node| {
                node.source
                    .as_ref()
                    .is_some_and(|source| source.path == "src/lib.rs")
            })
            .collect();
        assert!(selected.len() >= 5);
        assert_parent_edges(&graph, &selected);
        assert!(edge_names(&graph, "calls").contains(&("begin".into(), "helper".into())));
        assert!(graph.coverage.truncated);
        assert!(
            graph
                .coverage
                .limitations
                .iter()
                .any(|entry| entry.starts_with("graph-byte-limit:"))
        );
        assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
    }
}

#[test]
fn file_priority_reuses_explicit_inline_and_nested_function_module_routes() {
    fn fixture(heavy: bool) -> ProjectInput {
        let mut project = file_priority_fixture(false, heavy);
        project
            .files
            .retain(|file| file.path != "src/lib.rs" && file.path != "Cargo.toml");
        project.files.push(file(
            "Cargo.toml",
            "[package]\nname=\"demo\"\nversion=\"0.1.0\"\n[dependencies]\ncodec=\"1\"\n",
        ));
        let modules = (0..8)
            .map(|number| format!("mod bulk{number};\n"))
            .collect::<String>();
        project.files.push(file(
            "src/lib.rs",
            &format!(
                r#"{modules}
#[path="chosen.rs"] mod direct;
mod container {{ #[path="../chosen.rs"] mod inner; }}
fn harness() {{ #[path="chosen.rs"] mod local; }}
"#
            ),
        ));
        project.files.push(file(
            "src/chosen.rs",
            "pub fn visit() { helper(); codec::encode(); }\nfn helper() {}\n",
        ));
        project
    }
    let graph = analyze_file(&fixture(true), "src/chosen.rs").unwrap();
    let baseline = analyze(&fixture(false)).unwrap();
    let selected: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            node.source
                .as_ref()
                .is_some_and(|source| source.path == "src/chosen.rs")
        })
        .collect();
    assert_eq!(
        selected.iter().filter(|node| node.kind == "file").count(),
        3
    );
    assert_eq!(selected.len(), 9);
    assert_parent_edges(&graph, &selected);
    for node in &selected {
        assert!(
            baseline.nodes.iter().any(|expected| expected.id == node.id),
            "changed real module identity: {}",
            node.qualified_name
        );
        assert!(!node.conditions.contains(&"module-linkage=unknown".into()));
    }
    assert_eq!(
        edge_names(&graph, "calls")
            .iter()
            .filter(|(from, to)| from == "visit" && to == "helper")
            .count(),
        3
    );
    assert_eq!(
        edge_names(&graph, "calls")
            .iter()
            .filter(|(from, to)| from == "visit" && to == "codec")
            .count(),
        3
    );
}

#[test]
fn file_priority_does_not_relabel_a_target_dropped_by_input_limits() {
    let mut project = input(vec![
        manifest(),
        file("src/aaa.rs", "pub fn unrelated() {}"),
        file("src/lib.rs", "mod selected;"),
        file("src/selected.rs", "pub fn selected() {}"),
    ]);
    project.config.max_files = 2;
    let error = analyze_file(&project, "src/selected.rs").unwrap_err();
    assert!(error.starts_with("file-focus-limit:"), "{error}");
}

#[test]
fn directory_priority_keeps_late_scope_real_context_and_local_calls() {
    fn fixture(heavy: bool) -> ProjectInput {
        let mut project = file_priority_fixture(false, heavy);
        let root = project
            .files
            .iter_mut()
            .find(|file| file.path == "src/lib.rs")
            .unwrap();
        root.text
            .push_str("pub mod feature;\npub mod feature_extra;\n");
        project.files.push(file(
            "src/feature/mod.rs",
            "pub mod entry;\npub mod worker;\n",
        ));
        project.files.push(file(
            "src/feature/entry.rs",
            "pub fn start() { super::worker::work(); }\n",
        ));
        project
            .files
            .push(file("src/feature/worker.rs", "pub fn work() {}\n"));
        project
            .files
            .push(file("src/feature_extra.rs", "pub fn outside() {}\n"));
        project
    }
    let project = fixture(true);
    let graph = analyze_directory(&project, "src/feature").unwrap();
    let baseline = analyze(&fixture(false)).unwrap();
    let selected: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            node.source
                .as_ref()
                .is_some_and(|source| source.path.starts_with("src/feature/"))
        })
        .collect();
    assert_eq!(
        selected.iter().filter(|node| node.kind == "file").count(),
        3
    );
    assert_parent_edges(&graph, &selected);
    for node in &selected {
        let expected = baseline
            .nodes
            .iter()
            .find(|expected| expected.id == node.id)
            .expect("directory changed source identity");
        assert_eq!(
            node.source.as_ref().unwrap().analysis_config,
            expected.source.as_ref().unwrap().analysis_config
        );
        assert!(!node.conditions.contains(&"module-linkage=unknown".into()));
    }
    assert!(edge_names(&graph, "calls").contains(&("start".into(), "work".into())));
    let summary = graph
        .coverage
        .limitations
        .iter()
        .find(|line| line.starts_with("directory-focus:"))
        .unwrap();
    assert!(summary.contains("3 of 3 admitted Rust files"), "{summary}");
    assert!(summary.contains("partial=false"), "{summary}");
    assert!(graph.nodes.len() <= project.config.max_nodes);
}

#[test]
fn directory_priority_reports_bounded_partial_scope_but_file_mode_stays_strict() {
    let mut project = file_priority_fixture(false, true);
    project.config.max_nodes = 30;
    let graph = analyze_directory(&project, "src").unwrap();
    let selected: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            node.kind == "file"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path.starts_with("src/"))
        })
        .collect();
    assert!(!selected.is_empty());
    assert_parent_edges(&graph, &selected);
    assert!(graph.nodes.len() <= 30);
    assert!(graph.coverage.truncated);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("directory-focus:") && line.contains("partial=true"))
    );
    assert!(
        analyze_file(&project, "src/bulk0.rs")
            .unwrap_err()
            .starts_with("file-focus-limit:")
    );
    assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
}

#[test]
fn directory_priority_validates_empty_root_exclusions_and_input_limits() {
    let mut project = input(vec![
        manifest(),
        file("src/lib.rs", "mod feature;\n"),
        file("src/feature/mod.rs", "pub fn inside() {}\n"),
        file("src/feature_extra.rs", "pub fn outside() {}\n"),
    ]);
    let root = analyze_directory(&project, "").unwrap();
    assert_eq!(
        root.nodes.iter().filter(|node| node.kind == "file").count(),
        3
    );
    assert!(
        root.coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("directory-focus:")
                && line.contains("3 of 3 admitted Rust files"))
    );
    assert!(
        analyze_directory(&project, "missing")
            .unwrap_err()
            .starts_with("scope-focus-empty:")
    );
    assert!(analyze_directory(&project, "/").is_err());
    assert!(analyze_directory(&project, "../outside").is_err());
    project.config.exclude = vec!["src/feature".into()];
    assert!(
        analyze_directory(&project, "src/feature")
            .unwrap_err()
            .starts_with("scope-focus-empty:")
    );
    project.config.exclude.clear();
    project.config.max_files = 1;
    assert!(
        analyze_directory(&project, "src/feature")
            .unwrap_err()
            .starts_with("scope-focus-limit:")
    );
    project.config.max_files = 800;
    project.config.max_nodes = 2;
    assert!(
        analyze_directory(&project, "src/feature")
            .unwrap_err()
            .starts_with("scope-focus-limit:")
    );
}

// 聚焦只调整范围先后，不能把已做过的跨种类轮转重新排序成「全部调用在前」。
#[test]
fn focused_relation_categories_keep_space_after_dense_calls() {
    let mut source = String::from("fn sink() {}\nfn noisy() {\n");
    for _ in 0..1800 {
        source.push_str("sink();\n");
    }
    source.push_str(
        r#"}
trait Bound {}
struct Value;
impl Bound for Value {}
use self::sink as imported_sink;
fn typed(_value: Value) { imported_sink(); }
"#,
    );
    let project = input(vec![manifest(), file("src/lib.rs", &source)]);
    for (mode, graph) in [
        ("file", analyze_file(&project, "src/lib.rs").unwrap()),
        ("directory", analyze_directory(&project, "").unwrap()),
    ] {
        for kind in ["calls", "implements", "uses-type", "references"] {
            assert!(
                graph.edges.iter().any(|edge| edge.kind == kind),
                "{mode} focus lost {kind} after dense calls filled the edge budget"
            );
        }
        assert!(
            graph.coverage.truncated
                && graph
                    .coverage
                    .limitations
                    .iter()
                    .any(|line| line.contains("graph-byte-limit")),
            "fixture must exhaust the final edge budget: {mode}"
        );
        assert!(serde_json::to_vec(&graph).unwrap().len() <= 4 * 1024 * 1024);
        let selected: Vec<_> = graph
            .nodes
            .iter()
            .filter(|node| {
                node.source
                    .as_ref()
                    .is_some_and(|source| source.path == "src/lib.rs")
            })
            .collect();
        assert_parent_edges(&graph, &selected);
    }
}

#[test]
fn ordinary_comments_bind_file_struct_trait_and_methods_without_note_data() {
    let source = r#"// 文件级职责：保存并读取条目。
// 仅来自源码说明。

// 存储条目的类型。
#[derive(Debug)]
#[doc(hidden)]
#[doc(alias = "storage")]
pub struct Store;

/* 对外读取契约。
 * 实现者负责提供条目。
 */
pub trait Read {
    // 按编号读取条目。
    fn read_entry(&self);
}

impl Store {
    /* 保存当前条目。 */
    #[allow(dead_code)]
    pub fn save_entry(&self) {}
}

// 运行入口。
pub fn run() {}
"#;
    let graph = analyze(&input(vec![manifest(), file("src/lib.rs", source)])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(
        node(&graph, "lib.rs", "file").documentation,
        "文件级职责：保存并读取条目。\n仅来自源码说明。"
    );
    assert_eq!(
        node(&graph, "Store", "struct").documentation,
        "存储条目的类型。"
    );
    assert_eq!(
        node(&graph, "Read", "trait").documentation,
        "对外读取契约。\n实现者负责提供条目。"
    );
    assert_eq!(
        node(&graph, "read_entry", "method").documentation,
        "按编号读取条目。"
    );
    assert_eq!(
        node(&graph, "save_entry", "method").documentation,
        "保存当前条目。"
    );
    assert_eq!(node(&graph, "run", "function").documentation, "运行入口。");
    assert_anchor_exact(&graph, "src/lib.rs", source);
}

#[test]
fn source_documentation_precedes_ordinary_comments_and_first_item_is_not_file_header() {
    let source = r#"//! 正式文件文档。
// 辅助文件说明。

// 普通类型说明。
/// 正式类型文档。
pub struct Documented;

impl Documented {
    // 普通方法说明。
    #[doc = "正式方法文档。"]
    pub fn documented_method(&self) {}
}

// 不能填补显式空文档。
#[doc = ""]
pub fn empty_documentation() {}
"#;
    let graph = analyze(&input(vec![manifest(), file("src/lib.rs", source)])).unwrap();
    assert_eq!(
        node(&graph, "lib.rs", "file").documentation,
        "正式文件文档。"
    );
    assert_eq!(
        node(&graph, "Documented", "struct").documentation,
        "正式类型文档。"
    );
    assert_eq!(
        node(&graph, "documented_method", "method").documentation,
        "正式方法文档。"
    );
    assert!(
        node(&graph, "empty_documentation", "function")
            .documentation
            .is_empty()
    );
    for (comment, expected) in [
        ("// 首项说明。", "首项说明。"),
        ("/// 首项文档。", "首项文档。"),
        ("/* 首项块说明。 */", "首项块说明。"),
        ("//// 分隔线\n// 真正说明。", "// 分隔线\n真正说明。"),
        ("/*** 首项普通块。 */", "首项普通块。"),
        ("/* **保留加粗** */", "**保留加粗**"),
        ("/**/", ""),
    ] {
        let source = format!("{comment}\npub struct First;\n");
        let graph = analyze(&input(vec![manifest(), file("src/lib.rs", &source)])).unwrap();
        assert!(
            node(&graph, "lib.rs", "file").documentation.is_empty(),
            "{comment}"
        );
        assert_eq!(node(&graph, "First", "struct").documentation, expected);
    }
}

#[test]
fn ordinary_comments_do_not_cross_code_strings_bodies_blank_lines_or_indentation() {
    let source = r###"pub fn earlier() {
    // 函数体内说明。
}
pub fn after_body() {}

pub fn previous() {} // 前一声明的尾注释。
pub fn after_tail() {}

pub fn previous_with_tail() {} // 仍然属于前一声明。
// 后一声明自己的说明。
pub fn after_tail_with_own() {}

pub fn previous_with_block_tail() {} /* 前一声明的块尾注。 */
// 后一声明自己的块尾注邻居说明。
pub fn after_block_tail_with_own() {}

const RAW: &str = r#"原始字符串开始
// 原始字符串内的假注释。"#;
pub fn after_raw() {}

const TEXT: &str = "普通字符串开始
// 普通字符串内的假注释。";
pub fn after_string() {}

// 已与声明断开的段落。

pub fn after_blank() {}

impl Carrier {
// 缩进不属于此方法的说明。
    pub fn wrong_indent(&self) {}
}
pub struct Carrier;
"###;
    let graph = analyze(&input(vec![manifest(), file("src/lib.rs", source)])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    for name in [
        "after_body",
        "after_tail",
        "after_raw",
        "after_string",
        "after_blank",
    ] {
        assert!(
            node(&graph, name, "function").documentation.is_empty(),
            "{name}"
        );
    }
    assert!(
        node(&graph, "wrong_indent", "method")
            .documentation
            .is_empty()
    );
    assert_eq!(
        node(&graph, "after_tail_with_own", "function").documentation,
        "后一声明自己的说明。"
    );
    assert_eq!(
        node(&graph, "after_block_tail_with_own", "function").documentation,
        "后一声明自己的块尾注邻居说明。"
    );
}

#[test]
fn ordinary_comments_keep_bom_shebang_crlf_utf8_attributes_and_documentation_budget() {
    let long_comment = "中文😀".repeat(600);
    let source = format!(
        "\u{feff}#!/usr/bin/env rust-script\r\n// 文件头中文😀。\r\n\r\n// {long_comment}\r\n#[allow(dead_code)]\r\npub struct LongComment;\r\n\r\n/* 外层说明 /* 内层补充 */ 结束。 */\r\npub fn nested_block() {{}}\r\n"
    );
    let graph = analyze(&input(vec![manifest(), file("src/lib.rs", &source)])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(
        node(&graph, "lib.rs", "file").documentation,
        "文件头中文😀。"
    );
    let actual = &node(&graph, "LongComment", "struct").documentation;
    assert!(!actual.is_empty() && actual.len() <= 4096);
    assert!(long_comment.starts_with(actual));
    assert!(
        actual.len() >= 4092,
        "UTF-8 安全裁剪应保留完整预算附近的内容"
    );
    assert_eq!(
        node(&graph, "nested_block", "function").documentation,
        "外层说明 /* 内层补充 */ 结束。"
    );
    // 文件摘要本来有独立 2048 字节摘录上限；核对长注释之后的声明锚点而非完整文件摘录。
    let anchor = node(&graph, "LongComment", "struct")
        .source
        .as_ref()
        .unwrap();
    let start = byte_at_utf16(
        &source,
        anchor.range.start.line,
        anchor.range.start.character,
    );
    let end = byte_at_utf16(&source, anchor.range.end.line, anchor.range.end.character);
    assert_eq!(anchor.excerpt, source[start..end]);
}
