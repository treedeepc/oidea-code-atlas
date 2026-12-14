//! JVM AI evidence keeps each selected source and its required manifests together.
use openidea_plugin::{
    Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    model::{AiRequest, Graph, stable_id},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};

const ROOT: &str = "/jvm-ai-scope";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "agents",
    "vcs.read",
    "storage",
];
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn request(plugin: &mut Main, host: &MockHost, kind: &str, mut payload: Value) -> Value {
    if kind != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
        if let Some(snapshot) = host.view_messages().iter().rev().find_map(|(_, raw)| {
            let message: Value = serde_json::from_str(raw).ok()?;
            message["data"]["graph"]["snapshotId"]
                .as_str()
                .map(str::to_owned)
        }) {
            payload["expectedSnapshotId"] = json!(snapshot);
        }
    }
    let id = format!("jvm-ai-scope-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":kind,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let mut chunks = BTreeMap::new();
    for (_, raw) in &host.view_messages()[before..] {
        let reply: Value = serde_json::from_str(raw).unwrap();
        if reply["requestId"] != id {
            continue;
        }
        if reply["type"] == "transport-chunk" {
            chunks.insert(
                reply["data"]["index"].as_u64().unwrap(),
                reply["data"]["chunk"].as_str().unwrap().to_string(),
            );
        } else {
            assert_eq!(reply["ok"], true, "{kind}: {reply}");
            return reply["data"].clone();
        }
    }
    assert!(!chunks.is_empty(), "missing {kind} response");
    let reply: Value = serde_json::from_str(&chunks.into_values().collect::<String>()).unwrap();
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}
fn pom(name: &str) -> String {
    format!(
        "<project><modelVersion>4.0.0</modelVersion><groupId>example</groupId><artifactId>{name}</artifactId><version>1.0.0</version></project>"
    )
}
fn start(files: &[(&str, String)]) -> (MockHost, Main, AiRequest) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_dir(ROOT);
    host.add_dir("modules");
    host.add_file("pom.xml", &pom("parent"));
    for (path, text) in files {
        host.add_file(path, text);
    }
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = request(&mut plugin, &host, "ready", json!({}));
    let mut config = state["workspace"]["config"].clone();
    config["ai"]["mode"] = json!("host-agent");
    config["ai"]["providerId"] = json!("mock-jvm-scope-provider");
    let state = request(
        &mut plugin,
        &host,
        "save-config",
        json!({
            "config":config, "expectedRevision":state["workspace"]["revision"],
        }),
    );
    let directory = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["name"] == "modules" && node["kind"] == "directory")
        .unwrap_or_else(|| panic!("missing modules directory: {state}"));
    let started = request(
        &mut plugin,
        &host,
        "ai-request",
        json!({
            "nodeIds":[directory["id"]], "kind":"architecture",
            "question":"解释模块职责并说明未读取来源",
        }),
    );
    let ai_request = serde_json::from_value(started["request"].clone()).unwrap();
    (host, plugin, ai_request)
}

#[test]
fn more_than_eight_maven_modules_skip_sources_whose_complete_identity_does_not_fit() {
    let mut files = Vec::new();
    for index in 0..10 {
        files.push((
            format!("modules/m{index:02}/pom.xml"),
            pom(&format!("module-{index}")),
        ));
        files.push((
            format!("modules/m{index:02}/src/Main.java"),
            "class Main {}".into(),
        ));
    }
    let borrowed: Vec<_> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.clone()))
        .collect();
    let (host, mut plugin, ai_request) = start(&borrowed);
    // The common parent consumes one manifest slot; seven complete child identities fit.
    let sources: Vec<_> = ai_request
        .anchors
        .iter()
        .filter(|anchor| anchor.kind == "file")
        .collect();
    assert_eq!(sources.len(), 7);
    assert!(ai_request.scope_binding.as_ref().unwrap().files_discovered >= 10);
    assert!(ai_request.scope_binding.as_ref().unwrap().evidence_files <= 16);
    for anchor in sources {
        let module = anchor.path.split("/src/").next().unwrap();
        assert_eq!(anchor.package.manifest_path, format!("{module}/pom.xml"));
    }
    let current = request(&mut plugin, &host, "ready", json!({}));
    let graph: Graph = serde_json::from_value(current["graph"].clone()).unwrap();
    assert_eq!(graph.coverage.files_analyzed, 0);
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && node.source.is_some())
            .count(),
        7
    );
    assert!(
        current["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning.as_str().is_some_and(|warning| {
                    warning.starts_with("ai-source-identity:") && warning.contains("8 份清单")
                })
            })
    );
    assert!(host.requests().is_empty());
    plugin.deactivate();
}

#[test]
fn oversized_required_pom_skips_its_source_instead_of_borrowing_the_parent_identity() {
    let oversized = format!("{}<!--{}-->", pom("too-large"), "x".repeat(65 * 1024));
    let files = [
        ("modules/large/pom.xml", oversized),
        ("modules/large/src/Large.java", "class Large {}".into()),
        ("modules/ok/pom.xml", pom("ok")),
        ("modules/ok/src/Okay.kt", "class Okay".into()),
    ];
    let (host, mut plugin, ai_request) = start(&files);
    let sources: Vec<_> = ai_request
        .anchors
        .iter()
        .filter(|anchor| anchor.kind == "file")
        .collect();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].path, "modules/ok/src/Okay.kt");
    assert_eq!(sources[0].package.manifest_path, "modules/ok/pom.xml");
    assert!(ai_request.scope_binding.as_ref().unwrap().files_discovered >= 2);
    let current = request(&mut plugin, &host, "ready", json!({}));
    let graph: Graph = serde_json::from_value(current["graph"].clone()).unwrap();
    assert!(
        !graph
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .any(|source| source.path == "modules/large/src/Large.java")
    );
    assert!(
        current["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning.as_str().is_some_and(|warning| {
                    warning.starts_with("ai-source-identity:")
                        && warning.contains("modules/large/pom.xml")
                        && warning.contains("64 KiB")
                })
            })
    );
    assert!(host.requests().is_empty());
    plugin.deactivate();
}
