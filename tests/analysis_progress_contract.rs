//! 显式全量任务的小回执、进度与终态合同；只用合成源码和内存宿主。
use openidea_plugin::{
    Event, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    model::stable_id,
    store::{AtlasStore, Files},
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(1);
const ROOT: &str = "/progress-contract";
const PROGRESS: &str = ".atlas/cache/analysis-progress.json";
const TASK: &str = ".atlas/cache/analysis-task.json";
const DENSE_ARCHIVE_FUNCTIONS: usize = 800;

struct MockFiles<'a>(&'a MockHost);
impl Files for MockFiles<'_> {
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        let project = self.0.invocation().project().unwrap();
        if project.exists(path).map_err(|error| error.to_string())? {
            project
                .read_file(path)
                .map(Some)
                .map_err(|error| error.to_string())
        } else {
            Ok(None)
        }
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        self.0
            .invocation()
            .project()
            .unwrap()
            .write_file(path, text)
            .map_err(|error| error.to_string())
    }
}

fn fixture(extra_files: usize) -> (MockHost, Main) {
    let host = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "events",
        "storage",
    ]);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"progress\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    let mut entry = "pub fn entry() {}\n".to_string();
    for index in 0..extra_files {
        entry.push_str(&format!("pub mod item_{index:03};\n"));
        host.add_file(
            &format!("src/item_{index:03}.rs"),
            &format!("pub fn step_{index:03}() {{}}\n"),
        );
    }
    host.add_file("src/lib.rs", &entry);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    (host, plugin)
}

fn messages_since(host: &MockHost, before: usize) -> Vec<Value> {
    let mut decoded = Vec::new();
    let mut transfers = std::collections::BTreeMap::<String, Vec<Option<String>>>::new();
    for (_, raw) in host.view_messages().into_iter().skip(before) {
        let message: Value = serde_json::from_str(&raw).unwrap();
        if message["type"] != "transport-chunk" {
            decoded.push(message);
            continue;
        }
        let data = &message["data"];
        let id = data["transferId"].as_str().unwrap().to_owned();
        let total = data["total"].as_u64().unwrap() as usize;
        let index = data["index"].as_u64().unwrap() as usize;
        let parts = transfers
            .entry(id.clone())
            .or_insert_with(|| vec![None; total]);
        parts[index] = Some(data["chunk"].as_str().unwrap().to_owned());
        if parts.iter().all(Option::is_some) {
            let text = transfers
                .remove(&id)
                .unwrap()
                .into_iter()
                .map(Option::unwrap)
                .collect::<String>();
            decoded.push(serde_json::from_str(&text).unwrap());
        }
    }
    assert!(
        transfers.is_empty(),
        "view transfer must finish within one host callback"
    );
    decoded
}

fn call(plugin: &mut Main, host: &MockHost, op: &str, mut payload: Value) -> (Value, Vec<Value>) {
    if op != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
    }
    let id = format!("progress-test-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":op,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let messages = messages_since(host, before);
    let reply = messages
        .iter()
        .find(|message| message["requestId"] == id)
        .expect("reply")
        .clone();
    (reply, messages)
}

fn success(plugin: &mut Main, host: &MockHost, op: &str, payload: Value) -> Value {
    let (reply, _) = call(plugin, host, op, payload);
    assert_eq!(reply["ok"], true, "{op}: {reply}");
    reply["data"].clone()
}

fn timer(task: &Value) -> String {
    stable_id("atlas-batch", task["analysisTask"]["id"].as_str().unwrap())
}

fn tick(plugin: &mut Main, host: &MockHost, id: &str) -> Vec<Value> {
    let before = host.view_messages().len();
    let event = host.fire_timer(id).expect("scheduled task timer");
    plugin.handle_events(&[event], &host.invocation());
    messages_since(host, before)
}

fn cached_text(host: &MockHost, path: &str) -> String {
    host.invocation()
        .project()
        .unwrap()
        .read_file(path)
        .unwrap()
}

#[test]
fn full_analysis_ack_is_small_batches_only_send_progress_and_final_state_is_sent_once() {
    let (host, mut plugin) = fixture(64);
    let old = success(&mut plugin, &host, "ready", json!({}));
    assert!(!old["graph"].is_null());
    let tasks_before = host.tasks().len();
    let (reply, started) = call(&mut plugin, &host, "analyze-project", json!({}));
    assert_eq!(reply["ok"], true);
    assert_eq!(started.len(), 1, "begin must only return its ack");
    let ack = &reply["data"];
    assert_eq!(ack["projectRoot"], ROOT);
    assert_eq!(ack["analysisTask"]["requestId"], reply["requestId"]);
    assert_eq!(ack["analysisTask"]["status"], "running");
    assert_eq!(ack["analysisProgress"]["completed"], 0);
    assert!(ack.get("workspace").is_none() && ack.get("graph").is_none());
    assert!(reply.to_string().len() < 8192);
    assert_eq!(
        host.tasks().len(),
        tasks_before,
        "ack must not parse sources synchronously"
    );
    let id = timer(ack);
    let mut completed = 0u64;
    let mut batch_limit = ack["analysisProgress"]["batchSize"].as_u64().unwrap();
    let mut progress_updates = 0;
    let mut final_state = Value::Null;
    for _ in 0..128 {
        let messages = tick(&mut plugin, &host, &id);
        assert_eq!(messages.len(), 1);
        let update = &messages[0];
        if update["type"] == "state" {
            final_state = update["data"].clone();
            break;
        }
        assert_eq!(update["type"], "analysis-progress");
        assert_eq!(update["data"]["projectId"], ack["projectId"]);
        assert_eq!(update["data"]["projectRoot"], ROOT);
        assert_eq!(
            update["data"]["analysisTask"]["id"],
            ack["analysisTask"]["id"]
        );
        assert_eq!(update["data"]["analysisTask"]["status"], "running");
        let next_completed = update["data"]["analysisTask"]["result"]["completed"]
            .as_u64()
            .unwrap();
        assert!(
            next_completed > completed && next_completed - completed <= batch_limit,
            "each committed prefix must respect the previously reported target limit"
        );
        assert_eq!(
            update["data"]["analysisProgress"]["completed"],
            next_completed
        );
        assert_eq!(update["data"]["analysisProgress"]["total"], 65);
        batch_limit = update["data"]["analysisProgress"]["batchSize"]
            .as_u64()
            .unwrap();
        assert!((1..=32).contains(&batch_limit));
        completed = next_completed;
        progress_updates += 1;
        assert!(update["data"].get("workspace").is_none());
        assert!(
            update["data"].get("graph").is_none(),
            "existing map must not be resent"
        );
        assert!(update.to_string().len() < 8192);
    }
    assert!(
        progress_updates > 0 && final_state.is_object(),
        "bounded progress must end with one final state"
    );
    assert_eq!(final_state["analysisTask"]["id"], ack["analysisTask"]["id"]);
    assert_eq!(final_state["analysisTask"]["status"], "completed");
    assert_eq!(final_state["analysisMode"], "full");
    assert!(final_state["analysisProgress"].is_null());
    assert_eq!(final_state["graph"]["coverage"]["filesAnalyzed"], 65);
    assert_eq!(final_state["graph"]["coverage"]["filesDiscovered"], 66);
    assert!(final_state["graph"]["nodes"].as_array().unwrap().len() > 64);
    assert!(!host.timers().contains_key(&id));
    assert_eq!(cached_text(&host, PROGRESS), "null");
    let stored: Value = serde_json::from_str(&cached_text(&host, TASK)).unwrap();
    assert_eq!(stored["task"]["status"], "completed");
    assert_eq!(
        final_state["graph"]["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|line| line
                .as_str()
                .unwrap()
                .starts_with("incremental-source-batches:"))
            .count(),
        1,
        "obsolete batch counters must not accumulate",
    );
}

#[test]
fn queued_refresh_timer_during_full_analysis_cannot_retransmit_the_old_map() {
    let (host, mut plugin) = fixture(64);
    let old = success(&mut plugin, &host, "ready", json!({}));
    let ack = success(&mut plugin, &host, "analyze-project", json!({}));
    let before = host.view_messages().len();
    // 模拟在新全量开始前就已经进入宿主队列的刷新事件，取消schedule也无法撤回该事件。
    plugin.handle_events(
        &[Event::Timer(stable_id(
            "atlas-refresh",
            old["projectId"].as_str().unwrap(),
        ))],
        &host.invocation(),
    );
    assert!(
        messages_since(&host, before).is_empty(),
        "retired refresh must not resend full state"
    );
    assert!(host.timers().contains_key(&timer(&ack)));
    let progress = tick(&mut plugin, &host, &timer(&ack));
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0]["type"], "analysis-progress");
    assert_eq!(
        progress[0]["data"]["analysisProgress"]["completed"],
        ack["analysisProgress"]["batchSize"]
    );
    assert!(progress[0]["data"].get("graph").is_none());
}

#[test]
fn replacing_workspace_identity_at_the_same_root_clears_the_old_analysis_task() {
    let (host, mut plugin) = fixture(64);
    let old = success(&mut plugin, &host, "ready", json!({}));
    let ack = success(&mut plugin, &host, "analyze-project", json!({}));
    let old_timer = timer(&ack);
    tick(&mut plugin, &host, &old_timer);
    // 模拟用户完整恢复了另一份合法Atlas工作区，不构造配置/manifest身份不一致的损坏数据。
    let files = MockFiles(&host);
    let store = AtlasStore::new(&files, ROOT);
    let mut replacement = store.load().unwrap();
    replacement.config.project_id = stable_id("project", "/replacement-workspace");
    let revision = replacement.revision;
    store.save(&mut replacement, revision).unwrap();
    let current = success(&mut plugin, &host, "ready", json!({}));
    assert_ne!(current["projectId"], old["projectId"]);
    assert_eq!(current["projectId"], replacement.config.project_id);
    assert_eq!(current["graph"]["project"]["id"], current["projectId"]);
    assert_eq!(current["analysisMode"], "on-demand");
    assert_eq!(current["status"], "catalog");
    assert!(current["analysisTask"].is_null());
    assert!(current["analysisProgress"].is_null());
    assert!(!host.timers().contains_key(&old_timer));
    let before = host.view_messages().len();
    plugin.handle_events(&[Event::Timer(old_timer)], &host.invocation());
    assert!(messages_since(&host, before).is_empty());
}

#[test]
fn reactivating_the_same_instance_cannot_leave_a_running_task_without_a_timer() {
    let (host, mut plugin) = fixture(64);
    success(&mut plugin, &host, "ready", json!({}));
    let first = success(&mut plugin, &host, "analyze-project", json!({}));
    let old_timer = timer(&first);
    tick(&mut plugin, &host, &old_timer);
    let checkpoint = cached_text(&host, PROGRESS);
    let tasks_before = host.tasks().len();
    plugin.deactivate();
    assert!(!host.timers().contains_key(&old_timer));
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let current = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(current["analysisMode"], "on-demand");
    assert_eq!(current["status"], "catalog");
    assert_eq!(current["analysisTask"]["status"], "cancelled");
    assert!(current["analysisProgress"].is_null());
    assert_eq!(
        host.tasks().len(),
        tasks_before,
        "reactivation must not reparse old sources"
    );
    assert_eq!(cached_text(&host, PROGRESS), checkpoint);
    let before = host.view_messages().len();
    plugin.handle_events(&[Event::Timer(old_timer)], &host.invocation());
    assert!(messages_since(&host, before).is_empty());
    let next = success(&mut plugin, &host, "analyze-project", json!({}));
    assert_eq!(next["analysisTask"]["status"], "running");
    assert_ne!(next["analysisTask"]["id"], first["analysisTask"]["id"]);
    assert!(host.timers().contains_key(&timer(&next)));
    success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":next["analysisTask"]["id"]}),
    );
}

#[test]
fn even_a_small_project_returns_ack_before_parsing_and_finishes_on_its_timer() {
    let (host, mut plugin) = fixture(0);
    let before = host.tasks().len();
    let ack = success(&mut plugin, &host, "analyze-project", json!({}));
    assert_eq!(ack["analysisTask"]["status"], "running");
    assert_eq!(host.tasks().len(), before);
    assert!(ack.get("graph").is_none());
    let messages = tick(&mut plugin, &host, &timer(&ack));
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["type"], "state");
    assert_eq!(messages[0]["data"]["analysisTask"]["status"], "completed");
    assert!(
        messages[0]["data"]["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "entry" && node["kind"] == "function")
    );
}

#[test]
fn same_file_listing_with_changed_source_gets_a_new_completed_snapshot() {
    let (host, mut plugin) = fixture(0);
    let first = success(&mut plugin, &host, "analyze-project", json!({}));
    let before = tick(&mut plugin, &host, &timer(&first));
    let before_graph = &before[0]["data"]["graph"];
    host.add_file(
        "src/lib.rs",
        "pub fn entry() { let updated = 7; let _ = updated; }\n",
    );
    let second = success(&mut plugin, &host, "analyze-project", json!({}));
    let after = tick(&mut plugin, &host, &timer(&second));
    let after_graph = &after[0]["data"]["graph"];
    assert_ne!(before_graph["snapshotId"], after_graph["snapshotId"]);
    assert!(
        after_graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|node| { node.get("source").filter(|source| source.is_object()) })
            .all(|source| source["snapshotId"] == after_graph["snapshotId"])
    );
    let third = success(&mut plugin, &host, "analyze-project", json!({}));
    let unchanged = tick(&mut plugin, &host, &timer(&third));
    assert_eq!(
        unchanged[0]["data"]["graph"]["snapshotId"],
        after_graph["snapshotId"]
    );
}

#[test]
fn first_batch_without_an_existing_map_can_deliver_one_real_preview() {
    let (host, mut plugin) = fixture(64);
    let ack = success(&mut plugin, &host, "analyze-project", json!({}));
    let id = timer(&ack);
    let first = tick(&mut plugin, &host, &id);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["type"], "analysis-progress");
    let graph = &first[0]["data"]["graph"];
    assert!(
        graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["source"].is_object())
    );
    assert_eq!(graph["coverage"]["truncated"], true);
    assert!(first[0]["data"].get("workspace").is_none());
    let second = tick(&mut plugin, &host, &id);
    assert_eq!(second[0]["type"], "analysis-progress");
    assert!(second[0]["data"].get("graph").is_none());
    let mut done = Value::Null;
    for _ in 0..12 {
        let update = tick(&mut plugin, &host, &id);
        if update[0]["type"] == "state" {
            done = update[0]["data"].clone();
            break;
        }
        assert_eq!(update[0]["type"], "analysis-progress");
        assert!(update[0]["data"].get("graph").is_none());
    }
    assert_eq!(done["analysisTask"]["status"], "completed");
}

#[test]
fn cancellation_keeps_checkpoint_and_rejects_old_task_cancels_and_timers() {
    let (host, mut plugin) = fixture(64);
    let old = success(&mut plugin, &host, "ready", json!({}));
    let first = success(&mut plugin, &host, "analyze-project", json!({}));
    let first_id = timer(&first);
    tick(&mut plugin, &host, &first_id);
    let checkpoint = cached_text(&host, PROGRESS);
    assert!(!checkpoint.is_empty());
    let (wrong, _) = call(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":"another-task"}),
    );
    assert_eq!(wrong["ok"], false);
    assert_eq!(wrong["error"]["code"], "STALE_ANALYSIS_TASK");
    assert!(host.timers().contains_key(&first_id));
    let stopped = success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":first["analysisTask"]["id"]}),
    );
    assert_eq!(stopped["analysisTask"]["status"], "cancelled");
    assert_eq!(stopped["analysisMode"], "on-demand");
    assert!(stopped["analysisProgress"].is_null());
    assert!(!host.timers().contains_key(&first_id));
    assert_eq!(cached_text(&host, PROGRESS), checkpoint);
    let retained = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(retained["graph"]["snapshotId"], old["graph"]["snapshotId"]);
    assert_eq!(retained["analysisMode"], "on-demand");
    assert!(retained["analysisProgress"].is_null());
    let second = success(&mut plugin, &host, "analyze-project", json!({}));
    assert_ne!(second["analysisTask"]["id"], first["analysisTask"]["id"]);
    let second_checkpoint = cached_text(&host, PROGRESS);
    let before = host.view_messages().len();
    plugin.handle_events(&[Event::Timer(first_id)], &host.invocation());
    assert_eq!(
        host.view_messages().len(),
        before,
        "retired timer must not advance a newer task"
    );
    assert_eq!(cached_text(&host, PROGRESS), second_checkpoint);
    let (late_cancel, _) = call(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":first["analysisTask"]["id"]}),
    );
    assert_eq!(late_cancel["error"]["code"], "STALE_ANALYSIS_TASK");
    assert!(host.timers().contains_key(&timer(&second)));
    success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":second["analysisTask"]["id"]}),
    );
}

#[test]
fn batch_failure_has_a_persisted_terminal_task_and_preserves_existing_map_and_checkpoint() {
    let (host, mut plugin) = fixture(64);
    let old = success(&mut plugin, &host, "ready", json!({}));
    let ack = success(&mut plugin, &host, "analyze-project", json!({}));
    let id = timer(&ack);
    tick(&mut plugin, &host, &id);
    let checkpoint = cached_text(&host, PROGRESS);
    host.add_file(
        "src/added_after_first_batch.rs",
        "pub fn changed_listing() {}\n",
    );
    let messages = tick(&mut plugin, &host, &id);
    let failed = messages
        .iter()
        .find(|message| message["type"] == "analysis-progress")
        .expect("failure update");
    assert_eq!(
        failed["data"]["analysisTask"]["id"],
        ack["analysisTask"]["id"]
    );
    assert_eq!(failed["data"]["analysisTask"]["status"], "failed");
    assert_eq!(failed["data"]["analysisMode"], "on-demand");
    assert!(failed["data"]["analysisProgress"].is_null());
    assert!(failed["data"].get("graph").is_none());
    assert!(
        failed["data"]["message"]
            .as_str()
            .unwrap()
            .contains("列表已变化")
    );
    assert!(!host.timers().contains_key(&id));
    assert_eq!(cached_text(&host, PROGRESS), checkpoint);
    let stored: Value = serde_json::from_str(&cached_text(&host, TASK)).unwrap();
    assert_eq!(stored["task"]["status"], "failed");
    let state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["graph"]["snapshotId"], old["graph"]["snapshotId"]);
    assert_eq!(state["analysisTask"]["status"], "failed");
    assert_eq!(state["analysisMode"], "on-demand");
    assert!(state["analysisProgress"].is_null());
}

fn directory_id(state: &Value, path: &str) -> String {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["pendingSource"]["kind"] == "directory" && node["pendingSource"]["path"] == path
        })
        .unwrap_or_else(|| panic!("missing directory {path}"))
        .get("id")
        .unwrap()
        .as_str()
        .unwrap()
        .into()
}
fn start_directory(plugin: &mut Main, host: &MockHost, state: &Value, path: &str) -> Value {
    success(
        plugin,
        host,
        "analyze-scope",
        json!({
            "nodeId":directory_id(state,path),"directoryAnalysis":true,
            "expectedSnapshotId":state["graph"]["snapshotId"]
        }),
    )
}
fn apply_delta(graph: &mut Value, delta: &Value) {
    assert_eq!(graph["snapshotId"], delta["baseSnapshotId"]);
    for (list, upserts, removed) in [
        ("nodes", "upsertNodes", "removeNodeIds"),
        ("edges", "upsertEdges", "removeEdgeIds"),
    ] {
        let removed = delta[removed].as_array().unwrap();
        let upserts = delta[upserts].as_array().unwrap();
        let items = graph[list].as_array_mut().unwrap();
        items.retain(|item| {
            !removed.contains(&item["id"]) && !upserts.iter().any(|next| next["id"] == item["id"])
        });
        items.extend(upserts.iter().cloned());
        for item in items {
            if item["source"].is_object() {
                item["source"]["snapshotId"] = delta["snapshotId"].clone();
            }
        }
    }
    for key in [
        "schemaVersion",
        "snapshotId",
        "project",
        "config",
        "packages",
        "coverage",
    ] {
        graph[key] = delta[key].clone();
    }
}
fn graph_records(graph: &Value, key: &str) -> std::collections::BTreeMap<String, Value> {
    graph[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| (record["id"].as_str().unwrap().to_string(), record.clone()))
        .collect()
}
fn file_paths(graph: &Value) -> std::collections::BTreeSet<String> {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "file")
        .filter_map(|node| node["source"]["path"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn directory_requires_explicit_flag_then_runs_automatically_with_real_cumulative_deltas() {
    let (host, mut plugin) = fixture(34);
    host.add_file("outside/never.rs", "pub fn never_read() {}\n");
    host.add_file(
        "outside/Cargo.toml",
        "[package]\nname=\"outside\"\nversion=\"0.1.0\"\n",
    );
    host.add_file(
        "Cargo.lock",
        "version = 4\n[[package]]\nname = \"progress\"\nversion = \"0.1.0\"\n",
    );
    let initial = success(&mut plugin, &host, "ready", json!({}));
    let tasks = host.tasks().len();
    let passive = success(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({
            "nodeId":directory_id(&initial,"src"),"expectedSnapshotId":initial["graph"]["snapshotId"]
        }),
    );
    assert_eq!(
        passive["graph"]["snapshotId"],
        initial["graph"]["snapshotId"]
    );
    assert!(passive["analysisTask"].is_null());
    assert_eq!(
        host.tasks().len(),
        tasks,
        "old page/ordinary directory expansion cannot start source parsing"
    );
    let ack = start_directory(&mut plugin, &host, &passive, "src");
    assert_eq!(
        host.tasks().len(),
        tasks,
        "start returns before source parsing"
    );
    assert!(ack.get("graph").is_none());
    assert_eq!(ack["analysisMode"], "scope");
    assert_eq!(ack["analysisTask"]["mode"], "scope");
    assert_eq!(ack["analysisTask"]["scope"]["path"], "src");
    let mut batch_limit = ack["analysisProgress"]["batchSize"].as_u64().unwrap();
    assert!(
        (1..35).contains(&batch_limit),
        "fixture must exercise cumulative pages"
    );
    assert_eq!(ack["analysisProgress"]["resumable"], false);
    let id = timer(&ack);
    let mut displayed = initial["graph"].clone();
    let mut previous = std::collections::BTreeSet::new();
    let mut completed = 0u64;
    let mut finished = None;
    for _ in 0..35 {
        let messages = tick(&mut plugin, &host, &id);
        assert_eq!(messages.len(), 1);
        let update = &messages[0];
        if update["type"] == "state" {
            let next = update["data"]["analysisTask"]["result"]["completed"]
                .as_u64()
                .unwrap();
            assert!(next > completed && next - completed <= batch_limit);
            finished = Some(update["data"].clone());
            break;
        }
        assert_eq!(
            update["type"], "analysis-progress",
            "task={} warnings={}",
            update["data"]["analysisTask"], update["data"]["warnings"]
        );
        assert!(update["data"].get("graph").is_none());
        let next = update["data"]["analysisProgress"]["completed"]
            .as_u64()
            .unwrap();
        assert!(next > completed && next - completed <= batch_limit && next < 35);
        completed = next;
        assert_eq!(update["data"]["analysisProgress"]["total"], 35);
        batch_limit = update["data"]["analysisProgress"]["batchSize"]
            .as_u64()
            .unwrap();
        assert!(batch_limit > 0);
        assert_eq!(
            update["data"]["analysisUsage"]["snapshotId"],
            update["data"]["graphDelta"]["snapshotId"]
        );
        apply_delta(&mut displayed, &update["data"]["graphDelta"]);
        assert_eq!(
            update["data"]["analysisArchive"]["usage"]["maxFiles"],
            update["data"]["analysisUsage"]["values"]["maxFiles"],
            "archive usage counts each unique committed source and Cargo input"
        );
        assert_eq!(
            update["data"]["analysisArchive"]["usage"]["maxFiles"],
            completed + 2,
            "directory targets exclude the real Cargo manifest and lock inputs"
        );
        assert_eq!(
            displayed["coverage"]["filesDiscovered"], 39,
            "global inventory includes the unread other manifest and the actually read lock without double counting"
        );
        let paths = file_paths(&displayed);
        assert!(
            previous.is_subset(&paths),
            "earlier page sources must remain present"
        );
        assert!(!paths.contains("outside/never.rs"));
        previous = paths;
        assert!(
            displayed["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["pendingSource"]["path"] == "src"
                    && node["pendingSource"]["kind"] == "directory")
        );
        let baseline = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(
            baseline["graph"]["snapshotId"], displayed["snapshotId"],
            "ready repairs the current delta baseline without restarting analysis"
        );
        assert_eq!(baseline["analysisProgress"]["completed"], completed);
        assert_eq!(baseline["demandScope"]["completed"], completed);
        assert_eq!(
            graph_records(&baseline["graph"], "nodes"),
            graph_records(&displayed, "nodes"),
            "delta nodes must equal the authoritative baseline"
        );
        assert_eq!(
            graph_records(&baseline["graph"], "edges"),
            graph_records(&displayed, "edges"),
            "delta edges must equal the authoritative baseline"
        );
    }
    let done = finished.expect("all directory targets must complete within one tick per source");
    assert_eq!(done["analysisTask"]["status"], "completed");
    assert_eq!(done["analysisTask"]["result"]["completed"], 35);
    assert_eq!(done["analysisTask"]["result"]["total"], 35);
    assert_eq!(
        done["analysisArchive"]["usage"]["maxFiles"],
        done["analysisUsage"]["values"]["maxFiles"]
    );
    assert_eq!(done["graph"]["coverage"]["filesAnalyzed"], 35);
    assert_eq!(done["analysisArchive"]["usage"]["maxFiles"], 37);
    assert_eq!(done["graph"]["coverage"]["filesDiscovered"], 39);
    assert_eq!(done["analysisTask"]["result"]["unread"], 0);
    assert_eq!(done["analysisMode"], "scope");
    assert!(done["analysisProgress"].is_null());
    assert!(previous.is_subset(&file_paths(&done["graph"])));
    assert_eq!(file_paths(&done["graph"]).len(), 35);
    assert!(!host.timers().contains_key(&id));
}

#[test]
fn directory_budget_rejects_new_batch_without_evicting_committed_prefix() {
    let (host, mut plugin) = fixture(47);
    for index in 0..47 {
        let text = (0..5)
            .map(|function| format!("pub fn step_{index}_{function}() {{}}\n"))
            .collect::<String>();
        host.add_file(&format!("src/item_{index:03}.rs"), &text);
    }
    let initial = success(&mut plugin, &host, "ready", json!({}));
    let mut config = initial["workspace"]["config"].clone();
    config["analysis"]["maxNodes"] = json!(200);
    let configured = success(
        &mut plugin,
        &host,
        "save-config",
        json!({
            "config":config,"expectedRevision":initial["workspace"]["revision"]
        }),
    );
    let ack = start_directory(&mut plugin, &host, &configured, "src");
    let id = timer(&ack);
    let mut displayed = configured["graph"].clone();
    let mut completed = 0;
    let mut archive = Value::Null;
    let done = loop {
        let checkpoint = cached_text(&host, PROGRESS);
        let messages = tick(&mut plugin, &host, &id);
        let update = &messages[0];
        if update["type"] == "state" {
            break update["data"].clone();
        }
        if let Some(delta) = update["data"].get("graphDelta") {
            apply_delta(&mut displayed, delta);
        } else {
            assert_eq!(update["data"]["analysisProgress"]["completed"], completed);
            assert_eq!(update["data"]["analysisArchive"], archive);
            assert_eq!(cached_text(&host, PROGRESS), checkpoint);
        }
        archive = update["data"]["analysisArchive"].clone();
        completed = update["data"]["analysisProgress"]["completed"]
            .as_u64()
            .unwrap();
        assert!(completed < 48);
    };
    assert!(
        (16..48).contains(&completed),
        "fixture must accept a real prefix before the aggregate limit"
    );
    assert_eq!(done["analysisTask"]["status"], "cancelled");
    assert_eq!(done["analysisTask"]["reason"], "budget-limit");
    assert_eq!(done["analysisTask"]["result"]["completed"], completed);
    assert!(
        done["analysisTask"]["result"]["attempted"]
            .as_u64()
            .unwrap()
            > completed
    );
    assert_eq!(done["analysisTask"]["result"]["total"], 48);
    assert_eq!(
        done["graph"]["snapshotId"], displayed["snapshotId"],
        "rejected batch must not change the accepted source snapshot"
    );
    assert_eq!(file_paths(&done["graph"]), file_paths(&displayed));
    assert_eq!(
        graph_records(&done["graph"], "nodes"),
        graph_records(&displayed, "nodes")
    );
    assert_eq!(
        graph_records(&done["graph"], "edges"),
        graph_records(&displayed, "edges")
    );
    assert_eq!(done["analysisMode"], "scope");
    assert_eq!(done["analysisUsage"]["snapshotId"], displayed["snapshotId"]);
    assert!(
        done["analysisUsage"]["values"]["maxNodes"]
            .as_u64()
            .unwrap()
            <= 200
    );
    assert!(
        !done["analysisTask"]["result"]["budgetExceeded"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!host.timers().contains_key(&id));
    let before = host.view_messages().len();
    plugin.handle_events(&[Event::Timer(id)], &host.invocation());
    assert_eq!(
        host.view_messages().len(),
        before,
        "old queued timer cannot read the rejected remainder"
    );
}

#[test]
fn directory_cancel_and_range_replacement_keep_prefix_and_retire_old_timers() {
    let (host, mut plugin) = fixture(34);
    host.add_dir("other");
    host.add_dir("other/src");
    host.add_file("other/src/lib.rs", "pub fn other() {}\n");
    let initial = success(&mut plugin, &host, "ready", json!({}));
    let first = start_directory(&mut plugin, &host, &initial, "src");
    let old_timer = timer(&first);
    let update = tick(&mut plugin, &host, &old_timer);
    let mut displayed = initial["graph"].clone();
    apply_delta(&mut displayed, &update[0]["data"]["graphDelta"]);
    let prefix = success(&mut plugin, &host, "ready", json!({}));
    let second = start_directory(&mut plugin, &host, &prefix, "other");
    assert_ne!(second["analysisTask"]["id"], first["analysisTask"]["id"]);
    assert!(!host.timers().contains_key(&old_timer));
    let before = host.view_messages().len();
    plugin.handle_events(&[Event::Timer(old_timer)], &host.invocation());
    assert_eq!(host.view_messages().len(), before);
    let (stale, _) = call(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":first["analysisTask"]["id"]}),
    );
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["error"]["code"], "STALE_ANALYSIS_TASK");
    let cancelled = success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":second["analysisTask"]["id"]}),
    );
    assert_eq!(cancelled["analysisTask"]["status"], "cancelled");
    assert_eq!(cancelled["analysisMode"], "scope");
    let final_state = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(final_state["graph"]["snapshotId"], displayed["snapshotId"]);
    assert_eq!(file_paths(&final_state["graph"]), file_paths(&displayed));
}

#[test]
fn native_directory_command_starts_one_background_task_and_keeps_directory_focus() {
    let (host, mut plugin) = fixture(20);
    host.add_dir("src");
    let initial = success(&mut plugin, &host, "ready", json!({}));
    let pending = directory_id(&initial, "src");
    host.select_paths(&[&format!("{ROOT}/src")]);
    let tasks = host.tasks().len();
    plugin
        .run_command("analyze-current", &host.invocation(), None)
        .unwrap();
    assert_eq!(
        host.tasks().len(),
        tasks,
        "native directory command must acknowledge before reading sources"
    );
    let started = success(&mut plugin, &host, "ready", json!({}));
    assert_eq!(started["analysisTask"]["status"], "running");
    assert_eq!(started["analysisTask"]["mode"], "scope");
    assert_eq!(started["pendingFileFocus"]["nodeId"], pending);
    let id = timer(&started);
    let mut batch_limit = started["analysisProgress"]["batchSize"].as_u64().unwrap();
    assert!(batch_limit > 0);
    let mut completed = 0u64;
    let mut finished = None;
    for _ in 0..21 {
        let updates = tick(&mut plugin, &host, &id);
        assert_eq!(updates.len(), 1);
        let update = &updates[0];
        if update["type"] == "state" {
            let next = update["data"]["analysisTask"]["result"]["completed"]
                .as_u64()
                .unwrap();
            assert!(next > completed && next - completed <= batch_limit);
            finished = Some(update["data"].clone());
            break;
        }
        assert_eq!(update["type"], "analysis-progress");
        let next = update["data"]["analysisProgress"]["completed"]
            .as_u64()
            .unwrap();
        assert!(next > completed && next - completed <= batch_limit && next < 21);
        completed = next;
        assert_eq!(update["data"]["analysisProgress"]["total"], 21);
        batch_limit = update["data"]["analysisProgress"]["batchSize"]
            .as_u64()
            .unwrap();
        assert!(batch_limit > 0);
        let current = success(&mut plugin, &host, "ready", json!({}));
        assert_eq!(current["analysisProgress"]["completed"], completed);
        assert_eq!(current["pendingFileFocus"]["nodeId"], pending);
    }
    let finished = finished.expect("native directory task must finish within one tick per source");
    assert_eq!(finished["analysisTask"]["status"], "completed");
    assert_eq!(finished["analysisTask"]["result"]["completed"], 21);
    assert_eq!(finished["pendingFileFocus"]["nodeId"], pending);
    assert!(!host.timers().contains_key(&id));
}

#[test]
fn directory_source_change_fails_the_task_but_preserves_committed_graph_and_usage() {
    let (host, mut plugin) = fixture(34);
    let initial = success(&mut plugin, &host, "ready", json!({}));
    let ack = start_directory(&mut plugin, &host, &initial, "src");
    let id = timer(&ack);
    let batch_limit = ack["analysisProgress"]["batchSize"].as_u64().unwrap();
    let first = tick(&mut plugin, &host, &id);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["type"], "analysis-progress");
    let completed = first[0]["data"]["analysisProgress"]["completed"]
        .as_u64()
        .unwrap();
    assert!(completed > 0 && completed <= batch_limit && completed < 35);
    let mut displayed = initial["graph"].clone();
    apply_delta(&mut displayed, &first[0]["data"]["graphDelta"]);
    let old_usage = first[0]["data"]["analysisUsage"].clone();
    host.add_file("src/item_000.rs", "pub fn changed_source() {}\n");
    let before = host.view_messages().len();
    plugin.handle_events(
        &[Event::FileSaved(format!("{ROOT}/src/item_000.rs"))],
        &host.invocation(),
    );
    let states = messages_since(&host, before);
    assert_eq!(
        states
            .iter()
            .filter(|message| message["type"] == "state")
            .count(),
        1,
        "source changes publish the terminal prefix only once"
    );
    let stopped = states
        .iter()
        .rev()
        .find(|message| message["type"] == "state")
        .unwrap();
    let data = &stopped["data"];
    assert_eq!(data["analysisTask"]["status"], "failed");
    assert_eq!(data["analysisTask"]["result"]["completed"], completed);
    assert_eq!(data["analysisMode"], "scope");
    assert_eq!(data["analysisUsage"], old_usage);
    assert_eq!(data["graph"]["snapshotId"], displayed["snapshotId"]);
    assert_eq!(
        graph_records(&data["graph"], "nodes"),
        graph_records(&displayed, "nodes")
    );
    assert_eq!(
        graph_records(&data["graph"], "edges"),
        graph_records(&displayed, "edges")
    );
    assert!(!host.timers().contains_key(&id));
}

#[test]
fn analyze_current_reads_one_level_only_and_merges_across_clicks_and_reloads() {
    let (host, mut plugin) = fixture(3);
    host.add_dir("src/nested");
    host.add_file("src/nested/deep.rs", "pub fn deep() {}\n");
    host.add_dir("src/nested/more");
    host.add_file("src/nested/more/skip.rs", "pub fn skip() {}\n");
    let catalog = success(&mut plugin, &host, "ready", json!({}));
    let find = |state: &Value, path: &str| -> String {
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| {
                n["pendingSource"]["path"] == path && n["pendingSource"]["kind"] == "directory"
            })
            .unwrap_or_else(|| panic!("missing directory {path}"))["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let root_id = find(&catalog, "");
    let src_id = find(&catalog, "src");
    let nested_id = find(&catalog, "src/nested");

    // 根本层没有 Rust 源文件时无需误报失败、更无需递归 src。
    let root = success(
        &mut plugin,
        &host,
        "analyze-current",
        json!({"nodeId":root_id}),
    );
    assert!(
        root["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == root_id)
            .unwrap()["summary"]
            .as_str()
            .unwrap()
            .starts_with("当前层已解析")
    );
    assert!(root["analysisTask"].is_null());
    assert_eq!(root["graph"]["coverage"]["filesAnalyzed"], 0);

    let src = success(
        &mut plugin,
        &host,
        "analyze-current",
        json!({"nodeId":src_id}),
    );
    assert_eq!(src["analysisTask"]["status"], "running");
    assert_eq!(src["analysisTask"]["scope"]["kind"], "layer");
    let mut done = Value::Null;
    for _ in 0..12 {
        let messages = tick(&mut plugin, &host, &timer(&src));
        if let Some(final_state) = messages.iter().find(|m| m["type"] == "state") {
            done = final_state["data"].clone();
            break;
        }
    }
    assert_eq!(done["analysisTask"]["status"], "completed", "{done}");
    let nodes = done["graph"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|n| n["source"]["path"] == "src/lib.rs"));
    assert!(
        nodes
            .iter()
            .any(|n| n["source"]["path"] == "src/item_000.rs")
    );
    assert!(
        !nodes
            .iter()
            .any(|n| n["source"]["path"] == "src/nested/deep.rs")
    );
    assert!(
        !nodes
            .iter()
            .any(|n| n["source"]["path"] == "src/nested/more/skip.rs")
    );
    assert!(
        nodes.iter().find(|n| n["id"] == src_id).unwrap()["summary"]
            .as_str()
            .unwrap()
            .starts_with("当前层已解析")
    );
    assert_eq!(
        nodes.iter().find(|n| n["id"] == src_id).unwrap()["pendingSource"],
        Value::Null
    );
    assert!(
        nodes
            .iter()
            .any(|n| n["id"] == nested_id && n["pendingSource"]["kind"] == "directory")
    );

    // 明确解析子目录，第二个图应保留已解析的 lib.rs 与 item_xxx，而非覆盖前一层。
    let nested = success(
        &mut plugin,
        &host,
        "analyze-current",
        json!({"nodeId":nested_id}),
    );
    assert_eq!(nested["analysisTask"]["status"], "running");
    let next = tick(&mut plugin, &host, &timer(&nested));
    let state = next.iter().find(|m| m["type"] == "state").unwrap()["data"].clone();
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["source"]["path"] == "src/lib.rs")
    );
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["source"]["path"] == "src/nested/deep.rs")
    );
    assert!(
        !state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["source"]["path"] == "src/nested/more/skip.rs")
    );

    // 崩溃/关闭插件后 ready 不自动读源码；下一次用户解析才从 .atlas 缓存验证并合并。
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let recovered = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(recovered["graph"]["coverage"]["filesAnalyzed"], 0);
    let deep_id = find(&recovered, "src/nested/more");
    let deep = success(
        &mut restarted,
        &host,
        "analyze-current",
        json!({"nodeId":deep_id}),
    );
    let final_update = tick(&mut restarted, &host, &timer(&deep));
    let merged = &final_update.iter().find(|m| m["type"] == "state").unwrap()["data"];
    let merged_nodes = merged["graph"]["nodes"].as_array().unwrap();
    for path in [
        "src/lib.rs",
        "src/nested/deep.rs",
        "src/nested/more/skip.rs",
    ] {
        assert!(
            merged_nodes.iter().any(|n| n["source"]["path"] == path),
            "lost {path}"
        );
    }
    let actual = merged_nodes
        .iter()
        .filter(|n| n["kind"] == "file" && n["source"].is_object())
        .filter_map(|n| n["source"]["path"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        actual.len(),
        6,
        "should have 3+1+1 direct Rust files without duplicates"
    );
}

#[test]
fn full_scan_explicit_resume_uses_saved_cursor_after_stop_and_plugin_restart() {
    let (host, mut plugin) = fixture(64);
    let catalog = success(&mut plugin, &host, "ready", json!({}));
    let started = success(&mut plugin, &host, "analyze-project", json!({}));
    let old_timer = timer(&started);
    let mut committed = 0u64;
    let mut batch_limit = started["analysisProgress"]["batchSize"].as_u64().unwrap();
    for _ in 0..2 {
        let update = tick(&mut plugin, &host, &old_timer);
        assert_eq!(update[0]["type"], "analysis-progress");
        let next = update[0]["data"]["analysisProgress"]["completed"]
            .as_u64()
            .unwrap();
        assert!(next > committed && next - committed <= batch_limit && next < 65);
        committed = next;
        batch_limit = update[0]["data"]["analysisProgress"]["batchSize"]
            .as_u64()
            .unwrap();
    }
    let checkpoint = cached_text(&host, PROGRESS);
    let stored: Value = serde_json::from_str(&checkpoint).unwrap();
    assert_eq!(stored["cursor"], committed);
    let cancelled = success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":started["analysisTask"]["id"]}),
    );
    assert_eq!(cancelled["analysisTask"]["status"], "cancelled");
    assert_eq!(cancelled["analysisResume"]["completed"], committed);
    assert_eq!(cached_text(&host, PROGRESS), checkpoint);

    let mut resumed_plugin = Main::default();
    resumed_plugin
        .activate(&host.context("treedeep.atlas"))
        .unwrap();
    let ready = success(&mut resumed_plugin, &host, "ready", json!({}));
    assert_eq!(ready["graph"]["snapshotId"], catalog["graph"]["snapshotId"]);
    assert_eq!(
        ready["graph"]["coverage"]["filesAnalyzed"], 0,
        "cold ready must not deserialize stage graph"
    );
    assert_eq!(ready["analysisTask"]["status"], "cancelled");
    assert_eq!(ready["analysisResume"]["completed"], committed);
    assert_eq!(ready["analysisResume"]["total"], 65);
    let resumed = success(&mut resumed_plugin, &host, "analysis-resume", json!({}));
    assert_eq!(resumed["analysisTask"]["status"], "running");
    assert_ne!(resumed["analysisTask"]["id"], started["analysisTask"]["id"]);
    assert_eq!(resumed["analysisProgress"]["completed"], committed);
    assert_eq!(resumed["analysisProgress"]["total"], 65);
    // 过期的旧定时器不继续旧任务，不移动新的游标。
    let before = host.view_messages().len();
    resumed_plugin.handle_events(&[Event::Timer(old_timer)], &host.invocation());
    assert_eq!(host.view_messages().len(), before);
    let mut completed = Value::Null;
    for _ in 0..10 {
        let messages = tick(&mut resumed_plugin, &host, &timer(&resumed));
        if messages[0]["type"] == "state" {
            completed = messages[0]["data"].clone();
            break;
        }
        assert!(
            messages[0]["data"]["analysisProgress"]["completed"]
                .as_u64()
                .unwrap()
                >= committed,
            "paged input validation leaves the committed cursor unchanged"
        );
    }
    assert_eq!(completed["analysisTask"]["status"], "completed");
    assert_eq!(completed["analysisArchive"]["completed"], 65);
    assert_eq!(completed["analysisArchive"]["retainedFiles"], 65);
    assert_eq!(cached_text(&host, PROGRESS), "null");
    let restored = read_archived_file(&mut resumed_plugin, &host, "src/item_000.rs");
    assert_eq!(restored["analysisArchive"]["loadedForReading"], true);
    assert!(
        restored["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "step_000")
    );
}

#[test]
fn older_analysis_rules_require_a_new_run_without_deleting_saved_records() {
    use openidea_plugin_treedeep_atlas::model::AnalysisConfig;

    let (host, mut plugin) = fixture(64);
    let initial = success(&mut plugin, &host, "ready", json!({}));
    let started = success(&mut plugin, &host, "analyze-project", json!({}));
    let first = tick(&mut plugin, &host, &timer(&started));
    let committed = first[0]["data"]["analysisTask"]["result"]["completed"]
        .as_u64()
        .unwrap();
    assert!(
        committed > 0 && committed < 65,
        "fixture must retain a resumable prefix"
    );
    success(
        &mut plugin,
        &host,
        "analysis-cancel",
        json!({"taskId":started["analysisTask"]["id"]}),
    );
    let project = host.invocation().project().unwrap();
    let config: AnalysisConfig =
        serde_json::from_value(initial["workspace"]["config"]["analysis"].clone()).unwrap();
    let legacy = stable_id(
        "atlas-analysis-config",
        &format!(
            "multilanguage-inputs-v1\0{}",
            serde_json::to_string(&config).unwrap()
        ),
    );
    let mut progress: Value = serde_json::from_str(&cached_text(&host, PROGRESS)).unwrap();
    assert_eq!(progress["cursor"], committed);
    progress["configHash"] = json!(legacy);
    let old_run = progress["archive"]["runId"].as_str().unwrap().to_owned();
    let legacy_progress = progress.to_string();
    project.write_file(PROGRESS, &legacy_progress).unwrap();
    let pointer_path = ".atlas/cache/archive-current.json";
    let mut pointer: Value = serde_json::from_str(&cached_text(&host, pointer_path)).unwrap();
    pointer["configHash"] = json!(legacy);
    let legacy_pointer = pointer.to_string();
    project.write_file(pointer_path, &legacy_pointer).unwrap();
    let files = MockFiles(&host);
    let store = AtlasStore::new(&files, ROOT);
    let old_summary = serde_json::to_value(store.archive_summary(&old_run).unwrap()).unwrap();
    let old_workspace = serde_json::to_value(store.load().unwrap()).unwrap();
    plugin.deactivate();

    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let ready = success(&mut restarted, &host, "ready", json!({}));
    assert!(ready["analysisResume"].is_null());
    assert!(ready["analysisArchive"].is_null());
    assert_eq!(ready["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(ready["warnings"].to_string().contains("分析规则已升级"));
    assert!(!host.timers().contains_key(&timer(&started)));
    let (blocked, _) = call(&mut restarted, &host, "analysis-resume", json!({}));
    assert_eq!(blocked["ok"], false);
    assert!(blocked.to_string().contains("分析规则已升级"));
    assert_eq!(cached_text(&host, PROGRESS), legacy_progress);
    assert_eq!(cached_text(&host, pointer_path), legacy_pointer);
    assert_eq!(
        serde_json::to_value(store.load().unwrap()).unwrap(),
        old_workspace
    );

    let fresh = success(&mut restarted, &host, "analyze-project", json!({}));
    assert_ne!(fresh["analysisTask"]["id"], started["analysisTask"]["id"]);
    let complete = drain_archive_task(&mut restarted, &host, &fresh);
    assert_eq!(complete["analysisTask"]["status"], "completed");
    assert_eq!(complete["analysisArchive"]["completed"], 65);
    assert_ne!(complete["analysisArchive"]["runId"], json!(old_run));
    assert_eq!(
        serde_json::to_value(store.archive_summary(&old_run).unwrap()).unwrap(),
        old_summary,
        "the incompatible historical archive must remain untouched"
    );
}

#[test]
fn status_heartbeat_detects_old_wasm_instance_without_restarting_the_scan() {
    let (host, mut plugin) = fixture(22);
    let ready = success(&mut plugin, &host, "ready", json!({}));
    let started = success(&mut plugin, &host, "analyze-project", json!({}));
    let first = tick(&mut plugin, &host, &timer(&started));
    let committed = first[0]["data"]["analysisTask"]["result"]["completed"]
        .as_u64()
        .unwrap();
    assert!(committed > 0 && committed < 23);
    let progress = cached_text(&host, PROGRESS);
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let heartbeat = success(&mut restarted, &host, "analysis-status", json!({}));
    assert_eq!(
        heartbeat["analysisTask"]["id"],
        started["analysisTask"]["id"]
    );
    assert_eq!(heartbeat["analysisTask"]["status"], "cancelled");
    assert_eq!(heartbeat["analysisResume"]["completed"], committed);
    assert_eq!(heartbeat["analysisResume"]["total"], 23);
    assert!(heartbeat["analysisProgress"].is_null());
    assert!(
        heartbeat.get("workspace").is_none() && heartbeat.get("graph").is_none(),
        "status heartbeat must not transfer a full project graph"
    );
    assert_eq!(
        cached_text(&host, PROGRESS),
        progress,
        "no new source was read"
    );
    let after = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(after["graph"]["snapshotId"], ready["graph"]["snapshotId"]);
    assert_eq!(after["analysisResume"]["completed"], committed);
}

fn drain_archive_task(plugin: &mut Main, host: &MockHost, started: &Value) -> Value {
    let id = timer(started);
    for _ in 0..128 {
        let messages = tick(plugin, host, &id);
        if let Some(done) = messages.iter().find(|message| message["type"] == "state") {
            return done["data"].clone();
        }
        if !host.timers().contains_key(&id) {
            return success(plugin, host, "ready", json!({}));
        }
    }
    panic!("archive task did not terminate");
}

fn read_archived_file(plugin: &mut Main, host: &MockHost, path: &str) -> Value {
    let state = success(plugin, host, "ready", json!({}));
    let node = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["kind"] == "file"
                && (node["pendingSource"]["path"] == path || node["source"]["path"] == path)
        })
        .expect("listed archive file");
    success(
        plugin,
        host,
        "analyze-current",
        json!({"nodeId":node["id"]}),
    )
}

#[test]
fn archive_final_pointer_write_failure_keeps_completed_run_readable_after_restart() {
    for directory in [false, true] {
        let (host, mut plugin) = fixture(2);
        let initial = success(&mut plugin, &host, "ready", json!({}));
        // The SDK mock refuses to overwrite an open editor buffer. Other project writes
        // still succeed, so this injects a failure after the archive manifest commits.
        host.add_file(".atlas/cache/archive-current.json", "");
        host.open_editor(".atlas/cache/archive-current.json", "json", "", &[]);
        let started = if directory {
            start_directory(&mut plugin, &host, &initial, "src")
        } else {
            success(&mut plugin, &host, "analyze-project", json!({}))
        };
        let done = drain_archive_task(&mut plugin, &host, &started);
        assert_eq!(done["analysisTask"]["status"], "completed", "{done}");
        assert_eq!(done["analysisArchive"]["completed"], 3);
        let saved: Value = serde_json::from_str(&cached_text(&host, PROGRESS)).unwrap();
        assert_eq!(saved["archive"]["runId"], started["analysisTask"]["id"]);
        assert!(saved["archive"]["generation"].as_u64().unwrap() > 0);
        assert!(
            done["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|warning| warning.as_str().unwrap().contains("索引"))
        );

        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let loaded = read_archived_file(&mut restarted, &host, "src/item_000.rs");
        assert_eq!(
            loaded["analysisArchive"]["runId"],
            started["analysisTask"]["id"]
        );
        assert_eq!(loaded["analysisArchive"]["loadedForReading"], true);
        assert_eq!(loaded["demandScope"]["cacheHit"], true);
        assert!(
            loaded["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["name"] == "step_000")
        );
    }
}

#[test]
fn archive_manifest_ahead_of_generation_zero_checkpoint_is_resumed_without_replaying_commit() {
    let (host, mut plugin) = fixture(19);
    success(&mut plugin, &host, "ready", json!({}));
    let started = success(&mut plugin, &host, "analyze-project", json!({}));
    let initial_checkpoint = cached_text(&host, PROGRESS);
    host.open_editor(PROGRESS, "json", &initial_checkpoint, &[]);
    let first = tick(&mut plugin, &host, &timer(&started));
    let committed = first[0]["data"]["analysisArchive"]["completed"]
        .as_u64()
        .unwrap();
    assert!(committed > 0 && committed < 20);
    assert_eq!(json!(committed), started["analysisProgress"]["batchSize"]);
    assert_eq!(cached_text(&host, PROGRESS), initial_checkpoint);
    let committed_generation = first[0]["data"]["analysisArchive"]["generation"].clone();
    // Restore disk readability while retaining the old valid checkpoint as if a process
    // stopped after archive commit and before its small progress record was synchronized.
    host.open_editor("src/item_018.rs", "rust", "pub fn step_018() {}\n", &[]);
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let ready = success(&mut restarted, &host, "ready", json!({}));
    assert_eq!(ready["analysisResume"]["completed"], committed);
    let resumed = success(&mut restarted, &host, "analysis-resume", json!({}));
    assert_eq!(resumed["analysisProgress"]["completed"], committed);
    assert_eq!(
        resumed["analysisArchive"]["generation"],
        committed_generation
    );
    let mut previous_completed = committed;
    let mut previous_generation = committed_generation.as_u64().unwrap();
    let mut done = Value::Null;
    for _ in 0..128 {
        let messages = tick(&mut restarted, &host, &timer(&resumed));
        assert_eq!(messages.len(), 1);
        let data = &messages[0]["data"];
        let next_completed = data["analysisTask"]["result"]["completed"]
            .as_u64()
            .unwrap();
        let generation = data["analysisArchive"]["generation"].as_u64().unwrap();
        assert!(next_completed >= previous_completed);
        assert_eq!(
            generation,
            previous_generation + u64::from(next_completed > previous_completed),
            "validation cannot replay an already committed batch or publish a duplicate generation"
        );
        previous_completed = next_completed;
        previous_generation = generation;
        if data["analysisTask"]["status"] == "completed" {
            done = data.clone();
            break;
        }
        assert_eq!(data["analysisTask"]["status"], "running");
    }
    assert_eq!(done["analysisTask"]["status"], "completed");
    assert_eq!(done["analysisArchive"]["completed"], 20);
    assert_eq!(done["analysisArchive"]["retainedFiles"], 20);
    assert_eq!(done["analysisArchive"]["generation"], previous_generation);
}

#[test]
fn archive_full_parse_error_is_recorded_and_later_targets_are_still_committed() {
    let (host, mut plugin) = fixture(19);
    host.add_file("src/item_005.rs", "pub fn unfinished( {");
    success(&mut plugin, &host, "ready", json!({}));
    let started = success(&mut plugin, &host, "analyze-project", json!({}));
    let done = drain_archive_task(&mut plugin, &host, &started);
    assert_eq!(done["analysisTask"]["status"], "completed", "{done}");
    assert_eq!(done["analysisArchive"]["completed"], 20);
    assert_eq!(done["analysisArchive"]["hasErrors"], true);
    assert!(done["analysisArchive"]["errorCount"].as_u64().unwrap() > 0);
    // A failed parser may still retain the real file anchor; it is not a successful symbol analysis.
    assert!(
        done["analysisArchive"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error.as_str().unwrap().contains("src/item_005.rs"))
    );
    let loaded = read_archived_file(&mut plugin, &host, "src/item_018.rs");
    assert_eq!(loaded["analysisArchive"]["loadedForReading"], true);
    assert!(
        loaded["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "step_018")
    );
}

#[test]
fn archive_read_recomputes_changed_source_instead_of_reusing_old_symbols() {
    let (host, mut plugin) = fixture(2);
    success(&mut plugin, &host, "ready", json!({}));
    let started = success(&mut plugin, &host, "analyze-project", json!({}));
    drain_archive_task(&mut plugin, &host, &started);
    host.add_file("src/item_000.rs", "pub fn replacement_symbol() {}\n");
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let loaded = read_archived_file(&mut restarted, &host, "src/item_000.rs");
    assert!(loaded["analysisArchive"].is_null());
    assert_eq!(loaded["demandScope"]["cacheHit"], false);
    assert!(
        loaded["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "replacement_symbol")
    );
    assert!(
        !loaded["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "step_000")
    );
}

fn dense_archive_fixture() -> (MockHost, Main) {
    let (host, plugin) = fixture(4);
    for file in 0..4 {
        let text = (0..DENSE_ARCHIVE_FUNCTIONS)
            .map(|function| {
                let body = if function + 1 < DENSE_ARCHIVE_FUNCTIONS {
                    format!("step_{file}_{}();", function + 1)
                } else {
                    String::new()
                };
                format!("pub fn step_{file}_{function}() {{ {body} }}\n")
            })
            .collect::<String>();
        host.add_file(&format!("src/item_{file:03}.rs"), &text);
    }
    (host, plugin)
}

#[test]
fn archive_dense_batches_shrink_and_exceed_the_resident_edge_window_without_stopping() {
    for directory in [false, true] {
        let (host, mut plugin) = dense_archive_fixture();
        let initial = success(&mut plugin, &host, "ready", json!({}));
        let started = if directory {
            start_directory(&mut plugin, &host, &initial, "src")
        } else {
            success(&mut plugin, &host, "analyze-project", json!({}))
        };
        let first = tick(&mut plugin, &host, &timer(&started));
        assert_eq!(first.len(), 1);
        let rejected = &first[0]["data"];
        assert_eq!(rejected["analysisProgress"]["completed"], 0);
        assert!(rejected["analysisArchive"].is_null());
        let mut batch_size = rejected["analysisProgress"]["batchSize"].as_u64().unwrap();
        assert!(batch_size < started["analysisProgress"]["batchSize"].as_u64().unwrap());
        let mut completed = 0;
        let mut generation = 0;
        let mut done = None;
        for _ in 0..32 {
            let messages = tick(&mut plugin, &host, &timer(&started));
            assert_eq!(messages.len(), 1);
            let data = &messages[0]["data"];
            let next_completed = data["analysisTask"]["result"]["completed"]
                .as_u64()
                .unwrap();
            let next_generation = data["analysisArchive"]["generation"].as_u64().unwrap_or(0);
            assert!(next_completed >= completed && next_completed - completed <= batch_size);
            assert_eq!(
                next_generation - generation,
                u64::from(next_completed > completed),
                "a rejected candidate must not create an archive generation"
            );
            if !data["analysisProgress"].is_null() {
                let next_size = data["analysisProgress"]["batchSize"].as_u64().unwrap();
                assert!(
                    next_size <= batch_size,
                    "later batches must remember the reduced limit"
                );
                if next_completed > completed {
                    assert_eq!(next_size, next_completed - completed);
                }
                batch_size = next_size;
            }
            completed = next_completed;
            generation = next_generation;
            if data["analysisTask"]["status"] == "completed" {
                done = Some(data.clone());
                break;
            }
        }
        let done = done.expect("reduced batches must complete across separate ticks");
        assert_eq!(
            done["analysisTask"]["status"], "completed",
            "{}",
            done["warnings"]
        );
        assert_eq!(done["analysisArchive"]["completed"], 5);
        assert!(
            done["analysisArchive"]["usage"]["maxEdgeBytes"]
                .as_u64()
                .unwrap()
                > 4 * 1024 * 1024
        );
        let resident_edge_bytes = done["graph"]["edges"].to_string().len();
        assert!(resident_edge_bytes <= 4 * 1024 * 1024);
        assert!(
            done["analysisArchive"]["usage"]["maxEdgeBytes"]
                .as_u64()
                .unwrap()
                > resident_edge_bytes as u64,
            "the bounded preview can retain edge counts by compacting repeated anchors"
        );
        assert!(done["graph"].to_string().len() <= 12 * 1024 * 1024);
        let coverage = &done["graph"]["coverage"];
        assert!(coverage["budgetExceeded"].as_array().unwrap().is_empty());
        let limitations = coverage["limitations"].as_array().unwrap();
        assert!(
            limitations
                .iter()
                .any(|line| { line.as_str().unwrap().starts_with("archive-working-set:") })
        );
        assert!(
            limitations.iter().all(|line| {
                ![
                    "node-limit:",
                    "edge-limit:",
                    "graph-byte-limit:",
                    "graph-json-limit:",
                ]
                .iter()
                .any(|prefix| line.as_str().unwrap().starts_with(prefix))
            }),
            "completed archive previews must not retain historical display-budget failures: {limitations:?}"
        );
        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let loaded = read_archived_file(&mut restarted, &host, "src/item_000.rs");
        assert_eq!(loaded["analysisArchive"]["loadedForReading"], true);
        for name in [
            "step_0_0".to_owned(),
            format!("step_0_{}", DENSE_ARCHIVE_FUNCTIONS - 1),
        ] {
            assert!(
                loaded["graph"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|node| node["name"] == name)
            );
        }
        assert!(
            loaded["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["kind"] == "calls")
        );
    }
}

#[test]
fn archive_dense_retry_keeps_the_committed_prefix_and_can_be_interrupted() {
    for directory in [false, true] {
        for source_change in [false, true] {
            let (host, mut plugin) = dense_archive_fixture();
            let initial = success(&mut plugin, &host, "ready", json!({}));
            let started = if directory {
                start_directory(&mut plugin, &host, &initial, "src")
            } else {
                success(&mut plugin, &host, "analyze-project", json!({}))
            };
            let checkpoint = cached_text(&host, PROGRESS);
            let id = timer(&started);
            let first = tick(&mut plugin, &host, &id);
            assert_eq!(first.len(), 1);
            assert_eq!(first[0]["type"], "analysis-progress");
            let retry = &first[0]["data"];
            assert_eq!(retry["analysisProgress"]["completed"], 0);
            assert_eq!(retry["analysisProgress"]["total"], 5);
            assert_eq!(retry["analysisProgress"]["attempted"], 5);
            assert!(retry["analysisArchive"].is_null());
            assert!(retry.get("graph").is_none() && retry.get("graphDelta").is_none());
            assert_eq!(cached_text(&host, PROGRESS), checkpoint);
            assert!(
                AtlasStore::new(&MockFiles(&host), ROOT)
                    .archive_summary(started["analysisTask"]["id"].as_str().unwrap())
                    .unwrap()
                    .is_none(),
                "rejected work must not publish an archive head"
            );
            let pending = success(&mut plugin, &host, "ready", json!({}));
            for field in ["completed", "attempted", "total", "batchSize"] {
                assert_eq!(
                    pending["analysisProgress"][field], retry["analysisProgress"][field],
                    "ready and retry acknowledgement must agree on {field}"
                );
            }
            assert_eq!(
                pending["analysisTask"]["result"]["unread"],
                retry["analysisTask"]["result"]["unread"]
            );
            assert_eq!(
                pending["graph"]["snapshotId"],
                initial["graph"]["snapshotId"]
            );
            if source_change {
                host.add_file("src/item_000.rs", "pub fn changed_during_retry() {}\n");
                plugin.handle_events(
                    &[Event::FileSaved(format!("{ROOT}/src/item_000.rs"))],
                    &host.invocation(),
                );
            } else {
                success(
                    &mut plugin,
                    &host,
                    "analysis-cancel",
                    json!({"taskId":started["analysisTask"]["id"]}),
                );
            }
            assert!(!host.timers().contains_key(&id));
            let before = host.view_messages().len();
            plugin.handle_events(&[Event::Timer(id)], &host.invocation());
            assert_eq!(
                host.view_messages().len(),
                before,
                "a stale retry timer must stay retired"
            );
            let stopped = success(&mut plugin, &host, "ready", json!({}));
            assert_eq!(
                stopped["analysisTask"]["status"],
                if source_change { "failed" } else { "cancelled" }
            );
            assert_eq!(stopped["analysisTask"]["result"]["completed"], 0);
            assert_eq!(stopped["analysisTask"]["result"]["retainedFiles"], 0);
            assert!(stopped["analysisArchive"].is_null());
            assert_eq!(
                stopped["graph"]["snapshotId"],
                initial["graph"]["snapshotId"]
            );
            assert!(stopped["analysisProgress"].is_null());
        }
    }
}
