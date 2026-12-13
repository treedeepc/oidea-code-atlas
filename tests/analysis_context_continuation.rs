//! 有界上下文只能限制关系覆盖，不能让一个宽入口阻断剩余真实目标。
use openidea_plugin::{
    Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    bridge::HostFiles,
    model::{AnalysisConfig, Graph, stable_id},
    store::AtlasStore,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "/context-continuation";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
    "storage",
];
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn messages(host: &MockHost, from: usize) -> Vec<Value> {
    let mut output = Vec::new();
    let mut chunks = std::collections::BTreeMap::<String, Vec<Option<String>>>::new();
    for (_, raw) in host.view_messages().into_iter().skip(from) {
        let message: Value = serde_json::from_str(&raw).unwrap();
        if message["type"] != "transport-chunk" {
            output.push(message);
            continue;
        }
        let data = &message["data"];
        let id = data["transferId"].as_str().unwrap().to_owned();
        let parts = chunks
            .entry(id.clone())
            .or_insert_with(|| vec![None; data["total"].as_u64().unwrap() as usize]);
        parts[data["index"].as_u64().unwrap() as usize] =
            Some(data["chunk"].as_str().unwrap().to_owned());
        if parts.iter().all(Option::is_some) {
            let text: String = chunks
                .remove(&id)
                .unwrap()
                .into_iter()
                .map(Option::unwrap)
                .collect();
            output.push(serde_json::from_str(&text).unwrap());
        }
    }
    assert!(
        chunks.is_empty(),
        "a host callback must finish its bounded transfer"
    );
    output
}
fn call(plugin: &mut Main, host: &MockHost, action: &str, mut payload: Value) -> Value {
    if action != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
    }
    let id = format!(
        "context-continuation-{}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let from = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":action,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let reply = messages(host, from)
        .into_iter()
        .find(|message| message["requestId"] == id)
        .expect("reply");
    assert_eq!(reply["ok"], true, "{action}: {}", reply["error"]);
    reply["data"].clone()
}
fn host() -> MockHost {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file("package.json", r#"{"name":"context-fixture","version":"1.0.0","type":"module","workspaces":["packages/*"]}"#);
    host.add_file(
        "tsconfig.json",
        r#"{"compilerOptions":{"module":"ESNext","moduleResolution":"Bundler"}}"#,
    );
    host
}
fn start(host: &MockHost, directory: bool) -> (Main, Value) {
    start_at(host, directory, "")
}
fn start_at(host: &MockHost, directory: bool, scope_path: &str) -> (Main, Value) {
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let ready = call(&mut plugin, host, "ready", json!({}));
    let started = if directory {
        let root = ready["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| {
                node["pendingSource"]["kind"] == "directory"
                    && node["pendingSource"]["path"] == scope_path
            })
            .expect("requested directory");
        call(
            &mut plugin,
            host,
            "analyze-scope",
            json!({"nodeId":root["id"],"directoryAnalysis":true,"expectedSnapshotId":ready["graph"]["snapshotId"]}),
        )
    } else {
        call(&mut plugin, host, "analyze-project", json!({}))
    };
    assert_eq!(started["analysisTask"]["status"], "running");
    (plugin, started)
}
fn finish(plugin: &mut Main, host: &MockHost, started: &Value) -> (Value, Vec<Value>) {
    let id = started["analysisTask"]["id"].as_str().unwrap();
    let timer = stable_id("atlas-batch", id);
    let mut updates = Vec::new();
    let mut previous = 0;
    for _ in 0..240 {
        let before = host.view_messages().len();
        let event = host
            .fire_timer(&timer)
            .expect("running task retains a scheduled continuation");
        plugin.handle_events(&[event], &host.invocation());
        for message in messages(host, before) {
            let data = message["data"].clone();
            if data["analysisTask"]["id"] != id {
                continue;
            }
            let completed = data["analysisTask"]["result"]["completed"]
                .as_u64()
                .unwrap_or(previous);
            assert!(
                completed >= previous,
                "committed progress cannot move backwards"
            );
            previous = completed;
            updates.push(data.clone());
            if data["analysisTask"]["status"] != "running" {
                return (data, updates);
            }
        }
    }
    panic!("a finite fixture must reach a terminal state without manual resume");
}
fn assert_complete(host: &MockHost, done: &Value, expected: usize, entry: &str, last: &str) {
    let task = &done["analysisTask"];
    assert_eq!(
        task["status"], "completed",
        "task={} warnings={} message={}",
        task, done["warnings"], done["message"]
    );
    assert_eq!(task["result"]["completed"], expected);
    assert_eq!(task["result"]["total"], expected);
    assert_eq!(task["result"]["unread"], 0);
    assert!(
        task["result"]["budgetExceeded"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "optional context must not become an aggregate budget failure"
    );
    assert_eq!(done["analysisArchive"]["completed"], expected);
    assert_eq!(done["analysisArchive"]["retainedFiles"], expected);
    assert_eq!(
        done["analysisArchive"]["discoveryLimited"], false,
        "bounded relation context does not mean the target file listing was truncated"
    );
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let run = done["analysisArchive"]["runId"].as_str().unwrap();
    let config = AnalysisConfig::default();
    let entry_page = store
        .archive_file(run, entry, &config)
        .unwrap()
        .expect("entry was fully admitted as a target");
    assert!(
        entry_page
            .graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("context-incomplete:")),
        "a wide entry must keep its unresolved context warning when reloaded: {:?}",
        entry_page.graph.coverage.limitations
    );
    assert!(
        entry_page
            .inputs
            .iter()
            .filter(|input| !input.path.ends_with(".json"))
            .count()
            <= 32
    );
    assert!(
        entry_page
            .inputs
            .iter()
            .filter(|input| input.path.ends_with(".json"))
            .count()
            <= 8
    );
    assert!(
        entry_page
            .inputs
            .iter()
            .map(|input| input.bytes)
            .sum::<u64>()
            <= 8 * 1024 * 1024
    );
    let last_page = store
        .archive_file(run, last, &config)
        .unwrap()
        .expect("the last target was processed after the wide entry");
    assert!(
        last_page
            .graph
            .nodes
            .iter()
            .any(|node| !node.analysis_context_only
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == last)),
        "last target cannot be counted merely because it appeared as somebody else's context"
    );
}
fn relation_paths(graph: &Graph, from: &str, to: &str, kind: &str) -> bool {
    let path = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.source.as_ref())
            .map(|source| source.path.as_str())
    };
    graph.edges.iter().any(|edge| {
        edge.kind == kind && path(&edge.from) == Some(from) && path(&edge.to) == Some(to)
    })
}
fn transitive(directory: bool, language: &str) {
    let host = host();
    let (entry, text) = match language {
        "ts" => (
            "src/main.ts",
            "import { layer0 } from './dep_00'; export function entry() { return layer0(); }",
        ),
        "vue" => (
            "src/App.vue",
            "<script setup lang=\"ts\">import { layer0 } from './dep_00'; const value = layer0();</script><template><main>{{ value }}</main></template>",
        ),
        "html" => (
            "src/index.html",
            "<!doctype html><html><body><script type=\"module\" src=\"./dep_00.ts\"></script></body></html>",
        ),
        _ => unreachable!(),
    };
    host.add_file(entry, text);
    for index in 0..48 {
        let text = if index == 47 {
            format!("export function layer{index}() {{ return {index}; }}")
        } else {
            format!(
                "import {{ layer{} }} from './dep_{:02}'; export function layer{index}() {{ return layer{}(); }}",
                index + 1,
                index + 1,
                index + 1
            )
        };
        host.add_file(&format!("src/dep_{index:02}.ts"), &text);
    }
    let (mut plugin, started) = start(&host, directory);
    let (done, updates) = finish(&mut plugin, &host, &started);
    assert!(
        updates
            .iter()
            .filter_map(|update| update["analysisArchive"]["discoveryLimited"].as_bool())
            .all(|limited| !limited),
        "optional context clipping must never change discovery evidence between batches"
    );
    assert_complete(&host, &done, 49, entry, "src/dep_47.ts");
}
fn many_configs(directory: bool) {
    let host = host();
    host.add_file(
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@own/*":["wrong/*"]}}}"#,
    );
    host.add_file(
        "src/package.json",
        r#"{"name":"entry-package","version":"2.0.0","type":"module"}"#,
    );
    host.add_file(
        "src/tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@own/*":["own/*"]}}}"#,
    );
    host.add_dir("src/own");
    host.add_dir("wrong");
    host.add_file(
        "src/own/identity.ts",
        "export function ownIdentity() { return 'correct'; }",
    );
    host.add_file(
        "wrong/identity.ts",
        "export function ownIdentity() { return 'wrong'; }",
    );
    let mut entry = String::new();
    for index in 0..12 {
        host.add_dir(&format!("packages/p{index:02}"));
        host.add_file(
            &format!("packages/p{index:02}/package.json"),
            &format!(r#"{{"name":"neighbor-{index}","version":"1.0.0","type":"module"}}"#),
        );
        host.add_file(
            &format!("packages/p{index:02}/tsconfig.json"),
            r#"{"compilerOptions":{"module":"ESNext"}}"#,
        );
        host.add_file(
            &format!("packages/p{index:02}/part.ts"),
            &format!("export function part{index}() {{ return {index}; }}"),
        );
        entry.push_str(&format!(
            "import {{ part{index} }} from '../packages/p{index:02}/part';\n"
        ));
    }
    entry.push_str("import { ownIdentity } from '@own/identity'; export function entry() { return ownIdentity() + part0() + part11(); }");
    host.add_file("src/main.ts", &entry);
    let (mut plugin, started) = start(&host, directory);
    let (done, _) = finish(&mut plugin, &host, &started);
    assert_complete(&host, &done, 15, "src/main.ts", "packages/p11/part.ts");
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let entry = store
        .archive_file(
            done["analysisArchive"]["runId"].as_str().unwrap(),
            "src/main.ts",
            &AnalysisConfig::default(),
        )
        .unwrap()
        .unwrap();
    assert!(
        entry
            .graph
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .any(|source| source.path == "src/main.ts" && source.package.name == "entry-package"),
        "the entry's own nearest package cannot be displaced by optional neighbors"
    );
    assert!(
        relation_paths(
            &entry.graph,
            "src/main.ts",
            "src/own/identity.ts",
            "imports"
        ),
        "the entry's own nearest alias must remain usable when neighbor manifests overflow"
    );
    assert!(
        !relation_paths(&entry.graph, "src/main.ts", "wrong/identity.ts", "imports"),
        "truncating optional context must never silently bind an alias to the ancestor config"
    );
    let page = AtlasStore::new(&files, ROOT)
        .archive_file(
            done["analysisArchive"]["runId"].as_str().unwrap(),
            "packages/p11/part.ts",
            &AnalysisConfig::default(),
        )
        .unwrap()
        .unwrap();
    assert!(
        page.graph
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .any(|source| source.path == "packages/p11/part.ts"
                && source.package.name == "neighbor-11"),
        "bounding optional manifests must preserve each target's actual package identity"
    );
}
fn oversized_target(directory: bool) {
    let host = host();
    host.add_file(
        "src/main.ts",
        &format!("export const too_large = \"{}\";", "x".repeat(2048)),
    );
    host.add_file("src/z_later.ts", "export const later = 1;");
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let mut workspace = store.load().unwrap();
    workspace.config.analysis.max_file_bytes = 1024;
    let revision = workspace.revision;
    store.save(&mut workspace, revision).unwrap();
    let (mut plugin, started) = start(&host, directory);
    let (done, _) = finish(&mut plugin, &host, &started);
    assert_ne!(
        done["analysisTask"]["status"], "completed",
        "an unread real target must not be skipped and counted as complete"
    );
    assert_eq!(
        done["analysisTask"]["reason"], "budget-limit",
        "{}",
        done["analysisTask"]
    );
    assert!(
        done["analysisTask"]["result"]["completed"]
            .as_u64()
            .unwrap()
            < done["analysisTask"]["result"]["total"].as_u64().unwrap()
    );
    assert!(
        done["analysisTask"]["result"]["budgetExceeded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == "maxFileBytes"
                && item["limit"] == 1024
                && item["observed"].as_u64().unwrap() > 1024)
    );
}

fn oversized_editor_neighbor(directory: bool) {
    let host = host();
    let (neighbor, specifier) = if directory {
        host.add_dir("shared");
        host.add_file("src/z_later.ts", "export const later = 1;");
        ("shared/oversized.ts", "../shared/oversized")
    } else {
        // 保证入口先有一个可提交批次，较后的邻居仍需作为真实目标接受校验。
        for index in 0..20 {
            host.add_file(
                &format!("src/a_{index:02}.ts"),
                &format!("export const value{index} = {index};"),
            );
        }
        ("src/zz_neighbor.ts", "./zz_neighbor")
    };
    host.add_file(
        "src/main.ts",
        &format!(
            "import {{ large }} from '{specifier}'; export function entry() {{ return large(); }}"
        ),
    );
    host.add_file(neighbor, "export function large() { return 'disk'; }");
    let unsaved = format!(
        "export function large() {{ return '{}'; }}",
        "x".repeat(2048)
    );
    host.open_editor(&format!("{ROOT}/{neighbor}"), "typescript", &unsaved, &[]);
    let project = host.invocation().project().unwrap();
    let files = HostFiles { project: &project };
    let store = AtlasStore::new(&files, ROOT);
    let mut workspace = store.load().unwrap();
    workspace.config.analysis.max_file_bytes = 1024;
    let revision = workspace.revision;
    store.save(&mut workspace, revision).unwrap();
    let (mut plugin, started) = start_at(&host, directory, "src");
    let (done, updates) = finish(&mut plugin, &host, &started);
    if directory {
        assert_complete(&host, &done, 2, "src/main.ts", "src/z_later.ts");
    } else {
        assert_eq!(done["analysisTask"]["status"], "cancelled");
        assert_eq!(
            done["analysisTask"]["reason"], "budget-limit",
            "{}",
            done["analysisTask"]
        );
        assert_eq!(done["analysisTask"]["result"]["total"], 22);
        assert!(
            updates
                .iter()
                .any(|update| update["analysisTask"]["status"] == "running"
                    && update["analysisTask"]["result"]["completed"]
                        .as_u64()
                        .unwrap_or(0)
                        > 0),
            "a large optional neighbor cannot prevent the small entry batch from committing"
        );
        assert!(
            done["analysisTask"]["result"]["completed"]
                .as_u64()
                .unwrap()
                < 22,
            "the large neighbor must not be silently counted as a completed target"
        );
        assert!(
            done["analysisTask"]["result"]["budgetExceeded"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["code"] == "maxFileBytes"
                    && item["limit"] == 1024
                    && item["observed"] == unsaved.len()),
            "the neighbor's own target turn must measure the current editor text, not disk metadata"
        );
    }
    let run = done["analysisArchive"]["runId"].as_str().unwrap();
    let entry = store
        .archive_file(run, "src/main.ts", &AnalysisConfig::default())
        .unwrap()
        .expect("small entry committed");
    assert!(
        entry
            .graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("context-incomplete:"))
    );
    assert!(
        !entry.inputs.iter().any(|input| input.path == neighbor),
        "do not substitute stale disk content for an over-budget unsaved neighbor"
    );
    assert!(
        store
            .archive_file(run, neighbor, &AnalysisConfig::default())
            .unwrap()
            .is_none(),
        "an omitted optional neighbor is not a completed target"
    );
}

#[test]
fn directory_continues_after_typescript_transitive_context_limit() {
    transitive(true, "ts");
}
#[test]
fn full_scan_continues_after_typescript_transitive_context_limit() {
    transitive(false, "ts");
}
#[test]
fn directory_continues_after_vue_transitive_context_limit() {
    transitive(true, "vue");
}
#[test]
fn full_scan_continues_after_vue_transitive_context_limit() {
    transitive(false, "vue");
}
#[test]
fn directory_continues_after_html_transitive_context_limit() {
    transitive(true, "html");
}
#[test]
fn full_scan_continues_after_html_transitive_context_limit() {
    transitive(false, "html");
}
#[test]
fn directory_continues_across_optional_neighbor_configs() {
    many_configs(true);
}
#[test]
fn full_scan_continues_across_optional_neighbor_configs() {
    many_configs(false);
}
#[test]
fn directory_still_rejects_an_oversized_real_target() {
    oversized_target(true);
}
#[test]
fn full_scan_still_rejects_an_oversized_real_target() {
    oversized_target(false);
}

#[test]
fn directory_skips_optional_neighbor_whose_unsaved_text_outgrows_disk_metadata() {
    oversized_editor_neighbor(true);
}

#[test]
fn full_scan_defers_unsaved_neighbor_limit_until_its_own_target_turn() {
    oversized_editor_neighbor(false);
}
