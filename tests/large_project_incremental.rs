//! 全量分析只由显式任务启动；Timer 小批次处理，重载不能自动恢复旧任务。
use openidea_plugin::{
    Event, FilesChanged, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, model::stable_id};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(1);
const ROOT: &str = "/incremental-project";
const CAPS: &[&str] = &["project.read", "project.write", "editor.read", "events"];

fn request(plugin: &mut Main, host: &MockHost, op: &str, mut payload: Value) -> Value {
    if op != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
    }
    let id = format!("batch-test-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":op,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let response = host.view_messages()[before..]
        .iter()
        .rev()
        .map(|(_, raw)| serde_json::from_str::<Value>(raw).unwrap())
        .find(|m| m["requestId"] == id)
        .expect("reply");
    assert_eq!(response["ok"], true, "{op}: {response}");
    response["data"].clone()
}

fn fixture() -> (MockHost, Main, Value) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"staged\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", "pub fn top() {}\n");
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(catalog["status"], "catalog");
    // 先显式生成一个可持久化的已完成图；临时目录骨架在重载时可以按新清单重建。
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let ready = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(ready["analysisTask"]["status"], "completed");
    assert_eq!(ready["status"], "partial");
    (host, plugin, ready)
}

#[test]
fn explicit_full_analysis_uses_bounded_batches_and_reload_requires_a_new_request() {
    let (host, mut plugin, previous) = fixture();
    // 最早准入的调用者指向最后一批才发现的符号，验证反向补齐。
    host.add_file(
        "src/lib.rs",
        "pub mod extra;\npub fn top() { crate::extra::item_094::item_094(); }\n",
    );
    host.add_file("src/extra/mod.rs", "pub mod item_094;\n");
    for n in 0..95 {
        host.add_file(
            &format!("src/extra/item_{n:03}.rs"),
            &if n == 94 {
                "pub fn item_094() { crate::top(); }\n".to_string()
            } else {
                format!("pub fn item_{n:03}() {{}}\n")
            },
        );
    }
    let state = request(
        &mut plugin,
        &host,
        "analyze-project",
        json!({
            "projectId":previous["projectId"], "expectedSnapshotId":previous["graph"]["snapshotId"]
        }),
    );
    assert_eq!(state["status"], "loading");
    assert_eq!(state["analysisProgress"]["completed"], 0);
    assert!(state.get("graph").is_none());
    assert!(state.get("workspace").is_none());
    let timer = stable_id("atlas-batch", state["analysisTask"]["id"].as_str().unwrap());
    assert!(host.timers().contains_key(&timer));
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let after_one = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(after_one["status"], "loading");
    assert_eq!(after_one["analysisProgress"]["completed"], 8);
    assert_eq!(after_one["analysisProgress"]["total"], 97);
    // 旧图及上下游关系直到新阶段全部完成仍保持可读，不被8个文件的阶段图覆盖。
    assert_eq!(
        after_one["graph"]["snapshotId"],
        previous["graph"]["snapshotId"]
    );
    // 回收后的 ready 只建轻目录骨架；旧大图留在缓存，不能自行恢复全项目扫描。
    plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let paused = request(&mut plugin, &host, "ready", json!({}));
    assert!(paused["analysisProgress"].is_null());
    assert_eq!(paused["analysisTask"]["status"], "cancelled");
    assert_eq!(paused["status"], "catalog");
    assert_eq!(paused["analysisMode"], "on-demand");
    assert!(
        paused["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| { node["source"].is_null() })
    );
    let cached: Value = serde_json::from_str(
        &host
            .invocation()
            .project()
            .unwrap()
            .read_file(".atlas/cache/graph.json")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(cached["snapshotId"], previous["graph"]["snapshotId"]);
    plugin.handle_events(&[Event::Timer(timer)], &host.invocation());
    assert_eq!(paused["analysisResume"]["completed"], 8);
    let restarted = request(&mut plugin, &host, "analysis-resume", json!({}));
    assert_eq!(restarted["analysisProgress"]["completed"], 8);
    assert_ne!(restarted["analysisTask"]["id"], state["analysisTask"]["id"]);
    let timer = stable_id(
        "atlas-batch",
        restarted["analysisTask"]["id"].as_str().unwrap(),
    );
    for _ in 0..20 {
        if !host.timers().contains_key(&timer) {
            break;
        }
        plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    }
    let final_state = request(&mut plugin, &host, "ready", json!({}));
    assert!(final_state["analysisProgress"].is_null(), "{final_state}");
    assert_eq!(final_state["status"], "partial");
    assert!(final_state["graph"]["nodes"].as_array().unwrap().len() > 50);
    let nodes = final_state["graph"]["nodes"].as_array().unwrap();
    let top = nodes
        .iter()
        .find(|n| n["name"] == "top" && n["kind"] == "function")
        .unwrap();
    let last = nodes
        .iter()
        .find(|n| n["name"] == "item_094" && n["kind"] == "function")
        .unwrap();
    assert!(
        final_state["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "calls" && e["from"] == last["id"] && e["to"] == top["id"]),
        "静态跨批调用必须给上下游保留真实候选边"
    );
    assert!(
        final_state["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "calls" && e["from"] == top["id"] && e["to"] == last["id"]),
        "早期调用者指向后续批次符号时必须回填反向候选: top={}, last={}, edges={}, module-errors={:?}",
        top["qualifiedName"],
        last["qualifiedName"],
        final_state["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "calls")
            .count(),
        final_state["graph"]["coverage"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e.as_str().unwrap_or("").contains("module-source"))
            .take(9)
            .collect::<Vec<_>>()
    );
    assert!(
        final_state["graph"]["coverage"]["filesAnalyzed"]
            .as_u64()
            .unwrap()
            >= 90
    );
    assert!(
        final_state["graph"]["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry.as_str().unwrap().contains("cross-batch"))
    );
    assert_eq!(
        final_state["graph"]["snapshotId"],
        request(&mut plugin, &host, "ready", json!({}))["graph"]["snapshotId"]
    );
}

#[test]
fn source_edits_during_batches_pause_without_replacing_previous_relationships() {
    let (host, mut plugin, baseline) = fixture();
    for n in 0..64 {
        host.add_file(&format!("src/extra/m_{n:03}.rs"), "pub fn f() {}\n");
    }
    let started = request(
        &mut plugin,
        &host,
        "analyze-project",
        json!({
            "projectId":baseline["projectId"],
            "expectedSnapshotId":baseline["graph"]["snapshotId"]
        }),
    );
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    assert_eq!(
        request(&mut plugin, &host, "ready", json!({}))["analysisProgress"]["completed"],
        8
    );
    plugin.handle_events(
        &[Event::FilesChanged(FilesChanged {
            project: Some(ROOT.into()),
            modified: vec![format!("{ROOT}/src/extra/m_050.rs")],
            ..Default::default()
        })],
        &host.invocation(),
    );
    let paused = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(paused["status"], "paused");
    assert!(paused["analysisProgress"].is_null());
    assert_eq!(
        paused["graph"]["snapshotId"],
        baseline["graph"]["snapshotId"]
    );
    assert!(!host.timers().contains_key(&timer));
}
