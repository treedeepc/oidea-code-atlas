//! 通过 SDK MockHost 运行实际 HTTP 流，不访问真实服务或用户凭据。
use openidea_plugin::{HttpResponse, mock::MockHost};
use openidea_plugin_treedeep_atlas::{
    ai::{self, AiResult, StreamJob, Streams},
    model::{AiConfig, AiRequest},
};
use serde_json::{Value, json};

const ROOT: &str = "/protocol-project";
const CREDENTIAL: &str = "mock-protocol-key-never-a-real-secret";

// 验证阅读向导通过现有 AI 协议传入的路线，不依赖 UI 内部状态或模型输出。
mod reading_guide_context {
    use super::*;
    use openidea_plugin_treedeep_atlas::model::{
        Graph, GraphEdge, GraphNode, ProjectInfo, SourceAnchor,
    };

    fn graph(count: usize) -> Graph {
        Graph {
            project: ProjectInfo {
                id: "guide-project".into(),
                ..Default::default()
            },
            snapshot_id: "guide-snapshot".into(),
            nodes: (0..count)
                .map(|index| {
                    let id = format!("node-{index}");
                    GraphNode {
                        id: id.clone(),
                        name: id.clone(),
                        kind: "function".into(),
                        source: Some(SourceAnchor {
                            project_id: "guide-project".into(),
                            snapshot_id: "guide-snapshot".into(),
                            path: "src/lib.rs".into(),
                            symbol: id,
                            excerpt: format!("fn step_{index}() {{}}"),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                })
                .collect(),
            ..Default::default()
        }
    }

    fn request(graph: &Graph, nodes: &[&str], kind: &str) -> AiRequest {
        ai::make_request(
            graph,
            &nodes.iter().map(|id| (*id).to_string()).collect::<Vec<_>>(),
            kind,
            "按给定顺序讲解可验证的静态调用关系。",
            "2026-12-11",
            0,
        )
        .unwrap()
    }

    #[test]
    fn preserves_selected_order_and_deduplicates_sources() {
        let graph = graph(4);
        let request = request(&graph, &["node-3", "node-1", "node-3", "node-2"], "flow");
        let expected = ["node-3", "node-1", "node-2"];
        assert_eq!(
            request
                .anchors
                .iter()
                .map(|a| a.symbol.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        let context = ai::request_context(&graph, &request).unwrap();
        assert_eq!(
            context["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            context["sources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["anchor"]["symbol"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn retains_first_sixteen_sources_and_validates_all_requested_ids() {
        let graph = graph(32);
        let nodes: Vec<_> = (0..32).rev().map(|n| format!("node-{n}")).collect();
        let request = ai::make_request(&graph, &nodes, "flow", "", "", 0).unwrap();
        assert_eq!(request.anchors.len(), 16);
        assert_eq!(
            request
                .anchors
                .iter()
                .map(|a| a.symbol.as_str())
                .collect::<Vec<_>>(),
            nodes
                .iter()
                .take(16)
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
        let context = ai::request_context(&graph, &request).unwrap();
        assert_eq!(context["nodes"].as_array().unwrap().len(), 16);
        let mut invalid = nodes.clone();
        invalid[31] = "missing-after-budget".into();
        assert!(
            ai::make_request(&graph, &invalid, "flow", "", "", 0)
                .unwrap_err()
                .starts_with("NODE_NOT_FOUND")
        );
        let mut too_many = nodes;
        too_many.push("node-0".into());
        assert!(
            ai::make_request(&graph, &too_many, "flow", "", "", 0)
                .unwrap_err()
                .starts_with("INVALID_REQUEST")
        );
        assert!(ai::make_request(&graph, &[], "flow", "", "", 0).is_err());
        assert!(
            ai::make_request(
                &graph,
                &["node-0".into()],
                "flow",
                &"读".repeat(2667),
                "",
                0
            )
            .unwrap_err()
            .starts_with("INVALID_REQUEST")
        );
    }

    #[test]
    fn keeps_each_adjacent_call_before_unrelated_edges_and_duplicate_calls() {
        let mut graph = graph(4);
        // 同一源码可有不同编译目标；别名不能插断相邻来源的调用关系。
        let mut alias = graph.nodes[2].clone();
        alias.id = "node-2-other-target".into();
        graph.nodes.insert(0, alias);
        graph.edges = (0..80)
            .map(|index| GraphEdge {
                id: format!("contains-{index}"),
                from: "node-2".into(),
                to: "node-3".into(),
                kind: "contains".into(),
                confidence: "confirmed".into(),
                evidence: "结构包含，不是调用".into(),
                ..Default::default()
            })
            .collect();
        graph.edges.extend((0..80).map(|index| GraphEdge {
            id: format!("duplicate-call-{index}"),
            from: "node-2".into(),
            to: "node-0".into(),
            kind: "calls".into(),
            confidence: "candidate".into(),
            evidence: "候选调用".into(),
            ..Default::default()
        }));
        graph.edges.extend([
            GraphEdge {
                id: "confirmed-first-hop".into(),
                from: "node-2".into(),
                to: "node-0".into(),
                kind: "calls".into(),
                confidence: "confirmed".into(),
                evidence: "确认的第一步".into(),
                ..Default::default()
            },
            GraphEdge {
                id: "candidate-second-hop".into(),
                from: "node-0".into(),
                to: "node-1".into(),
                kind: "calls".into(),
                confidence: "candidate".into(),
                evidence: "第二步尚待核对".into(),
                ..Default::default()
            },
        ]);
        let request = request(&graph, &["node-2", "node-0", "node-1"], "flow");
        let context = ai::request_context(&graph, &request).unwrap();
        let edges = context["edges"].as_array().unwrap();
        assert_eq!(edges.len(), 60);
        assert_eq!(edges[0]["from"], "node-2");
        assert_eq!(edges[0]["to"], "node-0");
        assert_eq!(edges[0]["confidence"], "confirmed");
        assert_eq!(edges[1]["from"], "node-0");
        assert_eq!(edges[1]["to"], "node-1");
        assert_eq!(edges[1]["confidence"], "candidate");
        assert_eq!(edges[1]["evidence"], "第二步尚待核对");
        assert!(edges.iter().any(|edge| edge["kind"] == "contains"));
    }

    #[test]
    fn single_step_and_scope_requests_keep_existing_source_behavior() {
        let mut graph = graph(3);
        let single = request(&graph, &["node-2"], "explain");
        assert_eq!(single.anchors[0].symbol, "node-2");
        graph.nodes[1].parent_id = Some("scope".into());
        graph.nodes.push(GraphNode {
            id: "scope".into(),
            kind: "package".into(),
            ..Default::default()
        });
        let scoped = request(&graph, &["scope"], "architecture");
        assert_eq!(scoped.anchors.len(), 1);
        assert_eq!(scoped.anchors[0].symbol, "node-1");
        let chosen = request(&graph, &["scope", "node-2"], "flow");
        assert_eq!(
            chosen
                .anchors
                .iter()
                .map(|a| a.symbol.as_str())
                .collect::<Vec<_>>(),
            ["node-2", "node-1"]
        );
        // 手动阅读的两个节点没有调用边，不应补出虚构关系。
        assert!(
            ai::request_context(&graph, &chosen).unwrap()["edges"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

fn config(route: &str) -> AiConfig {
    AiConfig {
        mode: "compatible-api".into(),
        endpoint: format!("https://model.example/v1/{route}"),
        model: "mock-model".into(),
        ..Default::default()
    }
}

fn context() -> Value {
    json!({"projectId":"project-1","requestId":"request-1","graphSnapshotId":"snapshot-1","sources":[]})
}

fn result() -> Value {
    json!({"title":"结构解读","markdown":"源码事实与推断分开。","citations":["source-1"]})
}

fn response(text: &str) -> Value {
    json!({
        "id":"resp-test","object":"response","status":"completed",
        "error":null,"incomplete_details":null,
        "output":[
            {"type":"reasoning","summary":[{"type":"summary_text","text":"不会作为结果正文"}]},
            {"type":"message","role":"assistant","status":"completed",
             "content":[{"type":"output_text","text":text,"annotations":[]}]}
        ]
    })
}

fn event(value: Value) -> String {
    format!(
        "event: {}\ndata: {value}\n\n",
        value["type"].as_str().unwrap()
    )
}

fn host(content_type: &str, body: Vec<u8>) -> MockHost {
    let host = MockHost::install().with_capabilities(&["net:model.example", "secrets", "agents"]);
    host.declare_secret(ai::SECRET_NAME);
    host.set_secret(ai::SECRET_NAME, CREDENTIAL);
    let content_type = content_type.to_string();
    host.on_fetch(move |request| {
        assert_eq!(request.timeout_ms, Some(30_000));
        assert!(request.headers.iter().any(|(name, value)| {
            name == "Authorization" && value == &format!("Bearer {CREDENTIAL}")
        }));
        Ok(HttpResponse {
            status: 200,
            headers: vec![("Content-Type".into(), content_type.clone())],
            body: body.clone(),
        })
    });
    host
}

fn finish(route: &str, content_type: &str, body: Vec<u8>) -> Result<(AiResult, String), String> {
    // 夹具仍有硬上限；按字节数留出有界轮次，避免固定 80 轮掩盖较大的合法 SSE。
    let max_polls = body.len().div_ceil(4 * 1024) + 8;
    assert!(body.len() < 5 * 1024 * 1024 && max_polls < 2400);
    let mock = host(content_type, body);
    let mut streams = Streams::default();
    streams
        .start(
            "request-1",
            StreamJob::open(ROOT, &config(route), &context()).unwrap(),
        )
        .unwrap();
    let mut delta = String::new();
    for _ in 0..max_polls {
        let mut updates = streams.poll(ROOT);
        assert_eq!(updates.len(), 1);
        let update = match updates.remove(0).1 {
            Ok(update) => update,
            Err(error) => {
                assert!(!streams.pending_for(ROOT), "失败必须移除流任务");
                assert!(streams.poll(ROOT).is_empty(), "失败后不能继续读取");
                assert!(streams.poll(ROOT).is_empty(), "后续轮询不能复活任务");
                assert_eq!(mock.requests().len(), 1, "失败不能自动重发请求");
                return Err(error);
            }
        };
        delta.push_str(&update.delta);
        if let Some(result) = update.result {
            assert!(!streams.pending_for(ROOT));
            assert!(streams.poll(ROOT).is_empty(), "完成后不能继续读取");
            assert_eq!(mock.requests().len(), 1);
            return Ok((result, delta));
        }
    }
    panic!("fixture did not finish within its bounded byte count");
}

// 真实服务的小 token 事件携带重复 id/model/created 等字段；传输大小远大于正文。
fn wrapped_delta(route: &str, token: &str, reasoning: bool, sequence: usize) -> String {
    if route == "responses" {
        event(json!({
            "type":if reasoning { "response.reasoning_summary_text.delta" } else { "response.output_text.delta" },
            "id":"resp-atlas-protocol-fixture-0000000000000001",
            "model":"mock-model-with-reasoning", "created":1796961600_u64,
            "sequence_number":sequence, "item_id":"msg-atlas-protocol-fixture-0000000000000001",
            "output_index":0, "content_index":0, "delta":token
        }))
    } else {
        let delta = if reasoning {
            json!({"reasoning_content":token})
        } else {
            json!({"content":token})
        };
        format!(
            "data: {}\n\n",
            json!({
                "id":"chatcmpl-atlas-protocol-fixture-0000000000000001",
                "object":"chat.completion.chunk", "created":1796961600_u64,
                "model":"mock-model-with-reasoning",
                "choices":[{"index":0,"delta":delta,"finish_reason":null}]
            })
        )
    }
}

fn wrapped_sse_completes_over_two_mib(route: &str, reasoning: bool) {
    let mut expected = result();
    if !reasoning {
        expected["markdown"] = json!("源码阅读😀。".repeat(1800));
    }
    let text = expected.to_string();
    let mut wire = String::new();
    if reasoning {
        for index in 0..10_000 {
            wire.push_str(&wrapped_delta(route, "推理😀", true, index));
        }
    }
    for (index, token) in text.chars().enumerate() {
        wire.push_str(&wrapped_delta(route, &token.to_string(), false, index));
    }
    if route == "responses" {
        wire.push_str(&event(
            json!({"type":"response.completed","response":response(&text)}),
        ));
    } else {
        wire.push_str("data: [DONE]\n\n");
    }
    assert!(wire.len() > 2 * 1024 * 1024 && wire.len() < 5 * 1024 * 1024);
    assert!(text.len() < ai::MAX_AI_TEXT);
    let (actual, deltas) = finish(route, "text/event-stream; charset=utf-8", wire.into_bytes())
        .unwrap_or_else(|error| panic!("{route}, reasoning={reasoning}: {error}"));
    assert_eq!(serde_json::to_value(actual).unwrap(), expected);
    assert_eq!(
        deltas, text,
        "推理字段不应成为正文；正文 UTF-8 不能重复或缺失"
    );
}

#[test]
fn chat_small_token_sse_over_two_mib_completes() {
    wrapped_sse_completes_over_two_mib("chat/completions", false);
}

#[test]
fn responses_small_token_sse_over_two_mib_completes() {
    wrapped_sse_completes_over_two_mib("responses", false);
}

#[test]
fn chat_reasoning_sse_over_two_mib_keeps_valid_final_text() {
    wrapped_sse_completes_over_two_mib("chat/completions", true);
}

#[test]
fn responses_reasoning_sse_over_two_mib_keeps_valid_final_text() {
    wrapped_sse_completes_over_two_mib("responses", true);
}

#[test]
fn endpoint_selects_actual_paths_and_keeps_existing_url_rules() {
    for route in [
        "responses",
        "chat/completions",
        "responses/",
        "proxy/responses",
    ] {
        ai::validate_config(&config(route)).unwrap();
    }
    for url in [
        "https://",
        "https:///v1",
        "https://model.example/v1/responses?key=secret",
        "https://user:secret@model.example/v1/responses",
        "http://remote.example/v1/responses",
        "https://model.example/v1/responses#fragment",
    ] {
        let mut value = config("responses");
        value.endpoint = url.into();
        assert!(ai::validate_config(&value).is_err(), "{url}");
    }
    let mut local = config("responses");
    local.endpoint = "http://127.0.0.1:8811/v1/responses".into();
    ai::validate_config(&local).unwrap();
}

#[test]
fn request_bodies_use_the_selected_protocol_without_extra_model_calls() {
    for route in ["responses", "chat/completions"] {
        let host = host(
            "application/json",
            response(&result().to_string()).to_string().into_bytes(),
        );
        let job = StreamJob::open(ROOT, &config(route), &context()).unwrap();
        let sent = host.requests();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].url.ends_with(route));
        let body: Value = serde_json::from_slice(sent[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["stream"], true);
        if route == "responses" {
            assert!(body.get("messages").is_none());
            assert_eq!(body["store"], false);
            assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
            assert!(body["instructions"].as_str().unwrap().contains("JSON"));
            assert!(
                body["input"][0]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("request-1")
            );
        } else {
            assert!(body.get("input").is_none());
            assert_eq!(body["messages"][0]["role"], "system");
        }
        drop(job);
        assert_eq!(host.requests().len(), 1);
    }
}

#[test]
fn compatible_requests_preserve_source_languages_without_assuming_rust() {
    for route in ["responses", "chat/completions"] {
        let host = host(
            "application/json",
            response(&result().to_string()).to_string().into_bytes(),
        );
        let mut multilingual = context();
        multilingual["sources"] = json!([
            {"key":"source-python", "anchor":{"language":"python", "path":"main.py", "excerpt":"def greet(): return 'hello'"}},
            {"key":"source-swift", "anchor":{"language":"swift", "path":"App.swift", "excerpt":"func greet() -> String { \"hello\" }"}}
        ]);
        let job = StreamJob::open(ROOT, &config(route), &multilingual).unwrap();
        let requests = host.requests();
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap()).unwrap();
        let (instructions, input) = if route == "responses" {
            (
                &body["instructions"],
                &body["input"][0]["content"][0]["text"],
            )
        } else {
            (
                &body["messages"][0]["content"],
                &body["messages"][1]["content"],
            )
        };
        let instructions = instructions.as_str().unwrap();
        assert!(
            !instructions.contains("Rust"),
            "the system prompt must not override actual source languages"
        );
        assert!(instructions.contains("language"));
        let input = input.as_str().unwrap();
        assert!(input.contains("main.py") && input.contains("App.swift"));
        assert!(input.contains("source-python") && input.contains("source-swift"));
        drop(job);
        assert_eq!(host.requests().len(), 1);
    }
}

#[test]
fn responses_stream_uses_final_output_once_across_utf8_chunks() {
    let mut value = result();
    value["markdown"] = json!("源码😀".repeat(12_000));
    let text = value.to_string();
    let split = text.char_indices().nth(text.chars().count() / 2).unwrap().0;
    let wire = [
        event(json!({"type":"response.created","response":{"status":"in_progress","error":null}})),
        event(json!({"type":"response.output_text.delta","delta":&text[..split]})),
        event(json!({"type":"response.output_text.delta","delta":&text[split..]})),
        event(json!({"type":"response.output_text.done","text":text})),
        event(json!({"type":"response.completed","response":response(&text)})),
    ]
    .concat();
    let (actual, deltas) = finish(
        "responses",
        "text/event-stream; charset=utf-8",
        wire.into_bytes(),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(actual).unwrap(), value);
    assert_eq!(deltas, text);
}

#[test]
fn responses_stream_accepts_completed_payload_without_text_deltas() {
    let text = result().to_string();
    let wire = event(json!({"type":"response.completed","response":response(&text)}));
    let (actual, deltas) = finish("responses", "text/event-stream", wire.into_bytes()).unwrap();
    assert_eq!(serde_json::to_value(actual).unwrap(), result());
    assert_eq!(deltas, text);
}

#[test]
fn responses_stream_accepts_event_name_when_body_omits_type() {
    let text = result().to_string();
    let wire = format!(
        "event: response.completed\ndata: {}\n\n",
        json!({"response":response(&text)})
    );
    assert!(finish("responses", "text/event-stream", wire.into_bytes()).is_ok());
}

#[test]
fn both_protocols_accept_bounded_nonstreaming_json() {
    let text = result().to_string();
    let chat = json!({
        "choices":[{"finish_reason":"stop","message":{"role":"assistant","content":text,"refusal":null}}]
    });
    for (route, body) in [("responses", response(&text)), ("chat/completions", chat)] {
        let (actual, deltas) = finish(
            route,
            "application/json; charset=utf-8",
            body.to_string().into_bytes(),
        )
        .unwrap();
        assert_eq!(serde_json::to_value(actual).unwrap(), result());
        assert_eq!(deltas, text);
    }
}

#[test]
fn existing_chat_sse_done_marker_remains_supported() {
    let text = result().to_string();
    let wire = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"delta":{"content":text}}]})
    );
    let (actual, deltas) =
        finish("chat/completions", "text/event-stream", wire.into_bytes()).unwrap();
    assert_eq!(serde_json::to_value(actual).unwrap(), result());
    assert_eq!(deltas, text);
}

#[test]
fn responses_terminal_errors_refusals_and_incomplete_never_become_results() {
    let cases = [
        (
            json!({"type":"error","message":"private server detail"}),
            "AI_BACKEND",
        ),
        (
            json!({"type":"response.failed","response":{"status":"failed","error":{"code":"server_error"}}}),
            "AI_BACKEND",
        ),
        (
            json!({"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}),
            "AI_TRUNCATED",
        ),
        (
            json!({"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"other"}}}),
            "AI_INCOMPLETE",
        ),
        (
            json!({"type":"response.refusal.delta","delta":"refused"}),
            "AI_REFUSED",
        ),
        (
            json!({"type":"response.refusal.done","refusal":"refused"}),
            "AI_REFUSED",
        ),
    ];
    for (value, code) in cases {
        let error = finish("responses", "text/event-stream", event(value).into_bytes())
            .err()
            .unwrap();
        assert!(error.starts_with(code), "{error}");
        assert!(!error.contains("private server detail"));
    }
}

#[test]
fn chat_refusal_filter_length_and_tools_are_not_saved_as_success() {
    for (reason, code) in [
        ("length", "AI_TRUNCATED"),
        ("content_filter", "AI_REFUSED"),
        ("tool_calls", "AI_PROTOCOL"),
    ] {
        let wire = format!(
            "data: {}\n\n",
            json!({
                "choices":[{"delta":{"content":result().to_string()},"finish_reason":reason}]
            })
        );
        assert!(
            finish("chat/completions", "text/event-stream", wire.into_bytes())
                .err()
                .unwrap()
                .starts_with(code)
        );
    }
    let wire = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"refusal":"denied"}}]})
    );
    assert!(
        finish("chat/completions", "text/event-stream", wire.into_bytes())
            .err()
            .unwrap()
            .starts_with("AI_REFUSED")
    );
}

#[test]
fn eof_is_not_a_model_completion_even_if_partial_json_parses() {
    let text = result().to_string();
    let response_wire = event(json!({"type":"response.output_text.delta","delta":text}));
    let chat_wire = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"content":text}}]})
    );
    for (route, wire) in [
        ("responses", response_wire),
        ("chat/completions", chat_wire),
    ] {
        assert!(
            finish(route, "text/event-stream", wire.into_bytes())
                .err()
                .unwrap()
                .starts_with("AI_PROTOCOL")
        );
    }
    let invalid_terminal = format!(
        "{}data: [DONE]\n\n",
        event(json!({"type":"response.output_text.delta","delta":text}))
    );
    assert!(
        finish(
            "responses",
            "text/event-stream",
            invalid_terminal.into_bytes()
        )
        .err()
        .unwrap()
        .starts_with("AI_PROTOCOL")
    );
}

#[test]
fn json_response_status_empty_refusal_and_errors_are_explicit() {
    let text = result().to_string();
    let mut incomplete = response(&text);
    incomplete["status"] = json!("incomplete");
    incomplete["incomplete_details"] = json!({"reason":"max_output_tokens"});
    let mut refused = response(&text);
    refused["output"][1]["content"] = json!([{"type":"refusal","refusal":"denied"}]);
    let mut failed = response(&text);
    failed["status"] = json!("failed");
    failed["error"] = json!({"code":"server_error"});
    let mut empty = response("");
    empty["output"] = json!([]);
    for (body, code) in [
        (incomplete, "AI_TRUNCATED"),
        (refused, "AI_REFUSED"),
        (failed, "AI_BACKEND"),
        (empty, "AI_EMPTY_RESULT"),
    ] {
        assert!(
            finish(
                "responses",
                "application/json",
                body.to_string().into_bytes()
            )
            .err()
            .unwrap()
            .starts_with(code)
        );
    }
}

#[test]
fn both_protocols_stop_when_streaming_body_exceeds_512_kib() {
    // 多个合法事件合计超过正文预算；不能只检查单次 delta 的长度。
    let chunk = "中文😀".repeat(12_000);
    assert!(chunk.len() < ai::MAX_AI_TEXT && chunk.len() * 5 > ai::MAX_AI_TEXT);
    for route in ["chat/completions", "responses"] {
        let wire: String = (0..5)
            .map(|sequence| wrapped_delta(route, &chunk, false, sequence))
            .collect();
        let error = finish(route, "text/event-stream", wire.into_bytes())
            .err()
            .unwrap();
        assert!(
            error.starts_with("AI_LIMIT") && error.contains("正文超过 512 KiB"),
            "{route}: {error}"
        );
    }
}

#[test]
fn both_protocols_stop_when_json_body_exceeds_512_kib() {
    let large = "中".repeat(ai::MAX_AI_TEXT / 3 + 1);
    assert!(large.len() > ai::MAX_AI_TEXT);
    let chat = json!({
        "choices":[{"finish_reason":"stop","message":{"role":"assistant","content":large}}]
    });
    for (route, value) in [("responses", response(&large)), ("chat/completions", chat)] {
        let error = finish(route, "application/json", value.to_string().into_bytes())
            .err()
            .unwrap();
        assert!(
            error.starts_with("AI_LIMIT") && error.contains("正文超过 512 KiB"),
            "{route}: {error}"
        );
    }
}

#[test]
fn both_protocols_keep_two_mib_json_envelope_limit() {
    let text = result().to_string();
    let chat = json!({
        "choices":[{"finish_reason":"stop","message":{"role":"assistant","content":text}}]
    });
    for (route, mut value) in [("responses", response(&text)), ("chat/completions", chat)] {
        // 正文很小，只有传输包装膨胀：精确 2 MiB 合法，多 1 字节明确拒绝 JSON。
        value["padding"] = json!("");
        let padding = 2 * 1024 * 1024 - value.to_string().len();
        value["padding"] = json!(" ".repeat(padding));
        let body = value.to_string().into_bytes();
        assert_eq!(body.len(), 2 * 1024 * 1024);
        let (actual, deltas) = finish(route, "application/json", body).unwrap();
        assert_eq!(serde_json::to_value(actual).unwrap(), result());
        assert_eq!(deltas, text);

        value["padding"] = json!(" ".repeat(padding + 1));
        let body = value.to_string().into_bytes();
        assert_eq!(body.len(), 2 * 1024 * 1024 + 1);
        let error = finish(route, "application/json", body).err().unwrap();
        assert!(
            error.starts_with("AI_LIMIT") && error.contains("非流式 JSON 响应超过 2 MiB"),
            "{route}: {error}"
        );
    }
}

#[test]
fn both_protocols_stop_oversized_unterminated_sse_line() {
    for route in ["chat/completions", "responses"] {
        // 没有行末和事件末尾，仍必须限制 parser 暂存，不能等 EOF 后才处理。
        let wire = format!("data: {}", "x".repeat(2 * 1024 * 1024 + 1));
        let error = finish(route, "text/event-stream", wire.into_bytes())
            .err()
            .unwrap();
        assert!(
            error.starts_with("AI_LIMIT") && error.contains("单个 SSE 事件超过 2 MiB"),
            "{route}: {error}"
        );
    }
}

#[test]
fn both_protocols_stop_oversized_sse_event_across_data_lines() {
    for route in ["chat/completions", "responses"] {
        // 每行都小于预算；没有空行就仍属于同一个未完成 SSE 事件。
        let line = format!("data: {}\n", " ".repeat(32 * 1024));
        let wire = line.repeat(65);
        assert!(wire.len() > 2 * 1024 * 1024);
        let error = finish(route, "text/event-stream", wire.into_bytes())
            .err()
            .unwrap();
        assert!(
            error.starts_with("AI_LIMIT") && error.contains("单个 SSE 事件超过 2 MiB"),
            "{route}: {error}"
        );
    }
}

#[test]
fn unsupported_content_type_and_cancel_stop_without_result() {
    let _host = host("text/html", b"<html>proxy error</html>".to_vec());
    assert!(
        StreamJob::open(ROOT, &config("responses"), &context())
            .err()
            .unwrap()
            .to_string()
            .contains("AI_PROTOCOL")
    );
    let _host = host(
        "application/json",
        response(&result().to_string()).to_string().into_bytes(),
    );
    let mut streams = Streams::default();
    streams
        .start(
            "cancel-me",
            StreamJob::open(ROOT, &config("responses"), &context()).unwrap(),
        )
        .unwrap();
    streams.cancel("cancel-me");
    assert!(!streams.pending_for(ROOT));
    assert!(streams.poll(ROOT).is_empty());
}

fn original_request() -> AiRequest {
    AiRequest {
        id: "request-1".into(),
        project_id: "project-1".into(),
        graph_snapshot_id: "snapshot-1".into(),
        ..Default::default()
    }
}

fn full_submission() -> Value {
    let mut body = result();
    body["projectId"] = json!("project-1");
    body["requestId"] = json!("request-1");
    body["graphSnapshotId"] = json!("snapshot-1");
    body
}

#[test]
fn manual_legacy_result_binds_only_to_explicit_request() {
    let request = original_request();
    let text = result().to_string();
    let parsed = ai::parse_submission(&text, &request, true).unwrap();
    assert_eq!(parsed.request_id, request.id);
    assert_eq!(parsed.graph_snapshot_id, request.graph_snapshot_id);
    assert_eq!(serde_json::to_value(parsed.result).unwrap(), result());
    assert!(ai::parse_submission(&text, &request, false).is_err());
    let fenced = format!(
        "\u{60}\u{60}\u{60}json\n{}\n\u{60}\u{60}\u{60}\n",
        full_submission()
    );
    ai::parse_submission(&fenced, &request, false).unwrap();
}

#[test]
fn submission_never_fills_partial_or_overwrites_conflicting_identity() {
    let request = original_request();
    let mut partial = result();
    partial["requestId"] = json!("request-1");
    assert!(
        ai::parse_submission(&partial.to_string(), &request, true)
            .unwrap_err()
            .starts_with("REQUEST_MISMATCH")
    );
    for key in ["projectId", "requestId", "graphSnapshotId"] {
        let mut wrong = full_submission();
        wrong[key] = json!("different");
        assert!(
            ai::parse_submission(&wrong.to_string(), &request, true)
                .unwrap_err()
                .starts_with("REQUEST_MISMATCH")
        );
    }
}

#[test]
fn submission_rejects_prose_invalid_fences_unknown_fields_and_oversize() {
    let request = original_request();
    for text in [
        format!("结果如下：{}", result()),
        format!("{}\n以上是结果", result()),
        format!("\u{60}\u{60}\u{60}json\n{}", result()),
        format!("\u{60}\u{60}\u{60}rust\n{}\n\u{60}\u{60}\u{60}", result()),
        "[]".to_string(),
        format!("{}\n{}", result(), result()),
    ] {
        assert!(ai::parse_submission(&text, &request, true).is_err());
    }
    let mut unknown = result();
    unknown["writePath"] = json!("/elsewhere");
    assert!(ai::parse_submission(&unknown.to_string(), &request, true).is_err());
    assert!(
        ai::parse_submission(&" ".repeat(ai::MAX_HOST_RESULT_BYTES + 1), &request, true)
            .unwrap_err()
            .starts_with("AI_LIMIT")
    );
}

#[test]
fn host_handoff_has_explicit_six_field_return_contract_and_single_derived_path() {
    for mcp_available in [false, true] {
        let host = MockHost::install().with_capabilities(&["agents"]);
        ai::hand_off(
            &AiConfig {
                provider_id: "codex".into(),
                ..Default::default()
            },
            &context(),
            ROOT,
            mcp_available,
        )
        .unwrap();
        let tasks = host.agent_tasks();
        assert_eq!(tasks.len(), 1);
        let prompt = &tasks[0].prompt;
        assert!(prompt.contains("allowedResultFile"));
        assert!(prompt.contains(&format!("{ROOT}/{}", ai::host_result_path("request-1"))));
        assert!(prompt.contains("accepted:true"));
        assert!(prompt.contains("graphSnapshotId"));
        if mcp_available {
            assert!(prompt.contains("mcp__OpenIDEA__"));
            assert!(prompt.contains("treedeep_atlas__atlas_submit"));
        } else {
            assert!(prompt.contains("未发现可用的 IDE MCP"));
        }
        assert!(!ai::prompt(&context()).contains("atlas_submit"));
    }
}

#[test]
fn result_paths_never_interpolate_untrusted_request_text() {
    let path = ai::host_result_path("../../other project/结果");
    assert!(path.starts_with(".atlas/local/agent-results/reply-"));
    assert!(path.ends_with(".json"));
    assert!(!path.contains(".."));
    assert!(!path.contains("other project"));
    assert_ne!(path, ai::host_result_path("another-request"));
    assert_ne!(
        ai::host_result_timer("project-1"),
        ai::host_result_timer("project-2")
    );
}

#[test]
fn api_base_url_uses_chat_and_retains_explicit_responses_without_probing() {
    for (endpoint, expected, responses) in [
        (
            "https://api.deepseek.com",
            "https://api.deepseek.com/chat/completions",
            false,
        ),
        (
            "https://api.deepseek.com/",
            "https://api.deepseek.com/chat/completions",
            false,
        ),
        (
            "https://api.deepseek.com/v1",
            "https://api.deepseek.com/v1/chat/completions",
            false,
        ),
        (
            "https://api.deepseek.com/proxy/openai/v1/",
            "https://api.deepseek.com/proxy/openai/v1/chat/completions",
            false,
        ),
        (
            "https://api.deepseek.com/chat/completions/",
            "https://api.deepseek.com/chat/completions",
            false,
        ),
        (
            "https://api.deepseek.com/responses",
            "https://api.deepseek.com/responses",
            true,
        ),
        (
            "https://api.deepseek.com/v1/responses/",
            "https://api.deepseek.com/v1/responses",
            true,
        ),
    ] {
        let host = MockHost::install().with_capabilities(&["net:api.deepseek.com", "secrets"]);
        host.declare_secret(ai::SECRET_NAME);
        host.set_secret(ai::SECRET_NAME, CREDENTIAL);
        host.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: b"{}".to_vec(),
            })
        });
        let mut settings = config("responses");
        settings.endpoint = endpoint.into();
        ai::validate_config(&settings).unwrap();
        let stream = StreamJob::open(ROOT, &settings, &context()).unwrap();
        let requests = host.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].url, expected);
        let body: Value = serde_json::from_slice(requests[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body.get("input").is_some(), responses);
        assert_eq!(body.get("messages").is_some(), !responses);
        assert_eq!(
            requests[0]
                .headers
                .iter()
                .find(|(name, _)| name == "Authorization")
                .unwrap()
                .1,
            format!("Bearer {CREDENTIAL}")
        );
        drop(stream);
        assert_eq!(host.requests().len(), 1, "不能探测接口或默默重试另一种协议");
    }
}

#[test]
fn api_network_permission_is_actionable_and_never_retries_or_self_grants() {
    // SDK Mock 不模拟宿主 net:ask 对话框；无域名授权时必须停在首跳之前。
    let host = MockHost::install().with_capabilities(&["net:ask", "secrets"]);
    host.declare_secret(ai::SECRET_NAME);
    host.set_secret(ai::SECRET_NAME, CREDENTIAL);
    let mut settings = config("chat/completions");
    settings.endpoint = "https://api.deepseek.com/chat/completions".into();
    let error = StreamJob::open(ROOT, &settings, &context())
        .err()
        .unwrap()
        .to_string();
    assert!(error.starts_with("AI_NETWORK_PERMISSION:"), "{error}");
    assert!(error.contains("api.deepseek.com"), "{error}");
    assert!(error.contains("net:ask"), "{error}");
    assert!(!error.contains(CREDENTIAL));
    assert!(host.requests().is_empty());
    assert_eq!(
        host.opened_permissions(),
        0,
        "权限界面应由用户明确打开，不能偷偷授权"
    );
}

#[test]
fn api_base_url_validates_authority_and_selects_protocol_only_from_path() {
    for (base, expected) in [
        ("https://responses", "https://responses/chat/completions"),
        (
            "https://responses/proxy/v1",
            "https://responses/proxy/v1/chat/completions",
        ),
        (
            "http://localhost:8811",
            "http://localhost:8811/chat/completions",
        ),
        (
            "http://127.0.0.1:8811/v1",
            "http://127.0.0.1:8811/v1/chat/completions",
        ),
        (
            "http://[::1]:8811/v1/responses",
            "http://[::1]:8811/v1/responses",
        ),
    ] {
        assert_eq!(ai::normalize_endpoint(base).unwrap(), expected);
    }
    assert_eq!(
        ai::endpoint_host("https://API.DeepSeek.COM.:443/v1").unwrap(),
        "api.deepseek.com"
    );
    for invalid in [
        "",
        "https://",
        "https:///v1",
        "http://remote.example",
        "https://user:key@model.example",
        "https://model.example:invalid",
        "https://model.example:",
        "https://model.example:99999",
        "https://[::1]suffix/v1",
        "https://[bad-ip]/v1",
        "https://model.example/v1?api_key=secret",
        "https://model.example/v1#fragment",
        "https://model.example/\nresponses",
        "https://model.example/with space",
        "https://model.example\\other.example",
        "file:///tmp/model",
    ] {
        assert!(ai::normalize_endpoint(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn api_permission_classification_does_not_relabel_secret_or_redirect_failures() {
    let mock = host("application/json", b"{}".to_vec()).with_capabilities(&["net:model.example"]);
    let error = match StreamJob::open(ROOT, &config("responses"), &context()) {
        Ok(_) => panic!("secrets permission must be checked"),
        Err(error) => error,
    };
    assert!(matches!(error, openidea_plugin::Error::Denied(ref cap) if cap == "secrets"));
    assert!(!error.to_string().contains("AI_NETWORK_PERMISSION"));
    assert!(!error.to_string().contains(CREDENTIAL));
    assert!(mock.requests().is_empty());
    drop(mock);

    let mock = host("application/json", b"{}".to_vec());
    mock.on_fetch(|_| {
        Err(openidea_plugin::Error::Denied(
            "net:redirect.example".into(),
        ))
    });
    let error = match StreamJob::open(ROOT, &config("responses"), &context()) {
        Ok(_) => panic!("redirect permission must be checked"),
        Err(error) => error,
    };
    // SDK 0.1.60 Mock masks handler errors after a request has expanded secrets.
    assert!(
        matches!(error, openidea_plugin::Error::Failed(ref message)
            if message == "HTTP request using secrets failed"),
        "{error}"
    );
    assert!(!error.to_string().contains(CREDENTIAL));
    assert!(!error.to_string().contains("redirect.example"));
    assert!(!error.to_string().contains("AI_NETWORK_PERMISSION"));
    assert_eq!(mock.requests().len(), 1, "首跳已经发出，不能标为尚未发送");
}

#[test]
fn streaming_progress_arrives_before_complete_for_both_protocols() {
    // 首个完整 SSE 事件小于读取预算，后续正文跨越多轮；不能等到完整 JSON 才交给 UI。
    for route in ["chat/completions", "responses"] {
        let body = "源码段落。\n".repeat(10_000);
        let complete =
            json!({"title":"流式解读","markdown":body,"citations":["source-1"]}).to_string();
        let first_end = complete.char_indices().nth(100).unwrap().0;
        let chunks = [&complete[..first_end], &complete[first_end..]];
        let wire = if route == "responses" {
            format!(
                "{}{}{}",
                event(json!({"type":"response.output_text.delta","delta":chunks[0]})),
                event(json!({"type":"response.output_text.delta","delta":chunks[1]})),
                event(json!({"type":"response.completed","response":response(&complete)}))
            )
        } else {
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content":chunks[0]}}]}),
                json!({"choices":[{"delta":{"content":chunks[1]}}]})
            )
        };
        let _host = host("text/event-stream", wire.into_bytes());
        let mut streams = Streams::default();
        streams
            .start(
                "streaming-preview",
                StreamJob::open(ROOT, &config(route), &context()).unwrap(),
            )
            .unwrap();
        let first = streams.poll(ROOT).remove(0).1.unwrap();
        assert!(
            !first.delta.is_empty(),
            "{route} must deliver a partial update"
        );
        assert!(
            first.result.is_none(),
            "{route} must not treat a partial JSON as a final result"
        );
        assert!(streams.pending_for(ROOT));
        let mut deltas = first.delta;
        let mut final_result = None;
        for _ in 0..30 {
            let next = streams.poll(ROOT).remove(0).1.unwrap();
            deltas.push_str(&next.delta);
            if next.result.is_some() {
                final_result = next.result;
                break;
            }
        }
        assert_eq!(final_result.unwrap().markdown, body);
        assert_eq!(deltas, complete);
        assert!(!streams.pending_for(ROOT));
    }
}
