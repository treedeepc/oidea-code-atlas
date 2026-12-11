//! 项目总览通过真实桥接与 SDK MockHost 验证，不调用任何外部模型。
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Event, HttpResponse, Plugin, mock::MockHost};
use openidea_plugin_treedeep_atlas::{Main, ai};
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
        let context = request_context(request.body.as_deref().unwrap());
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
    assert_eq!(restored["overview"]["staleReasons"], json!([]));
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
    use openidea_plugin_treedeep_atlas::{bridge::HostFiles, store::AtlasStore};
    for via_disk in [false, true] {
        let (host, mut plugin, state) = completed_overview();
        let saved = cache(&state).clone();
        let pending = start(&mut plugin, &host);
        let after_start = success(&mut plugin, &host, "ready", json!({}));
        if via_disk {
            let project = host.invocation().project().unwrap();
            let files = HostFiles { project: &project };
            let store = AtlasStore::new(&files, ROOT);
            let mut data = store.load().unwrap();
            let revision = data.revision;
            data.config.ai.model = "mock-overview-changed".into();
            store.save(&mut data, revision).unwrap();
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
    let (host, mut plugin, state) = setup();
    for index in 0..20 {
        host.add_file(
            &format!("src/adapters/adapter_{index:02}/mod.rs"),
            "pub fn adapt() {}\n",
        );
    }
    host.add_file("src/foundation/core.rs", "pub fn support() {}\n");
    host.add_file("src/modules/domain/mod.rs", "pub fn apply() {}\n");
    host.add_file("tests/integration.rs", "#[test] fn smoke() {}\n");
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
    assert_eq!(coverage["sampled"], true);
    assert!(coverage["sourceFiles"].as_u64().unwrap() > paths.len() as u64);
    assert_eq!(
        coverage["evidenceFiles"].as_u64().unwrap(),
        paths.len() as u64
    );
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
