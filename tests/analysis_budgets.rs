use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_demand_directory, analyze_directory, analyze_file},
    model::{
        AnalysisConfig, Coverage, Graph, GraphNode, InputFile, ProjectInfo, ProjectInput,
        SCHEMA_VERSION,
    },
    store::{AtlasStore, Files},
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

fn source(path: &str, text: impl Into<String>) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn project(mut files: Vec<InputFile>) -> ProjectInput {
    files.insert(
        0,
        source(
            "Cargo.toml",
            "[package]\nname=\"budgets\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        ),
    );
    ProjectInput {
        root: "/budget-project".into(),
        project_id: "budget-project".into(),
        files,
        ..Default::default()
    }
}
fn evidence(graph: &Graph, code: &str) {
    let item = graph
        .coverage
        .budget_exceeded
        .iter()
        .find(|item| item.code == code)
        .unwrap_or_else(|| panic!("missing {code}: {:?}", graph.coverage));
    assert!(item.observed > item.limit);
    assert!(graph.coverage.truncated);
}
fn assert_ancestry(graph: &Graph, path: &str) {
    let mut node = graph
        .nodes
        .iter()
        .find(|node| node.kind == "file" && node.source.as_ref().is_some_and(|s| s.path == path))
        .unwrap_or_else(|| panic!("missing {path}"));
    let mut visited = BTreeSet::new();
    while let Some(parent) = &node.parent_id {
        assert!(visited.insert(node.id.clone()));
        assert!(
            graph
                .edges
                .iter()
                .any(|edge| edge.kind == "contains" && edge.from == *parent && edge.to == node.id)
        );
        node = graph
            .nodes
            .iter()
            .find(|node| node.id == *parent)
            .expect("missing real parent");
    }
}
fn branches() -> ProjectInput {
    project(vec![
        source("src/lib.rs", "pub mod area;"),
        source(
            "src/area/mod.rs",
            "pub mod alpha; pub mod beta; pub mod gamma;",
        ),
        source(
            "src/area/alpha/mod.rs",
            (0..100)
                .map(|i| format!("pub fn a_{i}() {{}}\n"))
                .collect::<String>(),
        ),
        source("src/area/beta/mod.rs", "pub fn beta() {}"),
        source("src/area/gamma/mod.rs", "pub fn gamma() {}"),
    ])
}

#[test]
fn budget_defaults_preserve_explicit_legacy_settings_and_fill_new_fields() {
    let default = AnalysisConfig::default();
    assert_eq!(
        (default.max_files, default.max_nodes, default.max_edges),
        (100_000, 500_000, 2_000_000)
    );
    assert_eq!(
        (default.max_file_bytes, default.max_total_bytes),
        (4 * 1024 * 1024, 512 * 1024 * 1024)
    );
    assert_eq!(
        (
            default.max_node_bytes,
            default.max_edge_bytes,
            default.max_graph_bytes
        ),
        (256 * 1024 * 1024, 256 * 1024 * 1024, 768 * 1024 * 1024)
    );
    default.validate_budgets().unwrap();
    for field in ["maxFiles", "maxNodes", "maxEdges"] {
        let mut over = default.clone();
        match field {
            "maxFiles" => over.max_files += 1,
            "maxNodes" => over.max_nodes += 1,
            "maxEdges" => over.max_edges += 1,
            _ => unreachable!(),
        }
        assert!(over.validate_budgets().unwrap_err().contains(field));
    }
    let old: AnalysisConfig = serde_json::from_value(json!({"maxFiles":317,"maxFileBytes":65536,"maxNodes":4321,"exclude":["generated"],"features":["custom"]})).unwrap();
    assert_eq!(
        (old.max_files, old.max_file_bytes, old.max_nodes),
        (317, 65536, 4321)
    );
    assert_eq!(old.max_total_bytes, default.max_total_bytes);
    assert_eq!(old.max_graph_bytes, default.max_graph_bytes);
    assert_eq!(old.exclude, ["generated"]);
    assert_eq!(old.features, ["custom"]);
    let coverage: Coverage = serde_json::from_value(json!({"filesDiscovered":2,"filesAnalyzed":1,"truncated":true,"limitations":[],"errors":[]})).unwrap();
    assert!(coverage.budget_exceeded.is_empty());
    let mut invalid = default.clone();
    invalid.max_graph_bytes = 1024 * 1024;
    assert!(invalid.validate_budgets().unwrap_err().contains("之和"));
    invalid = default;
    invalid.max_total_bytes = 1024 * 1024 * 1024 + 1;
    assert!(
        invalid
            .validate_budgets()
            .unwrap_err()
            .contains("maxTotalBytes")
    );
}

#[test]
fn cumulative_capacity_limits_accept_a_consistent_profile_and_reject_overflow() {
    const MIB: usize = 1024 * 1024;
    let upper = AnalysisConfig {
        max_file_bytes: 8 * MIB,
        max_total_bytes: 1024 * MIB,
        max_node_bytes: 600 * MIB,
        max_edge_bytes: 500 * MIB,
        max_graph_bytes: 1536 * MIB,
        ..Default::default()
    };
    upper.validate_budgets().unwrap();
    let stored = serde_json::to_value(&upper).unwrap();
    for field in [
        "maxFileBytes",
        "maxTotalBytes",
        "maxNodeBytes",
        "maxEdgeBytes",
        "maxGraphBytes",
    ] {
        let mut changed = stored.clone();
        changed[field] = (changed[field].as_u64().unwrap() + 1).into();
        let config: AnalysisConfig = serde_json::from_value(changed).unwrap();
        assert!(config.validate_budgets().unwrap_err().contains(field));
    }
    let mut inconsistent = upper;
    inconsistent.max_graph_bytes = 800 * MIB;
    assert!(
        inconsistent
            .validate_budgets()
            .unwrap_err()
            .contains("之和")
    );
}

#[test]
fn directory_budget_reserves_each_sibling_real_file_and_parent_chain() {
    let mut input = branches();
    input.config.max_nodes = 24;
    let graph = analyze_directory(&input, "src/area").unwrap();
    for branch in ["alpha", "beta", "gamma"] {
        assert_ancestry(&graph, &format!("src/area/{branch}/mod.rs"));
    }
    assert!(graph.nodes.len() <= 24);
    evidence(&graph, "maxNodes");
    let baseline = analyze(&branches()).unwrap();
    for node in graph.nodes.iter().filter(|node| node.kind == "file") {
        assert!(
            baseline.nodes.iter().any(|original| original.id == node.id),
            "skeleton must use true source identity"
        );
    }
}

#[test]
fn global_budget_keeps_late_module_entries_before_heavy_details() {
    let mut input = branches();
    input.config.max_nodes = 32;
    let graph = analyze(&input).unwrap();
    for branch in ["alpha", "beta", "gamma"] {
        assert_ancestry(&graph, &format!("src/area/{branch}/mod.rs"));
    }
    evidence(&graph, "maxNodes");
    assert!(
        graph.nodes.iter().any(|node| node.kind == "function"),
        "structural prepass must leave room for details"
    );
}

#[test]
fn input_admission_prioritizes_entries_and_rotates_sibling_directories() {
    let mut files = vec![
        source("src/lib.rs", "pub mod alpha; pub mod zulu;"),
        source("src/alpha/mod.rs", "pub fn alpha() {}"),
        source("src/zulu/mod.rs", "pub fn zulu() {}"),
    ];
    for i in 0..30 {
        files.push(source(
            &format!("src/alpha/a{i:02}.rs"),
            "pub fn unused() {}",
        ));
    }
    files.push(source("src/zulu/extra.rs", "pub fn later() {}"));
    let mut input = project(files);
    input.config.max_files = 6;
    let graph = analyze(&input).unwrap();
    assert_ancestry(&graph, "src/alpha/mod.rs");
    assert_ancestry(&graph, "src/zulu/mod.rs");
    assert!(graph.nodes.iter().any(|node| {
        node.kind == "file"
            && node
                .source
                .as_ref()
                .is_some_and(|s| s.path == "src/zulu/extra.rs")
    }));
    evidence(&graph, "maxFiles");
}

#[test]
fn file_and_total_source_budgets_emit_distinct_evidence() {
    let mut input = project(vec![source(
        "src/lib.rs",
        format!("// {}\npub fn large() {{}}", "文".repeat(800)),
    )]);
    input.config.max_file_bytes = 1024;
    let graph = analyze(&input).unwrap();
    evidence(&graph, "maxFileBytes");
    assert!(
        analyze_file(&input, "src/lib.rs")
            .unwrap_err()
            .contains("maxFileBytes=1024; observed>=")
    );
    let padding = " ".repeat(600_000);
    let mut input = project(vec![
        source("src/lib.rs", "pub mod a; pub mod b;"),
        source("src/a.rs", format!("//{padding}\npub fn a() {{}}")),
        source("src/b.rs", format!("//{padding}\npub fn b() {{}}")),
    ]);
    input.config.max_total_bytes = 1024 * 1024;
    let graph = analyze(&input).unwrap();
    evidence(&graph, "maxTotalBytes");
    assert!(
        !graph
            .coverage
            .budget_exceeded
            .iter()
            .any(|item| item.code == "maxFileBytes")
    );
}

#[test]
fn edge_count_budget_bounds_contains_and_semantics_without_orphans() {
    let mut input = project(vec![source(
        "src/lib.rs",
        "fn sink() {} fn call() { sink(); }",
    )]);
    input.config.max_edges = 4;
    let graph = analyze(&input).unwrap();
    evidence(&graph, "maxEdges");
    assert!(graph.edges.len() <= 4);
    assert_ancestry(&graph, "src/lib.rs");
    for node in &graph.nodes {
        if let Some(parent) = &node.parent_id {
            assert!(graph.nodes.iter().any(|candidate| candidate.id == *parent));
        }
    }
    input.config.max_edges = 100;
    assert!(
        analyze(&input)
            .unwrap()
            .edges
            .iter()
            .any(|edge| edge.kind == "calls")
    );
}

#[test]
fn structure_relationship_and_json_byte_budgets_are_independent() {
    let docs = "文".repeat(1400);
    let text: String = (0..160)
        .map(|i| format!("/// {docs}\npub fn f{i}() {{}}\n"))
        .collect();
    let mut input = project(vec![source("src/lib.rs", text)]);
    input.config.max_node_bytes = 512 * 1024;
    let graph = analyze(&input).unwrap();
    evidence(&graph, "maxNodeBytes");
    let object_bytes: usize = graph
        .nodes
        .iter()
        .map(|node| serde_json::to_vec(node).unwrap().len())
        .sum();
    assert!(object_bytes <= input.config.max_node_bytes);
    let text = format!(
        "fn sink() {{}}\n{}",
        (0..250)
            .map(|i| format!("pub fn f{i}() {{ sink(); }}\n"))
            .collect::<String>()
    );
    let mut input = project(vec![source("src/lib.rs", text)]);
    input.config.max_edge_bytes = 256 * 1024;
    let graph = analyze(&input).unwrap();
    evidence(&graph, "maxEdgeBytes");
    assert!(
        graph
            .edges
            .iter()
            .map(|edge| serde_json::to_vec(edge).unwrap().len())
            .sum::<usize>()
            <= input.config.max_edge_bytes
    );
    // 纯引擎的极小预算用于确定性覆盖最终序列化裁剪，设置界面仍验证 1 MiB 下限。
    input.config.max_graph_bytes = 20_000;
    let graph = analyze(&input).unwrap();
    evidence(&graph, "maxGraphBytes");
    assert!(serde_json::to_vec(&graph).unwrap().len() <= 20_000);
}

#[derive(Default)]
struct MemoryFiles(RefCell<BTreeMap<String, String>>);
impl Files for MemoryFiles {
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.0.borrow().get(path).cloned())
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        assert!(
            text.len() <= 16 * 1024 * 1024,
            "real host single-file ceiling"
        );
        self.0.borrow_mut().insert(path.into(), text.into());
        Ok(())
    }
}

#[test]
fn graph_cache_uses_compact_separate_limit_and_keeps_record_limit() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/budget-project");
    let mut graph = Graph {
        schema_version: SCHEMA_VERSION,
        snapshot_id: "snapshot-test".into(),
        project: ProjectInfo {
            id: "budget-project".into(),
            ..Default::default()
        },
        nodes: vec![GraphNode {
            documentation: "文".repeat(3 * 1024 * 1024),
            ..Default::default()
        }],
        ..Default::default()
    };
    graph.config.max_graph_bytes = 8 * 1024 * 1024;
    assert!(
        store
            .cache_graph(&graph)
            .unwrap_err()
            .contains("maxGraphBytes")
    );
    graph.config.max_graph_bytes = 16 * 1024 * 1024;
    store.cache_graph(&graph).unwrap();
    let cached = files.0.borrow()[".atlas/cache/graph.json"].clone();
    assert!(cached.len() < 8 * 1024 * 1024 && cached.contains("atlas-graph-chunks-v1"));
    assert!(
        files
            .0
            .borrow()
            .keys()
            .any(|path| path.ends_with(".json.part"))
    );
    assert!(cached.contains("atlas-graph-chunks-v1"));
    assert_eq!(
        store.load_cached_graph().unwrap().unwrap().nodes[0]
            .documentation
            .len(),
        9 * 1024 * 1024
    );
    files
        .0
        .borrow_mut()
        .insert(".atlas/config.toml".into(), "#".repeat(8 * 1024 * 1024 + 1));
    assert!(store.load().unwrap_err().contains("8 MiB"));
}

#[test]
fn large_graph_cache_uses_bounded_chunks_and_rejects_corruption() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/large-cache-project");
    let mut graph = Graph {
        schema_version: SCHEMA_VERSION,
        snapshot_id: "snapshot-large".into(),
        project: ProjectInfo {
            id: "large-project".into(),
            ..Default::default()
        },
        nodes: vec![GraphNode {
            documentation: "x".repeat(17 * 1024 * 1024),
            ..Default::default()
        }],
        ..Default::default()
    };
    graph.config.max_graph_bytes = 32 * 1024 * 1024;
    store.cache_graph(&graph).unwrap();
    {
        let entries = files.0.borrow();
        let chunks: Vec<_> = entries
            .iter()
            .filter(|(path, _)| path.ends_with(".json.part"))
            .collect();
        assert_eq!(chunks.len(), 3);
        assert!(
            chunks
                .iter()
                .all(|(_, value)| value.len() <= 8 * 1024 * 1024)
        );
    }
    assert_eq!(
        store.load_cached_graph().unwrap().unwrap().nodes[0]
            .documentation
            .len(),
        17 * 1024 * 1024
    );
    {
        let key = files
            .0
            .borrow()
            .keys()
            .find(|path| path.ends_with(".json.part"))
            .unwrap()
            .clone();
        files.0.borrow_mut().insert(key, "corrupted".into());
    }
    assert!(
        store.load_cached_graph().unwrap_err().contains("校验失败")
            || store.load_cached_graph().unwrap_err().contains("大小异常")
    );
}

#[test]
fn unused_file_shares_cannot_erase_real_calls_in_a_large_scope() {
    let mut input = project(vec![
        source("src/lib.rs", "pub mod live;"),
        source(
            "src/live.rs",
            "use self::sink as imported; fn sink() {} pub fn call() { imported(); }",
        ),
    ]);
    input.project_id = "p".repeat(1024);
    input.config.max_edge_bytes = 512 * 1024;
    let baseline = analyze_directory(&input, "src").unwrap();
    assert!(baseline.edges.iter().any(|edge| edge.kind == "calls"));
    for index in 0..500 {
        input.files.push(source(
            &format!("src/empty/e{index:03}.rs"),
            "// empty source\n",
        ));
    }
    let graph = analyze_directory(&input, "src").unwrap();
    assert!(
        graph.edges.iter().any(|edge| edge.kind == "calls"),
        "unused file shares must remain borrowable by real calls"
    );
    assert!(
        graph
            .edges
            .iter()
            .map(|edge| serde_json::to_vec(edge).unwrap().len())
            .sum::<usize>()
            <= input.config.max_edge_bytes
    );
}

#[test]
fn long_source_identities_do_not_exhaust_candidates_before_the_output_budget() {
    // 标准库源码未提供时，这些合法调用仍先进入候选池，再在解析阶段排除。
    // 长项目身份和重复调用曾让候选先被截断，即使最终可显示的关系远未超限。
    let text = format!(
        "pub fn sink() {{}}\npub fn work() {{\n{}{} }}\n",
        "sink();\n".repeat(64),
        "std::mem::size_of::<u8>();\n".repeat(480)
    );
    let mut input = project(vec![source("src/lib.rs", text)]);
    input.root =
        "C:/Users/developer/Work/Workspace/plugins/code-atlas/dist/fixtures/project-with-long-identity"
            .into();
    input.project_id =
        "project-a76ea9290fb8a423fe4f031ddf993f52d1d7380a9eb784636e85bc1ea2086af3".into();
    input.config.max_edges = 24_000;
    input.config.max_node_bytes = 512 * 1024;
    input.config.max_edge_bytes = 256 * 1024;
    input.config.max_graph_bytes = 1024 * 1024;
    let graph = analyze_demand_directory(&input, "src").unwrap();
    assert!(graph.coverage.budget_exceeded.is_empty());
    assert!(
        !graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("pending-relation-byte-limit:")),
        "temporary candidates must leave room for unresolved syntax: {:?}",
        graph.coverage
    );
    let sink = graph.nodes.iter().find(|node| node.name == "sink").unwrap();
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls" && edge.to == sink.id)
            .count(),
        64,
        "every supplied call occurrence must remain independently navigable"
    );
    assert!(serde_json::to_vec(&graph.nodes).unwrap().len() <= input.config.max_node_bytes);
    assert!(serde_json::to_vec(&graph.edges).unwrap().len() <= input.config.max_edge_bytes);
    assert!(serde_json::to_vec(&graph).unwrap().len() <= input.config.max_graph_bytes);
}
