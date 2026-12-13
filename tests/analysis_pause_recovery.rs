//! 恢复已提交断点时保留匹配任务的真实终态证据，不把未提交尝试计为完成。
use openidea_plugin::{
    Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, model::stable_id};
use serde_json::{Value, json};

const ROOT: &str = "/pause-recovery";
const TASK: &str = ".atlas/cache/analysis-task.json";
const PROGRESS: &str = ".atlas/cache/analysis-progress.json";

fn request(plugin: &mut Main, host: &MockHost, op: &str, mut payload: Value, id: usize) -> Value {
    if op != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
    }
    let request_id = format!("pause-recovery-{id}");
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(
                json!({
                    "requestId": request_id, "type": op, "payload": payload,
                })
                .to_string(),
            ),
            &host.invocation(),
        )
        .unwrap();
    let reply = host
        .view_messages()
        .into_iter()
        .skip(before)
        .filter_map(|(_, raw)| serde_json::from_str::<Value>(&raw).ok())
        .find(|message| message["requestId"] == request_id)
        .unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    reply["data"].clone()
}

fn fixture() -> (MockHost, Value, String) {
    let host = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "events",
    ]);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"pause\"\nversion=\"0.1.0\"\n",
    );
    let mut root = String::new();
    for index in 0..40 {
        root.push_str(&format!("mod item_{index};\n"));
        host.add_file(
            &format!("src/item_{index}.rs"),
            &format!("fn item_{index}() {{}}\n"),
        );
    }
    host.add_file("src/lib.rs", &root);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    request(&mut plugin, &host, "ready", json!({}), 1);
    let started = request(&mut plugin, &host, "analyze-project", json!({}), 2);
    let batch_size = started["analysisProgress"]["batchSize"].as_u64().unwrap();
    assert!(batch_size > 0);
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let project = host.invocation().project().unwrap();
    let checkpoint = project.read_file(PROGRESS).unwrap();
    let progress: Value = serde_json::from_str(&checkpoint).unwrap();
    let total = progress["total"].as_u64().unwrap();
    assert_eq!(total, 41);
    assert!(
        (1..total).contains(&batch_size),
        "fixture must retain a resumable prefix"
    );
    let completed = progress["cursor"].as_u64().unwrap();
    assert_eq!(completed, batch_size.min(total));
    assert!(completed + 2 <= total);
    let mut task: Value = serde_json::from_str(&project.read_file(TASK).unwrap()).unwrap();
    task["task"]["status"] = json!("cancelled");
    task["task"]["reason"] = json!("working-set-limit");
    task["task"]["result"]["attempted"] = json!(completed + 2);
    task["task"]["result"]["budgetExceeded"] = json!([{
        "code":"maxEdgeBytes", "limit":4194304, "observed":4195530, "unit":"bytes",
    }]);
    (host, task, checkpoint)
}

#[test]
fn restart_preserves_matching_pause_reason_attempted_count_and_budget_evidence() {
    let (host, task, checkpoint) = fixture();
    let progress: Value = serde_json::from_str(&checkpoint).unwrap();
    let completed = progress["cursor"].as_u64().unwrap();
    let total = progress["total"].as_u64().unwrap();
    let stored = serde_json::to_string(&task).unwrap();
    host.add_file(TASK, &stored);
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let ready = request(&mut restarted, &host, "ready", json!({}), 3);
    assert_eq!(ready["analysisTask"]["status"], "cancelled");
    assert_eq!(ready["analysisTask"]["reason"], "working-set-limit");
    assert_eq!(ready["analysisTask"]["result"]["completed"], completed);
    assert_eq!(ready["analysisTask"]["result"]["attempted"], completed + 2);
    assert_eq!(ready["analysisTask"]["result"]["retainedFiles"], completed);
    assert_eq!(ready["analysisTask"]["result"]["unread"], total - completed);
    assert_eq!(
        ready["analysisTask"]["result"]["budgetExceeded"],
        task["task"]["result"]["budgetExceeded"]
    );
    assert_eq!(ready["analysisResume"]["completed"], completed);
    assert_eq!(ready["analysisResume"]["total"], 41);
    assert!(ready["analysisProgress"].is_null());
    let project = host.invocation().project().unwrap();
    assert_eq!(project.read_file(PROGRESS).unwrap(), checkpoint);
    assert_eq!(project.read_file(TASK).unwrap(), stored);
}

#[test]
fn unrelated_terminal_task_cannot_attach_its_budget_evidence_to_another_checkpoint() {
    let (host, mut task, checkpoint) = fixture();
    let progress: Value = serde_json::from_str(&checkpoint).unwrap();
    let completed = progress["cursor"].as_u64().unwrap();
    task["task"]["id"] = json!("another-analysis-task");
    host.add_file(TASK, &task.to_string());
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let ready = request(&mut restarted, &host, "ready", json!({}), 3);
    assert_eq!(ready["analysisTask"]["result"]["completed"], completed);
    assert_eq!(ready["analysisTask"]["result"]["attempted"], completed);
    assert_eq!(ready["analysisTask"]["result"]["retainedFiles"], 0);
    assert!(
        ready["analysisTask"]["result"]
            .get("budgetExceeded")
            .is_none()
    );
    assert_eq!(
        host.invocation()
            .project()
            .unwrap()
            .read_file(PROGRESS)
            .unwrap(),
        checkpoint
    );
}
