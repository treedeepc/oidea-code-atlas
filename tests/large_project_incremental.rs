//! 大项目只由独立 Timer 小批次处理；支持宿主实例回收后的真实文件检查点恢复。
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

fn request(plugin: &mut Main, host: &MockHost, op: &str, payload: Value) -> Value {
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
    let ready = request(&mut plugin, &host, "ready", json!({}));
    assert!(matches!(
        ready["status"].as_str(),
        Some("ready" | "partial")
    ));
    (host, plugin, ready)
}

#[test]
fn large_project_uses_bounded_batches_resumes_and_does_not_rebuild_cached_graph_on_ready() {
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
        "refresh",
        json!({
            "projectId":previous["projectId"], "expectedSnapshotId":previous["graph"]["snapshotId"]
        }),
    );
    assert_eq!(state["status"], "loading");
    assert_eq!(state["analysisProgress"]["completed"], 0);
    assert_eq!(
        state["graph"]["snapshotId"],
        previous["graph"]["snapshotId"]
    );
    let timer = stable_id("atlas-batch", state["projectId"].as_str().unwrap());
    assert!(host.timers().contains_key(&timer));
    plugin.handle_events(&[Event::Timer(timer.clone())], &host.invocation());
    let after_one = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(after_one["status"], "loading");
    assert_eq!(after_one["analysisProgress"]["completed"], 32);
    assert_eq!(after_one["analysisProgress"]["total"], 97);
    // 旧图及上下游关系直到新阶段全部完成仍保持可读，不被32个文件的阶段图覆盖。
    assert_eq!(
        after_one["graph"]["snapshotId"],
        previous["graph"]["snapshotId"]
    );
    // 模拟同一宿主打开的 Wasm 实例被回收；游标必须从文件与检查过的图恢复。
    plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let resumed = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(resumed["analysisProgress"]["completed"], 32);
    assert_eq!(
        resumed["graph"]["snapshotId"],
        previous["graph"]["snapshotId"]
    );
    for _ in 0..4 {
        plugin.handle_events(&[Event::Timer(timer.clone())], &host.invocation());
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
    let _ = request(
        &mut plugin,
        &host,
        "refresh",
        json!({
            "projectId":baseline["projectId"],
            "expectedSnapshotId":baseline["graph"]["snapshotId"]
        }),
    );
    let timer = stable_id("atlas-batch", baseline["projectId"].as_str().unwrap());
    plugin.handle_events(&[Event::Timer(timer.clone())], &host.invocation());
    assert_eq!(
        request(&mut plugin, &host, "ready", json!({}))["analysisProgress"]["completed"],
        32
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
