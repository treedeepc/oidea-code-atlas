//! 按需读取的真实桥接合同；只用 SDK MockHost，不扫描真实仓库或请求模型。
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{HttpResponse, Plugin, mock::MockHost};
use openidea_plugin_treedeep_atlas::{Main, ai};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "/demand-project";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
    "secrets",
    "net:ask",
    "net:model.example",
];
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn setup() -> (MockHost, Main, Value) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"demand-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", "pub mod alpha; pub mod beta;\n");
    host.add_file("src/alpha.rs", "pub fn alpha() -> u32 { 1 }\n");
    host.add_file("src/beta.rs", "pub fn beta() -> u32 { 2 }\n");
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = success(&mut plugin, &host, "ready", json!({}));
    (host, plugin, state)
}

fn binding(host: &MockHost) -> (String, String) {
    host.view_messages()
        .iter()
        .rev()
        .filter_map(|(_, raw)| {
            let message: Value = serde_json::from_str(raw).ok()?;
            let data = &message["data"];
            Some((
                data["projectId"].as_str()?.into(),
                data["graph"]["snapshotId"].as_str()?.into(),
            ))
        })
        .next()
        .expect("current project binding")
}

fn send(plugin: &mut Main, host: &MockHost, kind: &str, mut payload: Value) -> Value {
    if kind != "ready" {
        let (project, snapshot) = binding(host);
        payload["projectId"] = json!(project);
        payload["expectedSnapshotId"] = json!(snapshot);
    }
    send_bound(plugin, host, kind, payload)
}

// Cold-host regressions intentionally retain the exact identity and snapshot from the old page.
fn send_bound(plugin: &mut Main, host: &MockHost, kind: &str, payload: Value) -> Value {
    let id = format!("demand-test-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(
                json!({
                    "requestId":id,"type":kind,"payload":payload
                })
                .to_string(),
            ),
            &host.invocation(),
        )
        .unwrap();
    let messages = host.view_messages();
    let replies: Vec<Value> = messages[before..]
        .iter()
        .map(|(_, raw)| serde_json::from_str(raw).unwrap())
        .collect();
    if let Some(reply) = replies
        .iter()
        .rev()
        .find(|reply| reply["requestId"] == id && reply["type"] != "transport-chunk")
    {
        return reply.clone();
    }
    let mut chunks: Vec<_> = replies
        .iter()
        .filter(|reply| reply["requestId"] == id && reply["type"] == "transport-chunk")
        .collect();
    chunks.sort_by_key(|chunk| chunk["data"]["index"].as_u64().unwrap());
    assert!(!chunks.is_empty(), "no response for {kind}");
    let wire: String = chunks
        .iter()
        .map(|chunk| chunk["data"]["chunk"].as_str().unwrap())
        .collect();
    serde_json::from_str(&wire).unwrap()
}

fn success(plugin: &mut Main, host: &MockHost, kind: &str, payload: Value) -> Value {
    let reply = send(plugin, host, kind, payload);
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}

fn pending_id(state: &Value, path: &str) -> String {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["pendingSource"]["path"] == path)
        .unwrap_or_else(|| panic!("no pending node for {path}"))["id"]
        .as_str()
        .unwrap()
        .into()
}

fn source_paths(state: &Value) -> BTreeSet<String> {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|node| node["source"]["path"].as_str().map(str::to_owned))
        .collect()
}

fn actual_file_id(state: &Value, path: &str) -> String {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["kind"] == "file" && node["source"]["path"] == path)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}

fn assert_consistent_sources(state: &Value) {
    for node in state["graph"]["nodes"].as_array().unwrap() {
        if !node["source"].is_null() {
            assert_eq!(node["source"]["snapshotId"], state["graph"]["snapshotId"]);
            assert_eq!(node["source"]["projectId"], state["projectId"]);
            assert!(node["pendingSource"].is_null());
        }
    }
}

#[test]
fn ready_shows_real_path_stubs_without_loading_old_graph_or_starting_analysis() {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"demand-demo\"\nversion=\"0.1.0\"\n",
    );
    for index in 0..80 {
        host.add_file(
            &format!("src/domain/file_{index:02}.rs"),
            "not parsed until requested",
        );
    }
    host.add_file(
        ".atlas/cache/graph.json",
        "old cache intentionally not valid JSON",
    );
    host.add_file(
        ".atlas/cache/staging.json",
        "old staging must also remain unread",
    );
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["analysisMode"], "on-demand");
    assert!(state["activeAnalysisConfig"]["maxFiles"].as_u64().unwrap() <= 40);
    assert_eq!(
        state["activeAnalysisConfig"]["maxNodeBytes"],
        6 * 1024 * 1024
    );
    assert_eq!(
        state["activeAnalysisConfig"]["maxEdgeBytes"],
        4 * 1024 * 1024
    );
    assert_eq!(
        state["activeAnalysisConfig"]["maxGraphBytes"],
        12 * 1024 * 1024
    );
    assert_eq!(
        state["graph"]["config"],
        state["workspace"]["config"]["analysis"]
    );
    assert_eq!(state["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["source"].is_null())
    );
    assert!(
        state["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|edge| edge["kind"] == "contains")
    );
    assert!(pending_id(&state, "src/domain/file_79.rs").starts_with("pending-source-"));
    assert!(pending_id(&state, "src/domain").starts_with("pending-source-"));
    assert!(
        state["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|warning| !warning.as_str().unwrap().contains("图缓存不可用"))
    );
    assert!(
        !host
            .timers()
            .keys()
            .any(|timer| timer.starts_with("atlas-batch-"))
    );
    assert!(
        host.tasks().is_empty(),
        "listing must not start a source-analysis task"
    );
    let pending = pending_id(&state, "src/domain/file_00.rs");
    let denied = send(&mut plugin, &host, "open-source", json!({"nodeId":pending}));
    assert_eq!(denied["error"]["code"], "SOURCE_UNAVAILABLE");
    assert!(host.requests().is_empty());
    assert_eq!(
        host.invocation()
            .project()
            .unwrap()
            .read_file(".atlas/cache/graph.json")
            .unwrap(),
        "old cache intentionally not valid JSON"
    );
}

#[test]
fn file_scope_reads_only_target_and_ancestors_reuses_cache_and_invalidates_changed_hash() {
    let (host, mut plugin, state) = setup();
    let node = pending_id(&state, "src/alpha.rs");
    let first = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":node, "path":"src/beta.rs"}),
    );
    assert_eq!(
        first["demandScope"]["path"], "src/alpha.rs",
        "UI cannot substitute an arbitrary path"
    );
    assert_eq!(first["demandScope"]["cacheHit"], false);
    let inputs: BTreeSet<_> = first["demandScope"]["inputFiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| path.as_str().unwrap())
        .collect();
    assert!(inputs.contains("src/alpha.rs"));
    assert!(inputs.contains("src/lib.rs"));
    assert!(inputs.contains("Cargo.toml"));
    assert!(!inputs.contains("src/beta.rs"));
    assert!(!source_paths(&first).contains("src/beta.rs"));
    assert_consistent_sources(&first);
    let actual = actual_file_id(&first, "src/alpha.rs");
    let cached = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":actual}),
    );
    assert_eq!(cached["demandScope"]["cacheHit"], true);
    assert_eq!(cached["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    host.add_file("src/alpha.rs", "pub fn alpha() -> u32 { 77 }\n");
    let changed = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":actual_file_id(&cached,"src/alpha.rs")}),
    );
    assert_eq!(changed["demandScope"]["cacheHit"], false);
    assert_ne!(
        changed["graph"]["snapshotId"],
        cached["graph"]["snapshotId"]
    );
    assert_consistent_sources(&changed);
    host.add_file(
        "src/lib.rs",
        "pub mod alpha; pub mod beta; pub fn changed_entry() {}\n",
    );
    let ancestor_changed = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":actual_file_id(&changed,"src/alpha.rs")}),
    );
    assert_eq!(
        ancestor_changed["demandScope"]["cacheHit"], false,
        "ancestor input hash participates in cache identity"
    );
    assert_ne!(
        ancestor_changed["graph"]["snapshotId"],
        changed["graph"]["snapshotId"]
    );
    assert!(host.requests().is_empty());
    assert!(host.tasks().iter().all(|task| task.ended));
}

#[test]
fn previous_analysis_semantics_are_not_merged_from_the_saved_preview() {
    use openidea_plugin_treedeep_atlas::model::{AnalysisConfig, stable_id};

    for legacy in [true, false] {
        let (host, mut plugin, state) = setup();
        success(
            &mut plugin,
            &host,
            "analyze-current",
            json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
        );
        let project = host.invocation().project().unwrap();
        let fragments = project
            .find_files(".atlas/cache/demand-*.json", 20)
            .unwrap();
        assert_eq!(fragments.len(), 1);
        let record: Value =
            serde_json::from_str(&project.read_file(&fragments[0]).unwrap()).unwrap();
        let mut cached = record["graph"].clone();
        let config: AnalysisConfig = serde_json::from_value(cached["config"].clone()).unwrap();
        let legacy_fingerprint =
            stable_id("analysis-config", &serde_json::to_string(&config).unwrap());
        let mut marked = false;
        for field in ["nodes", "edges"] {
            for record in cached[field].as_array_mut().unwrap() {
                if legacy && record["source"].is_object() {
                    record["source"]["analysisConfig"] = json!(legacy_fingerprint);
                }
                if field == "nodes" && record["name"] == "alpha" {
                    record["name"] = json!("legacy_analysis_marker");
                    marked = true;
                }
            }
        }
        assert!(
            marked,
            "the old preview must contain a parsed alpha declaration"
        );
        let legacy_text = cached.to_string();
        project
            .write_file(".atlas/cache/graph.json", &legacy_text)
            .unwrap();
        host.add_file("fresh.js", "export function fresh() { return 1; }\n");
        plugin.deactivate();
        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let catalog = success(&mut restarted, &host, "ready", json!({}));
        assert_eq!(catalog["graph"]["coverage"]["filesAnalyzed"], 0);
        assert_eq!(
            project.read_file(".atlas/cache/graph.json").unwrap(),
            legacy_text
        );
        let current = success(
            &mut restarted,
            &host,
            "analyze-current",
            json!({"nodeId":pending_id(&catalog,"fresh.js")}),
        );
        let nodes = current["graph"]["nodes"].as_array().unwrap();
        assert!(nodes.iter().any(|node| node["name"] == "fresh"));
        assert_eq!(
            nodes
                .iter()
                .any(|node| node["name"] == "legacy_analysis_marker"),
            !legacy,
            "only current analysis semantics may reuse the saved preview"
        );
    }
}

#[test]
fn small_scope_cache_survives_restart_without_restoring_a_large_graph() {
    let (host, mut plugin, state) = setup();
    let first = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
    );
    plugin.deactivate();
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(catalog["graph"]["coverage"]["filesAnalyzed"], 0);
    let restored = success(
        &mut restarted,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&catalog,"src/alpha.rs")}),
    );
    assert_eq!(restored["demandScope"]["cacheHit"], true);
    assert_eq!(
        restored["graph"]["snapshotId"],
        first["graph"]["snapshotId"]
    );
    let project = host.invocation().project().unwrap();
    let caches = project
        .find_files(".atlas/cache/demand-*.json", 20)
        .unwrap();
    assert!(caches.len() <= 4);
    let record_limit = 12 * 1024 * 1024 + 4 * 1024;
    let total: u64 = caches
        .iter()
        .map(|path| {
            let size = project.stat(path).unwrap().size;
            assert!(size <= record_limit);
            let record: Value = serde_json::from_str(&project.read_file(path).unwrap()).unwrap();
            assert!(record["graph"].to_string().len() <= 12 * 1024 * 1024);
            size
        })
        .sum();
    assert!(total <= 4 * record_limit);
}

#[test]
fn cache_record_padding_cannot_enlarge_the_graph_budget() {
    use openidea_plugin_treedeep_atlas::model::{Graph, content_hash};

    for graph_limit in [12 * 1024 * 1024, 2 * 1024 * 1024] {
        let (host, mut plugin, mut state) = setup();
        if graph_limit < 12 * 1024 * 1024 {
            let mut config = state["workspace"]["config"].clone();
            config["analysis"]["maxNodeBytes"] = json!(1024 * 1024);
            config["analysis"]["maxEdgeBytes"] = json!(1024 * 1024);
            config["analysis"]["maxGraphBytes"] = json!(graph_limit);
            success(
                &mut plugin,
                &host,
                "save-config",
                json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
            );
            state = success(&mut plugin, &host, "ready", json!({}));
        }
        let first = success(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
        );
        assert_eq!(first["graph"]["config"]["maxGraphBytes"], graph_limit);
        let project = host.invocation().project().unwrap();
        let caches = project
            .find_files(".atlas/cache/demand-*.json", 20)
            .unwrap();
        assert_eq!(caches.len(), 1);
        let mut record: Value =
            serde_json::from_str(&project.read_file(&caches[0]).unwrap()).unwrap();
        let mut graph: Graph = serde_json::from_value(record["graph"].clone()).unwrap();
        graph.coverage.limitations.push(String::new());
        let base_bytes = serde_json::to_string(&graph).unwrap().len();
        *graph.coverage.limitations.last_mut().unwrap() =
            "x".repeat(graph_limit + 512 - base_bytes);
        let graph_json = serde_json::to_string(&graph).unwrap();
        assert_eq!(graph_json.len(), graph_limit + 512);
        record["graphHash"] = json!(content_hash(&graph_json));
        record["graph"] = serde_json::to_value(graph).unwrap();
        let oversized = record.to_string();
        assert!(oversized.len() <= graph_limit + 4 * 1024);
        assert!(oversized.len() <= 12 * 1024 * 1024 + 4 * 1024);
        project.write_file(&caches[0], &oversized).unwrap();

        let reparsed = success(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":actual_file_id(&first,"src/alpha.rs")}),
        );
        assert_eq!(
            reparsed["demandScope"]["cacheHit"], false,
            "a matching hash cannot let record padding enlarge a {graph_limit}-byte graph"
        );
        let replacement: Value =
            serde_json::from_str(&project.read_file(&caches[0]).unwrap()).unwrap();
        assert!(replacement["graph"].to_string().len() <= graph_limit);
    }
}

#[test]
fn legacy_directory_requests_only_show_all_structure_without_parsing_a_page() {
    let (host, mut plugin, _) = setup();
    for index in 0..35 {
        host.add_file(
            &format!("src/services/service_{index:02}.rs"),
            "invalid syntax must stay unread during directory browsing",
        );
    }
    host.add_file("src/unrelated/keep.rs", "not requested");
    let catalog = success(&mut plugin, &host, "refresh", json!({}));
    let directory = pending_id(&catalog, "src/services");
    for payload in [
        json!({"nodeId":directory}),
        json!({"nodeId":directory,"directoryAnalysis":false}),
        json!({"nodeId":directory}),
    ] {
        let state = success(&mut plugin, &host, "analyze-scope", payload);
        assert_eq!(state["graph"]["coverage"]["filesAnalyzed"], 0);
        assert!(source_paths(&state).is_empty());
        assert!(
            state["demandScope"].is_null(),
            "there is no legacy manual-next-page workflow"
        );
        assert!(state["analysisUsage"].is_null());
        assert!(pending_id(&state, "src/services/service_00.rs").starts_with("pending-source-"));
        assert!(pending_id(&state, "src/services/service_34.rs").starts_with("pending-source-"));
        assert_eq!(state["selectedNodeId"], directory);
        assert!(host.tasks().is_empty());
        assert!(host.timers().is_empty());
        assert!(host.requests().is_empty());
    }
}

#[test]
fn directory_refresh_updates_structure_without_creating_source_identity() {
    let (host, mut plugin, _) = setup();
    for index in 0..20 {
        host.add_file(
            &format!("src/page/file_{index:02}.rs"),
            "unread placeholder",
        );
    }
    let catalog = success(&mut plugin, &host, "refresh", json!({}));
    let directory = pending_id(&catalog, "src/page");
    let first = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":directory}),
    );
    host.add_file("src/page/aaa_new.rs", "also unread");
    let refreshed = success(&mut plugin, &host, "refresh", json!({}));
    let changed = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&refreshed,"src/page")}),
    );
    assert_ne!(changed["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert_eq!(changed["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(source_paths(&changed).is_empty());
    assert!(pending_id(&changed, "src/page/aaa_new.rs").starts_with("pending-source-"));
    assert!(pending_id(&changed, "src/page/file_19.rs").starts_with("pending-source-"));
    assert!(host.tasks().is_empty());
    assert!(host.timers().is_empty());
    assert!(host.requests().is_empty());
}

#[test]
fn switching_scopes_does_not_relabel_old_source_snapshots_or_delete_notes() {
    let (host, mut plugin, state) = setup();
    let alpha = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
    );
    let node = actual_file_id(&alpha, "src/alpha.rs");
    let saved = success(
        &mut plugin,
        &host,
        "save-note",
        json!({
            "nodeId":node,"title":"读过的源码","body":"保留原始来源","tags":[],
            "expectedRevision":alpha["workspace"]["revision"]
        }),
    );
    let note = saved["workspace"]["notes"][0].clone();
    let beta = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&saved,"src/beta.rs")}),
    );
    assert_ne!(beta["graph"]["snapshotId"], alpha["graph"]["snapshotId"]);
    assert_eq!(beta["workspace"]["notes"][0], note);
    assert!(!source_paths(&beta).contains("src/alpha.rs"));
    assert_consistent_sources(&beta);
}

#[test]
fn analysis_usage_measures_only_the_current_fragment_and_clears_on_catalog_refresh() {
    let (host, mut plugin, state) = setup();
    assert!(state["analysisUsage"].is_null());
    host.add_file(
        "src/alpha.rs",
        "/// 按 UTF-8 字节统计真实输入。\npub fn alpha() -> &'static str { \"源码\" }\n",
    );
    let scoped = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
    );
    let usage = &scoped["analysisUsage"];
    assert_eq!(usage["projectId"], scoped["projectId"]);
    assert_eq!(usage["snapshotId"], scoped["graph"]["snapshotId"]);
    let project = host.invocation().project().unwrap();
    let inputs: Vec<_> = scoped["demandScope"]["inputFiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| project.read_file(path.as_str().unwrap()).unwrap().len())
        .collect();
    assert_eq!(usage["values"]["maxFiles"], inputs.len());
    assert_eq!(
        usage["values"]["maxFileBytes"],
        *inputs.iter().max().unwrap()
    );
    assert_eq!(
        usage["values"]["maxTotalBytes"],
        inputs.iter().sum::<usize>()
    );

    let caches = project
        .find_files(".atlas/cache/demand-*.json", 20)
        .unwrap();
    assert_eq!(caches.len(), 1);
    let cached: Value = serde_json::from_str(&project.read_file(&caches[0]).unwrap()).unwrap();
    assert_eq!(cached["version"], 6);
    let fragment = &cached["graph"];
    assert_eq!(fragment["snapshotId"], usage["snapshotId"]);
    assert_eq!(
        usage["values"]["maxNodes"],
        fragment["nodes"].as_array().unwrap().len()
    );
    assert_eq!(
        usage["values"]["maxEdges"],
        fragment["edges"].as_array().unwrap().len()
    );
    assert_eq!(
        usage["values"]["maxNodeBytes"],
        serde_json::to_vec(&fragment["nodes"]).unwrap().len()
    );
    assert_eq!(
        usage["values"]["maxEdgeBytes"],
        serde_json::to_vec(&fragment["edges"]).unwrap().len()
    );
    assert_eq!(
        usage["values"]["maxGraphBytes"],
        serde_json::to_vec(fragment).unwrap().len()
    );
    assert!(
        scoped["graph"]["nodes"].as_array().unwrap().len()
            > usage["values"]["maxNodes"].as_u64().unwrap() as usize,
        "unparsed directory stubs are excluded from source analysis usage"
    );

    let ready = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        ready["analysisUsage"], *usage,
        "ordinary state publication retains the measured snapshot"
    );
    let catalog = success(&mut plugin, &host, "refresh", json!({}));
    assert!(
        catalog["analysisUsage"].is_null(),
        "a new catalog cannot display the prior source fragment's usage"
    );
    assert_eq!(catalog["graph"]["coverage"]["filesAnalyzed"], 0);
}

#[test]
fn discovered_inputs_include_read_lockfiles_and_correct_reused_fragment_counts() {
    use openidea_plugin_treedeep_atlas::model::{Graph, content_hash};

    let (host, mut plugin, state) = setup();
    assert_eq!(state["graph"]["coverage"]["filesDiscovered"], 4);
    host.add_file(
        "Cargo.lock",
        "version = 3\n\n[[package]]\nname = \"demand-demo\"\nversion = \"0.1.0\"\n",
    );
    let first = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
    );
    assert_eq!(first["graph"]["coverage"]["filesDiscovered"], 5);
    assert_eq!(first["graph"]["coverage"]["filesAnalyzed"], 4);
    assert_eq!(first["analysisUsage"]["values"]["maxFiles"], 4);
    assert!(
        first["demandScope"]["inputFiles"]
            .as_array()
            .unwrap()
            .contains(&json!("Cargo.lock"))
    );
    let original_sources: Vec<_> = first["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| !node["source"].is_null())
        .map(|node| node["source"].clone())
        .collect();

    // Reproduce a current fragment saved with the former Rust+manifest denominator.
    let project = host.invocation().project().unwrap();
    let caches = project
        .find_files(".atlas/cache/demand-*.json", 20)
        .unwrap();
    assert_eq!(caches.len(), 1);
    let mut cache: Value = serde_json::from_str(&project.read_file(&caches[0]).unwrap()).unwrap();
    let mut fragment: Graph = serde_json::from_value(cache["graph"].clone()).unwrap();
    fragment.coverage.files_discovered = 4;
    cache["graphHash"] = json!(content_hash(&serde_json::to_string(&fragment).unwrap()));
    cache["graph"] = serde_json::to_value(fragment).unwrap();
    let old_wire = cache.to_string();
    project.write_file(&caches[0], &old_wire).unwrap();

    let reused = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":actual_file_id(&first,"src/alpha.rs")}),
    );
    assert_eq!(reused["demandScope"]["cacheHit"], true);
    assert_eq!(reused["graph"]["coverage"]["filesDiscovered"], 5);
    assert_eq!(reused["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert_eq!(
        project.read_file(&caches[0]).unwrap(),
        old_wire,
        "coverage correction does not rewrite the cache"
    );
    let reused_sources: Vec<_> = reused["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| !node["source"].is_null())
        .map(|node| node["source"].clone())
        .collect();
    assert_eq!(reused_sources, original_sources);

    // A new path changes the known catalog without changing this fragment's actual input.
    host.add_file("src/unread_new.rs", "not read by this scope");
    let catalog = success(&mut plugin, &host, "refresh", json!({}));
    let updated = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&catalog,"src/alpha.rs")}),
    );
    assert_eq!(updated["demandScope"]["cacheHit"], true);
    assert_eq!(updated["graph"]["coverage"]["filesDiscovered"], 6);
    assert_eq!(updated["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert_eq!(updated["analysisUsage"]["values"]["maxFiles"], 4);
    assert!(!source_paths(&updated).contains("src/unread_new.rs"));
}

#[test]
fn legacy_demand_cache_version_is_reparsed_without_reusing_old_dependency_graphs() {
    // 旧依赖图、候选预算和 v4 工作区身份可能留下旧片段；显式重读必须重新解析。
    for version in [1, 3, 4, 5] {
        let (host, mut plugin, state) = setup();
        let first = success(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
        );
        let project = host.invocation().project().unwrap();
        let caches = project
            .find_files(".atlas/cache/demand-*.json", 20)
            .unwrap();
        assert_eq!(caches.len(), 1);
        let mut legacy: Value =
            serde_json::from_str(&project.read_file(&caches[0]).unwrap()).unwrap();
        legacy["version"] = json!(version);
        project.write_file(&caches[0], &legacy.to_string()).unwrap();
        let reparsed = success(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":actual_file_id(&first,"src/alpha.rs")}),
        );
        assert_eq!(reparsed["demandScope"]["cacheHit"], false);
        assert_eq!(
            reparsed["analysisUsage"]["snapshotId"],
            reparsed["graph"]["snapshotId"]
        );
        let replaced: Value =
            serde_json::from_str(&project.read_file(&caches[0]).unwrap()).unwrap();
        assert_eq!(replaced["version"], 6);
        let cached = success(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":actual_file_id(&reparsed,"src/alpha.rs")}),
        );
        assert_eq!(cached["demandScope"]["cacheHit"], true);
        assert_eq!(cached["analysisUsage"], reparsed["analysisUsage"]);
    }
}

fn atlas_files(host: &MockHost) -> std::collections::BTreeMap<String, String> {
    let project = host.invocation().project().unwrap();
    let paths = project.find_files(".atlas/**", 256).unwrap();
    paths
        .into_iter()
        .map(|path| {
            let content = project.read_file(&path).unwrap();
            (path, content)
        })
        .collect()
}

fn messages_since(host: &MockHost, start: usize) -> Vec<Value> {
    host.view_messages()[start..]
        .iter()
        .map(|(_, raw)| serde_json::from_str(raw).unwrap())
        .collect()
}

#[test]
fn cold_host_rejects_old_selection_then_publishes_catalog_for_explicit_scope_recovery() {
    let (host, mut plugin, state) = setup();
    let old = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
    );
    let old_payload = json!({
        "projectId":old["projectId"], "projectRoot":ROOT,
        "expectedSnapshotId":old["graph"]["snapshotId"],
        "nodeId":actual_file_id(&old,"src/alpha.rs")
    });
    host.add_file(
        ".atlas/cache/graph.json",
        "old large cache must stay unread",
    );
    let persisted = atlas_files(&host);
    plugin.deactivate();
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let before = host.view_messages().len();
    let task_count = host.tasks().len();
    let denied = send_bound(&mut restarted, &host, "select-node", old_payload.clone());
    assert_eq!(denied["ok"], false);
    assert_eq!(denied["error"]["code"], "NO_GRAPH");
    let replies = messages_since(&host, before);
    let catalog_message = replies
        .iter()
        .find(|reply| reply["type"] == "state" && reply["requestId"].is_null())
        .expect("cold recovery publishes an independent catalog state");
    let catalog = &catalog_message["data"];
    assert_eq!(catalog["projectId"], old["projectId"]);
    assert_eq!(catalog["projectRoot"], ROOT);
    assert_eq!(catalog["analysisMode"], "on-demand");
    assert_eq!(catalog["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(source_paths(catalog).is_empty());
    assert_ne!(catalog["graph"]["snapshotId"], old["graph"]["snapshotId"]);
    assert!(pending_id(catalog, "src/alpha.rs").starts_with("pending-source-"));
    assert_eq!(catalog["workspace"], old["workspace"]);
    assert_eq!(
        atlas_files(&host),
        persisted,
        "recovery does not write artifacts or caches"
    );
    assert_eq!(host.tasks().len(), task_count, "recovery only lists paths");
    assert!(host.requests().is_empty());
    assert!(host.opened_locations().is_empty());
    assert!(host.timers().is_empty());

    let stale = send_bound(&mut restarted, &host, "select-node", old_payload);
    assert_eq!(
        stale["error"]["code"], "STALE_SOURCE",
        "recovered catalog must not authorize an old snapshot"
    );

    let ready = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(ready["graph"]["snapshotId"], catalog["graph"]["snapshotId"]);
    let restored = success(
        &mut restarted,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&ready,"src/alpha.rs")}),
    );
    assert_eq!(restored["demandScope"]["path"], "src/alpha.rs");
    assert_eq!(restored["demandScope"]["cacheHit"], true);
    assert_eq!(
        restored["selectedNodeId"],
        actual_file_id(&restored, "src/alpha.rs")
    );
    assert_consistent_sources(&restored);
}

#[test]
fn cold_host_identity_mismatch_or_missing_snapshot_does_not_publish_another_catalog() {
    let (host, mut plugin, state) = setup();
    plugin.deactivate();
    let persisted = atlas_files(&host);
    for (payload, code) in [
        (
            json!({
                "projectId":"another-project","projectRoot":ROOT,
                "expectedSnapshotId":state["graph"]["snapshotId"],"nodeId":"old-node"
            }),
            "PROJECT_MISMATCH",
        ),
        (
            json!({
                "projectId":state["projectId"],"projectRoot":"/different-project-directory",
                "expectedSnapshotId":state["graph"]["snapshotId"],"nodeId":"old-node"
            }),
            "PROJECT_MISMATCH",
        ),
        (
            json!({
                "projectId":state["projectId"],"projectRoot":ROOT,"nodeId":"old-node"
            }),
            "SNAPSHOT_REQUIRED",
        ),
    ] {
        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let before = host.view_messages().len();
        let denied = send_bound(&mut restarted, &host, "select-node", payload);
        assert_eq!(denied["ok"], false);
        assert_eq!(denied["error"]["code"], code);
        let replies = messages_since(&host, before);
        assert_eq!(
            replies.len(),
            1,
            "rejected identity must not expose a new project state"
        );
        assert!(replies.iter().all(|reply| reply["data"].is_null()));
        assert_eq!(atlas_files(&host), persisted);
        restarted.deactivate();
    }
    assert!(host.requests().is_empty());
    assert!(host.opened_locations().is_empty());
    assert!(host.tasks().is_empty());
    assert!(host.timers().is_empty());
}

#[test]
fn cold_host_never_replays_old_ai_navigation_or_note_mutations() {
    let (host, mut plugin, state) = setup();
    let old = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending_id(&state,"src/alpha.rs")}),
    );
    let node_id = actual_file_id(&old, "src/alpha.rs");
    let old_payload = json!({
        "projectId":old["projectId"],"projectRoot":ROOT,
        "expectedSnapshotId":old["graph"]["snapshotId"],"nodeId":node_id,
        "kind":"explanation","question":"Explain this node","title":"must not save",
        "body":"old-page mutation","tags":[],"expectedRevision":old["workspace"]["revision"]
    });
    plugin.deactivate();
    let persisted = atlas_files(&host);
    let task_count = host.tasks().len();
    for kind in ["ai-request", "overview-request", "save-note", "open-source"] {
        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let before = host.view_messages().len();
        let denied = send_bound(&mut restarted, &host, kind, old_payload.clone());
        assert_eq!(denied["ok"], false, "{kind}");
        assert_eq!(denied["error"]["code"], "NO_GRAPH", "{kind}");
        let replies = messages_since(&host, before);
        let catalog = &replies
            .iter()
            .find(|reply| reply["type"] == "state" && reply["requestId"].is_null())
            .unwrap()["data"];
        assert!(
            source_paths(catalog).is_empty(),
            "{kind} cannot implicitly parse a target"
        );
        assert_eq!(
            catalog["workspace"], old["workspace"],
            "{kind} cannot create an artifact or request"
        );
        let retry = send_bound(&mut restarted, &host, kind, old_payload.clone());
        assert_eq!(retry["error"]["code"], "STALE_SOURCE", "{kind}");
        assert_eq!(atlas_files(&host), persisted, "{kind}");
        assert_eq!(host.tasks().len(), task_count, "{kind}");
        assert!(host.requests().is_empty(), "{kind}");
        assert!(host.opened_locations().is_empty(), "{kind}");
        assert!(host.timers().is_empty(), "{kind}");
        restarted.deactivate();
    }
}

#[test]
fn overview_prepares_bounded_entry_evidence_instead_of_parsing_the_repository() {
    let (host, mut plugin, state) = setup();
    for partition in ["adapters", "foundation", "modules", "workers"] {
        for index in 0..12 {
            host.add_file(
                &format!("src/{partition}/part_{index:02}/mod.rs"),
                "pub fn entry() {}\n",
            );
        }
    }
    let catalog = success(&mut plugin, &host, "refresh", json!({}));
    let mut config = state["workspace"]["config"].clone();
    config["ai"] = json!({"mode":"compatible-api","endpoint":"https://model.example/chat/completions","model":"mock","secretName":ai::SECRET_NAME});
    let _ = success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":catalog["workspace"]["revision"]}),
    );
    host.declare_secret(ai::SECRET_NAME);
    host.set_secret(ai::SECRET_NAME, "test-only-key");
    host.on_fetch(|request| {
        let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
        let prompt = body["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap();
        let context: Value = serde_json::from_str(prompt.rsplit_once("\n\n").unwrap().1).unwrap();
        assert!(context["sources"].as_array().unwrap().len() <= 16);
        assert!(context["coverage"]["filesAnalyzed"].as_u64().unwrap() <= 32);
        assert!(
            context["coverage"]["filesDiscovered"].as_u64().unwrap()
                > context["coverage"]["filesAnalyzed"].as_u64().unwrap()
        );
        let paths: Vec<_> = context["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|source| source["path"].as_str().unwrap())
            .collect();
        for partition in ["adapters", "foundation", "modules", "workers"] {
            assert!(
                paths
                    .iter()
                    .any(|path| path.starts_with(&format!("src/{partition}/"))),
                "{partition}: {paths:?}"
            );
        }
        Ok(HttpResponse {
            status: 503,
            headers: vec![],
            body: vec![],
        })
    });
    let result = send(&mut plugin, &host, "overview-request", json!({}));
    assert_eq!(result["error"]["code"], "AI_HTTP");
    assert_eq!(host.requests().len(), 1);
    assert!(
        !host
            .timers()
            .keys()
            .any(|timer| timer.starts_with("atlas-batch-"))
    );
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_consistent_sources(&state);
    assert_eq!(
        state["analysisUsage"]["snapshotId"],
        state["graph"]["snapshotId"]
    );
    assert!(
        state["analysisUsage"]["values"]["maxEdges"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        state["graph"]["coverage"]["filesAnalyzed"]
            .as_u64()
            .unwrap()
            <= 32
    );
}

#[test]
fn source_search_is_snapshot_bound_and_reads_only_verified_files() {
    let (host, mut plugin, state) = setup();
    let node = pending_id(&state, "src/alpha.rs");
    host.add_file(
        "src/alpha.rs",
        &format!("// {}\nfn marker() {{}}\n", "x".repeat(12000)),
    );
    let graph = success(&mut plugin, &host, "analyze-scope", json!({"nodeId":node}));
    let id = actual_file_id(&graph, "src/alpha.rs");
    for (mode, query) in [
        ("contains", "fn Marker"),
        ("regex", "^fn mar.er"),
        ("exact", "fn marker() {}"),
    ] {
        let page = success(
            &mut plugin,
            &host,
            "search-source",
            json!({"ids":[id],"query":query,"mode":mode}),
        );
        assert_eq!(page["hits"][0]["line"], 2);
        assert_eq!(page["hits"][0]["snippet"], "fn marker() {}");
    }
    let mut payload = json!({"ids":[id],"query":"marker","mode":"contains"});
    let (project, _) = binding(&host);
    payload["projectId"] = json!(project);
    payload["expectedSnapshotId"] = json!("old");
    assert_eq!(
        send_bound(&mut plugin, &host, "search-source", payload.clone())["ok"],
        false
    );
    host.add_file("src/alpha.rs", "fn changed() {}");
    let page = success(&mut plugin, &host, "search-source", payload.clone());
    assert_eq!(page["skipped"], 1);
    assert_eq!(page["hits"], json!([]));
    payload["ids"] = json!(["src/beta.rs"]);
    assert_eq!(
        send(&mut plugin, &host, "search-source", payload)["ok"],
        false
    );
}
