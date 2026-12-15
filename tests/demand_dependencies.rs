//! 按需依赖图只保留直接边界，锁文件原始身份/哈希和静态调用证据不能改变。
use openidea_plugin_treedeep_atlas::{
    analysis::{
        analyze, analyze_demand_directory, analyze_demand_file, analyze_demand_overview,
        analyze_file,
    },
    model::{AnalysisConfig, Graph, InputFile, ProjectInput, content_hash},
};
use serde_json::json;
use std::collections::BTreeSet;

const ROOT: &str = "/demand-dependencies";
const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn file(path: &str, text: impl Into<String>) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}

fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: ROOT.into(),
        project_id: "demand-dependency-test".into(),
        files,
        config: AnalysisConfig {
            max_files: 40,
            max_total_bytes: 8 * 1024 * 1024,
            max_nodes: 6000,
            max_edges: 24000,
            max_node_bytes: 6 * 1024 * 1024,
            max_edge_bytes: 2 * 1024 * 1024,
            max_graph_bytes: 8 * 1024 * 1024,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn fixture() -> ProjectInput {
    let mut lock = format!(
        "version = 3\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\"direct 1.2.3 ({REGISTRY})\"]\n\n[[package]]\nname = \"direct\"\nversion = \"1.2.3\"\nsource = \"{REGISTRY}\"\nchecksum = \"{}\"\ndependencies = [\"trans_0\"]\n",
        "a".repeat(64),
    );
    for index in 0..20 {
        lock.push_str(&format!("\n[[package]]\nname = \"trans_{index}\"\nversion = \"9.0.0\"\nsource = \"{REGISTRY}\"\n"));
        if index < 19 {
            lock.push_str(&format!("dependencies = [\"trans_{}\"]\n", index + 1));
        }
    }
    input(vec![
        file(
            "Cargo.toml",
            "[package]\nname=\"app\"\nversion=\"0.1.0\"\nedition=\"2024\"\n[dependencies]\ndirect=\"1\"\n",
        ),
        file("Cargo.lock", lock),
        file(
            "src/lib.rs",
            "pub fn local() {}\npub fn entry() { direct::run(); local(); }\n",
        ),
    ])
}

#[test]
fn source_coverage_counts_parsed_sources_without_manifest_or_failed_file_nodes() {
    let manifest = "[package]\nname=\"coverage\"\nversion=\"0.1.0\"\n";
    let invalid = analyze(&input(vec![
        file("Cargo.toml", manifest),
        file("src/lib.rs", "pub fn broken( {"),
    ]))
    .unwrap();
    assert!(invalid.nodes.iter().any(|node| node.kind == "file"));
    assert!(
        invalid
            .coverage
            .errors
            .iter()
            .any(|error| error.starts_with("rust-parse:"))
    );
    assert_eq!(
        invalid.coverage.files_analyzed, 1,
        "the valid manifest is analyzed"
    );
    assert_eq!(invalid.coverage.source_files_analyzed, 0);

    let valid = analyze(&input(vec![
        file("Cargo.toml", manifest),
        file("src/lib.rs", "pub fn valid() {}"),
    ]))
    .unwrap();
    assert_eq!(valid.coverage.files_analyzed, 2);
    assert_eq!(valid.coverage.source_files_analyzed, 1);

    let mut legacy = serde_json::to_value(&valid.coverage).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("sourceFilesAnalyzed");
    let decoded: openidea_plugin_treedeep_atlas::model::Coverage =
        serde_json::from_value(legacy).unwrap();
    assert_eq!(
        decoded.source_files_analyzed, 0,
        "old graphs do not invent source coverage"
    );
}

fn package_names(graph: &Graph) -> BTreeSet<&str> {
    graph
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect()
}

fn byte_len<T: serde::Serialize>(value: &T) -> usize {
    serde_json::to_vec(value).unwrap().len()
}

fn has_budget(graph: &Graph, code: &str) -> bool {
    graph
        .coverage
        .budget_exceeded
        .iter()
        .any(|item| item.code == code)
}

#[test]
fn demand_file_preserves_direct_lock_identity_source_and_call_evidence() {
    let input = fixture();
    let full = analyze_file(&input, "src/lib.rs").unwrap();
    let demand = analyze_demand_file(&input, "src/lib.rs").unwrap();
    assert!(
        full.packages
            .iter()
            .any(|package| package.name == "trans_19")
    );
    assert_eq!(package_names(&demand), BTreeSet::from(["app", "direct"]));
    assert!(
        full.edges
            .iter()
            .filter(|edge| edge.kind == "locks-dependency")
            .count()
            > 20
    );
    assert_eq!(
        demand
            .edges
            .iter()
            .filter(|edge| edge.kind == "locks-dependency")
            .count(),
        1
    );
    let direct = demand
        .packages
        .iter()
        .find(|package| package.name == "direct")
        .unwrap();
    let full_direct = full
        .packages
        .iter()
        .find(|package| package.id == direct.id)
        .unwrap();
    assert_eq!(direct, full_direct);
    assert_eq!(direct.version, "1.2.3");
    assert_eq!(direct.source, REGISTRY);
    assert_eq!(direct.checksum.as_deref(), Some("a".repeat(64).as_str()));
    assert!(
        !direct.resolved,
        "lock identity is not proof of active Cargo resolution"
    );
    let declaration = demand
        .edges
        .iter()
        .find(|edge| edge.kind == "declares-dependency")
        .unwrap();
    assert_eq!(declaration.confidence, "candidate");
    assert!(
        declaration
            .conditions
            .iter()
            .any(|value| value == "declaration-match=unique-owner-lock-entry")
    );
    let calls: Vec<_> = demand
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls")
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|edge| edge.confidence == "candidate" && edge.source.is_some())
    );
    assert!(
        calls
            .iter()
            .any(|edge| edge.evidence.contains("external package boundary only"))
    );
    for node in demand.nodes.iter().filter(|node| {
        node.source
            .as_ref()
            .is_some_and(|source| source.path == "src/lib.rs")
    }) {
        let before = full
            .nodes
            .iter()
            .find(|other| other.id == node.id)
            .unwrap()
            .source
            .as_ref()
            .unwrap();
        let after = node.source.as_ref().unwrap();
        assert_eq!(after.package, before.package);
        assert_eq!(after.range, before.range);
        assert_eq!(after.content_hash, before.content_hash);
        assert_eq!(after.excerpt, before.excerpt);
        assert_eq!(after.snapshot_id, demand.snapshot_id);
    }
    assert_ne!(full.snapshot_id, demand.snapshot_id);
    assert!(!has_budget(&demand, "maxEdgeBytes"));
    assert!(demand.coverage.limitations.iter().any(|line| {
        line.starts_with("on-demand-dependencies:") && line.contains("缺失不证明不存在")
    }));
    assert!(
        !full
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("on-demand-dependencies:"))
    );
}

#[test]
fn ambiguous_owner_lock_versions_remain_candidates_in_demand_graphs() {
    let mut input = fixture();
    let lock = input
        .files
        .iter_mut()
        .find(|file| file.path == "Cargo.lock")
        .unwrap();
    lock.text = lock.text.replace(
        &format!("dependencies = [\"direct 1.2.3 ({REGISTRY})\"]"),
        &format!("dependencies = [\"direct 1.2.3 ({REGISTRY})\", \"direct 1.9.0 ({REGISTRY})\"]"),
    );
    lock.text.push_str(&format!("\n[[package]]\nname = \"direct\"\nversion = \"1.9.0\"\nsource = \"{REGISTRY}\"\nchecksum = \"{}\"\n", "b".repeat(64)));
    let graph = analyze_demand_file(&input, "src/lib.rs").unwrap();
    let declaration = graph
        .edges
        .iter()
        .find(|edge| edge.kind == "declares-dependency")
        .unwrap();
    let target = graph
        .nodes
        .iter()
        .find(|node| node.id == declaration.to)
        .unwrap();
    assert!(
        target.package_id.starts_with("dependency-spec-"),
        "ambiguous versions must not become a guessed exact dependency"
    );
    assert!(
        !declaration
            .conditions
            .iter()
            .any(|value| value == "declaration-match=unique-owner-lock-entry")
    );
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "locks-dependency")
            .count(),
        2
    );
    assert!(graph.packages.iter().any(|package| package.name == "direct"
        && package.version == "1.2.3"
        && package.source == REGISTRY));
    assert!(graph.packages.iter().any(|package| package.name == "direct"
        && package.version == "1.9.0"
        && package.source == REGISTRY));
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls")
            .all(|edge| edge.confidence == "candidate")
    );
}

#[test]
fn directory_and_overview_use_the_same_direct_dependency_boundary() {
    let input = fixture();
    for graph in [
        analyze_demand_directory(&input, "src").unwrap(),
        analyze_demand_overview(&input).unwrap(),
    ] {
        assert_eq!(package_names(&graph), BTreeSet::from(["app", "direct"]));
        assert_eq!(
            graph
                .edges
                .iter()
                .filter(|edge| edge.kind == "calls")
                .count(),
            2
        );
        assert!(byte_len(&graph.edges) < input.config.max_edge_bytes);
        assert!(graph.coverage.budget_exceeded.is_empty());
    }
    let full = analyze(&input).unwrap();
    assert!(
        full.packages
            .iter()
            .any(|package| package.name == "trans_19")
    );
    assert_eq!(analyze(&input).unwrap().snapshot_id, full.snapshot_id);
}

#[test]
fn lockfile_hash_and_snapshot_still_cover_the_unmodified_full_lock_text() {
    let mut input = fixture();
    let before = analyze_demand_file(&input, "src/lib.rs").unwrap();
    let lock = input
        .files
        .iter()
        .find(|file| file.path == "Cargo.lock")
        .unwrap();
    let lock_edge = before
        .edges
        .iter()
        .find(|edge| edge.kind == "locks-dependency")
        .unwrap();
    let source = lock_edge.source.as_ref().unwrap();
    assert_eq!(source.path, "Cargo.lock");
    assert_eq!(source.content_hash, content_hash(&lock.text));
    assert_eq!(source.range.start.line, 0);
    assert_eq!(
        source.range.end.line,
        lock.text.bytes().filter(|byte| *byte == b'\n').count() as u32
    );
    let selected_hash = content_hash(
        &input
            .files
            .iter()
            .find(|file| file.path == "src/lib.rs")
            .unwrap()
            .text,
    );
    let lock = input
        .files
        .iter_mut()
        .find(|file| file.path == "Cargo.lock")
        .unwrap();
    lock.text = lock.text.replace(
        "name = \"trans_19\"\nversion = \"9.0.0\"",
        "name = \"trans_19\"\nversion = \"9.0.1\"",
    );
    let changed_hash = content_hash(&lock.text);
    let after = analyze_demand_file(&input, "src/lib.rs").unwrap();
    assert_ne!(
        before.snapshot_id, after.snapshot_id,
        "omitted lock topology still contributes its original source hash"
    );
    assert_eq!(package_names(&after), package_names(&before));
    assert_eq!(
        after
            .edges
            .iter()
            .find(|edge| edge.kind == "locks-dependency")
            .unwrap()
            .source
            .as_ref()
            .unwrap()
            .content_hash,
        changed_hash
    );
    assert!(
        after
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .filter(|source| source.path == "src/lib.rs")
            .all(|source| source.content_hash == selected_hash)
    );
}

#[test]
fn unrelated_workspace_manifest_does_not_expand_its_dependencies() {
    let input = input(vec![
        file("Cargo.toml", "[workspace]\nmembers=[\"crates/*\"]\n"),
        file(
            "crates/app/Cargo.toml",
            "[package]\nname=\"app\"\nversion=\"0.1.0\"\n[dependencies]\ndirect=\"1\"\n",
        ),
        file(
            "crates/unused/Cargo.toml",
            "[package]\nname=\"unused\"\nversion=\"0.1.0\"\n[dependencies]\nunrelated=\"4\"\n",
        ),
        file(
            "crates/app/src/lib.rs",
            "pub fn entry() { direct::run(); }\n",
        ),
    ]);
    let graph = analyze_demand_file(&input, "crates/app/src/lib.rs").unwrap();
    assert_eq!(package_names(&graph), BTreeSet::from(["app", "direct"]));
    let entry = graph
        .nodes
        .iter()
        .find(|node| node.name == "entry")
        .unwrap()
        .source
        .as_ref()
        .unwrap();
    assert_eq!(entry.package.name, "app");
    assert!(
        entry
            .package
            .manifest_path
            .ends_with("/crates/app/Cargo.toml")
    );
}

#[test]
fn metadata_direct_resolution_keeps_its_confirmed_identity_without_transitive_graph() {
    let mut input = fixture();
    let dependency = |name: &str| json!({"name":name,"req":"1","kind":null,"rename":null,"source":REGISTRY,"optional":false,"uses_default_features":true,"features":[]});
    input.cargo_metadata = Some(json!({
        "packages":[
            {"id":"app-id","name":"app","version":"0.1.0","source":null,"manifest_path":format!("{ROOT}/Cargo.toml"),
             "targets":[{"name":"app","kind":["lib"],"src_path":format!("{ROOT}/src/lib.rs")}],"dependencies":[dependency("direct")]},
            {"id":"direct-id","name":"direct","version":"1.2.3","source":REGISTRY,"manifest_path":"/registry/direct/Cargo.toml","targets":[],"dependencies":[dependency("trans")]},
            {"id":"trans-id","name":"trans","version":"1.0.0","source":REGISTRY,"manifest_path":"/registry/trans/Cargo.toml","targets":[],"dependencies":[]}
        ],
        "workspace_members":["app-id"],
        "resolve":{"nodes":[
            {"id":"app-id","features":[],"deps":[{"name":"direct","pkg":"direct-id","dep_kinds":[{"kind":null,"target":null}]}]},
            {"id":"direct-id","features":[],"deps":[{"name":"trans","pkg":"trans-id","dep_kinds":[{"kind":null,"target":null}]}]},
            {"id":"trans-id","features":[],"deps":[]}
        ]}
    }).to_string());
    let full = analyze(&input).unwrap();
    let demand = analyze_demand_overview(&input).unwrap();
    assert!(package_names(&full).contains("trans"));
    assert_eq!(package_names(&demand), BTreeSet::from(["app", "direct"]));
    let direct = demand
        .packages
        .iter()
        .find(|package| package.id == "direct-id")
        .unwrap();
    assert!(direct.resolved);
    assert_eq!(direct.source, REGISTRY);
    assert_eq!(direct.checksum.as_deref(), Some("a".repeat(64).as_str()));
    assert!(
        demand
            .edges
            .iter()
            .any(|edge| edge.kind == "resolves-dependency" && edge.confidence == "confirmed")
    );
    assert!(
        demand
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls")
            .all(|edge| edge.confidence == "candidate")
    );
}

fn calls_input() -> ProjectInput {
    let calls = "sink();".repeat(40);
    input(vec![
        file("Cargo.toml", "[package]\nname=\"app\"\nversion=\"0.1.0\"\n"),
        file(
            "src/lib.rs",
            format!("pub fn sink() {{}}\npub fn entry() {{ {calls} }}\n"),
        ),
    ])
}

#[test]
fn edge_budget_includes_array_brackets_and_commas_at_the_exact_boundary() {
    let mut input = calls_input();
    let baseline = analyze(&input).unwrap();
    let exact = byte_len(&baseline.edges);
    input.config.max_edge_bytes = exact;
    let at_limit = analyze(&input).unwrap();
    assert_eq!(byte_len(&at_limit.edges), exact);
    assert_eq!(at_limit.edges.len(), baseline.edges.len());
    assert!(!has_budget(&at_limit, "maxEdgeBytes"));
    input.config.max_edge_bytes = exact - 1;
    let clipped = analyze(&input).unwrap();
    assert!(byte_len(&clipped.edges) < exact);
    assert!(clipped.edges.len() < baseline.edges.len());
    assert!(has_budget(&clipped, "maxEdgeBytes"));
    for edge in clipped.edges.iter().filter(|edge| edge.kind == "calls") {
        assert_eq!(edge.confidence, "candidate");
        let source = edge.source.as_ref().unwrap();
        assert_eq!(source.content_hash, content_hash(&input.files[1].text));
        assert!(!source.excerpt.is_empty());
    }
}

#[test]
fn node_budget_includes_array_brackets_and_commas_at_the_exact_boundary() {
    let mut input = calls_input();
    let baseline = analyze(&input).unwrap();
    let exact = byte_len(&baseline.nodes);
    input.config.max_node_bytes = exact;
    let at_limit = analyze(&input).unwrap();
    assert_eq!(byte_len(&at_limit.nodes), exact);
    assert_eq!(at_limit.nodes.len(), baseline.nodes.len());
    assert!(!has_budget(&at_limit, "maxNodeBytes"));
    input.config.max_node_bytes = exact - 1;
    let clipped = analyze(&input).unwrap();
    assert!(byte_len(&clipped.nodes) < exact);
    assert!(clipped.nodes.len() < baseline.nodes.len());
    assert!(has_budget(&clipped, "maxNodeBytes"));
    assert!(
        clipped
            .edges
            .iter()
            .all(|edge| clipped.nodes.iter().any(|node| node.id == edge.from)
                && clipped.nodes.iter().any(|node| node.id == edge.to))
    );
}
