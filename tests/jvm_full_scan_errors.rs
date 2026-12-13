//! Full scans count committed scan/archive targets, including files with parser diagnostics.
//! A completed scan must preserve those diagnostics and must not invent successful declarations.
use openidea_plugin::{
    Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, model::stable_id};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};

const ROOT: &str = "/jvm-full-errors";
const POM: &str = "<project><modelVersion>4.0.0</modelVersion><groupId>demo</groupId><artifactId>full-errors</artifactId><version>1.0</version></project>";
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn messages_since(host: &MockHost, before: usize) -> Vec<Value> {
    let mut decoded = Vec::new();
    let mut transfers = BTreeMap::<String, Vec<Option<String>>>::new();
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
        "a callback must finish its transport chunks"
    );
    decoded
}

fn request(plugin: &mut Main, host: &MockHost, kind: &str, mut payload: Value) -> Value {
    if kind != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
    }
    let id = format!("jvm-full-errors-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":kind,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let messages = messages_since(host, before);
    let reply = messages
        .iter()
        .find(|reply| reply["requestId"] == id)
        .unwrap_or_else(|| panic!("missing {kind} response: {messages:?}"));
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}

fn setup(files: &[(&str, &str)]) -> (MockHost, Main) {
    let host = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "events",
        "storage",
    ]);
    host.set_project_root(Some(ROOT));
    host.add_dir(ROOT);
    for (path, text) in files {
        host.add_file(path, text);
    }
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    request(&mut plugin, &host, "ready", json!({}));
    (host, plugin)
}

fn timer_id(started: &Value) -> String {
    stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    )
}

fn finish(plugin: &mut Main, host: &MockHost, started: &Value) -> Value {
    let timer = timer_id(started);
    for _ in 0..96 {
        let Some(event) = host.fire_timer(&timer) else {
            break;
        };
        plugin.handle_events(&[event], &host.invocation());
    }
    let state = request(plugin, host, "ready", json!({}));
    assert_eq!(state["analysisTask"]["status"], "completed", "{state}");
    assert!(!host.timers().contains_key(&timer));
    state
}

fn assert_scanned_with_error(state: &Value, total: u64, diagnostic: &str, path: &str) {
    assert_eq!(state["analysisTask"]["status"], "completed", "{state}");
    assert_eq!(state["analysisTask"]["result"]["total"], total, "{state}");
    assert_eq!(
        state["analysisTask"]["result"]["completed"], total,
        "{state}"
    );
    assert_eq!(state["analysisArchive"]["completed"], total, "{state}");
    assert_eq!(state["analysisArchive"]["hasErrors"], true, "{state}");
    assert!(
        state["analysisArchive"]["errorCount"].as_u64().unwrap() > 0,
        "{state}"
    );
    assert!(
        state["analysisArchive"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error
                .as_str()
                .is_some_and(|error| error.contains(diagnostic) && error.contains(path))),
        "missing {diagnostic} diagnostic for {path}: {state}",
    );
}

fn read_archived_file(plugin: &mut Main, host: &MockHost, path: &str) -> Value {
    let state = request(plugin, host, "ready", json!({}));
    let file = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["kind"] == "file"
                && (node["pendingSource"]["path"] == path || node["source"]["path"] == path)
        })
        .unwrap_or_else(|| panic!("missing archived file {path}: {state}"));
    let loaded = request(
        plugin,
        host,
        "analyze-current",
        json!({"nodeId":file["id"]}),
    );
    assert_eq!(
        loaded["analysisArchive"]["loadedForReading"], true,
        "{path}: {loaded}"
    );
    assert_eq!(loaded["demandScope"]["cacheHit"], true, "{path}: {loaded}");
    loaded
}

fn has_symbol(state: &Value, path: &str, name: &str, kind: &str) -> bool {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["source"]["path"] == path && node["name"] == name && node["kind"] == kind)
}

fn assert_bad_source_is_archived_without_symbols(
    extension: &str,
    broken: &str,
    valid: &str,
    diagnostic: &str,
) {
    let bad_path = format!("src/demo/A_Broken.{extension}");
    let good_path = format!("src/demo/Z_Good.{extension}");
    let (host, mut plugin) = setup(&[("pom.xml", POM), (&bad_path, broken), (&good_path, valid)]);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let done = finish(&mut plugin, &host, &started);
    assert_scanned_with_error(&done, 2, diagnostic, &bad_path);

    let bad = read_archived_file(&mut plugin, &host, &bad_path);
    assert_eq!(
        bad["analysisArchive"]["runId"],
        started["analysisTask"]["id"]
    );
    assert!(
        bad["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| { node["kind"] == "file" && node["source"]["path"] == bad_path }),
        "the malformed source should retain a real file anchor: {bad}"
    );
    assert!(
        !bad["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| {
                node["source"]["path"] == bad_path
                    && (node["kind"] == "class" || node["name"] == "invented")
            }),
        "a failed source parse must not claim successful declarations: {bad}"
    );
    assert_scanned_with_error(&bad, 2, diagnostic, &bad_path);

    let good = read_archived_file(&mut plugin, &host, &good_path);
    assert_eq!(
        good["analysisArchive"]["runId"],
        started["analysisTask"]["id"]
    );
    assert!(has_symbol(&good, &good_path, "Good", "class"), "{good}");
    assert!(
        has_symbol(&good, &good_path, "afterError", "method"),
        "{good}"
    );
    assert!(host.requests().is_empty());
    plugin.deactivate();
}

#[test]
fn java_full_scan_archives_parse_errors_and_retains_later_valid_declarations() {
    assert_bad_source_is_archived_without_symbols(
        "java",
        "package demo; class Broken { void invented( {",
        "package demo; class Good { void afterError() {} }",
        "java-parse:",
    );
}

#[test]
fn kotlin_full_scan_archives_parse_errors_and_retains_later_valid_declarations() {
    assert_bad_source_is_archived_without_symbols(
        "kt",
        "package demo\nclass Broken { fun invented( {",
        "package demo\nclass Good { fun afterError() {} }",
        "kotlin-parse:",
    );
}

#[test]
fn groovy_full_scan_archives_parse_errors_and_retains_later_valid_declarations() {
    assert_bad_source_is_archived_without_symbols(
        "groovy",
        "package demo\nclass Broken { void invented( {",
        "package demo\nclass Good { void afterError() {} }",
        "groovy-parse:",
    );
}

#[test]
fn bad_maven_metadata_is_reported_during_full_scan_and_jvm_sources_remain_readable() {
    let java = "src/demo/JavaGood.java";
    let kotlin = "src/demo/KotlinGood.kt";
    let groovy = "src/demo/GroovyGood.groovy";
    let (host, mut plugin) = setup(&[
        ("pom.xml", "<project><artifactId>unfinished"),
        (java, "package demo; class JavaGood { void javaAfter() {} }"),
        (
            kotlin,
            "package demo\nclass KotlinGood { fun kotlinAfter() {} }",
        ),
        (
            groovy,
            "package demo\nclass GroovyGood { void groovyAfter() {} }",
        ),
    ]);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let done = finish(&mut plugin, &host, &started);
    assert_scanned_with_error(&done, 3, "java-config-parse:", "pom.xml");
    for (path, class, method) in [
        (java, "JavaGood", "javaAfter"),
        (kotlin, "KotlinGood", "kotlinAfter"),
        (groovy, "GroovyGood", "groovyAfter"),
    ] {
        let loaded = read_archived_file(&mut plugin, &host, path);
        assert!(
            has_symbol(&loaded, path, class, "class"),
            "{path}: {loaded}"
        );
        assert!(
            has_symbol(&loaded, path, method, "method"),
            "{path}: {loaded}"
        );
        assert_scanned_with_error(&loaded, 3, "java-config-parse:", "pom.xml");
    }
    assert!(host.requests().is_empty());
    plugin.deactivate();
}

#[test]
fn jvm_full_scan_keeps_earlier_commits_and_continues_past_a_later_bad_file() {
    let bad_path = "src/demo/Item09.kt";
    let after_path = "src/demo/Item10.groovy";
    let (host, mut plugin) = setup(&[("pom.xml", POM)]);
    for index in 0..9 {
        host.add_file(
            &format!("src/demo/Item{index:02}.java"),
            &format!("package demo; class Item{index:02} {{ void step{index:02}() {{}} }}"),
        );
    }
    host.add_file(bad_path, "package demo\nclass Broken { fun invented( {");
    host.add_file(
        after_path,
        "package demo\nclass Item10 { void afterBad() {} }",
    );
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = timer_id(&started);
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let prefix = request(&mut plugin, &host, "ready", json!({}));
    let committed = prefix["analysisProgress"]["completed"].as_u64().unwrap();
    assert!(
        committed > 0 && committed <= 9,
        "the first successful prefix must precede the bad target: {prefix}"
    );
    assert_eq!(prefix["analysisArchive"]["completed"], committed);
    let generation = prefix["analysisArchive"]["generation"].as_u64().unwrap();
    assert!(generation > 0);

    let done = finish(&mut plugin, &host, &started);
    assert_scanned_with_error(&done, 11, "kotlin-parse:", bad_path);
    assert!(done["analysisArchive"]["generation"].as_u64().unwrap() > generation);
    plugin.deactivate();

    // Committed prefixes and the source after the diagnostic remain readable after reload.
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    for (path, name) in [
        ("src/demo/Item00.java", "step00"),
        ("src/demo/Item08.java", "step08"),
        (after_path, "afterBad"),
    ] {
        let loaded = read_archived_file(&mut restarted, &host, path);
        assert_eq!(
            loaded["analysisArchive"]["runId"],
            started["analysisTask"]["id"]
        );
        assert!(
            has_symbol(&loaded, path, name, "method"),
            "{path}: {loaded}"
        );
        assert_eq!(loaded["analysisArchive"]["hasErrors"], true);
    }
    let bad = read_archived_file(&mut restarted, &host, bad_path);
    assert!(!has_symbol(&bad, bad_path, "Broken", "class"));
    assert!(!has_symbol(&bad, bad_path, "invented", "method"));
    assert_scanned_with_error(&bad, 11, "kotlin-parse:", bad_path);
    assert!(host.requests().is_empty());
    restarted.deactivate();
}
