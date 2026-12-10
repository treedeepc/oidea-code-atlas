use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_external},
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
