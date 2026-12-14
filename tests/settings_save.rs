//! 统一配置提交的安全存储、部分失败修订恢复与全局后端切换。
use openidea_plugin::{
    Plugin, host,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, bridge::HostFiles, store::AtlasStore};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(1);
const KEY: &str = "code-atlas/global-model/v1";
const SECRET: &str = "atlas-model-key";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
    "secrets",
];
const NO_SECRETS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
];

fn reply(plugin: &mut Main, host: &MockHost, action: &str, payload: Value) -> Value {
    let id = format!("settings-save-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":action,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    host.view_messages()[before..]
        .iter()
        .rev()
        .map(|(_, raw)| serde_json::from_str::<Value>(raw).unwrap())
        .find(|message| message["requestId"] == id)
        .expect("matching reply")
}
fn ready(plugin: &mut Main, host: &MockHost) -> Value {
    let response = reply(plugin, host, "ready", json!({}));
    assert_eq!(response["ok"], true);
    response["data"].clone()
}
fn fixture(caps: &[&str]) -> (MockHost, Main, Value) {
    let host = MockHost::install().with_capabilities(caps);
    host.set_project_root(Some("/settings-save"));
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"settings-save\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", "pub fn sample() {}\n");
    host.declare_secret(SECRET);
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = ready(&mut plugin, &host);
    (host, plugin, state)
}
fn api_config(state: &Value) -> Value {
    let mut config = state["workspace"]["config"].clone();
    config["ai"]["mode"] = json!("compatible-api");
    config["ai"]["endpoint"] = json!("https://model.example/v1");
    config["ai"]["model"] = json!("test-model");
    config
}
fn payload(state: &Value, config: Value, secret: Option<&str>) -> Value {
    let mut value = json!({"projectId":state["projectId"],"expectedSnapshotId":state["graph"]["snapshotId"],
        "expectedRevision":state["workspace"]["revision"],"config":config});
    if let Some(secret) = secret {
        value["secretValue"] = json!(secret);
    }
    value
}

#[test]
fn one_submit_saves_public_fields_and_secret_without_disclosing_it() {
    let (host, mut plugin, state) = fixture(CAPS);
    assert_eq!(state["capabilities"]["apiSecretSet"], false);
    let fake = "fixture-only-sensitive-value";
    let saved = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, api_config(&state), Some(fake)),
    );
    assert_eq!(saved["ok"], true);
    assert_eq!(saved["data"]["settingsSave"]["secretUpdated"], true);
    assert_eq!(
        saved["data"]["workspace"]["config"]["ai"]["mode"],
        "compatible-api"
    );
    assert!(host::secret_is_set(SECRET));
    let reopened = ready(&mut plugin, &host);
    assert_eq!(reopened["capabilities"]["apiSecretSet"], true);
    assert_eq!(
        reopened["workspace"]["config"]["ai"],
        saved["data"]["workspace"]["config"]["ai"]
    );
    assert_eq!(host.fetches(), 0);
    assert!(host.requests().is_empty());
    assert!(host.storage().values().all(|value| !value.contains(fake)));
    assert!(host.logs().iter().all(|(_, value)| !value.contains(fake)));
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, value)| !value.contains(fake))
    );
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let stored = AtlasStore::new(&files, "/settings-save").load().unwrap();
    assert!(!serde_json::to_string(&stored).unwrap().contains(fake));
    assert_eq!(
        saved["data"]["graph"]["snapshotId"], state["graph"]["snapshotId"],
        "AI-only settings preserve the graph"
    );
}

#[test]
fn invalid_public_fields_and_stale_revision_never_store_a_key() {
    let (host, mut plugin, state) = fixture(CAPS);
    let revision = state["workspace"]["revision"].clone();
    for field in ["endpoint", "model", "secretName"] {
        let mut config = api_config(&state);
        config["ai"][field] = json!(match field {
            "endpoint" => "http://remote.example/v1",
            "model" => "",
            _ => "undeclared-key",
        });
        let response = reply(
            &mut plugin,
            &host,
            "save-config",
            payload(&state, config, Some("fixture-key")),
        );
        assert_eq!(response["ok"], false);
        assert!(response["error"]["settingsUpdate"].is_null());
        assert!(!host::secret_is_set(SECRET));
        assert_eq!(ready(&mut plugin, &host)["workspace"]["revision"], revision);
        assert!(!host.storage().contains_key(KEY));
    }
    let mut stale = payload(&state, api_config(&state), Some("fixture-key"));
    stale["expectedRevision"] = json!(revision.as_u64().unwrap() + 1);
    let response = reply(&mut plugin, &host, "save-config", stale);
    assert_eq!(response["error"]["code"], "STALE_REVISION");
    assert!(!host::secret_is_set(SECRET));
    assert_eq!(ready(&mut plugin, &host)["workspace"]["revision"], revision);
}

#[test]
fn secret_failure_reports_committed_revision_and_retry_succeeds() {
    let (host, mut plugin, state) = fixture(NO_SECRETS);
    let draft = api_config(&state);
    let failed = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, draft.clone(), Some("fixture-key")),
    );
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"]["code"], "CONFIG_SAVED_SECRET_FAILED");
    let update = &failed["error"]["settingsUpdate"];
    assert_eq!(update["projectId"], state["projectId"]);
    assert_eq!(update["config"]["ai"]["model"], "test-model");
    assert!(
        update["revision"].as_u64().unwrap() > state["workspace"]["revision"].as_u64().unwrap()
    );
    assert_eq!(update["secretUpdated"], false);
    assert!(!host::secret_is_set(SECRET));
    let current = ready(&mut plugin, &host);
    assert_eq!(current["workspace"]["revision"], update["revision"]);
    assert_eq!(current["workspace"]["config"], update["config"]);

    let host = host.with_capabilities(CAPS);
    let mut retry_state = state.clone();
    retry_state["workspace"]["revision"] = update["revision"].clone();
    let saved = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&retry_state, draft, Some("fixture-key")),
    );
    assert_eq!(saved["ok"], true, "retry uses the reported revision");
    assert_eq!(saved["data"]["settingsSave"]["secretUpdated"], true);
    assert!(host::secret_is_set(SECRET));
    assert_eq!(host.fetches(), 0);
}

#[test]
fn partial_save_marks_old_analysis_stale_and_retry_refreshes_committed_budget() {
    let (host, mut plugin, state) = fixture(NO_SECRETS);
    let mut draft = api_config(&state);
    draft["analysis"]["maxFiles"] = json!(7);
    let failed = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, draft.clone(), Some("fixture-key")),
    );
    assert_eq!(failed["error"]["code"], "CONFIG_SAVED_SECRET_FAILED");
    let update = &failed["error"]["settingsUpdate"];
    assert_eq!(update["status"], "stale");
    assert_eq!(update["settingsRefreshPending"], true);
    assert_eq!(update["config"]["analysis"]["maxFiles"], 7);

    // 不调用 ready/refresh 帮忙修复状态：直接用失败回执修订重试原表单。
    let host = host.with_capabilities(CAPS);
    let mut retry_state = state.clone();
    retry_state["workspace"]["revision"] = update["revision"].clone();
    let saved = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&retry_state, draft, Some("fixture-key")),
    );
    assert_eq!(saved["ok"], true);
    assert_ne!(saved["data"]["status"], "stale");
    assert_eq!(saved["data"]["graph"]["config"]["maxFiles"], 7);
    assert!(host::secret_is_set(SECRET));
    assert_eq!(host.fetches(), 0);
}

#[test]
fn disabling_and_reenabling_are_immediately_effective_and_blank_keeps_key() {
    let (host, mut plugin, state) = fixture(CAPS);
    host.set_secret(SECRET, "existing-fixture-key");
    let configured = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, api_config(&state), None),
    );
    assert_eq!(configured["ok"], true);
    assert_eq!(configured["data"]["settingsSave"]["secretUpdated"], false);
    let configured = configured["data"].clone();
    let mut disabled = configured["workspace"]["config"].clone();
    disabled["ai"]["mode"] = json!("disabled");
    let saved = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&configured, disabled, Some("")),
    );
    assert_eq!(saved["ok"], true);
    assert_eq!(
        saved["data"]["workspace"]["config"]["ai"]["mode"],
        "disabled"
    );
    assert_eq!(saved["data"]["capabilities"]["backend"], "disabled");
    assert_eq!(saved["data"]["settingsSave"]["secretUpdated"], false);
    assert!(host::secret_is_set(SECRET));
    let reopened = ready(&mut plugin, &host);
    assert_eq!(reopened["workspace"]["config"]["ai"]["mode"], "disabled");
    let global: Value = serde_json::from_str(host.storage().get(KEY).unwrap()).unwrap();
    assert_eq!(global["mode"], "disabled");

    let enabled = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&reopened, api_config(&reopened), None),
    );
    assert_eq!(enabled["ok"], true);
    assert_eq!(
        enabled["data"]["workspace"]["config"]["ai"]["mode"],
        "compatible-api"
    );
    assert_eq!(
        ready(&mut plugin, &host)["workspace"]["config"]["ai"]["mode"],
        "compatible-api"
    );
    assert!(host::secret_is_set(SECRET));
    assert_eq!(host.fetches(), 0);
}
