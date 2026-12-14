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
const NO_STORAGE: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "secrets",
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
    assert_eq!(saved["data"]["settingsSave"]["globalModelSaved"], true);
    assert_eq!(saved["data"]["globalAiUpdate"]["configurationSaved"], true);
    assert_eq!(saved["data"]["globalAiUpdate"]["apiSecretSet"], true);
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
    assert_eq!(update["settingsSave"]["analysisSaved"], true);
    assert_eq!(update["settingsSave"]["globalModelSaved"], true);
    assert_eq!(
        failed["error"]["globalAiUpdate"]["configurationSaved"],
        true
    );
    assert_eq!(failed["error"]["globalAiUpdate"]["secretStatus"], "failed");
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
    assert_eq!(update["settingsSave"]["refreshCompleted"], false);
    assert_eq!(
        failed["error"]["globalAiUpdate"]["config"]["model"],
        "test-model"
    );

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

#[test]
fn unified_save_confirms_both_scopes_and_broadcasts_saved_model() {
    let (host, mut plugin, state) = fixture(CAPS);
    let mut config = api_config(&state);
    config["analysis"]["maxFiles"] = json!(7);
    let before = host.view_messages().len();
    let saved = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, config, Some("unified-fixture-key")),
    );
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(saved["type"], "save-config");
    assert_eq!(
        saved["data"]["settingsSave"],
        json!({"configurationSaved":true,"analysisSaved":true,"globalModelSaved":true,
            "secretUpdated":true,"refreshCompleted":true})
    );
    let data = &saved["data"];
    assert_eq!(data["workspace"]["config"]["analysis"]["maxFiles"], 7);
    assert_eq!(data["graph"]["config"]["maxFiles"], 7);
    let global = &data["globalAiUpdate"];
    assert_eq!(global["scope"], "global");
    assert_eq!(global["configurationSaved"], true);
    assert_eq!(global["secretStatus"], "updated");
    assert_eq!(global["apiSecretSet"], true);
    assert_eq!(global["config"], data["workspace"]["config"]["ai"]);
    let stored: Value = serde_json::from_str(host.storage().get(KEY).unwrap()).unwrap();
    assert_eq!(stored, global["config"]);
    assert!(host.view_messages()[before..].iter().any(|(_, raw)| {
        let notice: Value = serde_json::from_str(raw).unwrap();
        notice["type"] == "global-ai-config"
            && notice["requestId"].is_null()
            && notice["data"]["globalAiUpdate"] == *global
    }));
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let persisted = AtlasStore::new(&files, "/settings-save").load().unwrap();
    assert_eq!(persisted.config.analysis.max_files, 7);
    assert_eq!(persisted.config.ai.model, "test-model");
    assert!(
        !serde_json::to_string(&persisted)
            .unwrap()
            .contains("unified-fixture-key")
    );
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, raw)| !raw.contains("unified-fixture-key"))
    );
    assert!(host.requests().is_empty());
    assert_eq!(host.fetches(), 0);
}

#[test]
fn unified_save_without_storage_leaves_project_unchanged() {
    let (host, mut plugin, state) = fixture(NO_STORAGE);
    let mut config = state["workspace"]["config"].clone();
    config["analysis"]["maxFiles"] = json!(7);
    let failed = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, config.clone(), None),
    );
    assert_eq!(
        failed["ok"], false,
        "a full save must confirm the global store"
    );
    assert_eq!(failed["error"]["code"], "PERMISSION_DENIED");
    assert!(failed["error"]["settingsUpdate"].is_null());
    let current = ready(&mut plugin, &host);
    assert_eq!(
        current["workspace"]["revision"],
        state["workspace"]["revision"]
    );
    assert_eq!(current["workspace"]["config"], state["workspace"]["config"]);
    assert!(host.storage().is_empty());

    let mut analysis_only = payload(&state, config, None);
    analysis_only["analysisOnly"] = json!(true);
    let saved = reply(&mut plugin, &host, "save-config", analysis_only);
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(saved["data"]["settingsSave"]["analysisSaved"], true);
    assert_eq!(saved["data"]["settingsSave"]["globalModelSaved"], false);
    assert!(saved["data"]["globalAiUpdate"].is_null());
    assert!(host.storage().is_empty());
}

#[test]
fn unified_save_repairs_corrupt_global_records_in_existing_and_rebuilt_sessions() {
    for rebuilt in [false, true] {
        let (host, mut plugin, state) = fixture(CAPS);
        let baseline = reply(
            &mut plugin,
            &host,
            "save-config",
            payload(&state, api_config(&state), None),
        );
        assert_eq!(baseline["ok"], true);
        let state = baseline["data"].clone();
        host::storage::set(KEY, "{broken-public-model").unwrap();
        if rebuilt {
            plugin = Main::default();
            plugin.activate(&host.context("treedeep.atlas")).unwrap();
        }
        let mut draft = api_config(&state);
        draft["ai"]["model"] = json!("repaired-model");
        draft["analysis"]["maxFiles"] = json!(7);
        let saved = reply(
            &mut plugin,
            &host,
            "save-config",
            payload(&state, draft, None),
        );
        assert_eq!(saved["ok"], true, "rebuilt={rebuilt}: {saved}");
        assert_eq!(saved["data"]["settingsSave"]["globalModelSaved"], true);
        assert_eq!(
            saved["data"]["globalAiUpdate"]["config"]["model"],
            "repaired-model"
        );
        assert_eq!(saved["data"]["graph"]["config"]["maxFiles"], 7);
        assert_eq!(
            ready(&mut plugin, &host)["workspace"]["config"]["ai"]["model"],
            "repaired-model"
        );
    }
}

#[test]
fn unified_invalid_drafts_do_not_repair_or_mutate_saved_state() {
    let (host, mut plugin, state) = fixture(CAPS);
    host::storage::set(KEY, "{broken-public-model").unwrap();
    for invalid in [
        "budget", "model", "secret", "revision", "project", "root", "schema",
    ] {
        let mut input = payload(&state, api_config(&state), Some("must-not-be-saved"));
        match invalid {
            "budget" => input["config"]["analysis"]["maxFiles"] = json!(0),
            "model" => input["config"]["ai"]["model"] = json!(""),
            "secret" => input["secretValue"] = json!("invalid\nsecret"),
            "revision" => {
                input["expectedRevision"] =
                    json!(state["workspace"]["revision"].as_u64().unwrap() + 1)
            }
            "project" => input["projectId"] = json!("another-project"),
            "root" => input["projectRoot"] = json!("/another-project"),
            "schema" => input["config"]["schemaVersion"] = json!(999),
            _ => unreachable!(),
        }
        let failed = reply(&mut plugin, &host, "save-config", input);
        assert_eq!(failed["ok"], false, "{invalid}: {failed}");
        assert!(failed["error"]["settingsUpdate"].is_null(), "{invalid}");
        assert_eq!(
            host.storage().get(KEY).map(String::as_str),
            Some("{broken-public-model")
        );
        assert!(!host::secret_is_set(SECRET));
        let project = host.invocation().project().unwrap();
        let files = HostFiles { project: &project };
        let persisted = AtlasStore::new(&files, "/settings-save").load().unwrap();
        assert_eq!(
            persisted.revision,
            state["workspace"]["revision"].as_u64().unwrap(),
            "{invalid}"
        );
    }
    let mut analysis = payload(&state, state["workspace"]["config"].clone(), None);
    analysis["analysisOnly"] = json!(true);
    let failed = reply(&mut plugin, &host, "save-config", analysis);
    assert_eq!(failed["error"]["code"], "GLOBAL_MODEL_CONFIG");
    assert_eq!(
        host.storage().get(KEY).map(String::as_str),
        Some("{broken-public-model")
    );
}

#[test]
fn unified_save_does_not_bypass_live_storage_denial_when_repairing() {
    let (host, mut plugin, state) = fixture(CAPS);
    host::storage::set(KEY, "{broken-public-model").unwrap();
    let host = host.with_capabilities(NO_STORAGE);
    let mut draft = api_config(&state);
    draft["analysis"]["maxFiles"] = json!(7);
    let failed = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, draft, Some("must-not-be-saved")),
    );
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"]["code"], "PERMISSION_DENIED");
    assert!(failed["error"]["settingsUpdate"].is_null());
    assert_eq!(
        host.storage().get(KEY).map(String::as_str),
        Some("{broken-public-model")
    );
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    assert_eq!(
        AtlasStore::new(&files, "/settings-save")
            .load()
            .unwrap()
            .revision,
        state["workspace"]["revision"].as_u64().unwrap()
    );
    assert!(!host::secret_is_set(SECRET));
}

#[test]
fn unified_save_keeps_inactive_api_drafts_and_blank_secret() {
    let (host, mut plugin, mut state) = fixture(CAPS);
    host.set_secret(SECRET, "existing-fixture-key");
    for mode in ["host-agent", "disabled"] {
        let mut config = state["workspace"]["config"].clone();
        config["ai"]["mode"] = json!(mode);
        config["ai"]["endpoint"] = json!("unfinished-api-draft");
        config["ai"]["model"] = json!("");
        let saved = reply(
            &mut plugin,
            &host,
            "save-config",
            payload(&state, config, Some("")),
        );
        assert_eq!(saved["ok"], true, "{mode}: {saved}");
        assert_eq!(saved["data"]["settingsSave"]["secretUpdated"], false);
        assert_eq!(
            saved["data"]["globalAiUpdate"]["config"]["endpoint"],
            "unfinished-api-draft"
        );
        assert!(host::secret_is_set(SECRET));
        state = saved["data"].clone();
    }
    let mut invalid_api = state["workspace"]["config"].clone();
    invalid_api["ai"]["mode"] = json!("compatible-api");
    let failed = reply(
        &mut plugin,
        &host,
        "save-config",
        payload(&state, invalid_api, None),
    );
    assert_eq!(failed["error"]["code"], "AI_CONFIG");
    assert_eq!(
        ready(&mut plugin, &host)["workspace"]["revision"],
        state["workspace"]["revision"]
    );
}
