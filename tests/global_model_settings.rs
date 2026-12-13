//! 全局模型与项目分析配置分离，切换项目、重建实例仍复用插件模型后端。
use openidea_plugin::{
    Plugin, host,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::Main;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(1);
const KEY: &str = "code-atlas/global-model/v1";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
];

fn send(plugin: &mut Main, host: &MockHost, action: &str, payload: Value) -> Value {
    let id = format!("global-model-test-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":action,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let response = host.view_messages()[before..]
        .iter()
        .rev()
        .map(|(_, raw)| serde_json::from_str::<Value>(raw).unwrap())
        .find(|m| m["requestId"] == id)
        .expect("reply");
    assert_eq!(response["ok"], true, "{action}: {response}");
    response["data"].clone()
}

fn project(host: &MockHost, root: &str) {
    host.set_project_root(Some(root));
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"global-model-check\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", "pub fn main() {}\n");
}

#[test]
fn model_backend_is_global_while_budget_remains_project_scoped() {
    let persisted = {
        let host = MockHost::install().with_capabilities(CAPS);
        project(&host, "/global-a");
        let mut plugin = Main::default();
        plugin.activate(&host.context("treedeep.atlas")).unwrap();
        let initial = send(&mut plugin, &host, "ready", json!({}));
        assert_eq!(initial["workspace"]["config"]["ai"]["mode"], "host-agent");
        let mut config = initial["workspace"]["config"].clone();
        config["ai"]["mode"] = json!("compatible-api");
        config["ai"]["endpoint"] = json!("https://model.example/v1/chat/completions");
        config["ai"]["model"] = json!("shared-model");
        config["analysis"]["maxFiles"] = json!(7000);
        let saved = send(
            &mut plugin,
            &host,
            "save-config",
            json!({
                "projectId":initial["projectId"], "expectedSnapshotId":initial["graph"]["snapshotId"],
                "expectedRevision":initial["workspace"]["revision"],"config":config
            }),
        );
        assert_eq!(saved["workspace"]["config"]["analysis"]["maxFiles"], 7000);
        let raw = host.storage().get(KEY).cloned().expect("global persisted");
        assert!(!raw.contains("mock-key"));
        let ai: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(ai["model"], "shared-model");
        raw
    };
    let host = MockHost::install().with_capabilities(CAPS);
    project(&host, "/global-b");
    host::storage::set(KEY, &persisted).unwrap();
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = send(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["workspace"]["config"]["ai"]["model"], "shared-model");
    assert_eq!(
        state["workspace"]["config"]["analysis"]["maxFiles"],
        100_000
    );
    assert_eq!(host.storage().get(KEY).unwrap(), &persisted);
    let mut replacement: Value = serde_json::from_str(&persisted).unwrap();
    replacement["model"] = json!("global-updated-model");
    host::storage::set(KEY, &replacement.to_string()).unwrap();
    let next = send(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        next["workspace"]["config"]["ai"]["model"],
        "global-updated-model"
    );
    assert_eq!(next["workspace"]["config"]["analysis"]["maxFiles"], 100_000);
}

#[test]
fn old_project_model_is_migrated_only_when_global_is_empty() {
    use openidea_plugin_treedeep_atlas::{bridge::HostFiles, store::AtlasStore};
    let host = MockHost::install().with_capabilities(CAPS);
    project(&host, "/legacy-model");
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, "/legacy-model");
    let mut data = store.load().unwrap();
    data.config.ai.mode = "compatible-api".into();
    data.config.ai.endpoint = "https://legacy-model.example/v1".into();
    data.config.ai.model = "legacy-model-id".into();
    let revision = data.revision;
    store.save(&mut data, revision).unwrap();
    assert!(!host.storage().contains_key(KEY));
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = send(&mut plugin, &host, "ready", json!({}));
    assert_eq!(
        state["workspace"]["config"]["ai"]["model"],
        "legacy-model-id"
    );
    assert!(host.storage().get(KEY).unwrap().contains("legacy-model-id"));
}
