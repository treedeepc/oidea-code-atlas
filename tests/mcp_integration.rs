//! Exercises the public MCP provider with the real SDK mock transport.
//! No UI ready event or configured model is needed for the read-only MCP tools.
use openidea_plugin::{
    McpProvider, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    model::{AtlasConfig, stable_id},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "/atlas-mcp-fixture";
const SOURCE: &str = "pub fn greet() { helper(); }\nfn helper() {}\nfn caller() { greet(); }\n";
const CAPS: &[&str] = &[
    "mcp.project-root-isolation.v1",
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
];
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn activate(host: &MockHost) -> Main {
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    plugin
}
fn setup() -> (MockHost, Main) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"mcp-fixture\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", SOURCE);
    host.add_file("src/unread.rs", "pub fn outside() { crate::greet(); }\n");
    let plugin = activate(&host);
    (host, plugin)
}
fn call(plugin: &mut Main, host: &MockHost, tool: &str, payload: Value) -> Value {
    let result = plugin
        .call(tool, &payload.to_string(), &host.invocation())
        .unwrap_or_else(|error| panic!("{tool}({payload}): {error}"));
    serde_json::from_str(&result).expect("MCP response is structured JSON")
}
fn error(plugin: &mut Main, host: &MockHost, tool: &str, payload: Value) -> String {
    plugin
        .call(tool, &payload.to_string(), &host.invocation())
        .expect_err("invalid MCP request must fail")
        .to_string()
}
fn atlas_files(host: &MockHost) -> BTreeMap<String, String> {
    let project = host.invocation().project().unwrap();
    project
        .find_files(".atlas/**", 256)
        .unwrap()
        .into_iter()
        .map(|path| {
            let text = project.read_file(&path).unwrap();
            (path, text)
        })
        .collect()
}
fn symbol(result: &Value, name: &str) -> Value {
    result["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .find(|node| node["name"] == name)
        .unwrap_or_else(|| panic!("missing symbol {name}: {result}"))
        .clone()
}
fn analyze(plugin: &mut Main, host: &MockHost) -> Value {
    call(
        plugin,
        host,
        "atlas_analyze_file",
        json!({"path":"src/lib.rs","limit":100}),
    )
}

#[test]
fn cold_status_discovers_project_without_creating_workspace_or_ui_events() {
    let host = MockHost::install().with_capabilities(&[
        "project.read",
        "events",
        "mcp.project-root-isolation.v1",
    ]);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file("src/lib.rs", SOURCE);
    let mut plugin = activate(&host);
    let messages = host.view_messages();
    let timers = host.timers();
    let storage = host.storage();
    let tasks = host.tasks().len();
    let status = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(status["projectId"], stable_id("project", ROOT));
    assert_eq!(status["sourceKind"], "disk");
    assert_eq!(status["snapshotId"], Value::Null);
    assert_eq!(status["coverage"]["analyzedFiles"], 0);
    assert_eq!(status["coverage"]["complete"], false);
    assert!(atlas_files(&host).is_empty());
    assert_eq!(host.view_messages(), messages);
    assert_eq!(host.timers(), timers);
    assert_eq!(host.storage(), storage);
    assert_eq!(host.tasks().len(), tasks);
    assert!(host.requests().is_empty());
    assert!(host.process_runs().is_empty());
}

#[test]
fn public_mcp_flow_analyzes_searches_and_traces_direct_evidence() {
    let (host, mut plugin) = setup();
    let before_files = atlas_files(&host);
    let before_messages = host.view_messages();
    let before_timers = host.timers();
    let analyzed = analyze(&mut plugin, &host);
    assert_eq!(analyzed["sourceKind"], "disk");
    assert!(
        analyzed["snapshotId"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    );
    assert_eq!(analyzed["coverage"]["complete"], false);
    let query = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({
            "query":"greet", "exact":true, "kind":"function", "language":"rust", "scope":"src",
            "snapshotId":analyzed["snapshotId"]
        }),
    );
    assert_eq!(query["snapshotId"], analyzed["snapshotId"]);
    assert_eq!(query["nodes"].as_array().unwrap().len(), 1);
    let greet = symbol(&query, "greet");
    assert_eq!(greet["source"]["path"], "src/lib.rs");
    assert_eq!(greet["source"]["unsaved"], false);
    assert!(
        greet["citation"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    );

    let callers = call(
        &mut plugin,
        &host,
        "atlas_get_callers",
        json!({
            "nodeId":greet["id"],"snapshotId":query["snapshotId"]
        }),
    );
    assert!(
        callers["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["to"] == greet["id"])
    );
    assert!(
        callers["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "caller")
    );
    assert_eq!(callers["coverage"]["complete"], false);
    let callees = call(
        &mut plugin,
        &host,
        "atlas_get_callees",
        json!({"nodeId":greet["id"]}),
    );
    assert!(
        callees["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "helper")
    );
    for edge in callees["edges"].as_array().unwrap() {
        assert_eq!(edge["from"], greet["id"]);
        assert_eq!(edge["kind"], "calls");
        assert_eq!(edge["confidence"], "candidate");
        assert_eq!(edge["source"]["path"], "src/lib.rs");
        assert!(edge["citation"].is_string());
    }

    let first = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"kind":"function","limit":1}),
    );
    assert_eq!(first["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(first["truncated"], true);
    let second = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({
            "kind":"function","limit":1,"offset":first["nextOffset"],"snapshotId":first["snapshotId"]
        }),
    );
    assert_ne!(first["nodes"][0]["id"], second["nodes"][0]["id"]);
    let status = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(status["snapshotId"], analyzed["snapshotId"]);
    assert!(status["coverage"]["analyzedFiles"].as_u64().unwrap() >= 1);
    assert_eq!(atlas_files(&host), before_files);
    assert_eq!(host.view_messages(), before_messages);
    assert_eq!(host.timers(), before_timers);
    assert!(host.process_runs().is_empty());
    assert!(host.requests().is_empty());
}

#[test]
fn disk_source_wins_over_unsaved_editor_text() {
    let (host, mut plugin) = setup();
    host.open_editor(
        &format!("{ROOT}/src/lib.rs"),
        "rust",
        "pub fn unsaved_only() {}\n",
        &[(0, 0, 0, 0)],
    );
    let result = analyze(&mut plugin, &host);
    assert_eq!(result["sourceKind"], "disk");
    assert_eq!(symbol(&result, "greet")["source"]["unsaved"], false);
    let unsaved = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"unsaved_only","exact":true}),
    );
    assert!(unsaved["nodes"].as_array().unwrap().is_empty());
    assert_eq!(host.editor_text(), "pub fn unsaved_only() {}\n");
}

#[test]
fn source_changes_reject_pinned_results_and_automatically_refresh_unpinned_queries() {
    let (host, mut plugin) = setup();
    let old = analyze(&mut plugin, &host);
    host.add_file("src/lib.rs", "pub fn renamed() {}\n");
    let stale = error(
        &mut plugin,
        &host,
        "atlas_query",
        json!({
            "query":"greet","snapshotId":old["snapshotId"]
        }),
    );
    assert!(stale.contains("STALE_SOURCE"), "{stale}");
    let fresh = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"renamed","exact":true}),
    );
    assert_eq!(fresh["nodes"].as_array().unwrap().len(), 1);
    assert_ne!(fresh["snapshotId"], old["snapshotId"]);
    assert!(
        call(
            &mut plugin,
            &host,
            "atlas_query",
            json!({"query":"greet","exact":true})
        )["nodes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let stale = error(
        &mut plugin,
        &host,
        "atlas_get_callees",
        json!({
            "nodeId":symbol(&old,"greet")["id"],"snapshotId":old["snapshotId"]
        }),
    );
    assert!(
        stale.contains("STALE_SNAPSHOT") || stale.contains("STALE_SOURCE"),
        "{stale}"
    );
}

#[test]
fn empty_relations_preserve_coverage_and_differ_from_unknown_symbols() {
    let (host, mut plugin) = setup();
    let analyzed = analyze(&mut plugin, &host);
    let helper = symbol(&analyzed, "helper");
    let result = call(
        &mut plugin,
        &host,
        "atlas_get_callees",
        json!({"nodeId":helper["id"]}),
    );
    assert_eq!(result["total"], 0);
    assert_eq!(result["edges"], json!([]));
    assert_eq!(result["coverage"]["complete"], false);
    assert!(
        error(
            &mut plugin,
            &host,
            "atlas_get_callers",
            json!({"nodeId":"missing-node"})
        )
        .contains("NODE_NOT_FOUND")
    );
}

#[test]
fn independent_explicit_files_accumulate_in_one_bounded_snapshot() {
    let (host, mut plugin) = setup();
    host.add_file("first.py", "def alpha():\n    return 1\n");
    host.add_file("second.py", "def beta():\n    return 2\n");
    let first = call(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"first.py"}),
    );
    assert_eq!(symbol(&first, "alpha")["source"]["path"], "first.py");
    let second = call(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"second.py"}),
    );
    assert_ne!(first["snapshotId"], second["snapshotId"]);
    let combined = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"language":"python","kind":"function"}),
    );
    assert_eq!(symbol(&combined, "alpha")["source"]["path"], "first.py");
    assert_eq!(symbol(&combined, "beta")["source"]["path"], "second.py");
    assert!(combined["coverage"]["analyzedFiles"].as_u64().unwrap() >= 2);
    assert_eq!(combined["coverage"]["complete"], false);
}

#[test]
fn unsafe_paths_are_rejected_before_source_reads() {
    let (host, mut plugin) = setup();
    let files = atlas_files(&host);
    for path in [
        "../outside.rs",
        "/outside.rs",
        "C:\\outside.rs",
        "\\\\server\\share\\source.rs",
        "src/../lib.rs",
        "src/./lib.rs",
        "src/lib.rs:secret",
        "src/lib.rs.",
        "src/lib.rs ",
        "src//lib.rs",
    ] {
        let failure = error(
            &mut plugin,
            &host,
            "atlas_analyze_file",
            json!({"path":path}),
        );
        assert!(failure.contains("INVALID_PATH"), "{path}: {failure}");
    }
    host.add_file(".env", "TEST_FAKE_SECRET=not-a-real-secret\n");
    let failure = error(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":".env"}),
    );
    assert!(
        failure.contains("SENSITIVE_PATH") || failure.contains("UNSUPPORTED_SOURCE"),
        "{failure}"
    );
    assert_eq!(atlas_files(&host), files);
}

#[test]
fn analysis_exclusions_apply_without_requiring_ai_configuration() {
    let (host, mut plugin) = setup();
    let mut config = AtlasConfig {
        project_id: stable_id("project", ROOT),
        ..Default::default()
    };
    config.analysis.exclude.push("**/private*.rs".into());
    config.ai.mode = "disabled".into();
    config.ai.provider_id.clear();
    config.ai.endpoint = "invalid-unused-endpoint".into();
    config.ai.model.clear();
    host.add_dir(".atlas");
    host.add_file(".atlas/config.toml", &toml::to_string(&config).unwrap());
    host.add_file("src/private_service.rs", "pub fn private_service() {}\n");
    let persisted = atlas_files(&host);
    let failure = error(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"src/private_service.rs"}),
    );
    assert!(failure.contains("FILE_EXCLUDED"), "{failure}");
    assert_eq!(
        symbol(&analyze(&mut plugin, &host), "greet")["source"]["path"],
        "src/lib.rs"
    );
    assert_eq!(atlas_files(&host), persisted);
    assert!(host.storage().is_empty());
    assert!(host.requests().is_empty());
}

#[test]
fn project_identity_is_bound_to_each_invocation() {
    let (host, mut plugin) = setup();
    let old = analyze(&mut plugin, &host);
    assert!(
        error(
            &mut plugin,
            &host,
            "atlas_query",
            json!({"projectId":"wrong-project"})
        )
        .contains("PROJECT_MISMATCH")
    );
    host.set_project_root(Some("/another-project"));
    host.add_dir("/another-project/src");
    host.add_file(
        "/another-project/src/lib.rs",
        "pub fn second_project_only() {}\n",
    );
    let next = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_ne!(next["projectId"], old["projectId"]);
    assert_eq!(next["snapshotId"], Value::Null);
    let failure = error(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"projectId":old["projectId"]}),
    );
    assert!(failure.contains("PROJECT_MISMATCH"), "{failure}");
    host.set_project_root(None);
    assert!(error(&mut plugin, &host, "atlas_status", json!({})).contains("NO_PROJECT"));
}

#[test]
fn invalid_types_unknown_fields_and_pagination_limits_fail_closed() {
    let (host, mut plugin) = setup();
    for (tool, payload) in [
        ("atlas_status", json!({"projectPath":"/outside"})),
        ("atlas_status", json!({"projectId":false})),
        (
            "atlas_analyze_file",
            json!({"path":"src/lib.rs","execute":true}),
        ),
        ("atlas_analyze_file", json!({"path":123})),
        ("atlas_query", json!({"limit":0})),
        ("atlas_query", json!({"limit":101})),
        ("atlas_query", json!({"offset":-1})),
        ("atlas_query", json!({"offset":1.5})),
        ("atlas_query", json!({"exact":"true"})),
        ("atlas_query", json!({"snapshotId":42})),
        ("atlas_get_callers", json!({"nodeId":null})),
        ("atlas_get_callees", json!({})),
    ] {
        let failure = error(&mut plugin, &host, tool, payload.clone());
        assert!(
            failure.contains("INVALID_REQUEST"),
            "{tool}({payload}): {failure}"
        );
    }
    assert!(
        plugin
            .call("atlas_status", "{", &host.invocation())
            .is_err()
    );
    assert!(
        plugin
            .call("atlas_query", "[]", &host.invocation())
            .is_err()
    );
    assert!(atlas_files(&host).is_empty());
}

// These fixture messages stay below the transport chunk threshold.
fn ui(
    plugin: &mut Main,
    host: &MockHost,
    kind: &str,
    mut payload: Value,
    binding: Option<&Value>,
) -> Value {
    if let Some(binding) = binding {
        payload["projectId"] = binding["projectId"].clone();
        payload["expectedSnapshotId"] = binding["graph"]["snapshotId"].clone();
    }
    let id = format!("mcp-isolation-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":kind,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let reply = host.view_messages()[before..]
        .iter()
        .map(|(_, raw)| serde_json::from_str::<Value>(raw).unwrap())
        .find(|reply| reply["requestId"] == id)
        .unwrap_or_else(|| panic!("missing UI reply for {kind}"));
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}

#[test]
fn mcp_reads_preserve_live_canvas_notes_and_running_analysis_task() {
    let (host, mut plugin) = setup();
    let catalog = ui(&mut plugin, &host, "ready", json!({}), None);
    let pending = catalog["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["pendingSource"]["path"] == "src/lib.rs")
        .unwrap();
    let analyzed = ui(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending["id"]}),
        Some(&catalog),
    );
    let greet = symbol(&analyzed["graph"], "greet");
    let noted = ui(
        &mut plugin,
        &host,
        "save-note",
        json!({
            "nodeId":greet["id"],"title":"Keep this note","body":"Existing reader note",
            "status":"draft","tags":["mcp-isolation"],"scope":"project-usage","author":"reader",
            "expectedRevision":analyzed["workspace"]["revision"],"createdAt":"2026-12-15T00:00:00Z"
        }),
        Some(&analyzed),
    );
    let mut view = noted["workspace"]["view"].clone();
    view["selectedNode"] = greet["id"].clone();
    view["pinned"] = json!([greet["id"]]);
    let saved = ui(
        &mut plugin,
        &host,
        "save-view",
        json!({"view":view,"expectedRevision":noted["workspace"]["revision"]}),
        Some(&noted),
    );
    let running = ui(
        &mut plugin,
        &host,
        "analyze-project",
        json!({}),
        Some(&saved),
    );
    assert_eq!(running["analysisTask"]["status"], "running");
    // analyze-project returns a task acknowledgement, not the full canvas state.
    // Capture the same complete UI state before and after the MCP calls.
    let before_live = ui(&mut plugin, &host, "ready", json!({}), None);
    assert!(before_live["graph"]["snapshotId"].is_string());
    assert_eq!(
        before_live["analysisTask"]["id"],
        running["analysisTask"]["id"]
    );
    assert_eq!(before_live["analysisTask"]["status"], "running");
    assert_eq!(
        before_live["workspace"]["view"]["selectedNode"],
        greet["id"]
    );
    assert!(
        !before_live["workspace"]["notes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let persisted = atlas_files(&host);
    let messages = host.view_messages();
    let timers = host.timers();
    let tasks = host.tasks().len();
    let storage = host.storage();

    call(&mut plugin, &host, "atlas_status", json!({}));
    analyze(&mut plugin, &host);
    let searched = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"greet","exact":true}),
    );
    call(
        &mut plugin,
        &host,
        "atlas_get_callees",
        json!({"nodeId":symbol(&searched,"greet")["id"]}),
    );
    assert_eq!(
        atlas_files(&host),
        persisted,
        "MCP must not rewrite archive, task or note files"
    );
    assert_eq!(
        host.view_messages(),
        messages,
        "MCP must not send canvas state or selection messages"
    );
    assert_eq!(
        host.timers(),
        timers,
        "MCP must not cancel or reschedule analysis"
    );
    assert_eq!(host.tasks().len(), tasks);
    assert_eq!(host.storage(), storage);

    let after = ui(&mut plugin, &host, "ready", json!({}), None);
    assert_eq!(after["analysisTask"], before_live["analysisTask"]);
    assert_eq!(after["analysisTask"]["status"], "running");
    assert_eq!(
        after["graph"], before_live["graph"],
        "the complete canvas graph must remain unchanged"
    );
    assert_eq!(
        after["workspace"], before_live["workspace"],
        "selected view, notes and revision must remain unchanged"
    );
    assert_eq!(atlas_files(&host), persisted);
}

#[test]
fn bounded_working_set_can_be_replaced_after_the_ninth_file() {
    let (host, mut plugin) = setup();
    for index in 0..9 {
        host.add_file(
            &format!("item_{index}.py"),
            &format!("def item_{index}():\n    return {index}\n"),
        );
    }
    for index in 0..8 {
        call(
            &mut plugin,
            &host,
            "atlas_analyze_file",
            json!({"path":format!("item_{index}.py")}),
        );
    }
    let full = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(full["cache"]["retainedFiles"].as_array().unwrap().len(), 8);
    let failure = error(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"item_8.py"}),
    );
    assert!(failure.contains("SOURCE_LIMIT"), "{failure}");
    let persisted = atlas_files(&host);
    let messages = host.view_messages();
    let reset = call(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"item_8.py","resetScope":true}),
    );
    assert_eq!(symbol(&reset, "item_8")["source"]["path"], "item_8.py");
    let status = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(status["cache"]["retainedFiles"], json!(["item_8.py"]));
    assert_eq!(status["currentSnapshotValid"], true);
    let previous = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"item_0","exact":true}),
    );
    assert_eq!(previous["nodes"], json!([]));
    assert_eq!(atlas_files(&host), persisted);
    assert_eq!(host.view_messages(), messages);
}

#[test]
fn status_survives_excluded_retained_sources_and_reset_scope_recovers() {
    let (host, mut plugin) = setup();
    host.add_file("previous.py", "def previous():\n    return 1\n");
    host.add_file("replacement.py", "def replacement():\n    return 2\n");
    call(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"previous.py"}),
    );
    let mut config = AtlasConfig {
        project_id: stable_id("project", ROOT),
        ..Default::default()
    };
    config.analysis.exclude.push("previous.py".into());
    host.add_dir(".atlas");
    host.add_file(".atlas/config.toml", &toml::to_string(&config).unwrap());
    let stale = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["currentSnapshotValid"], false);
    let recovered = call(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"replacement.py","resetScope":true}),
    );
    assert_eq!(
        symbol(&recovered, "replacement")["source"]["path"],
        "replacement.py"
    );
    let state = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(state["stale"], false);
    assert_eq!(state["currentSnapshotValid"], true);
    assert_eq!(state["cache"]["retainedFiles"], json!(["replacement.py"]));
}

#[test]
fn status_survives_deleted_retained_sources_and_reset_scope_recovers() {
    let (original_host, mut plugin) = setup();
    original_host.add_file("removed.py", "def removed():\n    return 1\n");
    call(
        &mut plugin,
        &original_host,
        "atlas_analyze_file",
        json!({"path":"removed.py"}),
    );
    // The SDK mock has no file-removal method. Replace the mock filesystem at
    // the same project root while retaining the actual plugin MCP session.
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_file("replacement.py", "def replacement():\n    return 2\n");
    let stale = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["currentSnapshotValid"], false);
    call(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"replacement.py","resetScope":true}),
    );
    let query = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"replacement","exact":true}),
    );
    assert_eq!(query["nodes"].as_array().unwrap().len(), 1);
    let recovered = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(recovered["stale"], false);
    assert_eq!(recovered["currentSnapshotValid"], true);
    assert_eq!(
        recovered["cache"]["retainedFiles"],
        json!(["replacement.py"])
    );
}

#[test]
fn identical_explicit_analysis_reuses_the_validated_memory_snapshot() {
    let (host, mut plugin) = setup();
    let initial = analyze(&mut plugin, &host);
    assert_eq!(initial["cacheHit"], false);
    let repeated = analyze(&mut plugin, &host);
    assert_eq!(repeated["cacheHit"], true);
    assert_eq!(repeated["snapshotId"], initial["snapshotId"]);
    assert_eq!(repeated["nodes"], initial["nodes"]);
    assert_eq!(repeated["edges"], initial["edges"]);
}

#[test]
fn newly_added_build_context_and_changed_config_invalidate_pinned_snapshots() {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file("src/lib.rs", SOURCE);
    let mut plugin = activate(&host);
    let standalone = analyze(&mut plugin, &host);
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"added-context\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    let failure = error(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"snapshotId":standalone["snapshotId"],"query":"greet"}),
    );
    assert!(failure.contains("STALE_SOURCE"), "{failure}");
    let with_manifest = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"greet","exact":true}),
    );
    assert_ne!(with_manifest["snapshotId"], standalone["snapshotId"]);
    assert_eq!(with_manifest["nodes"].as_array().unwrap().len(), 1);

    let mut config = AtlasConfig {
        project_id: stable_id("project", ROOT),
        ..Default::default()
    };
    config.analysis.features.push("mcp-test-feature".into());
    host.add_dir(".atlas");
    host.add_file(".atlas/config.toml", &toml::to_string(&config).unwrap());
    let failure = error(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"snapshotId":with_manifest["snapshotId"],"query":"greet"}),
    );
    assert!(failure.contains("STALE_SOURCE"), "{failure}");
    let configured = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"greet","exact":true}),
    );
    assert_ne!(configured["snapshotId"], with_manifest["snapshotId"]);
    assert_eq!(configured["nodes"].as_array().unwrap().len(), 1);
}

#[test]
fn parse_failures_do_not_count_file_evidence_as_successful_source_analysis() {
    let (host, mut plugin) = setup();
    host.add_file("src/lib.rs", "pub fn broken( {\n");
    let result = analyze(&mut plugin, &host);
    assert_eq!(result["coverage"]["analyzedFiles"], 0);
    assert_eq!(result["coverage"]["complete"], false);
    assert!(
        result["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["kind"] == "file" && node["source"]["path"] == "src/lib.rs")
    );
    assert!(!result["coverage"]["errors"].as_array().unwrap().is_empty());
}

#[test]
fn invalid_or_failed_scope_reset_preserves_the_previous_snapshot() {
    let (host, mut plugin) = setup();
    let original = analyze(&mut plugin, &host);
    let failure = error(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({
            "path":"src/unread.rs","resetScope":true,"snapshotId":original["snapshotId"]
        }),
    );
    assert!(failure.contains("INVALID_REQUEST"), "{failure}");
    let failure = error(
        &mut plugin,
        &host,
        "atlas_analyze_file",
        json!({"path":"missing.py","resetScope":true}),
    );
    assert!(failure.contains("NOT_FOUND"), "{failure}");
    let previous = call(
        &mut plugin,
        &host,
        "atlas_query",
        json!({"query":"greet","exact":true,"snapshotId":original["snapshotId"]}),
    );
    assert_eq!(previous["snapshotId"], original["snapshotId"]);
    assert_eq!(
        symbol(&previous, "greet")["id"],
        symbol(&original, "greet")["id"]
    );
    let status = call(&mut plugin, &host, "atlas_status", json!({}));
    assert_eq!(status["currentSnapshotValid"], true);
    assert_eq!(status["cache"]["retainedFiles"], json!(["src/lib.rs"]));
}

#[test]
fn oversized_optional_lock_is_reported_without_blocking_small_source_analysis() {
    let (host, mut plugin) = setup();
    host.add_file("Cargo.lock", &"#".repeat(600 * 1024));
    let result = analyze(&mut plugin, &host);
    assert_eq!(symbol(&result, "greet")["source"]["path"], "src/lib.rs");
    assert!(result["coverage"]["analyzedFiles"].as_u64().unwrap() >= 1);
    assert!(
        result["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message.as_str().is_some_and(|text| text
                .contains("lock-context-omitted")
                && text.contains("Cargo.lock")))
    );
    assert_eq!(result["coverage"]["complete"], false);
}

#[test]
fn workspace_tools_read_analyze_trace_and_commit_with_guards() {
    let (host, mut plugin) = setup();
    let id = call(&mut plugin, &host, "atlas_status", json!({}))["projectId"].clone();
    assert!(id.is_string());
    let req = |action: &str| json!({"action":action,"projectId":id});
    assert!(error(&mut plugin, &host, "atlas_workspace", req("notes")).contains("NO_WORKSPACE"));
    assert!(
        error(
            &mut plugin,
            &host,
            "atlas_analysis",
            json!({"action":"initialize","projectId":"wrong"})
        )
        .contains("PROJECT_MISMATCH")
    );
    let init = call(&mut plugin, &host, "atlas_analysis", req("initialize"));
    let catalog = call(&mut plugin, &host, "atlas_workspace", req("nodes"));
    let file = catalog["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["pendingSource"]["path"] == "src/lib.rs")
        .unwrap();
    let mut analyze = req("analyze-scope");
    analyze["nodeId"] = file["id"].clone();
    analyze["expectedSnapshotId"] = init["snapshotId"].clone();
    let done = call(&mut plugin, &host, "atlas_analysis", analyze);
    let mut node_query = req("nodes");
    node_query["limit"] = json!(100);
    let nodes = call(&mut plugin, &host, "atlas_workspace", node_query);
    let node = |name: &str| {
        nodes["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["name"] == name)
            .unwrap()["id"]
            .clone()
    };
    let mut pinned = req("path");
    pinned["expectedSnapshotId"] = done["snapshotId"].clone();
    pinned["nodeId"] = node("caller");
    pinned["targetId"] = node("helper");
    let traced = call(&mut plugin, &host, "atlas_graph", pinned.clone());
    assert_eq!(traced["data"]["path"].as_array().unwrap().len(), 2);
    pinned["expectedSnapshotId"] = json!("stale");
    assert!(error(&mut plugin, &host, "atlas_graph", pinned).contains("STALE_SOURCE"));
    let mut note = json!({"projectId":id,"expectedSnapshotId":done["snapshotId"],"expectedRevision":done["revision"],"action":"save-note","nodeId":node("greet"),"title":"MCP note","body":"Review","author":"reader"});
    assert!(error(&mut plugin, &host, "atlas_workspace", note.clone()).contains("INVALID_REQUEST"));
    let written = call(&mut plugin, &host, "atlas_records", note.clone());
    assert!(error(&mut plugin, &host, "atlas_records", note.clone()).contains("STALE_REVISION"));
    assert_eq!(
        call(&mut plugin, &host, "atlas_workspace", req("notes"))["data"]["items"][0]["title"],
        "MCP note"
    );
    note["expectedRevision"] = written["revision"].clone();
    note["action"] = json!("set-secret");
    assert!(error(&mut plugin, &host, "atlas_records", note).contains("INVALID_REQUEST"));
    let cfg = call(&mut plugin, &host, "atlas_workspace", req("config"));
    assert!(cfg["data"].get("ai").is_none());
    let export = call(&mut plugin, &host, "atlas_project", req("export"));
    assert!(
        export["data"]["projectPath"]
            .as_str()
            .unwrap()
            .starts_with(".atlas/exports/")
    );
    assert!(error(&mut plugin,&host,"atlas_project",json!({"action":"save-config","config":{"ai":{}},"expectedRevision":written["revision"],"projectId":id})).contains("INVALID_REQUEST"));
}

#[test]
fn live_tools_bound_traversal_and_manage_directory_tasks() {
    let (host, mut plugin) = setup();
    host.add_file(
        "src/lib.rs",
        "pub fn greet(){helper();}\nfn helper(){greet();}\n",
    );
    let id = call(&mut plugin, &host, "atlas_status", json!({}))["projectId"].clone();
    let init = call(
        &mut plugin,
        &host,
        "atlas_analysis",
        json!({"action":"initialize","projectId":id}),
    );
    let mut nodes = call(
        &mut plugin,
        &host,
        "atlas_workspace",
        json!({"action":"nodes","projectId":id,"limit":1}),
    );
    assert_eq!(nodes["data"]["nextOffset"], 1);
    nodes = call(
        &mut plugin,
        &host,
        "atlas_workspace",
        json!({"action":"nodes","projectId":id}),
    );
    let file = nodes["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["pendingSource"]["path"] == "src/lib.rs")
        .unwrap();
    let done = call(
        &mut plugin,
        &host,
        "atlas_analysis",
        json!({"projectId":id,"action":"analyze-current","nodeId":file["id"],"expectedSnapshotId":init["snapshotId"]}),
    );
    let set = call(
        &mut plugin,
        &host,
        "atlas_workspace",
        json!({"action":"nodes","projectId":id}),
    );
    let items = set["data"]["items"].as_array().unwrap();
    let greet = items.iter().find(|n| n["name"] == "greet").unwrap();
    for action in ["cycle", "impact", "context", "callers", "callees"] {
        let result = call(
            &mut plugin,
            &host,
            "atlas_graph",
            json!({"action":action,"projectId":id,"expectedSnapshotId":done["snapshotId"],"nodeId":greet["id"]}),
        );
        if action == "cycle" {
            assert_eq!(result["data"]["path"].as_array().unwrap().len(), 2)
        } else {
            assert!(!result["data"]["items"].as_array().unwrap().is_empty())
        }
    }
    let focus = call(
        &mut plugin,
        &host,
        "atlas_navigation",
        json!({"action":"focus-node","projectId":id,"expectedSnapshotId":done["snapshotId"],"nodeId":greet["id"]}),
    );
    assert_eq!(focus["data"]["selectedNodeId"], greet["id"]);
    let dir = items
        .iter()
        .find(|n| n["pendingSource"]["path"] == "src")
        .unwrap();
    let started = call(
        &mut plugin,
        &host,
        "atlas_analysis",
        json!({"action":"analyze-scope","projectId":id,"nodeId":dir["id"],"expectedSnapshotId":done["snapshotId"],"directoryAnalysis":true}),
    );
    let task = &started["data"]["task"]["analysisTask"];
    assert_eq!(task["status"], "running");
    let stopped = call(
        &mut plugin,
        &host,
        "atlas_analysis",
        json!({"action":"analysis-cancel","projectId":id,"taskId":task["id"]}),
    );
    assert_ne!(stopped["data"]["task"]["analysisTask"]["status"], "running");
}

#[test]
fn legacy_host_cannot_use_project_tools_even_with_forged_arguments() {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "storage"]);
    let mut plugin = activate(&host);
    let ctx = host.invocation();
    let status = plugin.call("atlas_status", "{}", &ctx).unwrap();
    assert!(status.contains("MCP_PROJECT_ROOT_ISOLATION_REQUIRED"));
    assert!(!status.contains("projectId"));
    for tool in include_str!("../plugin.toml")
        .split("[[contributes.mcpTools]]")
        .skip(1)
    {
        let name = tool.split('"').nth(1).unwrap();
        if name == "atlas_status" {
            continue;
        }
        let result = plugin.call(name, r#"{"mcp.project-root-isolation.v1":true}"#, &ctx);
        assert!(
            matches!(result,Err(openidea_plugin::Error::Denied(ref msg)) if msg.contains("MCP_PROJECT_ROOT_ISOLATION_REQUIRED")),
            "{name}"
        );
    }
}
