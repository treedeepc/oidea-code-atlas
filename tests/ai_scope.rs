//! 目录 AI 使用 MockHost；不访问真实模型、密钥或 IDE。
use openidea_plugin::{
    Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, ai, model::*};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(1);
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "agents",
    "vcs.read",
    "storage",
];
fn latest_binding(host: &MockHost) -> (String, String) {
    let messages = host.view_messages();
    for (_, raw) in messages.iter().rev() {
        let mut value: Value = serde_json::from_str(raw).unwrap();
        if value["type"] == "transport-chunk" {
            let transfer = value["data"]["transferId"].as_str().unwrap();
            let mut chunks = BTreeMap::new();
            for (_, raw) in messages
                .iter()
                .rev()
                .filter(|(_, raw)| raw.contains(transfer))
            {
                let piece: Value = serde_json::from_str(raw).unwrap();
                chunks.insert(
                    piece["data"]["index"].as_u64().unwrap(),
                    piece["data"]["chunk"].as_str().unwrap().to_string(),
                );
                if chunks.len() == value["data"]["total"].as_u64().unwrap() as usize {
                    break;
                }
            }
            let Ok(complete) = serde_json::from_str(&chunks.into_values().collect::<String>())
            else {
                continue;
            };
            value = complete;
        }
        let data = &value["data"];
        if let (Some(project), Some(snapshot)) = (
            data["projectId"].as_str(),
            data["graph"]["snapshotId"]
                .as_str()
                .or(data["snapshotId"].as_str()),
        ) {
            return (project.to_string(), snapshot.to_string());
        }
    }
    (String::new(), String::new())
}
fn send(plugin: &mut Main, host: &MockHost, kind: &str, mut payload: Value) -> Value {
    if kind != "ready" {
        let (project_id, snapshot_id) = latest_binding(host);
        let object = payload.as_object_mut().unwrap();
        object.entry("projectId").or_insert(json!(project_id));
        object
            .entry("expectedSnapshotId")
            .or_insert(json!(snapshot_id));
    }
    send_unbound(plugin, host, kind, payload)
}
fn send_unbound(plugin: &mut Main, host: &MockHost, kind: &str, payload: Value) -> Value {
    let id = format!("test-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":kind,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let messages = host.view_messages();
    let mut chunks: BTreeMap<usize, String> = BTreeMap::new();
    for (_, message) in &messages[before..] {
        assert!(
            message.len() < 8 * 1024 * 1024,
            "SDK 单条消息限制必须由桥主动遵守"
        );
        let value: Value = serde_json::from_str(message).unwrap();
        if value["requestId"] != id {
            continue;
        }
        if value["type"] == "transport-chunk" {
            chunks.insert(
                value["data"]["index"].as_u64().unwrap() as usize,
                value["data"]["chunk"].as_str().unwrap().into(),
            );
        } else {
            return value;
        }
    }
    assert!(!chunks.is_empty(), "no response for {kind}");
    serde_json::from_str(&chunks.into_values().collect::<String>()).unwrap()
}

fn success(plugin: &mut Main, host: &MockHost, kind: &str, payload: Value) -> Value {
    let reply = send(plugin, host, kind, payload);
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}
fn node(state: &Value, name: &str) -> Value {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["name"] == name)
        .unwrap_or_else(|| panic!("missing node {name}: {}", state["graph"]))
        .clone()
}

fn setup(files: usize, enabled: bool) -> (MockHost, Main, Value) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.add_dir("/project");
    host.add_dir("src");
    host.add_dir("src/converter");
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"scope-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", "pub mod converter;\n");
    host.add_file("src/converter/mod.rs", "pub fn convert() {}\n");
    host.add_file("src/unrelated.rs", "pub fn do_not_include() {}\n");
    for i in 1..files {
        host.add_file(
            &format!("src/converter/part_{i}.rs"),
            &format!("pub fn part_{i}() {{}}\n"),
        );
    }
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = success(&mut plugin, &host, "ready", json!({}));
    let mut config = state["workspace"]["config"].clone();
    config["ai"]["mode"] = json!(if enabled { "host-agent" } else { "disabled" });
    config["ai"]["providerId"] = json!("mock-scope-provider");
    let state = success(
        &mut plugin,
        &host,
        "save-config",
        json!({
            "config":config, "expectedRevision":state["workspace"]["revision"]
        }),
    );
    (host, plugin, state)
}
fn directory(state: &Value) -> Value {
    node(state, "converter")
}
fn start(plugin: &mut Main, host: &MockHost, state: &Value) -> Value {
    success(
        plugin,
        host,
        "ai-request",
        json!({
            "nodeIds":[directory(state)["id"]], "kind":"architecture",
            "question":"解释目录职责和入口，并标明未覆盖的实现", "createdAt":"2026-12-13T15:00:00+08:00"
        }),
    )
}
fn result_text(request: &Value) -> String {
    let anchor: SourceAnchor = serde_json::from_value(request["anchors"][0].clone()).unwrap();
    json!({"title":"目录解读","markdown":"有限原文证据，职责需人工核对。",
        "citations":[ai::anchor_key(&anchor)]})
    .to_string()
}

#[test]
fn unread_directory_prepares_real_bounded_sources_without_analyzing_or_crossing_scope() {
    let (host, mut plugin, before) = setup(24, true);
    let started = start(&mut plugin, &host, &before);
    let request: AiRequest = serde_json::from_value(started["request"].clone()).unwrap();
    assert_eq!(request.status, "handed-off");
    let binding = request.scope_binding.as_ref().unwrap();
    assert_eq!(binding.scopes[0].path, "src/converter");
    assert_eq!(binding.files_discovered, 24);
    assert_eq!(binding.evidence_files, 16);
    assert_eq!(binding.analyzed_files, 0);
    assert!(binding.sampled);
    assert!(
        request
            .anchors
            .iter()
            .all(|a| a.path.starts_with("src/converter/") && a.kind == "file")
    );
    let current = success(&mut plugin, &host, "ready", json!({}));
    assert_ne!(
        current["graph"]["snapshotId"],
        before["graph"]["snapshotId"]
    );
    assert_eq!(current["graph"]["coverage"]["filesAnalyzed"], 0);
    let graph: Graph = serde_json::from_value(current["graph"].clone()).unwrap();
    assert!(
        graph
            .nodes
            .iter()
            .filter(|n| n.source.is_some() && n.kind == "file")
            .all(|n| n.source_evidence_only)
    );
    let context = ai::request_context(&graph, &request).unwrap();
    assert_eq!(context["scope"]["analyzedFiles"], 0);
    assert!(context["sources"].as_array().unwrap().len() <= 16);
    assert!(context.to_string().len() <= 96 * 1024);
    assert_eq!(host.agent_tasks().len(), 1);
    assert!(host.requests().is_empty());
}

#[test]
fn scope_result_remains_on_directory_and_saves_note_to_explicit_real_source() {
    let (host, mut plugin, before) = setup(3, true);
    let started = start(&mut plugin, &host, &before);
    let request = &started["request"];
    let current = success(&mut plugin, &host, "ready", json!({}));
    let accepted = success(
        &mut plugin,
        &host,
        "ai-import-result",
        json!({
            "requestId":request["id"], "resultText":result_text(request),
            "expectedRevision":current["workspace"]["revision"]
        }),
    );
    assert_eq!(
        accepted["analysis"]["scopeBinding"],
        request["scopeBinding"]
    );
    let selected = success(
        &mut plugin,
        &host,
        "select-node",
        json!({"nodeId":directory(&before)["id"]}),
    );
    assert!(selected["node"]["source"].is_null());
    assert_eq!(selected["analyses"].as_array().unwrap().len(), 1);
    let saved = success(
        &mut plugin,
        &host,
        "save-analysis-note",
        json!({
            "analysisId":accepted["analysis"]["id"],"sourceIndex":0,
            "title":"目录职责笔记","body":"依据有限取样，后续核对未覆盖部分。","tags":["AI 解读"],
            "scope":"project-usage","author":"user","createdAt":"2026-12-13",
            "expectedRevision":accepted["workspace"]["revision"]
        }),
    );
    let note = &saved["workspace"]["notes"][0];
    assert_eq!(
        note["bindings"][0]["anchor"],
        accepted["analysis"]["anchors"][0]
    );
    assert_eq!(
        note["revisions"][0]["origin"],
        format!(
            "ai-analysis:{}",
            accepted["analysis"]["id"].as_str().unwrap()
        )
    );
}

#[test]
fn changed_real_source_rejects_late_directory_result() {
    let (host, mut plugin, before) = setup(1, true);
    let started = start(&mut plugin, &host, &before);
    let current = success(&mut plugin, &host, "ready", json!({}));
    host.add_file(
        "src/converter/mod.rs",
        "pub fn convert() { panic!(\"changed\") }\n",
    );
    let rejected = send(
        &mut plugin,
        &host,
        "ai-import-result",
        json!({
            "requestId":started["request"]["id"], "resultText":result_text(&started["request"]),
            "expectedRevision":current["workspace"]["revision"]
        }),
    );
    assert_eq!(rejected["error"]["code"], "STALE_SOURCE", "{rejected}");
}

#[test]
fn disabled_ai_does_not_prepare_scope_or_start_agent() {
    let (host, mut plugin, before) = setup(2, false);
    let reply = send(
        &mut plugin,
        &host,
        "ai-request",
        json!({
            "nodeIds":[directory(&before)["id"]],"kind":"explain","question":"解释目录"
        }),
    );
    assert_eq!(reply["error"]["code"], "AI_DISABLED", "{reply}");
    let current = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        current["graph"]["snapshotId"],
        before["graph"]["snapshotId"]
    );
    assert_eq!(current["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(host.agent_tasks().is_empty());
}

fn module_graph() -> Graph {
    let package = PackageIdentity {
        id: "package".into(),
        name: "scope-demo".into(),
        workspace: true,
        ..Default::default()
    };
    let source = |path: &str, symbol: &str, kind: &str| SourceAnchor {
        project_id: "project".into(),
        snapshot_id: "snapshot".into(),
        path: path.into(),
        symbol: symbol.into(),
        kind: kind.into(),
        package: package.clone(),
        content_hash: content_hash(path),
        excerpt: "pub fn convert() {}".into(),
        ..Default::default()
    };
    Graph {
        project: ProjectInfo {
            id: "project".into(),
            ..Default::default()
        },
        snapshot_id: "snapshot".into(),
        nodes: vec![
            GraphNode {
                id: "module".into(),
                kind: "module".into(),
                name: "converter".into(),
                package_id: package.id.clone(),
                source: Some(source("src/converter/mod.rs", "converter", "module")),
                parent_id: Some("function".into()),
                ..Default::default()
            },
            GraphNode {
                id: "function".into(),
                kind: "function".into(),
                name: "convert".into(),
                parent_id: Some("module".into()),
                source: Some(source("src/converter/mod.rs", "convert", "function")),
                ..Default::default()
            },
            GraphNode {
                id: "outside".into(),
                kind: "file".into(),
                name: "unrelated".into(),
                source: Some(source("src/outside.rs", "outside", "file")),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

#[test]
fn parsed_module_handles_cyclic_parent_links_and_never_adopts_outside_evidence() {
    let graph = module_graph();
    let mut request = ai::scope::make_request(
        &graph,
        &["module".into()],
        "explain",
        "模块",
        "now",
        0,
        (None, &[]),
    )
    .unwrap();
    assert_eq!(request.anchors.len(), 1);
    assert_eq!(request.anchors[0].path, "src/converter/mod.rs");
    let context = ai::request_context(&graph, &request).unwrap();
    assert_eq!(context["scope"]["scopes"][0]["kind"], "module");
    request.anchors[0] = graph.nodes[2].source.clone().unwrap();
    assert!(
        ai::request_context(&graph, &request)
            .unwrap_err()
            .starts_with("INVALID_AI_SCOPE")
    );
}

#[test]
fn imported_scope_cannot_claim_complete_coverage_or_rebind_identity() {
    let graph = module_graph();
    let mut request = ai::scope::make_request(
        &graph,
        &["module".into()],
        "summary",
        "",
        "now",
        0,
        (Some(20), &[]),
    )
    .unwrap();
    request.scope_binding.as_mut().unwrap().sampled = false;
    assert!(
        ai::scope::validate_request(&request)
            .unwrap_err()
            .starts_with("INVALID_AI_SCOPE")
    );
    request.scope_binding.as_mut().unwrap().sampled = true;
    request.scope_binding.as_mut().unwrap().scopes[0].path = "src/outside.rs".into();
    assert!(
        ai::request_context(&graph, &request)
            .unwrap_err()
            .starts_with("STALE_SOURCE")
    );
}

#[test]
fn inline_module_completion_uses_real_file_identity_and_excludes_context_only_files() {
    let mut graph = module_graph();
    let mut source = graph.nodes[0].source.clone().unwrap();
    source.kind = "file".into();
    source.symbol = source.path.clone();
    graph.nodes.push(GraphNode {
        id: "ancestor-file".into(),
        kind: "file".into(),
        source: Some(source),
        ..Default::default()
    });
    let complete = ai::scope::make_request(
        &graph,
        &["module".into()],
        "explain",
        "",
        "now",
        0,
        (None, &[]),
    )
    .unwrap();
    assert_eq!(complete.scope_binding.unwrap().analyzed_files, 1);
    graph.nodes.last_mut().unwrap().analysis_context_only = true;
    let context = ai::scope::make_request(
        &graph,
        &["module".into()],
        "explain",
        "",
        "now",
        0,
        (None, &[]),
    )
    .unwrap();
    assert_eq!(context.scope_binding.unwrap().analyzed_files, 0);
}

#[test]
fn empty_scope_and_old_requests_have_explicit_backward_compatible_behavior() {
    let mut graph = module_graph();
    graph.nodes.retain(|node| node.id == "module");
    graph.nodes[0].source = None;
    assert!(
        ai::scope::make_request(
            &graph,
            &["module".into()],
            "explain",
            "",
            "now",
            0,
            (None, &[])
        )
        .unwrap_err()
        .starts_with("SOURCE_UNAVAILABLE")
    );
    let old: AiRequest = serde_json::from_value(json!({
        "id":"old","projectId":"project","kind":"explain","question":"","graphSnapshotId":"snapshot",
        "anchors":[],"status":"failed","createdAt":"old"
    })).unwrap();
    assert!(old.scope_binding.is_none());
    ai::scope::validate_request(&old).unwrap();
}
