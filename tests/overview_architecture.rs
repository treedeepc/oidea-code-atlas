//! 项目总览通过真实桥接与 SDK MockHost 验证，不调用任何外部模型。
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Event, HttpResponse, Plugin, mock::MockHost};
use openidea_plugin_treedeep_atlas::{
    Main, ai,
    model::{AiConfig, AiRequest, Graph, GraphNode, PackageIdentity, SourceAnchor},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "/overview-project";
const MOCK_SECRET: &str = "mock-overview-key-never-a-real-secret";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "agents",
    "code.semantics",
    "vcs.read",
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
        "[package]\nname=\"overview-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file(
        "src/lib.rs",
        "pub mod foundation;\npub mod service;\npub fn run() { service::serve(); }\n",
    );
    host.add_file("src/foundation.rs", "pub fn connect() {}\n");
    host.add_file(
        "src/service.rs",
        "pub fn serve() { crate::foundation::connect(); }\n",
    );
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = success(&mut plugin, &host, "ready", json!({}));
    (host, plugin, state)
}

fn binding(host: &MockHost) -> (String, String) {
    for (_, raw) in host.view_messages().iter().rev() {
        let message: Value = serde_json::from_str(raw).unwrap();
        let data = &message["data"];
        if let (Some(project), Some(snapshot)) = (
            data["projectId"].as_str(),
            data["graph"]["snapshotId"]
                .as_str()
                .or(data["snapshotId"].as_str()),
        ) {
            return (project.into(), snapshot.into());
        }
    }
    panic!("fixture is missing its initial project state");
}

fn send(plugin: &mut Main, host: &MockHost, kind: &str, mut payload: Value) -> Value {
    if kind != "ready" {
        let (project, snapshot) = binding(host);
        payload
            .as_object_mut()
            .unwrap()
            .entry("projectId")
            .or_insert(json!(project));
        payload
            .as_object_mut()
            .unwrap()
            .entry("expectedSnapshotId")
            .or_insert(json!(snapshot));
    }
    let id = format!("overview-test-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":kind,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    host.view_messages()[before..]
        .iter()
        .rev()
        .map(|(_, raw)| serde_json::from_str::<Value>(raw).unwrap())
        .find(|message| message["requestId"] == id)
        .unwrap_or_else(|| panic!("no response for {kind}"))
}

fn success(plugin: &mut Main, host: &MockHost, kind: &str, payload: Value) -> Value {
    let reply = send(plugin, host, kind, payload);
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}

fn configure(plugin: &mut Main, host: &MockHost, state: &Value, mode: &str) -> Value {
    let mut config = state["workspace"]["config"].clone();
    config["ai"]["mode"] = json!(mode);
    config["ai"]["providerId"] = json!("user-selected-ide-agent");
    config["ai"]["endpoint"] = json!("https://model.example/v1/chat/completions");
    config["ai"]["model"] = json!("mock-overview-model");
    success(
        plugin,
        host,
        "save-config",
        json!({
            "config":config,"expectedRevision":state["workspace"]["revision"]
        }),
    )
}

fn add_mock_secret(host: &MockHost) {
    host.declare_secret(ai::SECRET_NAME);
    host.set_secret(ai::SECRET_NAME, MOCK_SECRET);
}

fn request_context(body: &[u8]) -> Value {
    let request: Value = serde_json::from_slice(body).unwrap();
    let prompt = request["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    serde_json::from_str(prompt.rsplit_once("\n\n").unwrap().1).unwrap()
}

fn mock_success(host: &MockHost) {
    mock_result(host, |_| {});
}

fn mock_result(host: &MockHost, change: impl Fn(&mut Value) + 'static) {
    host.on_fetch(move |request| {
        assert_eq!(request.url, "https://model.example/v1/chat/completions");
        assert!(request.headers.iter().any(|(name, value)| {
            name == "Authorization" && value == &format!("Bearer {MOCK_SECRET}")
        }));
        let request_body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
        assert_eq!(request_body["stream"], true, "架构图必须主动请求流式响应");
        assert!(request_body["messages"][0]["content"].as_str().unwrap().contains("architecture"));
        let context = request_context(request.body.as_deref().unwrap());
        assert_eq!(context["sources"][0]["citation"], "S1");
        assert_eq!(context["kind"], "project-architecture");
        let sources: Vec<_> = context["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|source| source["citation"].clone())
            .collect();
        assert!(
            sources.len() >= 2,
            "fixture needs independent architecture evidence"
        );
        let mut result = json!({
            "title":"项目架构（模拟结果）","markdown":"AI 推断，待核对；仅基于所给项目源码。",
            "citations":sources,
            "architecture":{
                "modules":[
                    {"id":"entry","name":"调用层","responsibility":"连接项目中的主要逻辑",
                     "layer":0,"sourceIds":[sources[0]]},
                    {"id":"foundation","name":"基础逻辑","responsibility":"提供可复用的底层操作",
                     "layer":2,"sourceIds":sources[1..]}
                ],
                "dependencies":[{"from":"entry","to":"foundation","label":"调用基础逻辑",
                    "sourceIds":[sources[0],sources[1]]}]
            }
        });
        change(&mut result);
        let text = result.to_string();
        let middle = text.char_indices().map(|(pos, _)| pos).find(|pos| *pos >= text.len() / 2).unwrap_or(text.len());
        let wire = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"index":0,"delta":{"content":&text[..middle]},"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{"content":&text[middle..]},"finish_reason":"stop"}]}),
        );
        Ok(HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream; charset=utf-8".into())],
            body: wire.into_bytes(),
        })
    });
}

fn start(plugin: &mut Main, host: &MockHost) -> Value {
    success(
        plugin,
        host,
        "overview-request",
        json!({"createdAt":"2026-12-11T02:00:00Z"}),
    )
}

fn tick(plugin: &mut Main, host: &MockHost) -> Value {
    let timer = ai::stream_timer(&binding(host).0);
    plugin.handle_events(&[Event::Timer(timer)], &host.invocation());
    success(plugin, host, "ready", json!({}))
}

fn request<'a>(state: &'a Value, id: &Value) -> &'a Value {
    state["workspace"]["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|request| request["id"] == *id)
        .unwrap()
}

fn finish(plugin: &mut Main, host: &MockHost, id: &Value) -> Value {
    for _ in 0..8 {
        let state = tick(plugin, host);
        if !matches!(
            request(&state, id)["status"].as_str(),
            Some("streaming" | "pending")
        ) {
            return state;
        }
    }
    panic!("bounded mock response did not finish");
}

fn completed_overview() -> (MockHost, Main, Value) {
    let (host, mut plugin, state) = setup();
    add_mock_secret(&host);
    mock_success(&host);
    configure(&mut plugin, &host, &state, "host-agent");
    let started = start(&mut plugin, &host);
    let state = finish(&mut plugin, &host, &started["request"]["id"]);
    assert_eq!(
        request(&state, &started["request"]["id"])["status"],
        "completed",
        "{state}"
    );
    (host, plugin, state)
}

fn cache(state: &Value) -> &Value {
    let id = &state["overview"]["analysisId"];
    state["workspace"]["analyses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|analysis| analysis["id"] == *id)
        .unwrap()
}

#[test]
fn overview_requires_saved_api_configuration_and_secret_without_http_or_agent() {
    let (host, mut plugin, initial) = setup();
    assert_eq!(initial["overview"]["configReady"], false);
    let missing = send(&mut plugin, &host, "overview-request", json!({}));
    assert_eq!(missing["error"]["code"], "OVERVIEW_AI_CONFIG");
    let configured = configure(&mut plugin, &host, &initial, "host-agent");
    let missing_secret = send(&mut plugin, &host, "overview-request", json!({}));
    assert_eq!(missing_secret["error"]["code"], "AI_SECRET_MISSING");
    let disabled = configure(&mut plugin, &host, &configured, "disabled");
    assert_eq!(disabled["overview"]["configReady"], false);
    let stopped = send(&mut plugin, &host, "overview-request", json!({}));
    assert_eq!(stopped["error"]["code"], "OVERVIEW_AI_CONFIG");
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        state["workspace"]["requests"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(host.requests().is_empty());
    assert!(host.agent_tasks().is_empty());
    assert!(
        host.tasks().is_empty(),
        "未配置模型或密钥时不能先启动源码解析任务"
    );
}

#[test]
fn overview_after_cancelled_full_task_prepares_demand_evidence() {
    let (host, mut plugin, initial) = setup();
    add_mock_secret(&host);
    mock_success(&host);
    configure(&mut plugin, &host, &initial, "compatible-api");
    let ack = success(&mut plugin, &host, "analyze-project", json!({}));
    assert_eq!(ack["analysisTask"]["status"], "running");
    let cancelled = success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId": ack["analysisTask"]["id"]}),
    );
    assert_eq!(cancelled["analysisMode"], "on-demand");
    assert_eq!(cancelled["analysisTask"]["status"], "cancelled");
    let started = start(&mut plugin, &host);
    assert!(!started["request"]["anchors"].as_array().unwrap().is_empty());
    let state = finish(&mut plugin, &host, &started["request"]["id"]);
    assert_eq!(
        request(&state, &started["request"]["id"])["status"],
        "completed"
    );
    assert_eq!(state["analysisMode"], "on-demand");
    assert_eq!(state["analysisTask"]["status"], "cancelled");
    assert!(state["analysisProgress"].is_null());
    assert_eq!(host.requests().len(), 1);
}

#[test]
fn overview_rejects_non_streamed_json_even_when_server_ignores_stream_true() {
    let (host, mut plugin, initial) = setup();
    add_mock_secret(&host);
    let _ = configure(&mut plugin, &host, &initial, "compatible-api");
    host.on_fetch(|request| {
        let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["stream"], true);
        Ok(HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            body: b"{\"choices\":[]}".to_vec(),
        })
    });
    let error = send(
        &mut plugin,
        &host,
        "overview-request",
        json!({
            "createdAt": "2026-12-11T03:00:00Z"
        }),
    );
    assert_eq!(error["error"]["code"], "AI_STREAM_REQUIRED", "{error}");
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("流式 SSE")
    );
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert!(
        state["workspace"]["analyses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(state["workspace"]["requests"].as_array().unwrap().len(), 1);
    assert_eq!(state["workspace"]["requests"][0]["status"], "failed");
}

#[test]
fn overview_uses_tool_api_under_host_agent_reuses_pending_and_restores_cache() {
    let (host, mut plugin, initial) = setup();
    add_mock_secret(&host);
    mock_success(&host);
    let configured = configure(&mut plugin, &host, &initial, "host-agent");
    let selected_config = configured["workspace"]["config"]["ai"].clone();
    let started = start(&mut plugin, &host);
    assert_eq!(started["delivery"], "streaming");
    let repeated = start(&mut plugin, &host);
    assert_eq!(repeated["request"]["id"], started["request"]["id"]);
    assert_eq!(repeated["reused"], true);
    assert_eq!(host.requests().len(), 1);
    assert!(host.agent_tasks().is_empty());
    let state = finish(&mut plugin, &host, &started["request"]["id"]);
    assert_eq!(
        request(&state, &started["request"]["id"])["status"],
        "completed"
    );
    assert_eq!(state["workspace"]["config"]["ai"], selected_config);
    assert_eq!(state["overview"]["staleReasons"], json!([]));
    let saved = cache(&state).clone();
    assert_eq!(saved["origin"], "compatible-api");
    assert_eq!(saved["overview"]["projectId"], state["projectId"]);
    assert_eq!(
        saved["overview"]["graphSnapshotId"],
        state["graph"]["snapshotId"]
    );
    assert_eq!(
        saved["overview"]["diagram"]["modules"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        saved["overview"]["diagram"]["dependencies"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for evidence in saved["overview"]["evidence"].as_array().unwrap() {
        let index = evidence["anchorIndex"].as_u64().unwrap() as usize;
        let anchor = serde_json::from_value(saved["anchors"][index].clone()).unwrap();
        assert_eq!(evidence["sourceId"], ai::anchor_key(&anchor));
        assert!(
            state["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["id"] == evidence["nodeId"])
        );
    }
    assert!(!state.to_string().contains(MOCK_SECRET));
    let mut restarted = Main::default();
    let restored = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(cache(&restored), &saved);
    assert_eq!(restored["status"], "catalog");
    assert_eq!(restored["overview"]["staleReasons"], json!(["source"]));
    assert!(
        restored["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["source"].is_null()),
        "重载只列目录，不能把缓存来源伪装成已核验"
    );
    assert_eq!(host.requests().len(), 1, "重载已保存架构不重复调用模型");
}

#[test]
fn overview_refresh_failure_and_cancellation_keep_the_previous_cache() {
    let (host, mut plugin, state) = completed_overview();
    let saved = cache(&state).clone();
    host.on_fetch(|_| {
        Ok(HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            body: b"data: {broken-json}\n\n".to_vec(),
        })
    });
    let failed = start(&mut plugin, &host);
    let state = finish(&mut plugin, &host, &failed["request"]["id"]);
    assert_eq!(
        request(&state, &failed["request"]["id"])["status"],
        "failed"
    );
    assert_eq!(cache(&state), &saved);
    mock_success(&host);
    let pending = start(&mut plugin, &host);
    success(
        &mut plugin,
        &host,
        "ai-cancel",
        json!({"requestId":pending["request"]["id"]}),
    );
    let state = tick(&mut plugin, &host);
    assert_eq!(
        request(&state, &pending["request"]["id"])["status"],
        "cancelled"
    );
    assert_eq!(cache(&state), &saved);
    assert_eq!(state["workspace"]["analyses"].as_array().unwrap().len(), 1);
}

#[test]
fn overview_rejects_changed_source_before_commit_and_preserves_old_cache() {
    let (host, mut plugin, state) = completed_overview();
    let saved = cache(&state).clone();
    let pending = start(&mut plugin, &host);
    // 不发送文件事件，仍须在结果落盘前核对实际源码指纹。
    host.add_file(
        "src/foundation.rs",
        "pub fn connect() { /* newer revision */ }\n",
    );
    let state = finish(&mut plugin, &host, &pending["request"]["id"]);
    assert_eq!(
        request(&state, &pending["request"]["id"])["status"],
        "failed"
    );
    assert_eq!(cache(&state), &saved);
    let refreshed = success(&mut plugin, &host, "refresh", json!({}));
    assert_eq!(cache(&refreshed), &saved);
    assert!(
        refreshed["overview"]["staleReasons"]
            .as_array()
            .unwrap()
            .contains(&json!("source"))
    );
    assert_eq!(
        refreshed["workspace"]["analyses"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn overview_rejects_configuration_changes_without_replacing_previous_cache() {
    for via_global_store in [false, true] {
        let (host, mut plugin, state) = completed_overview();
        let saved = cache(&state).clone();
        let pending = start(&mut plugin, &host);
        let after_start = success(&mut plugin, &host, "ready", json!({}));
        if via_global_store {
            // 模拟另一窗口改动实际生效的全局模型配置；来源/结果仍保留当前项目身份。
            let mut config = after_start["workspace"]["config"]["ai"].clone();
            config["model"] = json!("mock-overview-changed");
            openidea_plugin::host::storage::set("code-atlas/global-model/v1", &config.to_string())
                .unwrap();
            success(&mut plugin, &host, "ready", json!({}));
        } else {
            let mut config = after_start["workspace"]["config"].clone();
            config["ai"]["model"] = json!("mock-overview-changed");
            success(
                &mut plugin,
                &host,
                "save-config",
                json!({
                    "config":config,"expectedRevision":after_start["workspace"]["revision"]
                }),
            );
        }
        let state = finish(&mut plugin, &host, &pending["request"]["id"]);
        assert!(matches!(
            request(&state, &pending["request"]["id"])["status"].as_str(),
            Some("failed" | "cancelled")
        ));
        assert_eq!(
            state["workspace"]["revision"].as_u64().unwrap(),
            after_start["workspace"]["revision"].as_u64().unwrap() + 1
        );
        assert!(request(&state, &pending["request"]["id"])["apiAuthorization"].is_null());
        assert_eq!(cache(&state), &saved);
        assert!(
            state["overview"]["staleReasons"]
                .as_array()
                .unwrap()
                .contains(&json!("configuration"))
        );
        assert_eq!(state["workspace"]["analyses"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn overview_global_config_sync_without_active_requests_does_not_create_revisions() {
    let (host, mut plugin, state) = completed_overview();
    let saved = cache(&state).clone();
    let mut config = state["workspace"]["config"]["ai"].clone();
    config["model"] = json!("mock-overview-changed");
    openidea_plugin::host::storage::set("code-atlas/global-model/v1", &config.to_string()).unwrap();
    for _ in 0..2 {
        let current = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(current["workspace"]["config"]["ai"], config);
        assert_eq!(
            current["workspace"]["revision"],
            state["workspace"]["revision"]
        );
        assert_eq!(cache(&current), &saved);
    }
}

#[test]
fn overview_global_config_sync_write_denial_keeps_active_stream_recoverable() {
    let (host, mut plugin, _) = completed_overview();
    let pending = start(&mut plugin, &host);
    let state = success(&mut plugin, &host, "ready", json!({}));
    let original = state["workspace"]["config"]["ai"].clone();
    let mut changed = original.clone();
    changed["model"] = json!("mock-overview-changed");
    openidea_plugin::host::storage::set("code-atlas/global-model/v1", &changed.to_string())
        .unwrap();
    let restricted: Vec<_> = CAPS
        .iter()
        .copied()
        .filter(|grant| *grant != "project.write")
        .collect();
    let host = host.with_capabilities(&restricted);
    let failed = send(&mut plugin, &host, "ready", json!({}));
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"]["code"], "PERMISSION_DENIED");
    // 取消终态未写成时，不关闭处理器或假装保存；恢复原配置后原请求仍能完成。
    openidea_plugin::host::storage::set("code-atlas/global-model/v1", &original.to_string())
        .unwrap();
    let host = host.with_capabilities(CAPS);
    let restored = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        restored["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert_eq!(
        request(&restored, &pending["request"]["id"])["status"],
        "streaming"
    );
    let finished = finish(&mut plugin, &host, &pending["request"]["id"]);
    assert_eq!(
        request(&finished, &pending["request"]["id"])["status"],
        "completed"
    );
}

#[test]
fn overview_file_focus_and_saved_filters_do_not_reduce_project_evidence() {
    let (host, mut plugin, state) = setup();
    add_mock_secret(&host);
    mock_success(&host);
    configure(&mut plugin, &host, &state, "host-agent");
    host.select_paths(&["/overview-project/src/service.rs"]);
    plugin
        .run_command("analyze-file", &host.invocation(), None)
        .unwrap();
    let state = success(&mut plugin, &host, "ready", json!({}));
    let selected = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["kind"] == "file" && node["source"]["path"] == "src/service.rs")
        .unwrap();
    let mut view = state["workspace"]["view"].clone();
    view["selectedNode"] = selected["id"].clone();
    view["focusedNode"] = selected["id"].clone();
    view["filters"] = json!(["scope:file-relations"]);
    view["query"] = json!("only-this-function");
    success(
        &mut plugin,
        &host,
        "save-view",
        json!({
            "view":view,"expectedRevision":state["workspace"]["revision"]
        }),
    );
    let started = start(&mut plugin, &host);
    let paths: BTreeSet<_> = started["request"]["anchors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|anchor| anchor["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains("src/lib.rs"));
    assert!(paths.contains("src/foundation.rs"));
    assert!(paths.contains("src/service.rs"));
    assert_eq!(
        started["request"]["overviewBinding"]["coverage"]["sourceFiles"],
        3
    );
    let sent = host.requests();
    let context = request_context(sent[0].body.as_deref().unwrap());
    assert_eq!(context["files"].as_array().unwrap().len(), 3);
    assert!(host.agent_tasks().is_empty());
}

#[test]
fn overview_native_authorization_uses_effective_api_configuration_under_host_agent() {
    let (host, mut plugin, state) = setup();
    add_mock_secret(&host);
    mock_success(&host);
    configure(&mut plugin, &host, &state, "host-agent");
    let restricted: Vec<_> = CAPS
        .iter()
        .copied()
        .filter(|capability| *capability != "net:model.example")
        .collect();
    let host = host.with_capabilities(&restricted);
    let pending = start(&mut plugin, &host);
    assert_eq!(pending["delivery"], "permission-required");
    assert_eq!(pending["request"]["status"], "pending");
    assert!(host.requests().is_empty());
    let host = host.with_capabilities(CAPS);
    plugin
        .run_command(
            "continue-api-request",
            &host.invocation(),
            pending["request"]["id"].as_str(),
        )
        .unwrap();
    let state = finish(&mut plugin, &host, &pending["request"]["id"]);
    assert_eq!(
        request(&state, &pending["request"]["id"])["status"],
        "completed",
        "{state}"
    );
    assert_eq!(state["workspace"]["config"]["ai"]["mode"], "host-agent");
    assert_eq!(cache(&state)["origin"], "compatible-api");
    assert_eq!(host.requests().len(), 1);
    assert!(host.agent_tasks().is_empty());
}

#[test]
fn overview_sampling_retains_major_source_partitions_when_adapters_dominate() {
    let (host, mut plugin, _) = setup();
    for index in 0..20 {
        host.add_file(
            &format!("src/adapters/adapter_{index:02}/mod.rs"),
            "pub fn adapt() {}\n",
        );
    }
    host.add_file("src/foundation/core.rs", "pub fn support() {}\n");
    host.add_file("src/modules/domain/mod.rs", "pub fn apply() {}\n");
    host.add_file("tests/integration.rs", "#[test] fn smoke() {}\n");
    // 新文件通过目录刷新进入清单；只改 AI 配置不会触发源码重扫。
    let state = success(&mut plugin, &host, "refresh", json!({}));
    add_mock_secret(&host);
    mock_success(&host);
    configure(&mut plugin, &host, &state, "host-agent");
    let started = start(&mut plugin, &host);
    let paths: Vec<_> = started["request"]["anchors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|anchor| anchor["path"].as_str().unwrap())
        .collect();
    assert!(paths.len() <= 16);
    assert!(paths.iter().any(|path| path.starts_with("src/adapters/")));
    assert!(paths.iter().any(|path| path.starts_with("src/foundation/")));
    assert!(paths.iter().any(|path| path.starts_with("src/modules/")));
    assert!(paths.contains(&"src/lib.rs"));
    assert!(!paths.iter().any(|path| path.starts_with("tests/")));
    let coverage = &started["request"]["overviewBinding"]["coverage"];
    // 按需模式已在读取之前取样；AI 可能使用全部已读文件，但整仓覆盖仍明确不完整。
    assert_eq!(coverage["truncated"], true);
    assert!(
        coverage["filesAnalyzed"].as_u64().unwrap() < coverage["filesDiscovered"].as_u64().unwrap()
    );
    assert!(coverage["sourceFiles"].as_u64().unwrap() >= paths.len() as u64);
    assert!(coverage["sourceFiles"].as_u64().unwrap() <= 32);
    assert_eq!(
        coverage["evidenceFiles"].as_u64().unwrap(),
        paths.len() as u64
    );
}

#[test]
fn overview_tasks_finish_after_direct_and_authorized_start_and_result_save() {
    for needs_authorization in [false, true] {
        let (host, mut plugin, state) = setup();
        add_mock_secret(&host);
        mock_success(&host);
        configure(&mut plugin, &host, &state, "compatible-api");
        let before = host.tasks().len();
        let restricted: Vec<_> = CAPS
            .iter()
            .copied()
            .filter(|capability| *capability != "net:model.example")
            .collect();
        let host = if needs_authorization {
            host.with_capabilities(&restricted)
        } else {
            host
        };
        let started = start(&mut plugin, &host);
        let preparation = host.tasks()[before..].to_vec();
        assert!(
            preparation
                .iter()
                .any(|task| task.title.contains("准备项目架构图"))
        );
        assert!(
            preparation.iter().all(|task| task.ended),
            "start must release its task before stream ticks"
        );
        let host = if needs_authorization {
            assert_eq!(started["delivery"], "permission-required");
            assert!(host.requests().is_empty());
            let host = host.with_capabilities(CAPS);
            plugin
                .run_command(
                    "continue-api-request",
                    &host.invocation(),
                    started["request"]["id"].as_str(),
                )
                .unwrap();
            assert!(
                host.tasks()[before..]
                    .iter()
                    .any(|task| task.title.contains("继续生成项目架构图"))
            );
            assert!(host.tasks()[before..].iter().all(|task| task.ended));
            host
        } else {
            assert_eq!(started["delivery"], "streaming");
            host
        };
        let state = finish(&mut plugin, &host, &started["request"]["id"]);
        assert_eq!(
            request(&state, &started["request"]["id"])["status"],
            "completed"
        );
        assert_eq!(host.requests().len(), 1);
        let tasks = host.tasks();
        assert!(
            tasks[before..]
                .iter()
                .any(|task| task.title.contains("校验并保存项目架构图"))
        );
        assert!(
            tasks[before..].iter().all(|task| task.ended),
            "save must release its task"
        );
        assert_eq!(state["workspace"]["analyses"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn overview_tasks_end_on_http_failure_or_cancelled_transport_without_live_request() {
    for needs_authorization in [false, true] {
        for cancelled in [false, true] {
            let (host, mut plugin, state) = setup();
            add_mock_secret(&host);
            configure(&mut plugin, &host, &state, "compatible-api");
            // SDK MockHost holds its state borrow while invoking on_fetch; returning the
            // official cancellation error exercises transport cleanup without re-entering it.
            host.on_fetch(move |_| {
                if cancelled {
                    Err(openidea_plugin::Error::Cancelled)
                } else {
                    Ok(HttpResponse {
                        status: 503,
                        headers: vec![],
                        body: vec![],
                    })
                }
            });
            let before = host.tasks().len();
            let restricted: Vec<_> = CAPS
                .iter()
                .copied()
                .filter(|capability| *capability != "net:model.example")
                .collect();
            let host = if needs_authorization {
                host.with_capabilities(&restricted)
            } else {
                host
            };
            let host = if needs_authorization {
                let pending = start(&mut plugin, &host);
                assert_eq!(pending["delivery"], "permission-required");
                assert!(host.tasks()[before..].iter().all(|task| task.ended));
                let host = host.with_capabilities(CAPS);
                assert!(
                    plugin
                        .run_command(
                            "continue-api-request",
                            &host.invocation(),
                            pending["request"]["id"].as_str()
                        )
                        .is_err()
                );
                assert!(
                    host.tasks()[before..]
                        .iter()
                        .any(|task| task.title.contains("继续生成项目架构图"))
                );
                host
            } else {
                let response = send(&mut plugin, &host, "overview-request", json!({}));
                assert_eq!(response["ok"], false);
                host
            };
            let state = tick(&mut plugin, &host);
            let requests = state["workspace"]["requests"].as_array().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(
                requests[0]["status"], "failed",
                "authorization={needs_authorization}, cancellation={cancelled}"
            );
            assert!(
                state["workspace"]["analyses"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            assert!(state["overview"]["analysisId"].is_null());
            assert_eq!(host.requests().len(), 1);
            let tasks = host.tasks();
            assert!(
                tasks[before..]
                    .iter()
                    .any(|task| task.title.contains("架构图"))
            );
            assert!(
                tasks[before..].iter().all(|task| task.ended),
                "failure must release every task"
            );
        }
    }
}

fn evidence_fixture() -> (Graph, AiRequest) {
    let mut graph = Graph::default();
    graph.project.id = "project-overview-evidence".into();
    graph.snapshot_id = "snapshot-overview-evidence".into();
    // 同一个相对路径可属于两个包；候选定位不能把不同包的源码互换。
    for (id, package) in [("file-one", "package-one"), ("file-two", "package-two")] {
        let source = SourceAnchor {
            project_id: graph.project.id.clone(),
            snapshot_id: graph.snapshot_id.clone(),
            package: PackageIdentity {
                id: package.into(),
                name: package.into(),
                version: "1.0.0".into(),
                ..Default::default()
            },
            path: "src/lib.rs".into(),
            kind: "file".into(),
            symbol: "crate".into(),
            content_hash: "content-same".into(),
            excerpt: "pub fn run() {}".into(),
            analysis_config: "analysis-config-evidence".into(),
            ..Default::default()
        };
        graph.nodes.push(GraphNode {
            id: id.into(),
            name: "lib.rs".into(),
            kind: "file".into(),
            package_id: package.into(),
            source: Some(source),
            ..Default::default()
        });
    }
    graph.coverage.files_analyzed = 2;
    graph.coverage.files_discovered = 2;
    let request = ai::overview::make_request(
        &graph,
        &AiConfig::default(),
        None,
        "2026-12-11T11:00:00Z",
        0,
    )
    .unwrap();
    (graph, request)
}

#[test]
fn overview_evidence_lookup_preserves_exact_identity_order_and_first_match() {
    let (mut graph, request) = evidence_fixture();
    let mut duplicate = graph.nodes[1].clone();
    duplicate.id = "first-equivalent-node".into();
    graph.nodes.insert(0, duplicate);
    let mut misleading = graph.nodes[1].clone();
    misleading.id = "same-location-different-excerpt".into();
    misleading
        .source
        .as_mut()
        .unwrap()
        .excerpt
        .push_str(" changed");
    graph.nodes.insert(0, misleading);
    let anchors = vec![
        request.anchors[1].clone(),
        request.anchors[0].clone(),
        request.anchors[1].clone(),
    ];
    let expected: Vec<_> = anchors
        .iter()
        .map(|anchor| {
            let source_id = ai::anchor_key(anchor);
            &graph
                .nodes
                .iter()
                .find(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|source| ai::anchor_key(source) == source_id)
                })
                .unwrap()
                .id
        })
        .collect();
    let actual = ai::overview::evidence_nodes(&graph, &anchors).unwrap();
    assert_eq!(
        actual.iter().map(|node| &node.id).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(actual[0].id, "first-equivalent-node");
    assert_eq!(actual[0].id, actual[2].id);
    let context = ai::overview::request_context(&graph, &request).unwrap();
    let sources = context["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert_ne!(sources[0]["citation"], sources[1]["citation"]);
}

#[test]
fn overview_evidence_lookup_rejects_unknown_or_changed_anchor_fields() {
    let (graph, request) = evidence_fixture();
    type AnchorChange = (&'static str, fn(&mut SourceAnchor));
    let changes: &[AnchorChange] = &[
        ("project", |anchor| anchor.project_id.push('x')),
        ("snapshot", |anchor| anchor.snapshot_id.push('x')),
        ("package-id", |anchor| anchor.package.id.push('x')),
        ("package-name", |anchor| anchor.package.name.push('x')),
        ("package-version", |anchor| anchor.package.version.push('x')),
        ("package-origin", |anchor| anchor.package.source.push('x')),
        ("package-checksum", |anchor| {
            anchor.package.checksum = Some("changed".into())
        }),
        ("path", |anchor| anchor.path.push('x')),
        ("kind", |anchor| anchor.kind.push('x')),
        ("symbol", |anchor| anchor.symbol.push('x')),
        ("range", |anchor| anchor.range.end.character += 1),
        ("hash", |anchor| anchor.content_hash.push('x')),
        ("excerpt", |anchor| anchor.excerpt.push('x')),
        ("git", |anchor| anchor.git_commit = Some("changed".into())),
        ("unsaved", |anchor| anchor.unsaved = !anchor.unsaved),
        ("analysis-config", |anchor| anchor.analysis_config.push('x')),
    ];
    for (case, change) in changes {
        let mut altered = request.clone();
        change(&mut altered.anchors[0]);
        assert!(
            ai::overview::evidence_nodes(&graph, &altered.anchors).is_err(),
            "{case}"
        );
        assert!(
            ai::overview::request_context(&graph, &altered).is_err(),
            "{case}"
        );
    }
    let mut missing = graph.clone();
    missing.nodes.remove(0);
    assert!(
        ai::overview::request_context(&missing, &request)
            .unwrap_err()
            .starts_with("STALE_SOURCE")
    );
    let mut another_snapshot = graph.clone();
    another_snapshot.snapshot_id.push('x');
    assert!(
        ai::overview::request_context(&another_snapshot, &request)
            .unwrap_err()
            .starts_with("STALE_SOURCE")
    );
    assert!(ai::overview::evidence_nodes(&graph, &[]).is_err());
    assert!(ai::overview::evidence_nodes(&graph, &vec![request.anchors[0].clone(); 17]).is_err());
}

#[test]
fn overview_invalid_architecture_cannot_replace_the_previous_cache() {
    let (host, mut plugin, state) = completed_overview();
    let saved = cache(&state).clone();
    for case in ["unknown-source", "missing-endpoint", "module-budget"] {
        mock_result(&host, move |result| match case {
            "unknown-source" => {
                result["architecture"]["modules"][0]["sourceIds"] = json!(["source-not-provided"]);
            }
            "missing-endpoint" => {
                result["architecture"]["dependencies"][0]["to"] = json!("missing-module");
            }
            "module-budget" => {
                let prototype = result["architecture"]["modules"][0].clone();
                result["architecture"]["modules"] = json!(
                    (0..17)
                        .map(|index| {
                            let mut module = prototype.clone();
                            module["id"] = json!(format!("module-{index}"));
                            module
                        })
                        .collect::<Vec<_>>()
                );
            }
            _ => unreachable!(),
        });
        let pending = start(&mut plugin, &host);
        let state = finish(&mut plugin, &host, &pending["request"]["id"]);
        assert_eq!(
            request(&state, &pending["request"]["id"])["status"],
            "failed",
            "{case}"
        );
        assert_eq!(cache(&state), &saved, "{case}");
        assert_eq!(state["workspace"]["analyses"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn overview_layout_order_is_optional_and_unknown_aliases_cannot_replace_cache() {
    let (host, mut plugin, _) = completed_overview();
    for (order, first) in [
        (json!(["foundation", "entry"]), "foundation"),
        (json!(["bogus", "bogus"]), "entry"),
    ] {
        mock_result(&host, move |result| {
            result["architecture"]["readingOrder"] = order.clone();
        });
        let pending = start(&mut plugin, &host);
        let state = finish(&mut plugin, &host, &pending["request"]["id"]);
        assert_eq!(
            request(&state, &pending["request"]["id"])["status"],
            "completed"
        );
        let overview = &cache(&state)["overview"];
        assert_eq!(overview["diagram"]["modules"][0]["id"], first);
        assert!(
            overview["diagram"]["modules"][0]["sourceIds"][0]
                .as_str()
                .unwrap()
                .starts_with("source-")
        );
    }
    mock_result(&host, |result| {
        result["architecture"]["modules"][0]["sourceIds"] = json!(["S99"]);
    });
    let pending = start(&mut plugin, &host);
    let state = finish(&mut plugin, &host, &pending["request"]["id"]);
    assert_eq!(
        request(&state, &pending["request"]["id"])["status"],
        "failed"
    );
    assert_eq!(
        cache(&state)["overview"]["diagram"]["modules"][0]["id"],
        "entry"
    );
}

#[test]
fn overview_after_native_directory_analysis_samples_outside_the_priority_scope() {
    let (host, mut plugin, initial) = setup();
    host.add_dir("src/orders");
    host.add_file("src/orders/mod.rs", "pub fn submit() {}\n");
    add_mock_secret(&host);
    mock_success(&host);
    configure(&mut plugin, &host, &initial, "host-agent");
    host.select_paths(&["/overview-project/src/orders"]);
    plugin
        .run_command("analyze-current", &host.invocation(), None)
        .unwrap();
    let running = success(&mut plugin, &host, "ready", json!({}));
    let timer = openidea_plugin_treedeep_atlas::model::stable_id(
        "atlas-batch",
        running["analysisTask"]["id"].as_str().unwrap(),
    );
    let busy = send(&mut plugin, &host, "overview-request", json!({}));
    assert_eq!(busy["error"]["code"], "ANALYSIS_BUSY");
    assert!(host.requests().is_empty());
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let scoped = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(scoped["analysisTask"]["status"], "completed");
    assert_eq!(scoped["analysisMode"], "scope");
    let paths = scoped["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "file")
        .filter_map(|node| node["source"]["path"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["src/orders/mod.rs"]);
    let started = start(&mut plugin, &host);
    let anchors = started["request"]["anchors"].as_array().unwrap();
    assert!(anchors.iter().any(|a| a["path"] == "src/lib.rs"));
    assert!(anchors.iter().any(|a| a["path"] == "src/orders/mod.rs"));
    assert!(started["request"]["overviewBinding"]["coverage"]["priorityScope"].is_null());
    let state = finish(&mut plugin, &host, &started["request"]["id"]);
    assert_eq!(
        request(&state, &started["request"]["id"])["status"],
        "completed"
    );
    assert_eq!(state["analysisTask"]["id"], scoped["analysisTask"]["id"]);
    assert_eq!(state["workspace"]["view"], scoped["workspace"]["view"]);
    assert_eq!(
        state["graph"]["snapshotId"],
        cache(&state)["overview"]["graphSnapshotId"]
    );
    assert_eq!(host.requests().len(), 1);
}
