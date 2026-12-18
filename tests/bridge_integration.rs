use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{
    Event, FilesChanged, HttpResponse, Location, McpProvider, Plugin, Position, Range,
    mock::MockHost,
};
use openidea_plugin_treedeep_atlas::{Main, ai, model::SourceAnchor};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "/project";
const SOURCE: &str = "pub fn greet() { helper(); }\nfn helper() {}\nfn caller() { greet(); }\n";
const CAPS: &[&str] = &[
    "mcp.project-root-isolation.v1",
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "agents",
    "code.semantics",
    "vcs.read",
    "storage",
];
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn setup() -> (MockHost, Main, Value) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"bridge-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", SOURCE);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = success(&mut plugin, &host, "ready", json!({}));
    // ready 只建立目录索引。需要源码函数的旧核心链路必须经由公开消息
    // 明确分析目标文件，而不是依赖过去 ready 隐式全量分析的副作用。
    let pending = catalog["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["pendingSource"]["path"] == "src/lib.rs")
        .expect("ready should list src/lib.rs");
    let state = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({"nodeId":pending["id"]}),
    );
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "greet")
    );
    (host, plugin, state)
}

#[test]
fn ready_only_lists_sources_and_requires_explicit_analysis() {
    let host = MockHost::install().with_capabilities(CAPS);
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"bridge-demo\"\nversion=\"0.1.0\"\n",
    );
    host.add_file("src/lib.rs", SOURCE);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(catalog["analysisMode"], "on-demand");
    assert_eq!(catalog["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(
        catalog["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["pendingSource"]["path"] == "src/lib.rs")
    );
    assert!(
        catalog["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["name"] != "greet")
    );
    assert!(host.requests().is_empty());
}

// 经过真实 Views::handle 和 SDK MockHost 的消息管道，不直接调用内部实现冒充闭环。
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
fn current_stream_timer(host: &MockHost) -> String {
    ai::stream_timer(&latest_binding(host).0)
}
fn current_refresh_timer(host: &MockHost) -> String {
    openidea_plugin_treedeep_atlas::model::stable_id("atlas-refresh", &latest_binding(host).0)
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
// 显式从目录节点读取目标源码。AI 配置保存可能重建目录索引，
// 因此测试夹具必须重新走用户可调用的 analyze-scope 消息入口。
fn with_greet(plugin: &mut Main, host: &MockHost, state: Value) -> Value {
    if state["graph"]["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.iter().any(|node| node["name"] == "greet"))
    {
        return state;
    }
    let pending = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["pendingSource"]["path"] == "src/lib.rs")
        .expect("ready must list src/lib.rs before explicit analysis");
    success(
        plugin,
        host,
        "analyze-scope",
        json!({"nodeId":pending["id"]}),
    )
}
// 各种历史测试对“刷新并完成源码分析”的需求必须走真实 View Message。
// ready/refresh 不再隐式分析；普通索引加载绝不调用本辅助函数。
fn analyzed_file(plugin: &mut Main, host: &MockHost, state: Value, path: &str) -> Value {
    let source_node = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["source"]["path"] == path && node["kind"] == "file");
    if source_node.is_some() {
        return state;
    }
    let target = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["pendingSource"]["path"] == path)
        .unwrap_or_else(|| panic!("catalog does not contain {path}"));
    success(
        plugin,
        host,
        "analyze-scope",
        json!({"nodeId":target["id"]}),
    )
}

fn reread_file(plugin: &mut Main, host: &MockHost, path: &str) -> Value {
    let catalog = success(plugin, host, "refresh", json!({}));
    analyzed_file(plugin, host, catalog, path)
}

// 只用于过去明确依赖全项目源码/预算结果的旧测试。
// 以公开请求启动，逐个触发宿主计时器；ready 仍然只读取状态。
fn analyze_whole_project(plugin: &mut Main, host: &MockHost) -> Value {
    let mut state = success(plugin, host, "analyze-project", json!({}));
    for _ in 0..100 {
        if state["analysisTask"]["status"] != "running" {
            return state;
        }
        let id = state["analysisTask"]["id"]
            .as_str()
            .expect("full project analysis task id");
        let timer = openidea_plugin_treedeep_atlas::model::stable_id("atlas-batch", id);
        plugin.handle_events(
            &[host.fire_timer(&timer).expect("scheduled analysis batch")],
            &host.invocation(),
        );
        state = success(plugin, host, "ready", json!({}));
    }
    panic!("explicit project analysis did not finish within 100 test batches")
}

fn host_ai(plugin: &mut Main, host: &MockHost, state: &Value) -> Value {
    let mut config = state["workspace"]["config"].clone();
    config["ai"]["mode"] = json!("host-agent");
    config["ai"]["providerId"] = json!("user-chosen-provider");
    let saved = success(
        plugin,
        host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    with_greet(plugin, host, saved)
}
fn start_ai(plugin: &mut Main, host: &MockHost, state: &Value) -> Value {
    success(
        plugin,
        host,
        "ai-request",
        json!({"nodeIds":[node(state,"greet")["id"]],
        "kind":"explain","question":"解释函数边界","createdAt":"2026-12-11T00:00:00Z"}),
    )
}
fn submission(request: &Value) -> Value {
    let anchor: SourceAnchor = serde_json::from_value(request["anchors"][0].clone()).unwrap();
    json!({"projectId":request["projectId"],"requestId":request["id"],"graphSnapshotId":request["graphSnapshotId"],
        "title":"函数说明","markdown":"源码事实：函数调用 helper。推断：这是入口辅助逻辑。","citations":[ai::anchor_key(&anchor)]})
}
fn note_payload(state: &Value) -> Value {
    json!({"nodeId":node(state,"greet")["id"],"title":"阅读笔记","body":"需要检查边界",
        "status":"draft","tags":["review"],"scope":"project-usage","author":"reader",
        "expectedRevision":state["workspace"]["revision"],"createdAt":"2026-12-11T00:00:00Z"})
}

#[test]
fn real_view_bridge_analyzes_and_rejects_no_project() {
    let (host, mut plugin, state) = setup();
    assert_eq!(state["projectRoot"], ROOT);
    assert_eq!(state["graph"]["project"]["language"], "rust");
    assert!(!state["graph"]["nodes"].as_array().unwrap().is_empty());
    assert!(host.process_runs().is_empty(), "默认不能运行 Cargo");
    assert!(host.requests().is_empty(), "打开工作区不能调用模型");
    assert!(host.path_subscriptions().contains_key("document-changed"));
    plugin
        .run_command("open", &host.invocation(), None)
        .unwrap();
    assert_eq!(host.revealed_views().last().unwrap(), "atlas");
    host.set_project_root(None);
    assert_eq!(
        send(&mut plugin, &host, "ready", json!({}))["error"]["code"],
        "NO_PROJECT"
    );
}

#[test]
fn source_preview_open_and_unsaved_snapshot_are_real() {
    let (host, mut plugin, state) = setup();
    let selected = node(&state, "greet");
    let preview = success(
        &mut plugin,
        &host,
        "select-node",
        json!({"nodeId":selected["id"]}),
    );
    assert_eq!(preview["source"]["text"], SOURCE);
    assert_eq!(preview["source"]["available"], true);
    success(
        &mut plugin,
        &host,
        "open-source",
        json!({"nodeId":selected["id"]}),
    );
    assert_eq!(host.opened_locations()[0].0, "/project/src/lib.rs");
    host.open_editor(
        "/project/src/lib.rs",
        "rust",
        "pub fn greet() { /* dirty */ }\n",
        &[(0, 8, 0, 8)],
    );
    let refreshed = reread_file(&mut plugin, &host, "src/lib.rs");
    assert_eq!(node(&refreshed, "greet")["source"]["unsaved"], true);
    plugin
        .run_command("focus-current", &host.invocation(), None)
        .unwrap();
}

#[test]
fn writes_append_notes_conflicts_preserve_and_restart_restores() {
    let (host, mut plugin, state) = setup();
    let saved = success(&mut plugin, &host, "save-note", note_payload(&state));
    assert_eq!(saved["workspace"]["notes"].as_array().unwrap().len(), 1);
    let mut edit = note_payload(&saved);
    edit["noteId"] = saved["workspace"]["notes"][0]["id"].clone();
    edit["body"] = json!("新增理解，不覆盖旧修订");
    let revised = success(&mut plugin, &host, "save-note", edit);
    assert_eq!(
        revised["workspace"]["notes"][0]["revisions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        send(&mut plugin, &host, "save-note", note_payload(&state))["error"]["code"],
        "STALE_REVISION"
    );
    let mut restarted = Main::default();
    let restored = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(
        restored["workspace"]["notes"][0]["revisions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let exported = success(&mut restarted, &host, "export", json!({}));
    let project = host.invocation().project().unwrap();
    assert!(
        project
            .read_file(exported["projectPath"].as_str().unwrap())
            .is_ok()
    );
}

#[test]
fn denied_save_never_changes_in_memory_revision_or_notes() {
    let (host, mut plugin, state) = setup();
    // 只拒绝项目写入；全局模型读取不属于本用例的拒绝目标。
    let host = host.with_capabilities(&["project.read", "editor.read", "events", "storage"]);
    let reply = send(&mut plugin, &host, "save-note", note_payload(&state));
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["error"]["code"], "PERMISSION_DENIED");
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        after["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert!(after["workspace"]["notes"].as_array().unwrap().is_empty());
}

#[test]
fn excludes_atlas_and_marks_source_events_without_own_save_loop() {
    let (host, mut plugin, _) = setup();
    host.add_file(".atlas/should-not-scan.rs", "fn atlas_private() {}");
    let state = reread_file(&mut plugin, &host, "src/lib.rs");
    assert!(
        !state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["name"] == "atlas_private")
    );
    plugin.handle_events(
        &[Event::FilesChanged(FilesChanged {
            project: Some(ROOT.into()),
            modified: vec!["/project/.atlas/notes/fake.rs".into()],
            ..Default::default()
        })],
        &host.invocation(),
    );
    assert!(!host.timers().contains_key(&current_refresh_timer(&host)));
    plugin.handle_events(
        &[Event::FilesChanged(FilesChanged {
            project: Some(ROOT.into()),
            modified: vec!["/project/src/lib.rs".into()],
            ..Default::default()
        })],
        &host.invocation(),
    );
    assert!(host.timers().contains_key(&current_refresh_timer(&host)));
    let selected = send(
        &mut plugin,
        &host,
        "select-node",
        json!({"nodeId":node(&state,"greet")["id"]}),
    );
    assert_eq!(selected["data"]["source"]["historical"], true);
}

#[test]
fn semantic_results_use_utf16_locations_and_confirmed_evidence() {
    let (host, mut plugin, state) = setup();
    host.set_lsp_references(
        ROOT,
        "/project/src/lib.rs",
        Position::new(0, 7),
        vec![Location {
            path: "/project/src/lib.rs".into(),
            range: Range::new(Position::new(2, 14), Position::new(2, 19)),
        }],
    );
    let result = success(
        &mut plugin,
        &host,
        "semantic",
        json!({"nodeId":node(&state,"greet")["id"],"kind":"references"}),
    );
    assert_eq!(result["added"], 1);
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        state["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["kind"] == "references"
                && edge["confidence"] == "confirmed"
                && edge["evidence"]
                    .as_str()
                    .unwrap()
                    .starts_with("LSP references"))
    );
}

#[test]
fn host_prefill_requires_user_provider_and_mcp_submission_is_idempotent() {
    let (host, mut plugin, state) = setup();
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-request",
            json!({
        "nodeIds":[node(&state,"greet")["id"]],"kind":"explain"})
        )["error"]["code"],
        "AI_CONFIG"
    );
    let configured = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &configured);
    assert_eq!(started["delivery"], "host-prefill");
    assert_eq!(started["request"]["status"], "handed-off");
    assert_eq!(host.agent_tasks()[0].provider, "user-chosen-provider");
    assert!(host.requests().is_empty());
    let request = &started["request"];
    let context: Value = serde_json::from_str(
        &plugin
            .call(
                "atlas_context",
                &json!({"projectId":request["projectId"],"requestId":request["id"]}).to_string(),
                &host.invocation(),
            )
            .unwrap(),
    )
    .unwrap();
    assert!(
        context["sources"][0]["anchor"]["excerpt"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    let body = submission(request);
    let first: Value = serde_json::from_str(
        &plugin
            .call("atlas_submit", &body.to_string(), &host.invocation())
            .unwrap(),
    )
    .unwrap();
    let repeated: Value = serde_json::from_str(
        &plugin
            .call("atlas_submit", &body.to_string(), &host.invocation())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(first["revision"], repeated["revision"]);
    assert_eq!(first["analysis"]["id"], repeated["analysis"]["id"]);
    let mut changed = body.clone();
    changed["markdown"] = json!("不同的重复结果");
    assert!(
        plugin
            .call("atlas_submit", &changed.to_string(), &host.invocation())
            .unwrap_err()
            .to_string()
            .contains("REQUEST_ALREADY_COMPLETED")
    );
    let mut wrong = body;
    wrong["projectId"] = json!("another-project");
    assert!(
        plugin
            .call("atlas_submit", &wrong.to_string(), &host.invocation())
            .unwrap_err()
            .to_string()
            .contains("PROJECT_MISMATCH")
    );
}

#[test]
fn cancelled_and_changed_source_reject_late_host_results() {
    let (host, mut plugin, state) = setup();
    let configured = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &configured);
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":started["request"]["id"]}),
    );
    assert!(
        plugin
            .call(
                "atlas_submit",
                &submission(&started["request"]).to_string(),
                &host.invocation()
            )
            .unwrap_err()
            .to_string()
            .contains("REQUEST_CANCELLED")
    );
    let state = success(&mut plugin, &host, "ready", json!({}));
    let other = start_ai(&mut plugin, &host, &state);
    host.add_file("src/lib.rs", "pub fn greet() { /* source changed */ }\n");
    assert!(
        plugin
            .call(
                "atlas_submit",
                &submission(&other["request"]).to_string(),
                &host.invocation()
            )
            .unwrap_err()
            .to_string()
            .contains("STALE_SOURCE")
    );
}

fn compatible(
    host: MockHost,
    plugin: &mut Main,
    state: &Value,
    response: impl Fn(&str) -> Vec<u8> + 'static,
) -> (MockHost, Value) {
    let host = host.with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "events",
        "net:model.example",
        "secrets",
        "storage",
    ]);
    host.declare_secret(ai::SECRET_NAME);
    host.set_secret(ai::SECRET_NAME, "test-only-not-a-real-credential");
    let anchor: SourceAnchor =
        serde_json::from_value(node(state, "greet")["source"].clone()).unwrap();
    let citation = ai::anchor_key(&anchor);
    host.on_fetch(move |request| {
        assert_eq!(request.timeout_ms, Some(30_000));
        assert!(
            request
                .headers
                .iter()
                .any(|(name, value)| name == "Authorization"
                    && value == "Bearer test-only-not-a-real-credential")
        );
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: response(&citation),
        })
    });
    let mut config = state["workspace"]["config"].clone();
    config["ai"]["mode"] = json!("compatible-api");
    config["ai"]["endpoint"] = json!("https://model.example/v1/chat/completions");
    config["ai"]["model"] = json!("mock-only-model");
    let state = success(
        plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    // 保存兼容 API 配置后，按需目录图需要显式恢复源码证据。
    let state = with_greet(plugin, &host, state);
    (host, state)
}
fn sse_result(citation: &str) -> Vec<u8> {
    let result =
        json!({"title":"流式结果","markdown":"源码事实与 AI 推断分开。","citations":[citation]})
            .to_string();
    format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"delta":{"content":result}}]})
    )
    .into_bytes()
}

#[test]
fn compatible_sse_completes_on_timer_and_secret_stays_out_of_workspace() {
    let (host, mut plugin, state) = setup();
    let (host, state) = compatible(host, &mut plugin, &state, sse_result);
    let started = start_ai(&mut plugin, &host, &state);
    assert_eq!(started["request"]["status"], "streaming");
    let timer = host.fire_timer(&current_stream_timer(&host)).unwrap();
    plugin.handle_events(&[timer], &host.invocation());
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["workspace"]["requests"][0]["status"], "completed");
    assert_eq!(
        state["workspace"]["analyses"][0]["origin"],
        "compatible-api"
    );
    assert!(
        !state
            .to_string()
            .contains("test-only-not-a-real-credential")
    );
    assert!(!host.timers().contains_key(&current_stream_timer(&host)));
}

#[test]
fn compatible_connections_use_background_budget_and_release_task_after_headers() {
    for continued in [false, true] {
        let (host, mut plugin, state, pending) = if continued {
            let (host, plugin, state, pending) = api_pending_fixture();
            (
                api_network_capabilities(host, true),
                plugin,
                state,
                Some(pending),
            )
        } else {
            let (host, mut plugin, state) = setup();
            let (host, state) = compatible(host, &mut plugin, &state, sse_result);
            (host, plugin, state, None)
        };
        let tasks_before = host.tasks().len();
        host.on_fetch(move |_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/event-stream".into())],
                body: sse_result("source-test"),
            })
        });
        if let Some(pending) = pending {
            plugin
                .run_command(
                    "continue-api-request",
                    &host.invocation(),
                    pending["id"].as_str(),
                )
                .unwrap();
        } else {
            let started = start_ai(&mut plugin, &host, &state);
            assert_eq!(started["request"]["status"], "streaming");
        }
        assert_eq!(host.requests().len(), 1);
        let tasks = host.tasks();
        assert!(
            tasks[tasks_before..].iter().any(|task| task
                .reports
                .iter()
                .any(|(_, _, message)| message.as_deref() == Some("正在连接模型服务"))),
            "model connection must report under the public background-task budget"
        );
        assert_eq!(host.requests()[0].timeout_ms, Some(30_000));
        assert!(
            tasks.iter().all(|task| task.ended),
            "stream polling must not retain a synchronous background task"
        );
    }
}

#[test]
fn failed_model_connection_releases_task_without_automatic_retry() {
    for continued in [false, true] {
        let (host, mut plugin, state, pending) = if continued {
            let (host, plugin, state, pending) = api_pending_fixture();
            (
                api_network_capabilities(host, true),
                plugin,
                state,
                Some(pending),
            )
        } else {
            let (host, mut plugin, state) = setup();
            let (host, state) = compatible(host, &mut plugin, &state, sse_result);
            (host, plugin, state, None)
        };
        let tasks_before = host.tasks().len();
        host.on_fetch(move |_| {
            Ok(HttpResponse {
                status: 503,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: b"{}".to_vec(),
            })
        });
        if let Some(pending) = pending {
            let error = plugin
                .run_command(
                    "continue-api-request",
                    &host.invocation(),
                    pending["id"].as_str(),
                )
                .unwrap_err();
            assert!(error.to_string().contains("AI_HTTP"));
        } else {
            let reply = send(
                &mut plugin,
                &host,
                "ai-request",
                json!({"nodeIds":[node(&state, "greet")["id"]], "kind":"explain", "question":"Explain this function"}),
            );
            assert_eq!(reply["error"]["code"], "AI_HTTP");
        }
        assert_eq!(host.requests().len(), 1);
        let tasks = host.tasks();
        assert!(tasks.len() > tasks_before);
        assert!(tasks.iter().all(|task| task.ended));
        let state = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(state["workspace"]["requests"][0]["status"], "failed");
        assert!(
            state["workspace"]["analyses"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(host.timers().keys().all(|key| !key.starts_with("atlas-ai")));
    }
}

#[test]
fn global_model_save_immediately_drives_the_selected_model_and_secret() {
    let (host, mut plugin, state) = setup();
    let (host, state) = compatible(host, &mut plugin, &state, sse_result);
    let anchor: SourceAnchor =
        serde_json::from_value(node(&state, "greet")["source"].clone()).unwrap();
    let citation = ai::anchor_key(&anchor);
    success(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({
            "ai":{"mode":"compatible-api", "endpoint":"https://model.example/v1/responses",
                "model":"new-global-model", "secretName":ai::SECRET_NAME},
            "secretValue":"replacement-fixture-only"
        }),
    );
    host.on_fetch(move |request| {
        assert_eq!(request.url, "https://model.example/v1/responses");
        let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["model"], "new-global-model");
        assert!(
            request
                .headers
                .iter()
                .any(|(name, value)| name == "Authorization"
                    && value == "Bearer replacement-fixture-only")
        );
        let result =
            json!({"title":"Global model roundtrip", "markdown":"The selected model is effective.",
            "citations":[citation]})
            .to_string();
        let response = json!({"type":"response.completed", "response":{
            "status":"completed", "error":null, "incomplete_details":null,
            "output":[{"type":"message", "role":"assistant", "status":"completed",
                "content":[{"type":"output_text", "text":result}]}]
        }});
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: format!("event: response.completed\ndata: {response}\n\n").into_bytes(),
        })
    });
    let started = start_ai(&mut plugin, &host, &state);
    assert_eq!(started["request"]["status"], "streaming");
    let timer = host.fire_timer(&current_stream_timer(&host)).unwrap();
    plugin.handle_events(&[timer], &host.invocation());
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["workspace"]["requests"][0]["status"], "completed");
    assert_eq!(
        state["workspace"]["analyses"][0]["title"],
        "Global model roundtrip"
    );
    assert_eq!(host.requests().len(), 1);
    assert!(!state.to_string().contains("replacement-fixture-only"));
    assert!(
        host.storage()
            .values()
            .all(|value| !value.contains("replacement-fixture-only"))
    );
}

#[test]
fn compatible_cancel_and_malformed_stream_do_not_save_an_analysis() {
    let (host, mut plugin, state) = setup();
    let (host, state) = compatible(host, &mut plugin, &state, sse_result);
    let started = start_ai(&mut plugin, &host, &state);
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":started["request"]["id"]}),
    );
    plugin.handle_events(
        &[Event::Timer(current_stream_timer(&host))],
        &host.invocation(),
    );
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        after["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    host.on_fetch(|_| {
        Ok(HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            body: b"data: {bad-json}\n\n".to_vec(),
        })
    });
    let started = start_ai(&mut plugin, &host, &after);
    plugin.handle_events(
        &[host.fire_timer(&current_stream_timer(&host)).unwrap()],
        &host.invocation(),
    );
    let after = success(&mut plugin, &host, "ready", json!({}));
    let request = after["workspace"]["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == started["request"]["id"])
        .unwrap();
    assert_eq!(request["status"], "failed");
    assert!(
        after["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn compatible_late_stream_checks_live_hash_even_without_file_event() {
    let (host, mut plugin, state) = setup();
    let (host, state) = compatible(host, &mut plugin, &state, sse_result);
    start_ai(&mut plugin, &host, &state);
    host.add_file(
        "src/lib.rs",
        "pub fn greet() { /* changed before commit */ }\n",
    );
    plugin.handle_events(
        &[host.fire_timer(&current_stream_timer(&host)).unwrap()],
        &host.invocation(),
    );
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["workspace"]["requests"][0]["status"], "failed");
    assert!(
        state["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn metadata_requires_explicit_opt_in_and_denied_process_falls_back_honestly() {
    let (host, mut plugin, state) = setup();
    assert!(host.process_runs().is_empty());
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["useCargoMetadata"] = json!(true);
    success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    assert!(
        host.process_runs().is_empty(),
        "保存配置也不能隐式运行 cargo"
    );
    let state = analyze_whole_project(&mut plugin, &host);
    assert!(state["warnings"].as_array().unwrap().iter().any(|warning| {
        warning.as_str().unwrap().contains("Cargo metadata")
            && warning.as_str().unwrap().contains("process:cargo")
    }));
    assert!(!state["graph"]["nodes"].as_array().unwrap().is_empty());
}

#[test]
fn large_unicode_source_uses_lossless_bounded_transport_chunks() {
    let (host, mut plugin, state) = setup();
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["maxFileBytes"] = json!(2 * 1024 * 1024);
    success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    let source = format!("// {}\npub fn greet() {{}}\n", "源码🙂".repeat(110_000));
    host.add_file("src/lib.rs", &source);
    let state = reread_file(&mut plugin, &host, "src/lib.rs");
    let before = host.view_messages().len();
    let preview = success(
        &mut plugin,
        &host,
        "select-node",
        json!({"nodeId":node(&state,"greet")["id"]}),
    );
    assert_eq!(preview["source"]["text"], source);
    let messages = host.view_messages();
    assert!(
        messages[before..].iter().any(
            |(_, raw)| serde_json::from_str::<Value>(raw).unwrap()["type"] == "transport-chunk"
        )
    );
}

#[test]
fn ai_context_budget_keeps_source_once_and_rejects_unknown_citations() {
    use openidea_plugin_treedeep_atlas::model::*;
    let excerpt = "中🙂".repeat(50_000);
    let anchor = SourceAnchor {
        project_id: "p".into(),
        snapshot_id: "s".into(),
        excerpt: excerpt.clone(),
        ..Default::default()
    };
    let graph = Graph {
        project: ProjectInfo {
            id: "p".into(),
            ..Default::default()
        },
        snapshot_id: "s".into(),
        nodes: vec![GraphNode {
            id: "n".into(),
            source: Some(anchor.clone()),
            ..Default::default()
        }],
        edges: vec![GraphEdge {
            from: "n".into(),
            to: "n".into(),
            source: Some(anchor.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let request = AiRequest {
        id: "r".into(),
        project_id: "p".into(),
        graph_snapshot_id: "s".into(),
        anchors: vec![anchor],
        ..Default::default()
    };
    let context = ai::request_context(&graph, &request).unwrap();
    assert!(context.to_string().len() < 96 * 1024);
    assert_eq!(context["sources"][0]["anchor"]["excerpt"], "");
    assert!(context["sources"][0]["excerpt"].as_str().unwrap().len() <= 8 * 1024);
    let invalid = ai::AiResult {
        architecture: None,
        title: "标题".into(),
        markdown: "内容".into(),
        citations: vec!["invented".into()],
    };
    assert!(
        ai::validate_result(&invalid, &request)
            .unwrap_err()
            .starts_with("INVALID_CITATION")
    );
}

#[test]
fn historical_reading_remains_editable_without_rebinding_original_sources() {
    let (host, mut plugin, state) = setup();
    let anchor = node(&state, "greet")["source"].clone();
    let record = json!({"id":"","title":"历史阅读","question":"原始边界","anchors":[anchor.clone()],
        "summary":"初始理解","candidateChanges":[],"constraints":[],"verificationClues":[],"questions":[],
        "createdAt":"2026-12-11T00:00:00Z","updatedAt":"2026-12-11T00:00:00Z"});
    let saved = success(
        &mut plugin,
        &host,
        "save-reading",
        json!({"record":record,"expectedRevision":0}),
    );
    host.add_file("src/lib.rs", "pub fn greet() { /* new version */ }\n");
    let refreshed = success(&mut plugin, &host, "refresh", json!({}));
    let mut edited = saved["workspace"]["readings"][0].clone();
    edited["summary"] = json!("后续理解，仍引用旧版本");
    edited["anchors"] = json!([]);
    let updated = success(
        &mut plugin,
        &host,
        "save-reading",
        json!({"record":edited,"expectedRevision":refreshed["workspace"]["revision"]}),
    );
    assert_eq!(updated["workspace"]["readings"][0]["anchors"][0], anchor);
    assert_eq!(
        updated["workspace"]["readings"][0]["summary"],
        "后续理解，仍引用旧版本"
    );
    let mut malicious = updated["workspace"]["readings"][0].clone();
    let mut foreign = anchor;
    foreign["path"] = json!("../outside.rs");
    malicious["anchors"] = json!([foreign]);
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "save-reading",
            json!({
        "record":malicious,"expectedRevision":updated["workspace"]["revision"]})
        )["error"]["code"],
        "SOURCE_MISMATCH"
    );
}

#[test]
fn explicit_refresh_recovers_external_manifest_revision_conflict() {
    use openidea_plugin_treedeep_atlas::{bridge::HostFiles, store::AtlasStore};
    let (host, mut plugin, state) = setup();
    let saved = success(&mut plugin, &host, "save-note", note_payload(&state));
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let mut concurrent = store.load().unwrap();
    let revision = concurrent.revision;
    concurrent.view.query = "other-window".into();
    store.save(&mut concurrent, revision).unwrap();
    let failed = send(&mut plugin, &host, "save-note", note_payload(&saved));
    assert_eq!(failed["error"]["code"], "STALE_REVISION");
    let reloaded = success(&mut plugin, &host, "refresh", json!({}));
    assert_eq!(reloaded["workspace"]["revision"], concurrent.revision);
    assert_eq!(reloaded["workspace"]["view"]["query"], "other-window");
}

#[test]
fn exported_large_bundle_round_trips_through_reordered_inbound_chunks() {
    let (host, mut plugin, mut state) = setup();
    for index in 0..6 {
        let mut payload = note_payload(&state);
        payload["title"] = json!(format!("长笔记 {index}"));
        payload["body"] = json!("阅读内容🙂".repeat(12_000));
        state = success(&mut plugin, &host, "save-note", payload);
    }
    let exported = success(&mut plugin, &host, "export", json!({}));
    let request_id = "large-import-roundtrip";
    let raw = json!({"requestId":request_id,"type":"import","payload":{
        "projectId":state["projectId"],"bundle":exported["content"],"expectedRevision":state["workspace"]["revision"]
    }}).to_string();
    assert!(raw.len() > 1024 * 1024);
    let mut parts = Vec::new();
    let mut start = 0;
    while start < raw.len() {
        let mut end = (start + 200 * 1024).min(raw.len());
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        parts.push(raw[start..end].to_owned());
        start = end;
    }
    let before = host.view_messages().len();
    for index in (0..parts.len()).rev() {
        let message = json!({"requestId":request_id,"type":"transport-chunk","payload":{
            "projectId":state["projectId"],"transferId":"roundtrip","index":index,"total":parts.len(),"chunk":parts[index]
        }}).to_string();
        plugin
            .handle(
                "atlas",
                ViewEvent::Message(message.clone()),
                &host.invocation(),
            )
            .unwrap();
        if index == parts.len() - 1 {
            plugin
                .handle("atlas", ViewEvent::Message(message), &host.invocation())
                .unwrap();
            assert_eq!(
                host.view_messages().len(),
                before,
                "不完整分片不得执行导入或伪报完成"
            );
        }
    }
    let mut replies = BTreeMap::new();
    for (_, raw) in &host.view_messages()[before..] {
        let value: Value = serde_json::from_str(raw).unwrap();
        if value["requestId"] != request_id {
            continue;
        }
        assert_eq!(value["type"], "transport-chunk");
        replies.insert(
            value["data"]["index"].as_u64().unwrap(),
            value["data"]["chunk"].as_str().unwrap().to_owned(),
        );
    }
    let result: Value = serde_json::from_str(&replies.into_values().collect::<String>()).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        result["data"]["workspace"]["notes"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(result["data"]["importReport"]["skipped"], 6);
}

#[test]
fn source_intents_require_project_and_displayed_snapshot() {
    let (host, mut plugin, state) = setup();
    assert_eq!(
        send_unbound(&mut plugin, &host, "save-note", note_payload(&state))["error"]["code"],
        "PROJECT_CONTEXT_REQUIRED"
    );
    let mut missing_snapshot = note_payload(&state);
    missing_snapshot["projectId"] = state["projectId"].clone();
    assert_eq!(
        send_unbound(&mut plugin, &host, "save-note", missing_snapshot)["error"]["code"],
        "SNAPSHOT_REQUIRED"
    );
    assert_eq!(
        send_unbound(
            &mut plugin,
            &host,
            "select-node",
            json!({
                "projectId":state["projectId"],"nodeId":node(&state,"greet")["id"]
            })
        )["error"]["code"],
        "SNAPSHOT_REQUIRED"
    );
}

#[test]
fn queued_stale_snapshot_cannot_bind_or_migrate_stable_node_id() {
    let (host, mut plugin, state) = setup();
    let saved = success(&mut plugin, &host, "save-note", note_payload(&state));
    let old_node = node(&saved, "greet");
    let old_snapshot = saved["graph"]["snapshotId"].clone();
    // 等长改动保留声明范围与 nodeId，专门验证仅靠节点 ID 和成果 revision 无法挡住旧请求。
    host.add_file("src/lib.rs", &SOURCE.replacen("helper();", "caller();", 1));
    let refreshed = reread_file(&mut plugin, &host, "src/lib.rs");
    assert_eq!(
        refreshed["workspace"]["revision"],
        saved["workspace"]["revision"]
    );
    assert_eq!(
        node(&refreshed, "greet")["id"],
        old_node["id"],
        "此回归必须覆盖稳定nodeId"
    );
    assert_ne!(refreshed["graph"]["snapshotId"], old_snapshot);
    let mut queued = note_payload(&saved);
    queued["projectId"] = saved["projectId"].clone();
    queued["expectedSnapshotId"] = old_snapshot.clone();
    assert_eq!(
        send_unbound(&mut plugin, &host, "save-note", queued)["error"]["code"],
        "STALE_SOURCE"
    );
    let migrated = send_unbound(
        &mut plugin,
        &host,
        "migrate-note",
        json!({
            "projectId":saved["projectId"],"expectedSnapshotId":old_snapshot,
            "nodeId":old_node["id"],"noteId":saved["workspace"]["notes"][0]["id"],
            "expectedRevision":saved["workspace"]["revision"],"createdAt":"2026-12-11T00:02:00Z"
        }),
    );
    assert_eq!(migrated["error"]["code"], "STALE_SOURCE");
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(after["workspace"]["notes"].as_array().unwrap().len(), 1);
    assert_eq!(
        after["workspace"]["notes"][0]["bindings"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn switching_project_with_same_revision_rejects_queued_source_write() {
    let (host, mut plugin, state) = setup();
    host.set_project_root(Some("/other-project"));
    let other = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        other["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert_ne!(other["projectId"], state["projectId"]);
    let mut queued = note_payload(&state);
    queued["projectId"] = state["projectId"].clone();
    queued["expectedSnapshotId"] = state["graph"]["snapshotId"].clone();
    assert_eq!(
        send_unbound(&mut plugin, &host, "save-note", queued)["error"]["code"],
        "PROJECT_MISMATCH"
    );
    assert!(
        success(&mut plugin, &host, "ready", json!({}))["workspace"]["notes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn failed_ai_launch_broadcasts_committed_revision_before_next_user_save() {
    let (host, mut plugin, state) = setup();
    let state = host_ai(&mut plugin, &host, &state);
    // 允许配置读取与请求落盘，只拒绝真正的 Agent 交接。
    let host = host.with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "events",
        "storage",
    ]);
    let failed = send(
        &mut plugin,
        &host,
        "ai-request",
        json!({
            "nodeIds":[node(&state,"greet")["id"]],"kind":"explain","createdAt":"2026-12-11T00:00:00Z"
        }),
    );
    assert_eq!(failed["error"]["code"], "PERMISSION_DENIED");
    assert!(
        failed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("agents"),
        "{failed}"
    );
    let current: Value = host
        .view_messages()
        .iter()
        .rev()
        .filter_map(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
        .find(|value| value["type"] == "state")
        .unwrap()["data"]
        .clone();
    assert_eq!(current["workspace"]["requests"][0]["status"], "failed");
    assert_eq!(
        current["workspace"]["revision"].as_u64(),
        Some(state["workspace"]["revision"].as_u64().unwrap() + 2)
    );
    success(&mut plugin, &host, "save-note", note_payload(&current));
}

fn latest_file_focus(host: &MockHost) -> Value {
    host.view_messages()
        .iter()
        .rev()
        .filter_map(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
        .find(|message| {
            message["type"] == "select-node"
                && message["requestId"].is_null()
                && message["data"]["focusMode"] == "file-relations"
        })
        .expect("文件分析必须发出完整选择通知")["data"]
        .clone()
}

#[test]
fn file_analysis_command_works_before_ready_without_editor_and_waits_for_matching_ack() {
    let host = MockHost::install().with_capabilities(CAPS);
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"file-start\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", SOURCE);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    assert!(host.invocation().editor().is_none());
    host.select_paths(&["/project/src/lib.rs"]);
    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    let selected = latest_file_focus(&host);
    assert_eq!(selected["node"]["kind"], "file");
    assert_eq!(selected["node"]["source"]["path"], "src/lib.rs");
    assert_eq!(selected["source"]["available"], true);
    assert_eq!(selected["source"]["text"], SOURCE);
    assert_eq!(host.revealed_views().last().unwrap(), "atlas");
    assert!(
        host.opened_locations().is_empty(),
        "从文件菜单分析不偷换编辑器"
    );
    assert!(host.process_runs().is_empty());
    assert!(host.requests().is_empty());

    // 即时事件可在 iframe 首次加载时丢失；ready 的待办保留同一命令直到页面确认。
    let state = success(&mut plugin, &host, "ready", json!({}));
    let pending = &state["pendingFileFocus"];
    assert_eq!(pending["nodeId"], selected["node"]["id"]);
    assert_eq!(pending["commandId"], selected["commandId"]);
    assert_eq!(pending["focusMode"], "file-relations");
    assert_eq!(pending["projectId"], state["projectId"]);
    assert_eq!(pending["snapshotId"], state["graph"]["snapshotId"]);
    let repeated = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(repeated["pendingFileFocus"], *pending);
    let ack = send_unbound(
        &mut plugin,
        &host,
        "file-focus-applied",
        json!({"projectId":state["projectId"],"commandId":pending["commandId"]}),
    );
    assert_eq!(ack["ok"], true);
    assert_eq!(ack["data"]["acknowledged"], true);
    let later = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        later["pendingFileFocus"].is_null(),
        "确认后重新加载不能再次强制聚焦"
    );
    assert_eq!(
        later["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert_eq!(later["workspace"]["view"], state["workspace"]["view"]);
}

#[test]
fn file_analysis_command_uses_menu_file_in_existing_graph_and_ignores_old_ack() {
    let (host, mut plugin, _) = setup();
    host.add_file("src/selected.rs", "pub fn selected_file() {}\n");
    host.open_editor("/project/src/lib.rs", "rust", SOURCE, &[(0, 8, 0, 8)]);
    let warm = reread_file(&mut plugin, &host, "src/lib.rs");
    let mut original_view = warm["workspace"]["view"].clone();
    original_view["selectedNode"] = node(&warm, "greet")["id"].clone();
    let warm = success(
        &mut plugin,
        &host,
        "save-view",
        json!({"view":original_view,"expectedRevision":warm["workspace"]["revision"]}),
    );
    host.select_paths(&["/project/src/selected.rs"]);
    plugin
        .run_command(
            "analyze-file",
            &host.invocation(),
            Some("/project/src/lib.rs"),
        )
        .unwrap();
    let first = latest_file_focus(&host);
    assert_eq!(first["node"]["kind"], "file");
    assert_eq!(first["node"]["source"]["path"], "src/selected.rs");
    assert_ne!(
        first["snapshotId"], warm["graph"]["snapshotId"],
        "新文件按需分析必须建立新快照，不能静默复用旧文件图"
    );
    let after_first = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(after_first["workspace"]["view"], warm["workspace"]["view"]);
    assert_eq!(
        after_first["workspace"]["revision"],
        warm["workspace"]["revision"]
    );

    // 模拟未到达文件事件的源码修改，不能把旧图和旧正文当作此次文件分析。
    let current_source = "pub fn selected_file() { changed(); }\nfn changed() {}\n";
    host.add_file("src/selected.rs", current_source);
    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    let second = latest_file_focus(&host);
    assert_ne!(second["commandId"], first["commandId"]);
    assert_ne!(second["snapshotId"], first["snapshotId"]);
    assert_eq!(second["source"]["text"], current_source);
    assert_eq!(second["source"]["historical"], false);
    let old_ack = success(
        &mut plugin,
        &host,
        "file-focus-applied",
        json!({"commandId":first["commandId"]}),
    );
    assert_eq!(old_ack["acknowledged"], false);
    let pending = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        pending["pendingFileFocus"]["commandId"],
        second["commandId"]
    );
    assert_eq!(pending["workspace"]["view"], warm["workspace"]["view"]);
    assert_eq!(
        pending["workspace"]["revision"],
        warm["workspace"]["revision"]
    );
    let wrong_project = send(
        &mut plugin,
        &host,
        "file-focus-applied",
        json!({"projectId":"another-project","commandId":second["commandId"]}),
    );
    assert_eq!(wrong_project["error"]["code"], "PROJECT_MISMATCH");
    let ack = success(
        &mut plugin,
        &host,
        "file-focus-applied",
        json!({"commandId":second["commandId"]}),
    );
    assert_eq!(ack["acknowledged"], true);
    let after_ack = success(&mut plugin, &host, "ready", json!({}));
    assert!(after_ack["pendingFileFocus"].is_null());
    assert_eq!(after_ack["workspace"]["view"], warm["workspace"]["view"]);
    assert_eq!(
        after_ack["workspace"]["revision"],
        warm["workspace"]["revision"]
    );

    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    plugin
        .run_command("focus-current", &host.invocation(), None)
        .unwrap();
    let after_editor_focus = success(&mut plugin, &host, "ready", json!({}));
    assert!(after_editor_focus["pendingFileFocus"].is_null());
    assert_ne!(
        after_editor_focus["workspace"]["view"]["selectedNode"], second["node"]["id"],
        "后续明确选择当前编辑器不能被旧文件待办覆盖"
    );
}

#[test]
fn file_analysis_command_rejects_invalid_selection_without_editor_fallback() {
    let (host, mut plugin, _) = setup();
    host.open_editor("/project/src/lib.rs", "rust", SOURCE, &[(0, 8, 0, 8)]);
    host.add_dir("directory.rs");
    for (paths, code) in [
        (vec![], "FILE_SELECTION_REQUIRED"),
        (
            vec!["/project/src/lib.rs", "/project/another.rs"],
            "FILE_SELECTION_REQUIRED",
        ),
        (vec!["/project/directory.rs"], "INVALID_FILE_SELECTION"),
        (vec!["/project/Cargo.toml"], "INVALID_FILE_SELECTION"),
        (vec!["/other/src/lib.rs"], "PROJECT_MISMATCH"),
        (vec!["/project/src/../src/lib.rs"], "PROJECT_MISMATCH"),
        (vec!["src/lib.rs"], "INVALID_FILE_SELECTION"),
        (vec!["/project/missing.rs"], "NOT_FOUND"),
    ] {
        host.select_paths(&paths);
        let error = plugin
            .run_command(
                "analyze-file",
                &host.invocation(),
                Some("/project/src/lib.rs"),
            )
            .unwrap_err();
        assert!(error.to_string().contains(code), "{paths:?}: {error}");
    }
    assert!(
        host.view_messages().iter().all(|(_, raw)| {
            let message: Value = serde_json::from_str(raw).unwrap();
            message["data"]["focusMode"] != "file-relations"
        }),
        "拒绝的目标不能改成当前编辑器继续分析"
    );
    host.select_paths(&["/project/src/lib.rs"]);
    host.set_project_root(None);
    let error = plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap_err();
    assert!(error.to_string().contains("NO_PROJECT"));
}

#[test]
fn file_analysis_command_keeps_multi_target_file_identity_and_selects_stable_primary() {
    let host = MockHost::install().with_capabilities(CAPS);
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"dual-target\"\nversion=\"0.1.0\"\nedition=\"2024\"\n[lib]\npath=\"src/shared.rs\"\n[[bin]]\nname=\"cli\"\npath=\"src/shared.rs\"\n",
    );
    host.add_file(
        "src/shared.rs",
        "pub fn shared() {}\nfn main() { shared(); }\n",
    );
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(catalog["graph"]["coverage"]["filesAnalyzed"], 0);
    // 旧多目标验证需要 Cargo target 真实身份，必须显式启动全项目分析。
    let state = analyze_whole_project(&mut plugin, &host);
    let mut candidates: Vec<_> = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "file" && node["source"]["path"] == "src/shared.rs")
        .collect();
    assert!(
        candidates.len() >= 2,
        "夹具须保留库与二进制目标的真实文件身份"
    );
    candidates.sort_by_key(|node| {
        (
            node["qualifiedName"].as_str().unwrap_or_default(),
            node["parentId"].as_str(),
            node["id"].as_str().unwrap_or_default(),
        )
    });
    host.select_paths(&["/project/src/shared.rs"]);
    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    assert_eq!(latest_file_focus(&host)["node"]["id"], candidates[0]["id"]);
    let repeated = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        repeated["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["id"] == candidates[0]["id"]),
        "按需图允许缩小覆盖，但不能更换已验证的主目标文件身份"
    );
    assert_eq!(repeated["workspace"]["view"], state["workspace"]["view"]);
    assert_eq!(
        repeated["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert_eq!(repeated["pendingFileFocus"]["nodeId"], candidates[0]["id"]);
    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    assert_eq!(latest_file_focus(&host)["node"]["id"], candidates[0]["id"]);
}

#[test]
fn markdown_external_links_use_public_host_without_changing_records() {
    let (host, mut plugin, state) = setup();
    let urls = [
        "https://docs.rs/serde/latest/serde/?search=Serialize#traits",
        "http://localhost:3000/docs/readme",
    ];
    assert!(host.opened_urls().is_empty());
    for url in urls {
        // 外链不重新绑定源码，无需图快照；仍需来自当前项目的明确 UI 消息。
        let reply = send_unbound(
            &mut plugin,
            &host,
            "open-external-link",
            json!({"projectId":state["projectId"],"url":url}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["data"]["status"], "requested");
        assert_eq!(reply["data"]["projectId"], state["projectId"]);
    }
    assert_eq!(host.opened_urls(), urls);
    let latest = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        latest["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert_eq!(
        latest["workspace"]["analyses"],
        state["workspace"]["analyses"]
    );
}

#[test]
fn markdown_external_links_reject_unsupported_or_invalid_urls_without_host_calls() {
    let (host, mut plugin, _) = setup();
    for url in [
        "",
        " ",
        "https://example.com/with space",
        "https://example.com/\nnext",
        "https://example.com/\u{0}",
        "https://example.com/\u{2003}",
        "https://example.com\\other",
        "../src/lib.rs",
        "//example.com/docs",
        "mailto:shushen@treedeep.cn",
        "file:///tmp/readme.md",
        "data:text/plain,hello",
        "javascript:void(0)",
        "https:///missing-host",
        "http://?missing-host",
        "https://",
    ] {
        let reply = send(&mut plugin, &host, "open-external-link", json!({"url":url}));
        assert_eq!(
            reply["error"]["code"], "INVALID_REQUEST",
            "{url:?}: {reply}"
        );
    }
    for payload in [
        json!({}),
        json!({"url":42}),
        json!({"url":format!("https://example.com/{}", "a".repeat(8192))}),
    ] {
        let reply = send(&mut plugin, &host, "open-external-link", payload);
        assert_eq!(reply["error"]["code"], "INVALID_REQUEST", "{reply}");
    }
    assert!(host.opened_urls().is_empty());
}

#[test]
fn markdown_external_links_keep_project_binding_before_host_calls() {
    let (host, mut plugin, state) = setup();
    let url = "https://docs.rs/serde/";
    let missing = send_unbound(&mut plugin, &host, "open-external-link", json!({"url":url}));
    assert_eq!(missing["error"]["code"], "PROJECT_CONTEXT_REQUIRED");
    let wrong = send_unbound(
        &mut plugin,
        &host,
        "open-external-link",
        json!({"projectId":"another-project","url":url}),
    );
    assert_eq!(wrong["error"]["code"], "PROJECT_MISMATCH");
    host.set_project_root(None);
    let absent = send_unbound(
        &mut plugin,
        &host,
        "open-external-link",
        json!({"projectId":state["projectId"],"url":url}),
    );
    assert_eq!(absent["error"]["code"], "NO_PROJECT");
    assert!(host.opened_urls().is_empty());
}

#[test]
fn native_window_request_is_fixed_permission_gated_and_project_bound() {
    let (host, mut plugin, state) = setup();
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    for action in [
        "toolwindow.viewMode.window",
        "toolwindow.viewMode.float",
        "toolwindow.viewMode.dockPinned",
    ] {
        let calls = calls.clone();
        host.on_command(action, move |arg| {
            assert_eq!(arg, Some("plugin.treedeep.atlas.atlas"));
            calls.borrow_mut().push(action.to_owned());
            Ok(None)
        });
    }
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "set-window-mode",
            json!({"mode":"window"})
        )["error"]["code"],
        "PERMISSION_DENIED"
    );
    assert!(calls.borrow().is_empty());
    let capabilities = CAPS
        .iter()
        .copied()
        .chain(std::iter::once("ide.commands"))
        .collect::<Vec<_>>();
    let host = host.with_capabilities(&capabilities);
    for mode in ["window", "float", "dockPinned"] {
        let result = success(&mut plugin, &host, "set-window-mode", json!({"mode":mode}));
        assert_eq!(result["status"], "requested");
        assert_eq!(result["mode"], mode);
        assert!(
            result.get("opened").is_none(),
            "接受动作不能伪报原生窗口已创建"
        );
    }
    assert_eq!(calls.borrow().len(), 3);
    for payload in [
        json!({"mode":"invalid"}),
        json!({"mode":"window","windowId":"plugin.other.panel"}),
        json!({"mode":"window","command":"other.action"}),
    ] {
        assert_eq!(
            send(&mut plugin, &host, "set-window-mode", payload)["error"]["code"],
            "INVALID_REQUEST"
        );
    }
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "set-window-mode",
            json!({"mode":"window","projectId":"another-project"})
        )["error"]["code"],
        "PROJECT_MISMATCH"
    );
    assert_eq!(calls.borrow().len(), 3);
    assert_eq!(
        success(&mut plugin, &host, "ready", json!({}))["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    let requested = plugin
        .run_command("open-window", &host.invocation(), None)
        .unwrap()
        .unwrap();
    assert!(requested.contains("已请求"));
    assert_eq!(calls.borrow().len(), 4);
    host.set_project_root(None);
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "set-window-mode",
            json!({"mode":"window"})
        )["error"]["code"],
        "NO_PROJECT"
    );
    assert_eq!(calls.borrow().len(), 4);
}

#[test]
fn native_window_missing_host_action_is_reported_without_fallback() {
    let (host, mut plugin, _) = setup();
    let capabilities = CAPS
        .iter()
        .copied()
        .chain(std::iter::once("ide.commands"))
        .collect::<Vec<_>>();
    let host = host.with_capabilities(&capabilities);
    let fallback_calls = Rc::new(RefCell::new(0));
    for action in [
        "toolwindow.viewMode.undock",
        "toolwindow.maximize",
        "toolwindow.viewMode.dockPinned",
    ] {
        let calls = fallback_calls.clone();
        host.on_command(action, move |_| {
            *calls.borrow_mut() += 1;
            Ok(None)
        });
    }
    let result = send(
        &mut plugin,
        &host,
        "set-window-mode",
        json!({"mode":"window"}),
    );
    assert_eq!(result["error"]["code"], "WINDOW_MODE_UNAVAILABLE");
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("不支持")
    );
    assert_eq!(*fallback_calls.borrow(), 0);
}

fn source_navigation_payload(state: &Value, name: &str) -> Value {
    let selected = node(state, name);
    json!({
        "projectId":state["projectId"],"projectRoot":state["projectRoot"],
        "expectedSnapshotId":state["graph"]["snapshotId"],
        "nodeId":selected["id"],"expectedSource":selected["source"]
    })
}

fn source_navigation_graph_change() -> (MockHost, Main, Value, Value) {
    let (host, mut plugin, _) = setup();
    host.add_file("src/other.rs", "pub fn other() {}\n");
    let catalog = success(&mut plugin, &host, "refresh", json!({}));
    let file_id = |state: &Value, path: &str| {
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["pendingSource"]["path"] == path)
            .unwrap()["id"]
            .clone()
    };
    let before = success(
        &mut plugin,
        &host,
        "analyze-current",
        json!({"nodeId":file_id(&catalog,"src/lib.rs")}),
    );
    let after = success(
        &mut plugin,
        &host,
        "analyze-current",
        json!({"nodeId":file_id(&before,"src/other.rs")}),
    );
    assert_ne!(before["graph"]["snapshotId"], after["graph"]["snapshotId"]);
    assert_eq!(node(&before, "greet")["id"], node(&after, "greet")["id"]);
    let mut original: SourceAnchor =
        serde_json::from_value(node(&before, "greet")["source"].clone()).unwrap();
    let current: SourceAnchor =
        serde_json::from_value(node(&after, "greet")["source"].clone()).unwrap();
    original.snapshot_id.clone_from(&current.snapshot_id);
    assert_eq!(original, current, "only the surrounding graph may change");
    (host, plugin, before, after)
}

#[test]
fn source_navigation_rebinds_unchanged_anchor_across_graph_snapshots() {
    let (host, mut plugin, before, _) = source_navigation_graph_change();
    let intent = source_navigation_payload(&before, "greet");
    let mut legacy = intent.clone();
    legacy.as_object_mut().unwrap().remove("expectedSource");
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", legacy)["error"]["code"],
        "STALE_SOURCE",
        "legacy requests without source evidence keep the strict snapshot gate"
    );
    let opened = send_unbound(&mut plugin, &host, "open-source", intent);
    assert_eq!(opened["data"]["opened"], true, "{opened}");
    assert_eq!(host.opened_locations().len(), 1);
    assert_eq!(host.opened_locations()[0].0, "/project/src/lib.rs");
}

#[test]
fn source_navigation_evidence_does_not_relax_other_source_intents() {
    let (host, mut plugin, before, _) = source_navigation_graph_change();
    let intent = source_navigation_payload(&before, "greet");
    for kind in ["select-node", "save-note", "migrate-note", "ai-request"] {
        assert_eq!(
            send_unbound(&mut plugin, &host, kind, intent.clone())["error"]["code"],
            "STALE_SOURCE",
            "{kind} must still require the displayed graph snapshot"
        );
    }
    assert!(host.opened_locations().is_empty());
}

#[test]
fn source_navigation_requires_exact_displayed_source_identity() {
    let (host, mut plugin, before, after) = source_navigation_graph_change();
    type SourceMutation = (&'static str, fn(&mut Value));
    let changes: &[SourceMutation] = &[
        ("project", |source| {
            source["projectId"] = json!("other-project")
        }),
        ("package", |source| {
            source["package"]["source"] = json!("other-origin")
        }),
        ("path", |source| source["path"] = json!("src/other.rs")),
        ("symbol", |source| source["symbol"] = json!("other-symbol")),
        ("kind", |source| source["kind"] = json!("method")),
        ("range", |source| {
            source["range"]["start"]["line"] = json!(99)
        }),
        ("hash", |source| {
            source["contentHash"] = json!("other-content")
        }),
        ("unsaved", |source| source["unsaved"] = json!(true)),
        ("analysis config", |source| {
            source["analysisConfig"] = json!("other-config")
        }),
        ("commit", |source| {
            source["gitCommit"] = json!("other-commit")
        }),
        ("excerpt", |source| {
            source["excerpt"] = json!("other excerpt")
        }),
    ];
    // Exact evidence is required both across graph generations and within the current one.
    for state in [&before, &after] {
        let intent = source_navigation_payload(state, "greet");
        for (label, change) in changes {
            let mut altered = intent.clone();
            change(&mut altered["expectedSource"]);
            assert_eq!(
                send_unbound(&mut plugin, &host, "open-source", altered)["error"]["code"],
                "STALE_SOURCE",
                "changed {label} cannot inherit the old navigation intent"
            );
        }
        let mut other_node = intent;
        other_node["nodeId"] = node(state, "helper")["id"].clone();
        assert_eq!(
            send_unbound(&mut plugin, &host, "open-source", other_node)["error"]["code"],
            "STALE_SOURCE"
        );
    }
    assert!(host.opened_locations().is_empty());
}

#[test]
fn source_navigation_requires_source_snapshot_bound_to_the_request() {
    let (host, mut plugin, before, after) = source_navigation_graph_change();
    let intent = source_navigation_payload(&before, "greet");
    let mut rebound_envelope = intent.clone();
    rebound_envelope["expectedSnapshotId"] = after["graph"]["snapshotId"].clone();
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", rebound_envelope)["error"]["code"],
        "STALE_SOURCE"
    );
    let mut forged_source = intent.clone();
    forged_source["expectedSource"]["snapshotId"] = json!("unrelated-snapshot");
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", forged_source)["error"]["code"],
        "STALE_SOURCE"
    );
    for (field, code) in [
        ("projectId", "PROJECT_CONTEXT_REQUIRED"),
        ("expectedSnapshotId", "SNAPSHOT_REQUIRED"),
    ] {
        let mut missing = intent.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert_eq!(
            send_unbound(&mut plugin, &host, "open-source", missing)["error"]["code"],
            code
        );
    }
    let mut malformed = intent;
    malformed["expectedSource"] = Value::Null;
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", malformed)["error"]["code"],
        "INVALID_REQUEST"
    );
    assert!(host.opened_locations().is_empty());
}

#[test]
fn source_navigation_rejects_changed_file_and_stale_stable_node_intent() {
    let (host, mut plugin, before, _) = source_navigation_graph_change();
    let intent = source_navigation_payload(&before, "greet");
    host.add_file("src/lib.rs", &SOURCE.replacen("helper();", "caller();", 1));
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", intent.clone())["error"]["code"],
        "STALE_SOURCE",
        "current text must be checked even without a file-change event"
    );
    let refreshed = success(
        &mut plugin,
        &host,
        "analyze-current",
        json!({"nodeId":node(&before,"greet")["id"]}),
    );
    assert_eq!(
        node(&before, "greet")["id"],
        node(&refreshed, "greet")["id"]
    );
    assert_ne!(
        node(&before, "greet")["source"]["contentHash"],
        node(&refreshed, "greet")["source"]["contentHash"]
    );
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", intent)["error"]["code"],
        "STALE_SOURCE",
        "the stable node id must not silently bind the old intent to new source"
    );
    assert!(host.opened_locations().is_empty());
    let opened = send_unbound(
        &mut plugin,
        &host,
        "open-source",
        source_navigation_payload(&refreshed, "greet"),
    );
    assert_eq!(opened["data"]["opened"], true, "{opened}");
    assert_eq!(host.opened_locations().len(), 1);
}

#[test]
fn source_navigation_does_not_follow_source_evidence_outside_current_project_or_window() {
    let (host, mut plugin, before, _) = source_navigation_graph_change();
    let intent = source_navigation_payload(&before, "greet");
    let mut other_root = intent.clone();
    other_root["projectRoot"] = json!("/another-project");
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", other_root)["error"]["code"],
        "PROJECT_MISMATCH"
    );
    success(&mut plugin, &host, "refresh", json!({}));
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", intent.clone())["error"]["code"],
        "NODE_NOT_FOUND",
        "a supplied source path cannot restore a node absent from the reading window"
    );
    host.set_project_root(Some("/other-project"));
    success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        send_unbound(&mut plugin, &host, "open-source", intent)["error"]["code"],
        "PROJECT_MISMATCH"
    );
    assert!(host.opened_locations().is_empty());
}

// 更新另一个源码文件时，允许用户定位旧图中未变化的文件；
// 当前文件内容不同则仍必须拒绝，不能用过期位置误跳转。
#[test]
fn source_navigation_stays_available_during_background_refresh_if_file_is_unchanged() {
    let (host, mut plugin, state) = setup();
    let selected = node(&state, "greet");
    plugin.handle_events(
        &[Event::FilesChanged(FilesChanged {
            project: Some(ROOT.into()),
            modified: vec!["/project/src/other.rs".into()],
            ..Default::default()
        })],
        &host.invocation(),
    );
    assert!(host.timers().contains_key(&current_refresh_timer(&host)));
    let opened = success(
        &mut plugin,
        &host,
        "open-source",
        json!({"nodeId":selected["id"]}),
    );
    assert_eq!(opened["opened"], true);
    assert_eq!(
        host.opened_locations().last().unwrap().0,
        "/project/src/lib.rs"
    );
    host.add_file("src/lib.rs", "pub fn greet() { changed(); }\n");
    let reply = send(
        &mut plugin,
        &host,
        "open-source",
        json!({"nodeId":selected["id"]}),
    );
    assert_eq!(reply["error"]["code"], "STALE_SOURCE");
    assert_eq!(host.opened_locations().len(), 1);
}

#[test]
fn source_navigation_uses_current_declaration_identifiers_and_utf16() {
    let (host, mut plugin, _) = setup();
    let source = "mod scope {\n    /// target mentions target before the declaration.\n    #[target]\n    /* 中文🙂 */ pub(in crate::scope) fn target() {}\n}\nstruct Worker;\nimpl Worker {\n    #[work]\n    /* 😀 */ pub fn work(&self) {}\n}\n#[r#type]\npub fn r#type() {}\n";
    host.add_file("src/lib.rs", source);
    let state = reread_file(&mut plugin, &host, "src/lib.rs");
    for (name, kind, declaration) in [
        ("target", "function", "fn target"),
        ("work", "method", "fn work"),
        ("type", "function", "fn r#type"),
    ] {
        let selected = state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == name && node["kind"] == kind)
            .unwrap();
        let (line, text) = source
            .lines()
            .enumerate()
            .find(|(_, text)| text.contains(declaration))
            .unwrap();
        let byte_column = text.find(declaration).unwrap() + "fn ".len();
        let character = text[..byte_column].encode_utf16().count() as u32;
        let result = success(
            &mut plugin,
            &host,
            "open-source",
            json!({"nodeId":selected["id"]}),
        );
        assert_eq!(
            host.opened_locations().last().unwrap(),
            &("/project/src/lib.rs".to_owned(), line as u32, character)
        );
        assert_eq!(result["location"]["line"], line);
        assert_eq!(result["location"]["character"], character);
    }
    // 即使没收到文件事件、快照 ID 仍旧，也必须先比较当前文本 hash；不得把旧节点跳到新文件。
    let before = host.opened_locations().len();
    host.add_file(
        "src/lib.rs",
        &source.replace("fn target() {}", "fn target() { unreachable!(); }"),
    );
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "open-source",
            json!({"nodeId":node(&state,"target")["id"]})
        )["error"]["code"],
        "STALE_SOURCE"
    );
    assert_eq!(host.opened_locations().len(), before);
    let unsaved = format!("// 未保存位置调整\n{source}");
    host.open_editor("/project/src/lib.rs", "rust", &unsaved, &[(0, 0, 0, 0)]);
    let refreshed = reread_file(&mut plugin, &host, "src/lib.rs");
    let selected = node(&refreshed, "target");
    assert_eq!(selected["source"]["unsaved"], true);
    let result = success(
        &mut plugin,
        &host,
        "open-source",
        json!({"nodeId":selected["id"]}),
    );
    assert_eq!(result["location"]["line"], 4);
}

fn write_host_result_file(host: &MockHost, path: &str, text: &str) {
    // 用 SDK 写入模拟真实落盘；Mock 的 add_file 不会把绝对/相对键视为同一文件。
    let invocation = host.invocation();
    invocation
        .project()
        .unwrap()
        .write_file(path, text)
        .unwrap();
}

fn host_result_tick(plugin: &mut Main, host: &MockHost, request: &Value) {
    let timer = ai::host_result_timer(request["projectId"].as_str().unwrap());
    let event = host.fire_timer(&timer).expect("host result timer");
    plugin.handle_events(&[event], &host.invocation());
}

fn request_from_state(state: &Value, id: &Value) -> Value {
    state["workspace"]["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|request| &request["id"] == id)
        .unwrap()
        .clone()
}

#[test]
fn host_result_manual_legacy_reply_is_bound_saved_and_idempotent() {
    let (host, mut plugin, state) = setup();
    let state = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &state);
    let request = &started["request"];
    let full = submission(request);
    let legacy =
        json!({"title":full["title"],"markdown":full["markdown"],"citations":full["citations"]});
    let current = success(&mut plugin, &host, "ready", json!({}));
    let accepted = success(
        &mut plugin,
        &host,
        "ai-import-result",
        json!({
            "requestId":request["id"],"resultText":legacy.to_string(),
            "expectedRevision":current["workspace"]["revision"]
        }),
    );
    assert_eq!(
        request_from_state(&accepted, &request["id"])["status"],
        "completed"
    );
    assert_eq!(
        accepted["workspace"]["analyses"].as_array().unwrap().len(),
        1
    );
    assert_eq!(accepted["analysis"]["origin"], "host-agent");
    assert_eq!(host.agent_tasks().len(), 1, "接收回复不重新调用模型");
    let repeated = success(
        &mut plugin,
        &host,
        "ai-import-result",
        json!({
            "requestId":request["id"],"resultText":full.to_string(),
            "expectedRevision":accepted["workspace"]["revision"]
        }),
    );
    assert_eq!(
        repeated["workspace"]["revision"],
        accepted["workspace"]["revision"]
    );
    let mut changed = full;
    changed["markdown"] = json!("另一份不能覆盖的正文");
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-import-result",
            json!({
                "requestId":request["id"],"resultText":changed.to_string(),
                "expectedRevision":accepted["workspace"]["revision"]
            })
        )["error"]["code"],
        "REQUEST_ALREADY_COMPLETED"
    );
    plugin.deactivate();
    let mut reopened = Main::default();
    reopened.activate(&host.context("treedeep.atlas")).unwrap();
    let saved = success(&mut reopened, &host, "ready", json!({}));
    assert_eq!(saved["workspace"]["analyses"].as_array().unwrap().len(), 1);
}

#[test]
fn host_result_manual_rejects_foreign_identity_citation_revision_and_cancel() {
    let (host, mut plugin, state) = setup();
    let state = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &state);
    let request = &started["request"];
    let current = success(&mut plugin, &host, "ready", json!({}));
    let revision = current["workspace"]["revision"].clone();
    let mut wrong = submission(request);
    wrong["requestId"] = json!("different-request");
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-import-result",
            json!({
                "requestId":request["id"],"resultText":wrong.to_string(),"expectedRevision":revision
            })
        )["error"]["code"],
        "REQUEST_MISMATCH"
    );
    let mut wrong = submission(request);
    wrong["citations"] = json!(["invented"]);
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-import-result",
            json!({
                "requestId":request["id"],"resultText":wrong.to_string(),"expectedRevision":revision
            })
        )["error"]["code"],
        "INVALID_CITATION"
    );
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-import-result",
            json!({
                "requestId":request["id"],"resultText":submission(request).to_string(),"expectedRevision":0
            })
        )["error"]["code"],
        "STALE_REVISION"
    );
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":request["id"]}),
    );
    let cancelled = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-import-result",
            json!({
                "requestId":request["id"],"resultText":submission(request).to_string(),
                "expectedRevision":cancelled["workspace"]["revision"]
            })
        )["error"]["code"],
        "REQUEST_CANCELLED"
    );
    assert!(
        cancelled["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn host_result_file_waits_for_complete_bytes_then_accepts_without_mcp() {
    let (host, mut plugin, state) = setup();
    host.set_mcp_stdio_command(None);
    let state = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &state);
    let request = &started["request"];
    assert_eq!(request["hostAgent"]["mcpAvailable"], false);
    let path = format!(
        "{ROOT}/{}",
        ai::host_result_path(request["id"].as_str().unwrap())
    );
    assert!(host.agent_tasks()[0].prompt.contains(&path));
    write_host_result_file(&host, &path, "{\"title\":");
    host_result_tick(&mut plugin, &host, request);
    host_result_tick(&mut plugin, &host, request);
    let pending = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&pending, &request["id"])["status"],
        "handed-off"
    );
    assert!(
        pending["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let count = host.view_messages().len();
    host_result_tick(&mut plugin, &host, request);
    assert_eq!(
        host.view_messages().len(),
        count,
        "相同坏内容不应每次轮询重复刷屏"
    );
    let full = submission(request);
    write_host_result_file(&host, &path, &full.to_string());
    host_result_tick(&mut plugin, &host, request);
    let pending = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        pending["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    host_result_tick(&mut plugin, &host, request);
    let saved = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&saved, &request["id"])["status"],
        "completed"
    );
    assert_eq!(saved["workspace"]["analyses"].as_array().unwrap().len(), 1);
    assert!(!host.timers().contains_key(&ai::host_result_timer(
        request["projectId"].as_str().unwrap()
    )));
    let duplicate: Value = serde_json::from_str(
        &plugin
            .call("atlas_submit", &full.to_string(), &host.invocation())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(duplicate["revision"], saved["workspace"]["revision"]);
    assert_eq!(
        duplicate["analysis"]["id"],
        saved["workspace"]["analyses"][0]["id"]
    );
    assert!(host.requests().is_empty(), "结果文件接收不发网络模型请求");
}

#[test]
fn host_result_file_cannot_select_another_request_or_bypass_cancellation() {
    let (host, mut plugin, state) = setup();
    let state = host_ai(&mut plugin, &host, &state);
    let first = start_ai(&mut plugin, &host, &state);
    let current = success(&mut plugin, &host, "ready", json!({}));
    let second = start_ai(&mut plugin, &host, &current);
    let request = &first["request"];
    let path = format!(
        "{ROOT}/{}",
        ai::host_result_path(request["id"].as_str().unwrap())
    );
    write_host_result_file(&host, &path, &submission(&second["request"]).to_string());
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-check-result",
            json!({"requestId":request["id"]})
        )["error"]["code"],
        "REQUEST_MISMATCH"
    );
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":request["id"]}),
    );
    write_host_result_file(&host, &path, &submission(request).to_string());
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ai-check-result",
            json!({"requestId":request["id"]})
        )["error"]["code"],
        "REQUEST_CANCELLED"
    );
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        after["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        request_from_state(&after, &second["request"]["id"])["status"],
        "handed-off"
    );
}

#[test]
fn host_result_file_live_source_hash_rejects_stale_result_without_file_event() {
    let (host, mut plugin, state) = setup();
    let state = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &state);
    let request = &started["request"];
    let path = format!(
        "{ROOT}/{}",
        ai::host_result_path(request["id"].as_str().unwrap())
    );
    write_host_result_file(&host, &path, &submission(request).to_string());
    host.add_file("src/lib.rs", "pub fn greet() { /* revised */ }\n");
    host_result_tick(&mut plugin, &host, request);
    host_result_tick(&mut plugin, &host, request);
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        after["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        after["hostReceivers"][request["id"].as_str().unwrap()]["status"],
        "paused"
    );
    assert_eq!(
        request_from_state(&after, &request["id"])["status"],
        "handed-off"
    );
}

#[test]
fn host_result_mcp_handshake_is_read_only_and_manual_check_keeps_it() {
    let (host, mut plugin, state) = setup();
    host.set_mcp_stdio_command(Some(vec!["openidea".into(), "mcp".into()]));
    let state = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &state);
    let request = &started["request"];
    assert_eq!(request["hostAgent"]["mcpAvailable"], true);
    let before = success(&mut plugin, &host, "ready", json!({}));
    plugin
        .call(
            "atlas_context",
            &json!({
                "projectId":request["projectId"],"requestId":request["id"]
            })
            .to_string(),
            &host.invocation(),
        )
        .unwrap();
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        before["workspace"]["revision"],
        after["workspace"]["revision"]
    );
    assert_eq!(
        request_from_state(&after, &request["id"])["hostAgent"]["contextReceived"],
        true
    );
    let checked = success(
        &mut plugin,
        &host,
        "ai-check-result",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(checked["resultCheck"]["status"], "missing");
    assert_eq!(
        request_from_state(&checked, &request["id"])["hostAgent"]["contextReceived"],
        true
    );
    assert_eq!(
        before["workspace"]["revision"],
        checked["workspace"]["revision"]
    );
}

#[test]
fn host_result_timer_recovers_after_idle_instance_reclaim_without_ui_ready() {
    let (host, mut plugin, state) = setup();
    let state = host_ai(&mut plugin, &host, &state);
    let started = start_ai(&mut plugin, &host, &state);
    let request = started["request"].clone();
    let path = format!(
        "{ROOT}/{}",
        ai::host_result_path(request["id"].as_str().unwrap())
    );
    write_host_result_file(&host, &path, &submission(&request).to_string());
    // 模拟宿主空闲回收：计时器仍在，但 Rust 实例的 sessions/receivers 全部丢失。
    drop(plugin);
    let mut restored = Main::default();
    restored.activate(&host.context("treedeep.atlas")).unwrap();
    host_result_tick(&mut restored, &host, &request);
    host_result_tick(&mut restored, &host, &request);
    let state = success(&mut restored, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&state, &request["id"])["status"],
        "completed"
    );
    assert_eq!(state["workspace"]["analyses"].as_array().unwrap().len(), 1);
    assert_eq!(host.agent_tasks().len(), 1);
}

#[test]
fn file_analysis_command_editor_body_uses_editor_invocation() {
    let (host, mut plugin, state) = setup();
    host.add_file("src/editor.rs", "pub fn from_disk() {}\n");
    host.add_file("src/other.rs", "pub fn other() {}\n");
    let unsaved = "pub fn from_editor() { helper(); }\nfn helper() {}\n";
    host.open_editor("/project/src/editor.rs", "rust", unsaved, &[(0, 0, 0, 0)]);
    // 正文菜单不提供 selected_paths；只能使用这次 invocation 的编辑器快照。
    host.select_paths(&[]);
    plugin
        .run_command("analyze-editor-file", &host.invocation(), None)
        .unwrap();
    let selected = latest_file_focus(&host);
    assert_eq!(selected["node"]["source"]["path"], "src/editor.rs");
    assert_eq!(selected["source"]["text"], unsaved);
    assert_eq!(selected["source"]["historical"], false);
    let ready = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(ready["workspace"]["view"], state["workspace"]["view"]);
    assert_eq!(
        ready["workspace"]["revision"],
        state["workspace"]["revision"]
    );

    host.open_editor(
        "/project/README.md.oivault",
        "encrypted",
        "# readme",
        &[(0, 0, 0, 0)],
    );
    host.select_paths(&["/project/src/other.rs"]);
    let error = plugin
        .run_command("analyze-editor-file", &host.invocation(), None)
        .unwrap_err();
    assert!(error.to_string().contains("INVALID_FILE_SELECTION"));
}

#[test]
fn file_analysis_command_reserves_requested_file_beyond_limits() {
    for (max_files, max_nodes) in [(800, 12), (3, 1000)] {
        let (host, mut plugin, state) = setup();
        let mut source = (0..80)
            .map(|n| format!("fn early_{n}() {{}}\n"))
            .collect::<String>();
        source.push_str("mod z_selected;\n");
        host.add_file("src/lib.rs", &source);
        host.add_file(
            "src/z_selected.rs",
            "pub fn selected() { helper(); }\nfn helper() {}\n",
        );
        for n in 0..20 {
            host.add_file(
                &format!("src/a{n:02}.rs"),
                &format!("pub fn unrelated_{n}() {{}}\n"),
            );
        }
        let mut config = state["workspace"]["config"].clone();
        config["analysis"]["maxFiles"] = json!(max_files);
        config["analysis"]["maxNodes"] = json!(max_nodes);
        success(
            &mut plugin,
            &host,
            "save-config",
            json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
        );
        let bounded = success(&mut plugin, &host, "refresh", json!({}));
        assert!(
            bounded["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|node| node["kind"] != "function"
                    || node["source"]["path"] != "src/z_selected.rs"),
            "夹具必须先复现预算遗漏目标详情；入口骨架现在可能已保留目标文件"
        );
        host.select_paths(&["/project/src/z_selected.rs"]);
        plugin
            .run_command("analyze-file", &host.invocation(), None)
            .unwrap();
        let selected = latest_file_focus(&host);
        assert_eq!(selected["node"]["source"]["path"], "src/z_selected.rs");
        let focused = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(focused["workspace"]["view"], bounded["workspace"]["view"]);
        assert_eq!(
            focused["workspace"]["revision"],
            bounded["workspace"]["revision"]
        );
        assert!(
            focused["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|node| node["source"].is_object())
                .count()
                <= max_nodes,
            "directory placeholders must not consume source-node analysis budget"
        );
        let file_id = selected["node"]["id"].as_str().unwrap();
        assert!(
            focused["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["kind"] == "contains" && edge["from"] == file_id),
            "目标文件的真实内部结构必须有连线"
        );
        assert!(
            focused["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["kind"] == "calls"),
            "目标文件内部调用不能被其它文件抢完预算"
        );
    }
}

#[test]
fn file_analysis_command_replays_failure_in_atlas_ready() {
    let (host, mut plugin, state) = setup();
    host.add_file("ignored.rs", "pub fn ignored() {}\n");
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["exclude"] = json!(["ignored.rs"]);
    let saved = success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    host.select_paths(&["/project/ignored.rs"]);
    let error = plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap_err();
    assert!(error.to_string().contains("FILE_EXCLUDED"));
    let messages = host.view_messages();
    assert!(
        messages.iter().any(|(_, raw)| {
            let message: Value = serde_json::from_str(raw).unwrap();
            message["ok"] == false && message["error"]["code"] == "FILE_EXCLUDED"
        }),
        "命令错误必须同步通知 Atlas，不能只进入宿主通知列表"
    );
    // 首开 iframe 可能错过即时错误，ready 必须仍携带它。
    let ready = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(ready["fileAnalysisError"]["code"], "FILE_EXCLUDED");
    assert!(ready["pendingFileFocus"].is_null());
    assert_eq!(ready["workspace"]["view"], saved["workspace"]["view"]);
    assert_eq!(
        ready["workspace"]["revision"],
        saved["workspace"]["revision"]
    );
    host.select_paths(&["/project/src/lib.rs"]);
    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    let next = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        next["fileAnalysisError"].is_null(),
        "新的有效文件命令清除旧失败"
    );
}

// Native directory commands return immediately; only matching host timers advance the scope.
fn finish_small_native_scope(plugin: &mut Main, host: &MockHost) -> Value {
    let mut state = success(plugin, host, "ready", json!({}));
    for _ in 0..8 {
        if state["analysisTask"]["status"] != "running" {
            return state;
        }
        assert_eq!(state["analysisTask"]["mode"], "scope");
        let timer = openidea_plugin_treedeep_atlas::model::stable_id(
            "atlas-batch",
            state["analysisTask"]["id"].as_str().unwrap(),
        );
        assert!(host.timers().contains_key(&timer));
        plugin.handle_events(&[Event::Timer(timer)], &host.invocation());
        state = success(plugin, host, "ready", json!({}));
    }
    panic!("small native directory fixture did not finish: {state}");
}

#[test]
fn current_scope_command_accepts_directory_package_manifest_and_project_root() {
    let (host, mut plugin, initial) = setup();
    host.add_dir("/project");
    host.add_dir("src/feature");
    host.add_dir("src/feature/sub");
    host.add_file(
        "src/feature/a.rs",
        "pub fn feature_a() { crate::feature_b(); }",
    );
    host.add_file("src/feature/sub/b.rs", "pub fn feature_b() {}");
    host.add_file(
        "src/lib.rs",
        "pub mod feature { pub mod a; pub mod sub { pub mod b; } }
pub use feature::sub::b::feature_b;",
    );
    host.open_editor(
        "/project/src/lib.rs",
        "rust",
        "pub fn unrelated_editor() {}",
        &[],
    );
    for (path, kind, relative) in [
        ("/project/src/feature", "directory", "src/feature"),
        ("/project/Cargo.toml", "package", ""),
        ("/project", "package", ""),
    ] {
        host.select_paths(&[path]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let starting = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(starting["analysisTask"]["status"], "running");
        assert_eq!(starting["analysisTask"]["result"]["completed"], 0);
        let state = finish_small_native_scope(&mut plugin, &host);
        assert_eq!(state["analysisTask"]["status"], "completed", "{state}");
        assert_eq!(state["pendingFileFocus"]["focusMode"], "path-relations");
        assert_eq!(state["pendingFileFocus"]["analysisScope"]["kind"], kind);
        assert_eq!(state["pendingFileFocus"]["analysisScope"]["path"], relative);
        let node_id = state["pendingFileFocus"]["nodeId"].as_str().unwrap();
        let selected = state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == node_id)
            .unwrap();
        assert_eq!(
            selected["pendingSource"]["kind"], "directory",
            "native scope {path}: selected {selected}"
        );
        assert_eq!(selected["pendingSource"]["path"], relative);
        assert!(
            state["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["kind"] == "file" && node["source"]["path"] == "src/feature/a.rs")
        );
        assert_eq!(state["workspace"]["view"], initial["workspace"]["view"]);
        assert_eq!(
            state["workspace"]["revision"],
            initial["workspace"]["revision"]
        );
    }
}

#[test]
fn current_scope_command_reserves_directory_beyond_global_budget_and_rejects_empty_scope() {
    let (host, mut plugin, initial) = setup();
    host.add_dir("z_group");
    host.add_dir("empty");
    host.add_file(
        "z_group/one.rs",
        "pub fn center_one() { center_helper(); } fn center_helper() {}",
    );
    host.add_file("z_group/two.rs", "pub fn center_two() {}");
    host.add_file(
        "a_noise.rs",
        &(0..100)
            .map(|i| {
                format!(
                    "pub fn unrelated_{i}() {{}}
"
                )
            })
            .collect::<String>(),
    );
    let mut config = initial["workspace"]["config"].clone();
    config["analysis"]["maxNodes"] = json!(40);
    let saved = success(
        &mut plugin,
        &host,
        "save-config",
        json!({
            "config":config, "expectedRevision":initial["workspace"]["revision"]
        }),
    );
    host.select_paths(&["/project/z_group"]);
    plugin
        .run_command("analyze-current", &host.invocation(), None)
        .unwrap();
    let state = finish_small_native_scope(&mut plugin, &host);
    assert_eq!(state["analysisTask"]["status"], "completed", "{state}");
    let nodes = state["graph"]["nodes"].as_array().unwrap();
    assert!(
        !nodes
            .iter()
            .any(|node| node["source"]["path"] == "a_noise.rs")
    );
    for path in ["z_group/one.rs", "z_group/two.rs"] {
        assert!(
            nodes
                .iter()
                .any(|n| n["kind"] == "file" && n["source"]["path"] == path),
            "{path}"
        );
    }
    assert_eq!(
        state["workspace"]["revision"],
        saved["workspace"]["revision"]
    );
    host.select_paths(&["/project/empty"]);
    plugin
        .run_command("analyze-current", &host.invocation(), None)
        .unwrap();
    let empty = finish_small_native_scope(&mut plugin, &host);
    assert_eq!(empty["analysisTask"]["status"], "failed", "{empty}");
    assert_eq!(empty["analysisTask"]["result"]["completed"], 0);
    assert!(empty["warnings"].as_array().unwrap().iter().any(|warning| {
        warning
            .as_str()
            .is_some_and(|text| text.contains("没有可读取的源码"))
    }));
    assert!(empty["pendingFileFocus"].is_null());
}

/// 仅由显式环境变量启用：读取真实项目源码，所有 Atlas 写入留在 SDK MockHost 内存中。
/// 用真实 Main::run_command 链路验证大项目预算，禁止向被测项目写缓存或成果。
#[test]
#[ignore = "需要 ATLAS_REAL_PROJECT 与 ATLAS_REAL_TARGETS，默认测试不会扫描用户项目"]
fn real_project_menu_commands_read_only() {
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    let root = PathBuf::from(std::env::var("ATLAS_REAL_PROJECT").expect("ATLAS_REAL_PROJECT"));
    assert!(root.is_absolute() && root.is_dir());
    let targets: Vec<String> = std::env::var("ATLAS_REAL_TARGETS")
        .expect("ATLAS_REAL_TARGETS")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect();
    assert!(!targets.is_empty());
    let root_text = root.to_str().unwrap();
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(root_text));
    host.add_dir(root_text);
    let mut pending = vec![root.clone()];
    let mut read_count = 0usize;
    let mut total_bytes = 0usize;
    let mut supplied_rust = Vec::<String>::new();
    let skipped = [
        ".git",
        ".atlas",
        ".openidea",
        "target",
        "node_modules",
        ".idea",
        "dist",
        "build",
    ];
    while let Some(directory) = pending.pop() {
        let mut entries = std::fs::read_dir(&directory)
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let relative = path
                .strip_prefix(&root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            if kind.is_dir() {
                if !skipped.contains(&name.as_ref()) {
                    assert!(relative.matches('/').count() < 32, "目录过深");
                    host.add_dir(&relative);
                    pending.push(path);
                }
            } else if kind.is_file()
                && (name.ends_with(".rs") || name == "Cargo.toml" || name == "Cargo.lock")
            {
                if entry.metadata().unwrap().len() > 2 * 1024 * 1024 {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                total_bytes += text.len();
                read_count += 1;
                assert!(
                    read_count <= 20000 && total_bytes <= 128 * 1024 * 1024,
                    "只读复现输入上限"
                );
                if relative.ends_with(".rs") {
                    supplied_rust.push(relative.clone());
                }
                host.add_file(&relative, &text);
            }
        }
    }
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    // 直接从真实菜单入口开始；不用先做一轮与目标无关的全项目分析。
    let mut reports =
        vec![json!({"kind":"input", "suppliedFiles":read_count,"suppliedBytes":total_bytes})];
    for relative in targets {
        assert!(!relative.starts_with('/') && !relative.split('/').any(|p| p == ".."));
        let target_path = root.join(&relative);
        let selected_path = target_path.to_str().unwrap();
        host.select_paths(&[selected_path]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let state = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(state["workspace"]["revision"], 0, "分析不应改变成果修订");
        let nodes = state["graph"]["nodes"].as_array().unwrap();
        let scope = &state["pendingFileFocus"]["analysisScope"];
        let scope_path = scope["path"].as_str().unwrap();
        let is_file = scope["kind"] == "file";
        let ids = nodes
            .iter()
            .filter(|node| {
                !node["external"].as_bool().unwrap_or(false)
                    && node["source"]["path"].as_str().is_some_and(|path| {
                        if is_file {
                            path == scope_path
                        } else {
                            scope_path.is_empty() || path.starts_with(&format!("{scope_path}/"))
                        }
                    })
            })
            .map(|node| node["id"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        let edges = state["graph"]["edges"].as_array().unwrap();
        let touching: Vec<_> = edges
            .iter()
            .filter(|edge| {
                ids.contains(edge["from"].as_str().unwrap())
                    || ids.contains(edge["to"].as_str().unwrap())
            })
            .collect();
        let contains = touching
            .iter()
            .filter(|edge| edge["kind"] == "contains")
            .count();
        let calls = touching
            .iter()
            .filter(|edge| edge["kind"] == "calls")
            .count();
        assert!(!ids.is_empty(), "所选源码未进入图：{relative}");
        assert!(contains > 0, "所选源码结构边丢失：{relative}");
        assert!(calls > 0, "该验证目标应存在调用边：{relative}");
        let prefix = if scope_path.is_empty() {
            String::new()
        } else {
            format!("{scope_path}/")
        };
        let expected_branches: BTreeSet<_> = supplied_rust
            .iter()
            .filter_map(|path| path.strip_prefix(&prefix))
            .filter_map(|path| path.split_once('/').map(|(branch, _)| branch.to_string()))
            .collect();
        let scope_files: Vec<_> = nodes
            .iter()
            .filter(|node| node["kind"] == "file")
            .filter_map(|node| node["source"]["path"].as_str())
            .filter(|path| {
                if is_file {
                    *path == scope_path
                } else {
                    path.starts_with(&prefix)
                }
            })
            .collect();
        let represented_branches: BTreeSet<_> = scope_files
            .iter()
            .filter_map(|path| path.strip_prefix(&prefix))
            .filter_map(|path| path.split_once('/').map(|(branch, _)| branch.to_string()))
            .collect();
        if !is_file {
            assert!(
                expected_branches.is_subset(&represented_branches),
                "late branch missing: {:?}",
                expected_branches
                    .difference(&represented_branches)
                    .collect::<Vec<_>>()
            );
        }
        let report = json!({"target":relative,"scope":scope,"scopeNodes":ids.len(),
            "scopeFiles":scope_files.len(),"expectedBranches":expected_branches,"representedBranches":represented_branches,
            "budgetExceeded":state["graph"]["coverage"]["budgetExceeded"],
            "touchingEdges":touching.len(),"contains":contains,"calls":calls,
            "nodes":nodes.len(),"edges":edges.len(),"snapshotId":state["graph"]["snapshotId"],
            "truncated":state["graph"]["coverage"]["truncated"],
            "pendingNode":state["pendingFileFocus"]["nodeId"]});
        println!("{}", serde_json::to_string(&report).unwrap());
        reports.push(report);
        if let Ok(output) = std::env::var("ATLAS_REAL_OUTPUT") {
            let output = PathBuf::from(output);
            assert!(output.starts_with("/tmp/") && !output.starts_with(&root));
            std::fs::create_dir_all(&output).unwrap();
            let name = relative.replace(['/', '.'], "_");
            std::fs::write(
                output.join(format!("{name}.json")),
                serde_json::to_vec(&state).unwrap(),
            )
            .unwrap();
        }
        success(
            &mut plugin,
            &host,
            "file-focus-applied",
            json!({"commandId":state["pendingFileFocus"]["commandId"]}),
        );
    }
    if let Ok(output) = std::env::var("ATLAS_REAL_OUTPUT") {
        std::fs::write(
            PathBuf::from(output).join("report.json"),
            serde_json::to_vec_pretty(&reports).unwrap(),
        )
        .unwrap();
    }
}

/// MockHost 只模拟已经授予的域名；原生 net:ask 对话框的来源语义由宿主 run_command 契约保证。
fn api_pending_fixture() -> (MockHost, Main, Value, Value) {
    let (host, mut plugin, state) = setup();
    let (host, state) = compatible(host, &mut plugin, &state, sse_result);
    let host = api_network_capabilities(host, false);
    let started = start_ai(&mut plugin, &host, &state);
    assert_eq!(started["delivery"], "permission-required");
    assert_eq!(started["request"]["status"], "pending");
    assert!(started["request"]["apiAuthorization"]["configFingerprint"].is_string());
    assert!(host.requests().is_empty());
    (host, plugin, state, started["request"].clone())
}

fn api_network_capabilities(host: MockHost, allow_origin: bool) -> MockHost {
    let mut capabilities = CAPS.to_vec();
    capabilities.extend(["net:ask", "secrets"]);
    if allow_origin {
        capabilities.push("net:model.example");
    }
    host.with_capabilities(&capabilities)
}

#[test]
fn api_authorization_waits_without_http_and_only_native_action_can_resume() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    let notices = host.notifications_with_actions();
    assert_eq!(notices.len(), 1);
    assert!(
        host.project_notifications().is_empty(),
        "通知必须绑定当前调用窗口"
    );
    let notice = &notices[0];
    assert!(notice.notification.body.contains("尚未发送"));
    assert!(notice.notification.body.contains("model.example"));
    assert!(!notice.notification.body.contains(SOURCE));
    assert_eq!(notice.actions.len(), 2);
    assert_eq!(notice.actions[0].command, "continue-api-request");
    assert_eq!(notice.actions[0].label, "授权并继续");
    assert_eq!(
        notice.actions[0].argument.as_deref(),
        request["id"].as_str()
    );
    assert_eq!(notice.actions[1].command, "open-plugin-permissions");
    assert!(notice.actions[1].argument.is_none());
    assert_eq!(host.opened_permissions(), 0);
    assert!(
        !request
            .to_string()
            .contains("test-only-not-a-real-credential")
    );

    // 网页即使伪造相同消息名也不能直接走原生命令；显示通知本身不能发送请求。
    let rejected = send(
        &mut plugin,
        &host,
        "continue-api-request",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(rejected["error"]["code"], "UNKNOWN_OPERATION");
    let shown = success(
        &mut plugin,
        &host,
        "show-api-authorization-notice",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(shown["status"], "submitted");
    assert_eq!(shown["visibility"], "unknown");
    assert!(shown.get("shown").is_none());
    assert_eq!(shown["authorizationCommand"], "Atlas：授权并继续 AI 解读");
    assert_eq!(host.notifications_with_actions().len(), 2);
    assert!(host.requests().is_empty());
    success(&mut plugin, &host, "open-plugin-permissions", json!({}));
    assert_eq!(host.opened_permissions(), 1);

    let host = api_network_capabilities(host, true);
    plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap();
    assert_eq!(host.requests().len(), 1);
    assert_eq!(
        host.requests()[0].url,
        "https://model.example/v1/chat/completions"
    );
    let streaming = success(&mut plugin, &host, "ready", json!({}));
    let streaming_request = request_from_state(&streaming, &request["id"]);
    assert_eq!(streaming_request["status"], "streaming");
    assert!(streaming_request.get("apiAuthorization").is_none());
    let duplicate = plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    assert!(duplicate.to_string().contains("REQUEST_NOT_ACTIVE"));
    assert_eq!(host.requests().len(), 1);

    let timer = host.fire_timer(&current_stream_timer(&host)).unwrap();
    plugin.handle_events(&[timer], &host.invocation());
    let completed = success(&mut plugin, &host, "ready", json!({}));
    let finished = request_from_state(&completed, &request["id"]);
    assert_eq!(finished["status"], "completed");
    assert!(finished["resultId"].is_string());
    assert!(
        plugin
            .run_command(
                "continue-api-request",
                &host.invocation(),
                request["id"].as_str()
            )
            .is_err()
    );
    assert_eq!(host.requests().len(), 1);
    let after = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(request_from_state(&after, &request["id"]), finished);
}

#[test]
fn api_authorization_denial_stays_pending_then_cancel_blocks_late_actions() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    // net:ask 本身也可能尚未启用；拒绝后不自动重放，也不循环弹出通知。
    let mut caps = CAPS.to_vec();
    caps.push("secrets");
    let host = host.with_capabilities(&caps);
    plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap();
    let waiting = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&waiting, &request["id"])["status"],
        "pending"
    );
    assert!(request_from_state(&waiting, &request["id"])["apiAuthorization"].is_object());
    assert_eq!(host.notifications_with_actions().len(), 1);
    assert!(host.requests().is_empty());

    let cancelled = success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(cancelled["request"]["status"], "cancelled");
    assert!(cancelled["request"].get("apiAuthorization").is_none());
    assert!(
        !host
            .status_items()
            .contains_key("atlas-network-authorization")
    );
    assert!(
        cancelled["request"]["error"]
            .as_str()
            .unwrap()
            .contains("尚未发送")
    );
    let host = api_network_capabilities(host, true);
    let error = plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("REQUEST_CANCELLED"));
    let shown = send(
        &mut plugin,
        &host,
        "show-api-authorization-notice",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(shown["error"]["code"], "REQUEST_CANCELLED");
    assert!(host.requests().is_empty());
}

#[test]
fn api_authorization_rechecks_source_snapshot_and_configuration_before_http() {
    for change in ["live-hash", "new-snapshot", "saved-config"] {
        let (host, mut plugin, _, request) = api_pending_fixture();
        let host = api_network_capabilities(host, true);
        let code = match change {
            "live-hash" => {
                host.add_file("src/lib.rs", "pub fn greet() { /* changed */ }\n");
                "STALE_SOURCE"
            }
            "new-snapshot" => {
                host.add_file("src/lib.rs", "pub fn greet() { /* changed */ }\n");
                success(&mut plugin, &host, "refresh", json!({}));
                "STALE_SOURCE"
            }
            "saved-config" => {
                let state = success(&mut plugin, &host, "ready", json!({}));
                let mut config = state["workspace"]["config"].clone();
                config["ai"]["model"] = json!("another-mock-model");
                success(
                    &mut plugin,
                    &host,
                    "save-config",
                    json!({
                        "config":config, "expectedRevision":state["workspace"]["revision"]
                    }),
                );
                "REQUEST_CANCELLED"
            }
            _ => unreachable!(),
        };
        let error = plugin
            .run_command(
                "continue-api-request",
                &host.invocation(),
                request["id"].as_str(),
            )
            .unwrap_err();
        assert!(error.to_string().contains(code), "{change}: {error}");
        assert!(host.requests().is_empty(), "{change}");
    }
}

#[test]
fn api_authorization_is_bound_to_invocation_project_and_opaque_request_id() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    let host = api_network_capabilities(host, true);
    for argument in [
        None,
        Some("{\"requestId\":\"other\"}"),
        Some("request-short"),
    ] {
        let error = plugin
            .run_command("continue-api-request", &host.invocation(), argument)
            .unwrap_err();
        assert!(error.to_string().contains("INVALID_REQUEST"));
    }
    // SDK Mock 的相对文件键不按项目隔离；换一个真实独立存储 fixture，保留同一插件实例，
    // 才能证明它不会从内存中的原项目会话回退取出请求。
    let other = api_network_capabilities(MockHost::install(), true);
    other.set_project_root(Some("/other-project"));
    other.add_project(ROOT);
    other.declare_secret(ai::SECRET_NAME);
    other.set_secret(ai::SECRET_NAME, "test-only-not-a-real-credential");
    let error = plugin
        .run_command(
            "continue-api-request",
            &other.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("REQUEST_NOT_FOUND"), "{error}");
    other.set_project_root(None);
    let error = plugin
        .run_command(
            "continue-api-request",
            &other.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("NO_PROJECT"));
    // 权限设置本身不需要借用其它项目或授权网络。
    plugin
        .run_command("open-plugin-permissions", &other.invocation(), None)
        .unwrap();
    assert_eq!(other.opened_permissions(), 1);
    assert!(host.requests().is_empty());
    assert!(other.requests().is_empty());
}

#[test]
fn api_authorization_pending_ticket_survives_reload_without_sending() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    plugin.deactivate();
    let mut reloaded = Main::default();
    reloaded.activate(&host.context("treedeep.atlas")).unwrap();
    let state = success(&mut reloaded, &host, "ready", json!({}));
    let restored = request_from_state(&state, &request["id"]);
    assert_eq!(restored["status"], "pending");
    assert_eq!(restored["apiAuthorization"], request["apiAuthorization"]);
    assert!(host.requests().is_empty());
    assert_eq!(host.notifications_with_actions().len(), 1);
    // 重载后 ready 只给目录：由测试明确重新读取授权请求所绑定的源码。
    // 保留真正的权限校验，而不是将旧请求当成可直接发送的 HTTP。
    let verified = analyzed_file(&mut reloaded, &host, state, "src/lib.rs");
    assert_eq!(verified["graph"]["snapshotId"], request["graphSnapshotId"]);
    let host = api_network_capabilities(host, true);
    reloaded
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap();
    assert_eq!(host.requests().len(), 1);
}

#[test]
fn api_authorization_fingerprint_rejects_external_config_change_after_reload() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    plugin.deactivate();
    // 模拟另一窗口更改实际生效的插件级公开配置，不修改已退为旧项目副本的模型字段。
    let key = "code-atlas/global-model/v1";
    let saved = openidea_plugin::host::storage::get(key).unwrap().unwrap();
    assert!(saved.contains("mock-only-model"));
    openidea_plugin::host::storage::set(
        key,
        &saved.replace("mock-only-model", "changed-after-reload"),
    )
    .unwrap();
    let host = api_network_capabilities(host, true);
    let mut reloaded = Main::default();
    reloaded.activate(&host.context("treedeep.atlas")).unwrap();
    let error = reloaded
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("AI_CONFIG_CHANGED"), "{error}");
    assert!(host.requests().is_empty());
}

#[test]
fn api_authorization_must_persist_ticket_consumption_before_http() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    let mut caps: Vec<&str> = CAPS
        .iter()
        .copied()
        .filter(|cap| *cap != "project.write")
        .collect();
    caps.extend(["secrets", "net:model.example", "net:ask"]);
    let host = host.with_capabilities(&caps);
    let error = plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("permission") || error.to_string().contains("只读"),
        "{error}"
    );
    assert!(
        host.requests().is_empty(),
        "无法保存消费标记时不能先发 HTTP"
    );
    let host = api_network_capabilities(host, true);
    plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap();
    assert_eq!(host.requests().len(), 1);
}

#[test]
fn api_authorization_redirect_denial_after_initial_send_is_terminal_and_not_replayed() {
    const CREDENTIAL: &str = "test-only-not-a-real-credential";
    let (host, mut plugin, _, request) = api_pending_fixture();
    let host = api_network_capabilities(host, true);
    // SDK Mock 在进入处理器前记录首跳 HTTP；模拟宿主随后拒绝另一个重定向主机。
    host.on_fetch(|_| {
        Err(openidea_plugin::Error::Denied(
            "net:redirect.example".into(),
        ))
    });
    let error = plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            request["id"].as_str(),
        )
        .unwrap_err();
    // The SDK Mock redacts post-send handler errors for requests that expand secrets.
    assert!(error.to_string().contains("HOST_ERROR"), "{error}");
    assert!(
        error
            .to_string()
            .contains("HTTP request using secrets failed"),
        "{error}"
    );
    assert!(!error.to_string().contains(CREDENTIAL));
    assert!(!error.to_string().contains("AI_NETWORK_PERMISSION"));
    assert_eq!(host.requests().len(), 1);
    let state = success(&mut plugin, &host, "ready", json!({}));
    let failed = request_from_state(&state, &request["id"]);
    assert_eq!(failed["status"], "failed");
    assert!(!state.to_string().contains(CREDENTIAL));
    assert!(failed.get("apiAuthorization").is_none());
    assert_eq!(host.notifications_with_actions().len(), 1);
    assert!(
        plugin
            .run_command(
                "continue-api-request",
                &host.invocation(),
                request["id"].as_str()
            )
            .is_err()
    );
    assert_eq!(host.requests().len(), 1);
    plugin.deactivate();
    let mut reloaded = Main::default();
    reloaded.activate(&host.context("treedeep.atlas")).unwrap();
    assert!(
        reloaded
            .run_command(
                "continue-api-request",
                &host.invocation(),
                request["id"].as_str()
            )
            .is_err()
    );
    assert_eq!(host.requests().len(), 1);
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, message)| !message.contains(CREDENTIAL))
    );
}

#[test]
fn api_authorization_ui_actions_only_open_native_surfaces_and_fail_recoverably() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    let action_calls = Rc::new(RefCell::new(0));
    let center_calls = Rc::new(RefCell::new(0));
    let actions = action_calls.clone();
    host.on_command("navigate.findAction", move |argument| {
        assert!(argument.is_none(), "Find Action 没有受支持的预填参数");
        *actions.borrow_mut() += 1;
        Ok(None)
    });
    let centers = center_calls.clone();
    host.on_command("view.notifications", move |argument| {
        assert!(argument.is_none());
        *centers.borrow_mut() += 1;
        Ok(None)
    });
    for (operation, code) in [
        (
            "open-authorization-actions",
            "AUTHORIZATION_ACTIONS_UNAVAILABLE",
        ),
        (
            "open-notification-center",
            "NOTIFICATION_CENTER_UNAVAILABLE",
        ),
    ] {
        let reply = send(
            &mut plugin,
            &host,
            operation,
            json!({"requestId":request["id"]}),
        );
        assert_eq!(reply["error"]["code"], code);
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Atlas：授权并继续 AI 解读")
        );
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("ide.commands")
        );
    }
    assert_eq!(*action_calls.borrow(), 0);
    assert_eq!(*center_calls.borrow(), 0);
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&state, &request["id"])["apiAuthorization"],
        request["apiAuthorization"]
    );
    assert_eq!(
        request_from_state(&state, &request["id"])["status"],
        "pending"
    );
    let mut caps = CAPS.to_vec();
    caps.extend(["net:ask", "secrets", "ide.commands"]);
    let host = host.with_capabilities(&caps);
    let opened = success(
        &mut plugin,
        &host,
        "open-authorization-actions",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(opened["status"], "requested");
    assert_eq!(opened["authorizationCommand"], "Atlas：授权并继续 AI 解读");
    let center = success(&mut plugin, &host, "open-notification-center", json!({}));
    assert_eq!(center["status"], "requested");
    assert_eq!(center["mayToggle"], true);
    assert_eq!(*action_calls.borrow(), 1);
    assert_eq!(*center_calls.borrow(), 1);
    let rejected = send(&mut plugin, &host, "authorize-api-request", json!({}));
    assert_eq!(rejected["error"]["code"], "UNKNOWN_OPERATION");
    assert!(
        host.requests().is_empty(),
        "打开 UI 不能代替用户点击原生授权命令"
    );

    host.on_command("view.notifications", |_| {
        Err(openidea_plugin::Error::NotFound(
            "view.notifications".into(),
        ))
    });
    assert_eq!(
        send(&mut plugin, &host, "open-notification-center", json!({}))["error"]["code"],
        "NOTIFICATION_CENTER_UNAVAILABLE"
    );
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":request["id"]}),
    );
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "open-authorization-actions",
            json!({"requestId":request["id"]})
        )["error"]["code"],
        "REQUEST_CANCELLED"
    );
    assert_eq!(*action_calls.borrow(), 1);
    assert!(host.requests().is_empty());
}

#[test]
fn api_authorization_visible_native_action_resumes_one_once_and_is_published() {
    let manifest: toml::Value = toml::from_str(include_str!("../plugin.toml")).unwrap();
    let commands = manifest["contributes"]["commands"].as_array().unwrap();
    let visible = commands
        .iter()
        .find(|command| command["id"].as_str() == Some("authorize-api-request"))
        .unwrap();
    // The manifest uses the English localization key; the Chinese label is supplied by the locale.
    let title = "Atlas: Authorize and Continue AI Analysis";
    assert_eq!(visible["title"].as_str(), Some(title));
    let chinese: Value = serde_json::from_str(include_str!("../locales/zh-CN.json")).unwrap();
    assert_eq!(chinese[title].as_str(), Some("Atlas：授权并继续 AI 解读"));
    assert_eq!(visible["hidden"].as_bool(), Some(false));
    let hidden = commands
        .iter()
        .find(|command| command["id"].as_str() == Some("continue-api-request"))
        .unwrap();
    assert_eq!(hidden["hidden"].as_bool(), Some(true));

    let (host, mut plugin, _, request) = api_pending_fixture();
    assert_eq!(
        host.status_items()["atlas-network-authorization"]
            .command
            .as_deref(),
        Some("authorize-api-request")
    );
    assert!(
        plugin
            .run_command(
                "authorize-api-request",
                &host.invocation(),
                request["id"].as_str()
            )
            .is_err()
    );
    assert!(host.requests().is_empty());
    let host = api_network_capabilities(host, true);
    plugin
        .run_command("authorize-api-request", &host.invocation(), None)
        .unwrap();
    assert_eq!(host.requests().len(), 1);
    assert!(
        !host
            .status_items()
            .contains_key("atlas-network-authorization")
    );
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&state, &request["id"])["status"],
        "streaming"
    );
    assert!(
        plugin
            .run_command("authorize-api-request", &host.invocation(), None)
            .unwrap_err()
            .to_string()
            .contains("NO_API_AUTHORIZATION")
    );
    assert!(
        plugin
            .run_command("continue-api-request", &host.invocation(), None)
            .unwrap_err()
            .to_string()
            .contains("INVALID_REQUEST")
    );
    assert_eq!(host.requests().len(), 1);
}

#[test]
fn api_authorization_visible_picker_cancellation_and_choice_preserve_other_requests() {
    let (host, mut plugin, _, first) = api_pending_fixture();
    let state = success(&mut plugin, &host, "ready", json!({}));
    let second = start_ai(&mut plugin, &host, &state)["request"].clone();
    assert_ne!(first["id"], second["id"]);
    host.answer_next_prompt(None);
    assert!(
        plugin
            .run_command("authorize-api-request", &host.invocation(), None)
            .unwrap()
            .is_none()
    );
    assert!(host.requests().is_empty());
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&state, &first["id"])["status"],
        "pending"
    );
    assert_eq!(
        request_from_state(&state, &second["id"])["status"],
        "pending"
    );

    let host = api_network_capabilities(host, true);
    host.answer_next_prompt(Some(&[second["id"].as_str().unwrap()]));
    plugin
        .run_command("authorize-api-request", &host.invocation(), None)
        .unwrap();
    assert_eq!(host.requests().len(), 1);
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        request_from_state(&state, &second["id"])["status"],
        "streaming"
    );
    assert_eq!(
        request_from_state(&state, &first["id"])["status"],
        "pending"
    );
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":first["id"]}),
    );
    assert!(
        plugin
            .run_command("authorize-api-request", &host.invocation(), None)
            .unwrap_err()
            .to_string()
            .contains("NO_API_AUTHORIZATION")
    );
    assert_eq!(host.requests().len(), 1);
}

#[test]
fn api_authorization_visible_native_action_rechecks_source_and_never_falls_back_to_other_project() {
    let (host, mut plugin, _, request) = api_pending_fixture();
    let host = api_network_capabilities(host, true);
    host.add_file(
        "src/lib.rs",
        "pub fn greet() { /* changed before native action */ }\n",
    );
    assert!(
        plugin
            .run_command("authorize-api-request", &host.invocation(), None)
            .unwrap_err()
            .to_string()
            .contains("STALE_SOURCE")
    );
    assert!(host.requests().is_empty());

    // 同一插件保留原项目会话，但独立项目 fixture 中没有这张授权票据。
    let other = api_network_capabilities(MockHost::install(), true);
    other.set_project_root(Some("/other-authorization-project"));
    other.add_project(ROOT);
    let error = plugin
        .run_command("authorize-api-request", &other.invocation(), None)
        .unwrap_err();
    assert!(
        error.to_string().contains("NO_API_AUTHORIZATION"),
        "{error}"
    );
    let (project_id, _) = latest_binding(&other);
    assert!(project_id.is_empty() || project_id != request["projectId"].as_str().unwrap());
    other.set_project_root(None);
    assert!(
        plugin
            .run_command("authorize-api-request", &other.invocation(), None)
            .unwrap_err()
            .to_string()
            .contains("NO_PROJECT")
    );
    assert!(host.requests().is_empty());
    assert!(other.requests().is_empty());
}

fn analysis_note_completed_state(plugin: &mut Main, host: &MockHost, state: &Value) -> Value {
    let state = host_ai(plugin, host, state);
    let started = success(
        plugin,
        host,
        "ai-request",
        json!({
            "nodeIds":[node(&state,"greet")["id"],node(&state,"helper")["id"]],
            "kind":"explain","question":"解释调用与被调用两处源码","createdAt":"2026-12-11T00:00:00Z"
        }),
    );
    let request = &started["request"];
    let mut result = submission(request);
    result["citations"] = json!(
        request["anchors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|anchor| ai::anchor_key(
                &serde_json::from_value::<SourceAnchor>(anchor.clone()).unwrap()
            ))
            .collect::<Vec<_>>()
    );
    plugin
        .call("atlas_submit", &result.to_string(), &host.invocation())
        .unwrap();
    success(plugin, host, "ready", json!({}))
}

fn analysis_note_payload(state: &Value, source_index: usize) -> Value {
    json!({
        "projectId":state["projectId"],
        "analysisId":state["workspace"]["analyses"][0]["id"],
        "sourceIndex":source_index,"title":"我的理解","body":"## 核对记录\n保留 AI 原解读，并补充学习者自己的理解。",
        "status":"draft","tags":["待核对"],"scope":"project-usage","author":"reader",
        "createdAt":"2026-12-11T01:00:00Z","expectedRevision":state["workspace"]["revision"]
    })
}

// 通过真实存储恢复已保存的旧解读，模拟本次运行已无法再读取的第三方库版本或旧记录。
fn analysis_note_rewrite_saved(
    plugin: &mut Main,
    host: &MockHost,
    edit: impl FnOnce(&mut openidea_plugin_treedeep_atlas::model::WorkspaceData),
) -> Value {
    use openidea_plugin_treedeep_atlas::{bridge::HostFiles, store::AtlasStore};
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let mut workspace = store.load().unwrap();
    let revision = workspace.revision;
    edit(&mut workspace);
    store.save(&mut workspace, revision).unwrap();
    success(plugin, host, "ready", json!({}))
}

#[test]
fn analysis_note_save_creates_draft_bound_to_selected_analysis_source() {
    let (host, mut plugin, state) = setup();
    let state = analysis_note_completed_state(&mut plugin, &host, &state);
    let original = state["workspace"]["analyses"][0].clone();
    assert_eq!(original["anchors"].as_array().unwrap().len(), 2);
    let payload = analysis_note_payload(&state, 1);
    let reply = send_unbound(&mut plugin, &host, "save-analysis-note", payload.clone());
    assert_eq!(reply["ok"], true, "{reply}");
    let saved = &reply["data"];
    let note = &saved["workspace"]["notes"][0];
    assert_eq!(saved["createdNoteId"], note["id"]);
    assert_eq!(note["status"], "draft");
    assert_eq!(note["revisions"][0]["body"], payload["body"]);
    assert_eq!(
        note["revisions"][0]["origin"],
        format!("ai-analysis:{}", original["id"].as_str().unwrap())
    );
    assert_eq!(note["bindings"][0]["anchor"], original["anchors"][1]);
    assert_eq!(saved["workspace"]["analyses"][0], original);
    assert_eq!(
        saved["workspace"]["revision"].as_u64().unwrap(),
        state["workspace"]["revision"].as_u64().unwrap() + 1
    );
    assert!(host.requests().is_empty(), "添加笔记不能触发模型请求");
    let mut restarted = Main::default();
    let restored = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(restored["workspace"]["notes"][0], *note);
}

#[test]
fn analysis_note_save_preserves_historical_source_instead_of_current_file() {
    let (host, mut plugin, state) = setup();
    let state = analysis_note_completed_state(&mut plugin, &host, &state);
    let original = state["workspace"]["analyses"][0]["anchors"][0].clone();
    host.add_file(
        "src/lib.rs",
        "pub fn greet() { /* changed */ }\nfn helper() { /* changed */ }\n",
    );
    let current = reread_file(&mut plugin, &host, "src/lib.rs");
    assert_ne!(current["graph"]["snapshotId"], state["graph"]["snapshotId"]);
    let reply = send_unbound(
        &mut plugin,
        &host,
        "save-analysis-note",
        analysis_note_payload(&current, 0),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(
        reply["data"]["workspace"]["notes"][0]["bindings"][0]["anchor"],
        original
    );
    assert_ne!(
        original["contentHash"],
        node(
            &current,
            original["symbol"]
                .as_str()
                .unwrap()
                .rsplit("::")
                .next()
                .unwrap()
        )["source"]["contentHash"]
    );
}

#[test]
fn analysis_note_save_keeps_library_version_and_original_source_identity() {
    let (host, mut plugin, state) = setup();
    analysis_note_completed_state(&mut plugin, &host, &state);
    let state = analysis_note_rewrite_saved(&mut plugin, &host, |workspace| {
        let mut anchor = workspace.analyses[0].anchors[0].clone();
        anchor.package.id = "registry+https://example.invalid/index#demo-lib@1.2.3".into();
        anchor.package.name = "demo-lib".into();
        anchor.package.version = "1.2.3".into();
        anchor.package.source = "registry+https://example.invalid/index".into();
        anchor.package.checksum = Some("c".repeat(64));
        anchor.package.workspace = false;
        anchor.package.resolved = true;
        anchor.package.features = vec!["async".into()];
        anchor.package.manifest_path = "/old-cargo-cache/demo-lib-1.2.3/Cargo.toml".into();
        anchor.path = "/old-cargo-cache/demo-lib-1.2.3/src/lib.rs".into();
        anchor.snapshot_id = "external-fragment-original".into();
        anchor.git_commit = None;
        workspace.analyses[0].status = "historical".into();
        workspace.analyses[0].anchors = vec![anchor.clone()];
        workspace.requests[0].anchors = vec![anchor];
    });
    let original = state["workspace"]["analyses"][0]["anchors"][0].clone();
    assert_ne!(original["snapshotId"], state["graph"]["snapshotId"]);
    let mut payload = analysis_note_payload(&state, 0);
    payload["scope"] = json!("library-source");
    let reply = send_unbound(&mut plugin, &host, "save-analysis-note", payload);
    assert_eq!(reply["ok"], true, "{reply}");
    let note = &reply["data"]["workspace"]["notes"][0];
    assert_eq!(note["scope"], "library-source");
    assert_eq!(note["bindings"][0]["anchor"], original);
    assert!(host.requests().is_empty());
}

#[test]
fn analysis_note_save_rejects_forged_selection_overwrites_and_cross_project_messages() {
    let (host, mut plugin, state) = setup();
    let state = analysis_note_completed_state(&mut plugin, &host, &state);
    for (field, value, expected) in [
        ("analysisId", json!("missing"), "ANALYSIS_NOT_FOUND"),
        ("sourceIndex", json!(-1), "INVALID_REQUEST"),
        ("sourceIndex", json!(0.5), "INVALID_REQUEST"),
        ("sourceIndex", json!("0"), "INVALID_REQUEST"),
        ("sourceIndex", json!(99), "SOURCE_NOT_FOUND"),
        ("noteId", json!("existing-note"), "INVALID_REQUEST"),
        (
            "nodeId",
            node(&state, "greet")["id"].clone(),
            "INVALID_REQUEST",
        ),
        ("anchor", json!({"projectId":"forged"}), "INVALID_REQUEST"),
        ("anchors", json!([]), "INVALID_REQUEST"),
        ("status", json!("verified"), "INVALID_REQUEST"),
        ("projectId", json!("other-project"), "PROJECT_MISMATCH"),
        ("body", json!("x".repeat(256 * 1024 + 1)), "STORAGE_ERROR"),
    ] {
        let mut payload = analysis_note_payload(&state, 0);
        payload[field] = value;
        let reply = send_unbound(&mut plugin, &host, "save-analysis-note", payload);
        assert_eq!(reply["error"]["code"], expected, "{field}: {reply}");
    }
    let mut missing_project = analysis_note_payload(&state, 0);
    missing_project.as_object_mut().unwrap().remove("projectId");
    assert_eq!(
        send_unbound(&mut plugin, &host, "save-analysis-note", missing_project)["error"]["code"],
        "PROJECT_CONTEXT_REQUIRED"
    );
    let unchanged = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(unchanged["workspace"], state["workspace"]);
    host.set_project_root(None);
    assert_eq!(
        send_unbound(
            &mut plugin,
            &host,
            "save-analysis-note",
            analysis_note_payload(&state, 0)
        )["error"]["code"],
        "NO_PROJECT"
    );
    assert!(host.requests().is_empty());
}

#[test]
fn analysis_note_save_rejects_incomplete_or_inconsistent_saved_results() {
    for (case, expected) in [
        ("missing-request", "REQUEST_NOT_FOUND"),
        ("unfinished", "REQUEST_NOT_COMPLETED"),
        ("draft-result", "ANALYSIS_NOT_SAVED"),
        ("result-id", "ANALYSIS_SOURCE_MISMATCH"),
        ("kind", "ANALYSIS_SOURCE_MISMATCH"),
        ("snapshot", "ANALYSIS_SOURCE_MISMATCH"),
        ("source", "ANALYSIS_SOURCE_MISMATCH"),
        ("foreign-request", "PROJECT_MISMATCH"),
        ("foreign-anchor", "PROJECT_MISMATCH"),
    ] {
        let (host, mut plugin, state) = setup();
        analysis_note_completed_state(&mut plugin, &host, &state);
        let state = analysis_note_rewrite_saved(&mut plugin, &host, |workspace| match case {
            "missing-request" => workspace.requests.clear(),
            "unfinished" => workspace.requests[0].status = "handed-off".into(),
            "draft-result" => workspace.analyses[0].status = "draft".into(),
            "result-id" => workspace.requests[0].result_id = Some("another-analysis".into()),
            "kind" => workspace.requests[0].kind = "architecture".into(),
            "snapshot" => workspace.requests[0].graph_snapshot_id = "another-snapshot".into(),
            "source" => workspace.analyses[0].anchors[0].content_hash = "a".repeat(64),
            "foreign-request" => workspace.requests[0].project_id = "other-project".into(),
            "foreign-anchor" => {
                workspace.analyses[0].anchors[0].project_id = "other-project".into();
                workspace.requests[0].anchors = workspace.analyses[0].anchors.clone();
            }
            _ => unreachable!(),
        });
        let reply = send_unbound(
            &mut plugin,
            &host,
            "save-analysis-note",
            analysis_note_payload(&state, 0),
        );
        assert_eq!(reply["error"]["code"], expected, "{case}: {reply}");
        let unchanged = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(unchanged["workspace"], state["workspace"], "{case}");
        assert!(host.requests().is_empty());
    }
}

#[test]
fn analysis_note_save_conflicts_preserve_existing_records_and_retry_creates_new_note() {
    use openidea_plugin_treedeep_atlas::{bridge::HostFiles, store::AtlasStore};
    let (host, mut plugin, state) = setup();
    let state = analysis_note_completed_state(&mut plugin, &host, &state);
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let mut concurrent = store.load().unwrap();
    let revision = concurrent.revision;
    concurrent.view.query = "other-window".into();
    store.save(&mut concurrent, revision).unwrap();
    let original_payload = analysis_note_payload(&state, 0);
    let conflict = send_unbound(
        &mut plugin,
        &host,
        "save-analysis-note",
        original_payload.clone(),
    );
    assert_eq!(conflict["error"]["code"], "STALE_REVISION");
    assert!(store.load().unwrap().notes.is_empty());
    let reloaded = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(reloaded["workspace"]["view"]["query"], "other-window");
    let saved = success(
        &mut plugin,
        &host,
        "save-analysis-note",
        analysis_note_payload(&reloaded, 0),
    );
    assert_eq!(
        send_unbound(&mut plugin, &host, "save-analysis-note", original_payload)["error"]["code"],
        "STALE_REVISION"
    );
    let again = success(
        &mut plugin,
        &host,
        "save-analysis-note",
        analysis_note_payload(&saved, 0),
    );
    assert_eq!(again["workspace"]["notes"].as_array().unwrap().len(), 2);
    assert_ne!(again["createdNoteId"], saved["createdNoteId"]);
    assert_eq!(
        again["workspace"]["notes"][0],
        saved["workspace"]["notes"][0]
    );
    assert_eq!(
        again["workspace"]["analyses"],
        state["workspace"]["analyses"]
    );
}

fn assert_committed_budget_stop(state: &Value, host: &MockHost, code: &str, limit: u64) {
    assert_eq!(
        state["analysisTask"]["status"], "cancelled",
        "{}",
        state["analysisTask"]
    );
    assert_eq!(
        state["analysisTask"]["reason"], "budget-limit",
        "{}",
        state["analysisTask"]
    );
    let evidence = state["analysisTask"]["result"]["budgetExceeded"]
        .as_array()
        .expect("task budget evidence");
    let exceeded = evidence
        .iter()
        .find(|entry| entry["code"] == code)
        .expect("requested budget evidence");
    assert_eq!(exceeded["limit"], limit);
    assert!(exceeded["observed"].as_u64().unwrap() > limit);
    let project = host.invocation().project().unwrap();
    let stored: Value = serde_json::from_str(
        &project
            .read_file(".atlas/cache/analysis-task.json")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        stored["task"]["result"]["budgetExceeded"],
        state["analysisTask"]["result"]["budgetExceeded"],
        "the exact terminal evidence must survive reload"
    );
    let completed = state["analysisTask"]["result"]["completed"]
        .as_u64()
        .unwrap();
    if state["analysisArchive"].is_object() {
        assert_eq!(state["analysisArchive"]["completed"], completed);
        assert!(
            state["analysisArchive"]["usage"][code].as_u64().unwrap() <= limit,
            "rejected work must not enter the committed archive"
        );
    } else {
        assert_eq!(
            completed, 0,
            "no accepted batch may be claimed without an archive"
        );
    }
    let checkpoint: Value = serde_json::from_str(
        &project
            .read_file(".atlas/cache/analysis-progress.json")
            .unwrap(),
    )
    .unwrap();
    if checkpoint.is_object() {
        assert_eq!(
            checkpoint["cursor"], completed,
            "a failed candidate must not advance its saved cursor"
        );
    }
}

#[test]
fn budget_failures_replay_identical_structured_evidence() {
    for (field, limit, code) in [
        ("maxFileBytes", 1024, "maxFileBytes"),
        ("maxNodes", 10, "maxNodes"),
        ("maxEdges", 10, "maxEdges"),
    ] {
        let (host, mut plugin, state) = setup();
        host.add_dir("src");
        host.add_file("src/lib.rs", "pub mod large;");
        host.add_file(
            "src/large.rs",
            &(0..100)
                .map(|i| format!("pub fn large_{i}() {{}}\n"))
                .collect::<String>(),
        );
        let mut config = state["workspace"]["config"].clone();
        config["analysis"][field] = json!(limit);
        success(
            &mut plugin,
            &host,
            "save-config",
            json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
        );
        host.select_paths(&["/project/src/large.rs"]);
        let error = plugin
            .run_command("analyze-file", &host.invocation(), None)
            .unwrap_err();
        if field == "maxFileBytes" {
            assert!(error.to_string().contains("SOURCE_LIMIT"), "{error}");
            let ready = success(&mut plugin, &host, "ready", json!({}));
            assert!(ready["pendingFileFocus"].is_null());
            assert!(
                ready["graph"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|node| node["source"]["path"] != "src/large.rs")
            );
            // 对超过限制的文件，全量显式任务也必须保留超限证据。
            let analyzed = analyze_whole_project(&mut plugin, &host);
            assert_committed_budget_stop(&analyzed, &host, code, limit);
            continue;
        }
        assert!(error.to_string().contains("file-focus-limit"), "{error}");
        let immediate = host
            .view_messages()
            .iter()
            .rev()
            .filter_map(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
            .find(|reply| reply["ok"] == false && reply["error"]["code"] == "ANALYSIS_ERROR")
            .unwrap();
        let ready = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(
            ready["fileAnalysisError"]["code"],
            immediate["error"]["code"]
        );
        assert!(
            ready["fileAnalysisError"]["message"]
                .as_str()
                .unwrap()
                .contains(&format!("{field}={limit}"))
        );
        // 从正式显式任务获取结构化预算证据，保留引擎限额的原回归校验。
        let analyzed = analyze_whole_project(&mut plugin, &host);
        assert_committed_budget_stop(&analyzed, &host, code, limit);
        let replayed = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(
            replayed["analysisTask"]["result"]["budgetExceeded"],
            analyzed["analysisTask"]["result"]["budgetExceeded"]
        );
        // The directory scheduler must classify the same saved node/edge quota correctly.
        let directory = replayed["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| {
                node["pendingSource"]["kind"] == "directory"
                    && node["pendingSource"]["path"] == "src"
            })
            .expect("src directory");
        let mut scoped = success(
            &mut plugin,
            &host,
            "analyze-scope",
            json!({"nodeId":directory["id"],"directoryAnalysis":true}),
        );
        for _ in 0..8 {
            if scoped["analysisTask"]["status"] != "running" {
                break;
            }
            let timer = openidea_plugin_treedeep_atlas::model::stable_id(
                "atlas-batch",
                scoped["analysisTask"]["id"].as_str().unwrap(),
            );
            plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
            scoped = success(&mut plugin, &host, "ready", json!({}));
        }
        assert_committed_budget_stop(&scoped, &host, code, limit);
        assert!(ready["pendingFileFocus"].is_null());
        let mut config = ready["workspace"]["config"].clone();
        config["analysis"][field] = ready["analysisBudgetDefaults"][field].clone();
        success(
            &mut plugin,
            &host,
            "save-config",
            json!({"config":config,"expectedRevision":ready["workspace"]["revision"]}),
        );
        let recovered = reread_file(&mut plugin, &host, "src/large.rs");
        assert!(
            recovered["fileAnalysisError"].is_null(),
            "explicit successful analysis must clear previous budget failure"
        );
    }
}

#[test]
fn budget_discovery_reserves_module_entries_beyond_first_file_page() {
    let (host, mut plugin, state) = setup();
    host.add_file("src/lib.rs", "pub mod alpha; pub mod zulu;");
    host.add_file("src/alpha/mod.rs", "pub fn alpha() {}");
    host.add_file("src/zulu/mod.rs", "pub fn zulu() {}");
    for i in 0..50 {
        host.add_file(&format!("src/alpha/a{i:02}.rs"), "pub fn unused() {}");
    }
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["maxFiles"] = json!(8);
    success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    let graph = analyze_whole_project(&mut plugin, &host);
    assert_eq!(
        graph["analysisBudgetDefaults"]["maxFiles"],
        openidea_plugin_treedeep_atlas::model::MAX_ANALYSIS_FILES
    );
    assert_eq!(graph["analysisTask"]["status"], "completed");
    assert_eq!(graph["analysisArchive"]["limits"]["maxFiles"], 8);
    assert_eq!(graph["analysisArchive"]["usage"]["maxFiles"], 8);
    assert_eq!(
        graph["analysisArchive"]["completed"],
        graph["analysisTask"]["result"]["completed"]
    );
    assert_eq!(
        graph["analysisArchive"]["discoveryLimited"], true,
        "completing the bounded discovered list must not claim the whole project was scanned"
    );
    for path in ["src/alpha/mod.rs", "src/zulu/mod.rs"] {
        let loaded = reread_file(&mut plugin, &host, path);
        assert_eq!(
            loaded["analysisArchive"]["loadedForReading"], true,
            "reserved entries must be available from the accepted archive"
        );
        assert!(
            loaded["graph"]["coverage"]["budgetExceeded"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["code"] == "maxFiles" && entry["limit"] == 8),
            "the archived discovery evidence must remain readable"
        );
        let file = loaded["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["kind"] == "file" && node["source"]["path"] == path)
            .unwrap();
        assert!(
            loaded["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["kind"] == "contains" && edge["to"] == file["id"])
        );
        assert!(
            !file["conditions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == "module-linkage=unknown")
        );
    }
}

#[test]
fn budget_total_source_setting_reaches_collector_and_engine() {
    let (host, mut plugin, state) = setup();
    host.add_file("src/lib.rs", "pub mod a; pub mod b;");
    let padding = " ".repeat(600_000);
    host.add_file("src/a.rs", &format!("//{padding}\npub fn a() {{}}"));
    host.add_file("src/b.rs", &format!("//{padding}\npub fn b() {{}}"));
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["maxTotalBytes"] = json!(1024 * 1024);
    let saved = success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    let bounded = analyze_whole_project(&mut plugin, &host);
    assert_committed_budget_stop(&bounded, &host, "maxTotalBytes", 1024 * 1024);
    assert_eq!(
        bounded["analysisArchive"]["limits"]["maxTotalBytes"],
        1024 * 1024
    );
    let mut config = saved["workspace"]["config"].clone();
    config["analysis"]["maxTotalBytes"] = json!(2 * 1024 * 1024);
    success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":saved["workspace"]["revision"]}),
    );
    let expanded = analyze_whole_project(&mut plugin, &host);
    assert_eq!(expanded["analysisTask"]["status"], "completed");
    assert!(
        expanded["analysisTask"]["result"]["budgetExceeded"]
            .as_array()
            .is_none_or(|entries| entries.iter().all(|item| item["code"] != "maxTotalBytes"))
    );
    assert_eq!(
        expanded["analysisArchive"]["limits"]["maxTotalBytes"],
        2 * 1024 * 1024
    );
    assert!(
        expanded["analysisArchive"]["usage"]["maxTotalBytes"]
            .as_u64()
            .unwrap()
            > 1024 * 1024
    );
    assert!(
        expanded["graph"]["config"]["maxTotalBytes"]
            .as_u64()
            .unwrap()
            <= 8 * 1024 * 1024
    );
    for name in ["a", "b"] {
        assert!(
            expanded["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["kind"] == "function" && node["name"] == name)
        );
    }
}

#[test]
fn budget_discovery_exclusions_and_empty_scope_do_not_invent_evidence() {
    let (host, mut plugin, state) = setup();
    for i in 0..12 {
        host.add_file(&format!("generated/g{i:02}.rs"), "fn generated() {}");
    }
    host.add_dir("empty");
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["maxFiles"] = json!(10);
    config["analysis"]["exclude"] = json!(["generated"]);
    let saved = success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":state["workspace"]["revision"]}),
    );
    let partial = analyze_whole_project(&mut plugin, &host);
    assert_eq!(partial["graph"]["coverage"]["truncated"], true);
    assert!(
        partial["graph"]["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().starts_with("discovery-page-limit:")),
        "coverage: {}",
        partial["graph"]["coverage"]
    );
    assert!(
        partial["graph"]["coverage"]["budgetExceeded"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["code"] != "maxFiles"),
        "excluded raw discovery entries are not eligible budget evidence"
    );
    let mut config = saved["workspace"]["config"].clone();
    config["analysis"]["maxFiles"] = json!(1);
    success(
        &mut plugin,
        &host,
        "save-config",
        json!({"config":config,"expectedRevision":saved["workspace"]["revision"]}),
    );
    // 只有排除目录本身不会触发 maxFiles：额外加入第二个可分析文件，
    // 才能证明真正的预算超限，避免把排除路径错误计入用量。
    host.add_file("src/also_eligible.rs", "fn eligible() {}\n");
    host.add_file("src/lib.rs", "pub mod also_eligible; pub fn greet() {}\n");
    let limited = analyze_whole_project(&mut plugin, &host);
    // maxFiles=1 甚至无法准入必要入口，必须失败并保持目录清单，
    // 不得把未分析的文件算作完成或编造预算证据。
    assert_eq!(limited["analysisTask"]["status"], "failed");
    assert_eq!(limited["status"], "paused");
    assert_eq!(limited["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(
        limited["graph"]["coverage"]["budgetExceeded"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    host.select_paths(&["/project/empty"]);
    plugin
        .run_command("analyze-current", &host.invocation(), None)
        .unwrap();
    let mut ready = success(&mut plugin, &host, "ready", json!({}));
    for _ in 0..5 {
        if ready["analysisTask"]["status"] != "running" {
            break;
        }
        let task_id = ready["analysisTask"]["id"].as_str().unwrap();
        let timer = openidea_plugin_treedeep_atlas::model::stable_id("atlas-batch", task_id);
        plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
        ready = success(&mut plugin, &host, "ready", json!({}));
    }
    assert_eq!(ready["analysisTask"]["status"], "failed");
    assert_eq!(ready["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(
        ready["graph"]["coverage"]["budgetExceeded"]
            .as_array()
            .unwrap()
            .is_empty(),
        "empty selected scope must not inherit unrelated project budget evidence"
    );
}

fn runtime_view_payload(state: &Value, client: &str, sequence: u64, selected: &str) -> Value {
    let mut view = state["workspace"]["view"].clone();
    view["selectedNode"] = node(state, selected)["id"].clone();
    view["focusedNode"] = node(state, "greet")["id"].clone();
    view["zoom"] = json!(0.75);
    view["panX"] = json!(127.5);
    view["panY"] = json!(-68.0);
    view["tab"] = json!("map");
    view["filters"] = json!([
        "layout:compact-v2",
        "kind:function",
        "edge:calls",
        "direction:out"
    ]);
    view["panelWidths"] = json!({"navigation":260.0,"inspector":380.0});
    view["nodePositions"] =
        json!({node(state, selected)["id"].as_str().unwrap():{"x":77.0,"y":91.0}});
    json!({
        "projectId":state["projectId"],"projectRoot":state["projectRoot"],
        "expectedSnapshotId":state["graph"]["snapshotId"],
        "runtimeClientId":client,"viewSequence":sequence,"view":view,"viewDirty":true,
        "ui":{"selectedEdgeId":state["graph"]["edges"][0]["id"],"highlightEdgeKind":"calls",
            "inspector":"analysis","inspectorOpen":true,"canvasMaximized":false,
            "listOverride":false,"navigationCollapsed":["dependencies"],
            "readingId":"record-1","activeNoteId":"note-1",
            "graphSelection":[node(state,selected)["id"]]}
    })
}

#[test]
fn runtime_view_roundtrip_preserves_unsaved_state_without_project_writes() {
    let (host, mut plugin, state) = setup();
    let saved_a = runtime_view_payload(&state, "initial", 1, "greet")["view"].clone();
    let saved = success(
        &mut plugin,
        &host,
        "save-view",
        json!({"view":saved_a,"expectedRevision":state["workspace"]["revision"]}),
    );
    let project = host.invocation().project().unwrap();
    let manifest_before = project.read_file(".atlas/manifest.json").unwrap();
    let manifest: Value = serde_json::from_str(&manifest_before).unwrap();
    let saved_path = manifest["view"]["path"].as_str().unwrap();
    let saved_bytes = project.read_file(saved_path).unwrap();
    // No successful disk write is possible during the entire handoff loop.
    // The existing manifest and saved-view bytes must also remain identical.
    let capabilities = CAPS
        .iter()
        .copied()
        .filter(|cap| *cap != "project.write")
        .chain(std::iter::once("ide.commands"))
        .collect::<Vec<_>>();
    let host = host.with_capabilities(&capabilities);
    for action in [
        "toolwindow.viewMode.window",
        "toolwindow.viewMode.float",
        "toolwindow.viewMode.dockPinned",
    ] {
        host.on_command(action, |target| {
            assert_eq!(target, Some("plugin.treedeep.atlas.atlas"));
            Ok(None)
        });
    }
    let mut client = "runtime-page-0".to_owned();
    let mut current = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":client}),
    );
    assert_eq!(current["capabilities"]["runtimeViewCheckpoint"], true);
    let checkpoint = runtime_view_payload(&current, &client, 1, "helper");
    assert_eq!(
        success(
            &mut plugin,
            &host,
            "runtime-view-checkpoint",
            checkpoint.clone()
        )["status"],
        "cached"
    );
    let expected_view = checkpoint["view"].clone();
    for (index, mode) in [
        "float",
        "window",
        "dockPinned",
        "float",
        "window",
        "dockPinned",
    ]
    .iter()
    .enumerate()
    {
        let mut intent = runtime_view_payload(&current, &client, index as u64 + 2, "helper");
        intent["mode"] = json!(mode);
        let requested = success(&mut plugin, &host, "set-window-mode", intent);
        assert_eq!(requested["status"], "requested");
        assert!(requested.get("opened").is_none());
        client = format!("runtime-page-{}", index + 1);
        current = success(
            &mut plugin,
            &host,
            "ready",
            json!({"runtimeClientId":client}),
        );
        assert_eq!(current["runtimeView"]["view"], expected_view);
        assert_eq!(current["runtimeView"]["viewDirty"], true);
        assert_eq!(current["runtimeView"]["ui"], checkpoint["ui"]);
        assert_eq!(current["workspace"]["view"], saved["workspace"]["view"]);
        assert_eq!(
            current["workspace"]["revision"],
            saved["workspace"]["revision"]
        );
        assert_eq!(
            project.read_file(".atlas/manifest.json").unwrap(),
            manifest_before
        );
        assert_eq!(project.read_file(saved_path).unwrap(), saved_bytes);
    }
    // Restarting the plugin only restores explicitly saved A, never transient B.
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let cold = success(
        &mut restarted,
        &host,
        "ready",
        json!({"runtimeClientId":"cold-page"}),
    );
    assert!(cold["runtimeView"].is_null());
    assert_eq!(cold["workspace"]["view"], saved["workspace"]["view"]);
}

#[test]
fn runtime_view_rejects_stale_clients_sequences_and_foreign_bindings() {
    let (host, mut plugin, _) = setup();
    let current = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"page-a"}),
    );
    let payload = runtime_view_payload(&current, "page-a", 2, "helper");
    success(
        &mut plugin,
        &host,
        "runtime-view-checkpoint",
        payload.clone(),
    );
    for sequence in [1, 2] {
        let mut old = payload.clone();
        old["viewSequence"] = json!(sequence);
        assert_eq!(
            send(&mut plugin, &host, "runtime-view-checkpoint", old)["error"]["code"],
            "RUNTIME_VIEW_STALE"
        );
    }
    success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"page-b"}),
    );
    let mut old = payload.clone();
    old["viewSequence"] = json!(3);
    assert_eq!(
        send(&mut plugin, &host, "runtime-view-checkpoint", old)["error"]["code"],
        "RUNTIME_VIEW_STALE"
    );
    assert_eq!(
        send(
            &mut plugin,
            &host,
            "ready",
            json!({"runtimeClientId":"page-a"})
        )["error"]["code"],
        "RUNTIME_VIEW_STALE"
    );
    for (field, value, code) in [
        ("projectId", "other-project", "PROJECT_MISMATCH"),
        ("projectRoot", "/other-project", "PROJECT_MISMATCH"),
        ("expectedSnapshotId", "obsolete", "STALE_SOURCE"),
    ] {
        let mut invalid = runtime_view_payload(&current, "page-b", 1, "greet");
        invalid[field] = json!(value);
        assert_eq!(
            send(&mut plugin, &host, "runtime-view-checkpoint", invalid)["error"]["code"],
            code
        );
    }
    let unchanged = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"page-b"}),
    );
    assert_eq!(unchanged["runtimeView"]["view"], payload["view"]);
    host.add_file("src/lib.rs", &format!("{SOURCE}\nfn newer() {{}}\n"));
    let newer = reread_file(&mut plugin, &host, "src/lib.rs");
    assert_ne!(newer["graph"]["snapshotId"], current["graph"]["snapshotId"]);
    assert!(
        newer["runtimeView"].is_null(),
        "different source snapshot must not restore a previous checkpoint"
    );
    let mut stale = payload;
    stale["runtimeClientId"] = json!("page-b");
    stale["viewSequence"] = json!(3);
    assert_eq!(
        send(&mut plugin, &host, "runtime-view-checkpoint", stale)["error"]["code"],
        "STALE_SOURCE"
    );
    host.set_project_root(Some("/other-project"));
    let other = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"other-page"}),
    );
    assert!(
        other["runtimeView"].is_null(),
        "a new project cannot inherit the previous project's UI"
    );
}

#[test]
fn runtime_view_mode_permission_and_command_failure_roll_back_checkpoint() {
    let (host, mut plugin, _) = setup();
    let state = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"rollback-page"}),
    );
    let previous = runtime_view_payload(&state, "rollback-page", 1, "greet");
    success(
        &mut plugin,
        &host,
        "runtime-view-checkpoint",
        previous.clone(),
    );
    let mut next = runtime_view_payload(&state, "rollback-page", 2, "helper");
    next["mode"] = json!("window");
    assert_eq!(
        send(&mut plugin, &host, "set-window-mode", next.clone())["error"]["code"],
        "PERMISSION_DENIED"
    );
    let after = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"rollback-page"}),
    );
    assert_eq!(after["runtimeView"]["view"], previous["view"]);
    let capabilities = CAPS
        .iter()
        .copied()
        .chain(std::iter::once("ide.commands"))
        .collect::<Vec<_>>();
    let host = host.with_capabilities(&capabilities);
    assert_eq!(
        send(&mut plugin, &host, "set-window-mode", next.clone())["error"]["code"],
        "WINDOW_MODE_UNAVAILABLE"
    );
    host.on_command("toolwindow.viewMode.window", |_| {
        Err(openidea_plugin::Error::Invalid(
            "test command failed".into(),
        ))
    });
    assert_eq!(
        send(&mut plugin, &host, "set-window-mode", next.clone())["ok"],
        false
    );
    let after = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"rollback-page"}),
    );
    assert_eq!(after["runtimeView"]["view"], previous["view"]);
    assert_eq!(
        after["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    host.on_command("toolwindow.viewMode.window", |_| Ok(None));
    success(&mut plugin, &host, "set-window-mode", next.clone());
    let after = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"rollback-page"}),
    );
    assert_eq!(
        after["runtimeView"]["view"], next["view"],
        "rollback must not consume the sequence of a failed request"
    );
}

#[test]
fn runtime_view_bounds_payload_and_never_accepts_command_targets() {
    let (host, mut plugin, _) = setup();
    let state = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"bounded-page"}),
    );
    let valid = runtime_view_payload(&state, "bounded-page", 1, "helper");
    for field in [
        "command",
        "commandId",
        "windowId",
        "viewId",
        "target",
        "secretValue",
    ] {
        let mut invalid = valid.clone();
        invalid[field] = json!("forbidden");
        assert_eq!(
            send(&mut plugin, &host, "runtime-view-checkpoint", invalid)["error"]["code"],
            "INVALID_REQUEST"
        );
    }
    let mut too_big = valid.clone();
    too_big["view"]["query"] = json!("x".repeat(512 * 1024));
    assert_eq!(
        send(&mut plugin, &host, "runtime-view-checkpoint", too_big)["error"]["code"],
        "RUNTIME_VIEW_LIMIT"
    );
    for (field, value) in [
        ("zoom", json!(4)),
        ("panX", json!(1e12)),
        ("tab", json!("settings")),
        ("path", json!(vec!["id"; 1001])),
        ("query", json!("x".repeat(4097))),
    ] {
        let mut invalid = valid.clone();
        invalid["view"][field] = value;
        assert_eq!(
            send(&mut plugin, &host, "runtime-view-checkpoint", invalid)["ok"],
            false
        );
    }
    let mut leaked = valid.clone();
    leaked["ui"]["noteBody"] = json!("must not be retained");
    assert_eq!(
        send(&mut plugin, &host, "runtime-view-checkpoint", leaked)["ok"],
        false
    );
    let mut fresh = valid.clone();
    fresh["view"]["zoom"] = json!(0.000001);
    success(&mut plugin, &host, "runtime-view-checkpoint", fresh.clone());
    let restored = success(
        &mut plugin,
        &host,
        "ready",
        json!({"runtimeClientId":"next-bounded-page"}),
    );
    assert_eq!(restored["runtimeView"]["view"], fresh["view"]);
    assert_eq!(
        restored["workspace"]["revision"],
        state["workspace"]["revision"]
    );
}

#[test]
fn reading_menu_replays_on_ready_and_only_reads_the_selected_document_once() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let host = MockHost::install().with_capabilities(CAPS);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    host.add_file("小说.TXT", "on disk");
    host.add_file_bytes("小说.TXT", &[0xb5, 0xda, 0xd2, 0xbb, 0xd5, 0xc2]);
    host.add_file("other.txt", "unrelated");
    host.add_file("code.rs", "fn main() {}");
    for paths in [
        vec![],
        vec!["/project/code.rs"],
        vec!["/project/../other.txt"],
        vec!["/project/小说.TXT", "/project/other.txt"],
    ] {
        host.select_paths(&paths);
        assert!(
            plugin
                .run_command("read-document", &host.invocation(), None)
                .is_err()
        );
    }
    host.select_paths(&["/project/小说.TXT"]);
    plugin
        .run_command("read-document", &host.invocation(), None)
        .unwrap();
    assert_eq!(host.revealed_views().last().unwrap(), "atlas");
    let tokens = || {
        host.view_messages()
            .iter()
            .map(|(_, s)| serde_json::from_str::<Value>(s).unwrap())
            .filter(|m| m["type"] == "reading-document")
            .map(|m| m["data"]["token"].clone())
            .collect::<Vec<_>>()
    };
    let token = tokens()[0].clone();
    success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(tokens(), vec![token.clone(), token.clone()]);
    assert_eq!(
        send_unbound(&mut plugin, &host, "novel-document", json!({"token":"bad"}))["ok"],
        false
    );
    let read = send_unbound(
        &mut plugin,
        &host,
        "novel-document",
        json!({"token":token,"path":"other.txt"}),
    );
    assert_eq!(read["data"]["name"], "小说.TXT");
    assert_eq!(
        read["data"]["bytes"],
        STANDARD.encode([0xb5, 0xda, 0xd2, 0xbb, 0xd5, 0xc2])
    );
    assert_eq!(
        send_unbound(&mut plugin, &host, "novel-document", json!({"token":token}))["ok"],
        false
    );
    assert!(host.requests().is_empty() && host.process_runs().is_empty());
}

#[test]
fn complex_document_menu_defers_to_ide_without_reading_into_atlas() {
    let host = MockHost::install().with_capabilities(CAPS);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    for file in [
        "paper.pdf",
        "brief.docx",
        "sheet.xlsx",
        "slides.pptx",
        "book.epub",
        "legacy.doc",
    ] {
        host.add_file(file, "opaque document");
        let absolute = format!("/project/{file}");
        host.select_paths(&[&absolute]);
        let result = plugin
            .run_command("read-document", &host.invocation(), None)
            .unwrap();
        assert!(result.unwrap().contains("OpenIDEA"));
        assert_eq!(host.invocation().editor().unwrap().path(), absolute);
    }
    assert!(host.revealed_views().is_empty());
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, s)| !s.contains("reading-document") && !s.contains("opaque document"))
    );
    assert!(host.requests().is_empty() && host.process_runs().is_empty());
}
