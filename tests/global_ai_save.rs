//! Model settings are a plugin resource: project files/revisions/budgets cannot gate their save.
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
const GLOBAL: &[&str] = &["events", "storage", "secrets"];
const GLOBAL_NO_SECRET: &[&str] = &["events", "storage"];
const ALL: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
    "secrets",
];
fn reply(plugin: &mut Main, host: &MockHost, action: &str, payload: Value) -> Value {
    let id = format!("global-ai-save-{}", NEXT.fetch_add(1, Ordering::Relaxed));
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
fn activate(host: &MockHost) -> Main {
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    plugin
}
fn ai(model: &str) -> Value {
    json!({"mode":"compatible-api","providerId":"","endpoint":"https://model.example/v1",
        "model":model,"secretName":SECRET})
}
fn save(plugin: &mut Main, host: &MockHost, model: &str) -> Value {
    let response = reply(plugin, host, "save-ai-config", json!({"ai":ai(model)}));
    assert_eq!(response["ok"], true, "{response}");
    response["data"].clone()
}
fn ready(plugin: &mut Main, host: &MockHost) -> Value {
    let response = reply(plugin, host, "ready", json!({}));
    assert_eq!(response["ok"], true, "{response}");
    response["data"].clone()
}
fn project(host: &MockHost) {
    host.set_project_root(Some("/global-ai-save"));
    host.add_file(
        "Cargo.toml",
        "[package]\nname=\"global-ai-save\"\nversion=\"1.0.0\"\nedition=\"2024\"\n",
    );
    host.add_file("src/lib.rs", "pub fn sample() {}\n");
}
#[test]
fn first_global_read_without_a_project_returns_a_valid_unsaved_default() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    let mut plugin = activate(&host);
    let read = reply(&mut plugin, &host, "get-ai-config", json!({}));
    assert_eq!(read["ok"], true);
    let update = &read["data"]["globalAiUpdate"];
    assert_eq!(update["config"]["mode"], "host-agent");
    assert_eq!(update["config"]["secretName"], SECRET);
    assert_eq!(update["configurationSaved"], false);
    assert_eq!(update["apiSecretSet"], false);
    assert_eq!(update["overviewConfig"]["configReady"], false);
    assert!(
        host.storage().is_empty(),
        "reading defaults must not commit them globally"
    );
}

#[test]
fn no_project_or_project_capability_is_needed_to_save_model_and_key() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    host.declare_secret(SECRET);
    let mut plugin = activate(&host);
    let fake = "fixture-global-key-without-project";
    let response = reply(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({"ai":ai("shared"),"secretValue":fake}),
    );
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["data"]["globalAiUpdate"]["scope"], "global");
    assert_eq!(
        response["data"]["globalAiUpdate"]["configurationSaved"],
        true
    );
    assert_eq!(response["data"]["globalAiUpdate"]["secretUpdated"], true);
    assert_eq!(response["data"]["globalAiUpdate"]["apiSecretSet"], true);
    assert_eq!(
        response["data"]["globalAiUpdate"]["overviewConfig"]["configReady"],
        true
    );
    let read = reply(&mut plugin, &host, "get-ai-config", json!({}));
    assert_eq!(read["data"]["globalAiUpdate"]["config"]["model"], "shared");
    assert!(host::secret_is_set(SECRET));
    assert_eq!(host.storage().len(), 1);
    assert!(host.storage().values().all(|raw| !raw.contains(fake)));
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, raw)| !raw.contains(fake))
    );
    assert!(host.logs().iter().all(|(_, raw)| !raw.contains(fake)));
    assert!(host.requests().is_empty());
    assert_eq!(host.fetches(), 0);
}
#[test]
fn global_model_settings_work_without_event_subscription_permission() {
    let host = MockHost::install().with_capabilities(&["storage", "secrets"]);
    host.set_project_root(None);
    let mut plugin = activate(&host);
    save(&mut plugin, &host, "without-events");
    let read = reply(&mut plugin, &host, "get-ai-config", json!({}));
    assert_eq!(
        read["data"]["globalAiUpdate"]["config"]["model"],
        "without-events"
    );
}
#[test]
fn corrupt_read_only_project_and_invalid_budgets_do_not_block_global_model_save() {
    let host =
        MockHost::install().with_capabilities(&["project.read", "events", "storage", "secrets"]);
    project(&host);
    host.add_file(".atlas/config.toml", "{broken-project-data");
    let mut plugin = activate(&host);
    let response = reply(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({
            "ai":ai("independent"),"analysis":{"maxFiles":0,"maxNodes":-1},
            "config":{"analysis":{"maxFiles":"invalid"}},"projectId":"stale-window",
            "projectRoot":"/wrong","expectedRevision":"invalid"
        }),
    );
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(
        response["data"]["globalAiUpdate"]["config"]["model"],
        "independent"
    );
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    use openidea_plugin_treedeep_atlas::store::Files;
    assert_eq!(
        files.read(".atlas/config.toml").unwrap().as_deref(),
        Some("{broken-project-data")
    );
}
#[test]
fn global_save_leaves_project_revision_and_analysis_snapshot_unchanged() {
    let host = MockHost::install().with_capabilities(ALL);
    project(&host);
    let mut plugin = activate(&host);
    let before = ready(&mut plugin, &host);
    let saved = save(&mut plugin, &host, "revision-independent");
    assert!(saved["projectId"].is_null());
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let stored = AtlasStore::new(&files, "/global-ai-save").load().unwrap();
    assert_eq!(json!(stored.revision), before["workspace"]["revision"]);
    let after = ready(&mut plugin, &host);
    assert_eq!(
        after["workspace"]["revision"],
        before["workspace"]["revision"]
    );
    assert_eq!(
        after["workspace"]["config"]["analysis"],
        before["workspace"]["config"]["analysis"]
    );
    assert_eq!(
        after["workspace"]["config"]["ai"]["model"],
        "revision-independent"
    );
}
#[test]
fn other_window_refresh_and_analysis_only_save_cannot_overwrite_global_ai() {
    let host = MockHost::install().with_capabilities(ALL);
    project(&host);
    host.set_secret(SECRET, "existing-fixture-key");
    let mut first = activate(&host);
    let old_state = ready(&mut first, &host);
    let mut second = activate(&host);
    save(&mut second, &host, "other-window-model");
    let updated = reply(&mut first, &host, "get-ai-config", json!({}));
    assert_eq!(
        updated["data"]["globalAiUpdate"]["config"]["model"],
        "other-window-model"
    );
    let global_before = host.storage().get(KEY).cloned().unwrap();
    let mut config = old_state["workspace"]["config"].clone();
    config["analysis"]["maxFiles"] = json!(7000);
    config["ai"] = json!({"mode":"bad-old-form","model":23,"endpoint":null});
    let analysis = reply(
        &mut first,
        &host,
        "save-config",
        json!({
            "projectId":old_state["projectId"],"expectedRevision":old_state["workspace"]["revision"],
            "expectedSnapshotId":old_state["graph"]["snapshotId"],"config":config,
            "analysisOnly":true,"secretValue":"must-not-enter-secret-store"
        }),
    );
    assert_eq!(analysis["ok"], true, "{analysis}");
    assert_eq!(
        analysis["data"]["workspace"]["config"]["analysis"]["maxFiles"],
        7000
    );
    assert_eq!(
        analysis["data"]["workspace"]["config"]["ai"]["model"],
        "other-window-model"
    );
    assert_eq!(analysis["data"]["settingsSave"]["secretUpdated"], false);
    assert_eq!(host.storage().get(KEY).unwrap(), &global_before);
    assert!(host::secret_is_set(SECRET));
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, raw)| !raw.contains("must-not-enter-secret-store"))
    );
}
#[test]
fn secret_denial_has_a_precise_partial_receipt_and_retry_does_not_need_revision() {
    let host = MockHost::install().with_capabilities(GLOBAL_NO_SECRET);
    host.set_project_root(None);
    host.set_secret(SECRET, "previous-fixture-key");
    let mut plugin = activate(&host);
    let failed = reply(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({
            "ai":ai("saved-public-model"),"secretValue":"replacement-fixture-key"
        }),
    );
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"]["code"], "GLOBAL_CONFIG_SAVED_SECRET_FAILED");
    let update = &failed["error"]["globalAiUpdate"];
    assert_eq!(update["config"]["model"], "saved-public-model");
    assert_eq!(update["configurationSaved"], true);
    assert_eq!(update["secretUpdated"], false);
    assert!(failed["error"]["settingsUpdate"].is_null());
    assert!(update["projectId"].is_null());
    assert!(
        host.storage()
            .get(KEY)
            .unwrap()
            .contains("saved-public-model")
    );
    let host = host.with_capabilities(GLOBAL);
    assert!(
        host::secret_is_set(SECRET),
        "an existing secret was not cleared by the denied update"
    );
    let retried = reply(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({
            "ai":ai("saved-public-model"),"secretValue":"replacement-fixture-key"
        }),
    );
    assert_eq!(retried["ok"], true, "{retried}");
    assert_eq!(retried["data"]["globalAiUpdate"]["secretUpdated"], true);
}
#[test]
fn blank_key_keeps_existing_secret_even_without_secret_permission() {
    let host = MockHost::install().with_capabilities(GLOBAL_NO_SECRET);
    host.set_project_root(None);
    host.set_secret(SECRET, "keep-this-fixture-key");
    let mut plugin = activate(&host);
    let response = reply(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({"ai":ai("changed-model"),"secretValue":""}),
    );
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["data"]["globalAiUpdate"]["secretUpdated"], false);
    let _host = host.with_capabilities(GLOBAL);
    assert!(host::secret_is_set(SECRET));
}
#[test]
fn invalid_model_or_key_never_changes_persisted_state() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    host.set_secret(SECRET, "kept-fixture-key");
    let mut plugin = activate(&host);
    save(&mut plugin, &host, "before");
    let previous = host.storage().get(KEY).cloned().unwrap();
    for payload in [
        json!({"ai":{"mode":"compatible-api","endpoint":"http://untrusted.example","model":"bad"},"secretValue":"new-fixture-key"}),
        json!({"ai":ai("after"),"secretValue":"bad\nkey"}),
        json!({"ai":ai("after"),"secretValue":" "}),
        json!({"ai":ai("after"),"secretValue":"Bearer example"}),
        json!({"ai":ai("after"),"secretValue":" example "}),
        json!({"ai":ai("after"),"secretValue":false}),
    ] {
        let response = reply(&mut plugin, &host, "save-ai-config", payload);
        assert_eq!(response["ok"], false);
        assert_eq!(host.storage().get(KEY).unwrap(), &previous);
        assert!(host::secret_is_set(SECRET));
    }
}
#[test]
fn inactive_api_drafts_do_not_block_agent_or_disabled_settings() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    host.set_secret(SECRET, "kept-inactive-draft-fixture-key");
    let mut plugin = activate(&host);
    for mode in ["host-agent", "disabled"] {
        let draft = json!({"mode":mode,"providerId":"configured-agent",
            "endpoint":"unfinished-api-endpoint","model":"","secretName":SECRET});
        let response = reply(&mut plugin, &host, "save-ai-config", json!({"ai":draft}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["data"]["globalAiUpdate"]["config"], draft);
        assert_eq!(response["data"]["globalAiUpdate"]["secretUpdated"], false);
        assert!(host::secret_is_set(SECRET));
        let previous = host.storage().get(KEY).cloned().unwrap();
        let mut restarted = activate(&host);
        let read = reply(&mut restarted, &host, "get-ai-config", json!({}));
        assert_eq!(read["data"]["globalAiUpdate"]["config"], draft);

        let mut active = draft;
        active["mode"] = json!("compatible-api");
        let failed = reply(
            &mut restarted,
            &host,
            "save-ai-config",
            json!({"ai":active}),
        );
        assert_eq!(failed["ok"], false, "{failed}");
        assert_eq!(failed["error"]["code"], "AI_CONFIG");
        assert_eq!(host.storage().get(KEY).unwrap(), &previous);
    }
    assert!(host.requests().is_empty());
}

#[test]
fn inactive_api_drafts_can_save_an_explicit_key_without_exposing_it() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    host.declare_secret(SECRET);
    let mut plugin = activate(&host);
    let fake = "explicit-inactive-api-draft-fixture-key";
    for mode in ["host-agent", "disabled"] {
        let response = reply(
            &mut plugin,
            &host,
            "save-ai-config",
            json!({"ai":{"mode":mode,"providerId":"configured-agent",
                "endpoint":"unfinished-api-endpoint","model":"","secretName":SECRET},
                "secretValue":fake}),
        );
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(
            response["data"]["globalAiUpdate"]["configurationSaved"],
            true
        );
        assert_eq!(response["data"]["globalAiUpdate"]["secretUpdated"], true);
        assert_eq!(response["data"]["globalAiUpdate"]["apiSecretSet"], true);
        assert!(host::secret_is_set(SECRET));
    }
    assert!(host.storage().values().all(|raw| !raw.contains(fake)));
    assert!(
        host.view_messages()
            .iter()
            .all(|(_, raw)| !raw.contains(fake))
    );
    assert!(host.logs().iter().all(|(_, raw)| !raw.contains(fake)));
    assert!(host.requests().is_empty());
}

#[test]
fn inactive_model_fields_still_require_safe_structure_and_secret_text() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    host.set_secret(SECRET, "kept-structural-validation-fixture-key");
    let mut plugin = activate(&host);
    save(&mut plugin, &host, "before");
    let previous = host.storage().get(KEY).cloned().unwrap();
    for mode in ["host-agent", "disabled"] {
        let draft = json!({"mode":mode,"providerId":"configured-agent",
            "endpoint":"unfinished-api-endpoint","model":"","secretName":SECRET});
        for (field, invalid) in [
            ("providerId", json!("provider\nid")),
            ("endpoint", json!("bad\nendpoint")),
            ("model", json!("bad\nmodel")),
            ("endpoint", json!("x".repeat(2049))),
            ("model", json!("x".repeat(201))),
            ("secretName", json!("undeclared-secret-slot")),
        ] {
            let mut unsafe_draft = draft.clone();
            unsafe_draft[field] = invalid;
            let response = reply(
                &mut plugin,
                &host,
                "save-ai-config",
                json!({"ai":unsafe_draft}),
            );
            assert_eq!(response["ok"], false, "{response}");
            assert_eq!(response["error"]["code"], "AI_CONFIG");
            assert_eq!(host.storage().get(KEY).unwrap(), &previous);
        }
        let invalid_key = reply(
            &mut plugin,
            &host,
            "save-ai-config",
            json!({"ai":draft,"secretValue":"bad\nfixture-key"}),
        );
        assert_eq!(invalid_key["error"]["code"], "INVALID_SECRET");
        assert_eq!(host.storage().get(KEY).unwrap(), &previous);
        assert!(host::secret_is_set(SECRET));
    }
}

#[test]
fn corrupt_global_record_can_be_repaired_without_loading_a_project() {
    let host = MockHost::install().with_capabilities(GLOBAL);
    host.set_project_root(None);
    host::storage::set(KEY, "{invalid-global-record").unwrap();
    let mut plugin = activate(&host);
    let failed = reply(&mut plugin, &host, "get-ai-config", json!({}));
    assert_eq!(failed["ok"], false);
    save(&mut plugin, &host, "repaired");
    let read = reply(&mut plugin, &host, "get-ai-config", json!({}));
    assert_eq!(
        read["data"]["globalAiUpdate"]["config"]["model"],
        "repaired"
    );
}
#[test]
fn missing_storage_permission_never_updates_the_key() {
    let host = MockHost::install().with_capabilities(&["events", "secrets"]);
    host.set_project_root(None);
    host.set_secret(SECRET, "existing-storage-denial-key");
    let mut plugin = activate(&host);
    let response = reply(
        &mut plugin,
        &host,
        "save-ai-config",
        json!({"ai":ai("denied"),"secretValue":"not-written-key"}),
    );
    assert_eq!(response["error"]["code"], "PERMISSION_DENIED");
    assert!(host.storage().is_empty());
    assert!(host::secret_is_set(SECRET));
}
