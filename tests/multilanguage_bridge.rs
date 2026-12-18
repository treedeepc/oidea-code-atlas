//! 多语言宿主链路回归：目录发现、按需静态依赖、编辑器快照与分批任务。
use openidea_plugin::{
    Event, FilesChanged, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{Main, model::stable_id};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicUsize, Ordering},
};

const ROOT: &str = "/web-project";
const CAPS: &[&str] = &[
    "project.read",
    "project.write",
    "editor.read",
    "events",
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
    let id = format!("web-bridge-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":kind,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let messages: Vec<Value> = host.view_messages()[before..]
        .iter()
        .map(|(_, raw)| serde_json::from_str(raw).unwrap())
        .collect();
    if let Some(reply) = messages
        .iter()
        .rev()
        .find(|reply| reply["requestId"] == id && reply["type"] != "transport-chunk")
    {
        assert_eq!(reply["ok"], true, "{kind}: {reply}");
        return reply["data"].clone();
    }
    let mut chunks: Vec<_> = messages
        .iter()
        .filter(|reply| reply["requestId"] == id && reply["type"] == "transport-chunk")
        .collect();
    chunks.sort_by_key(|chunk| chunk["data"]["index"].as_u64().unwrap());
    assert!(!chunks.is_empty(), "missing {kind} response");
    let wire: String = chunks
        .iter()
        .map(|chunk| chunk["data"]["chunk"].as_str().unwrap())
        .collect();
    let reply: Value = serde_json::from_str(&wire).unwrap();
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}

fn setup(files: &[(&str, &str)]) -> (MockHost, Main, Value) {
    let host = MockHost::install().with_capabilities(CAPS);
    host.set_project_root(Some(ROOT));
    host.add_dir(ROOT);
    host.add_file("package.json", r#"{"name":"web-demo","version":"1.2.3","dependencies":{"react":"^19.0.0","vue":"^3.0.0"}}"#);
    for (path, text) in files {
        host.add_file(path, text);
    }
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    let state = request(&mut plugin, &host, "ready", json!({}));
    (host, plugin, state)
}

fn file_id(state: &Value, path: &str) -> String {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["pendingSource"]["path"] == path
                || node["source"]["path"] == path && node["kind"] == "file"
        })
        .unwrap_or_else(|| panic!("missing file {path}"))["id"]
        .as_str()
        .unwrap()
        .into()
}

fn source_paths(state: &Value) -> BTreeSet<String> {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|node| node["source"]["path"].as_str().map(str::to_owned))
        .collect()
}

fn analyze(plugin: &mut Main, host: &MockHost, state: &Value, path: &str) -> Value {
    request(
        plugin,
        host,
        "analyze-scope",
        json!({"nodeId":file_id(state,path)}),
    )
}

fn finish(plugin: &mut Main, host: &MockHost, started: &Value) -> Value {
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    for _ in 0..32 {
        if !host.timers().contains_key(&timer) {
            break;
        }
        plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    }
    let state = request(plugin, host, "ready", json!({}));
    assert_eq!(state["analysisTask"]["status"], "completed", "{state}");
    state
}

#[test]
fn catalog_admits_all_supported_web_sources_without_parsing_and_excludes_dependencies() {
    let sources = [
        "src/a.ts",
        "src/a.tsx",
        "src/a.js",
        "src/a.jsx",
        "src/a.mjs",
        "src/a.cjs",
        "src/a.mts",
        "src/a.cts",
        "src/a.vue",
        "index.html",
        "src/a.htm",
        "src/a.css",
        "src/a.scss",
        "src/a.sass",
        "src/a.less",
        "src/a.styl",
        "src/a.stylus",
        "src/readme.md",
        "src/book.markdown",
    ];
    let files: Vec<_> = sources
        .iter()
        .map(|path| (*path, "not parsed during listing"))
        .chain([
            ("node_modules/dependency/index.ts", "excluded"),
            ("src/readme.md.oivault", "encrypted"),
        ])
        .collect();
    let (host, _, state) = setup(&files);
    for path in sources {
        assert!(!file_id(&state, path).is_empty());
    }
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["source"].is_null())
    );
    assert_eq!(state["graph"]["coverage"]["filesAnalyzed"], 0);
    assert!(!state.to_string().contains("node_modules/dependency"));
    assert!(!state.to_string().contains("src/readme.md.oivault"));
    assert!(host.tasks().is_empty());
    assert!(host.requests().is_empty());
}

#[test]
fn tsx_analysis_reads_alias_dependency_and_configuration_then_reuses_exact_input_cache() {
    let (host, mut plugin, catalog) = setup(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@ui/*":["src/components/*"]}}}"#,
        ),
        (
            "src/App.tsx",
            "import { Card } from '@ui/Card'; export function App(){ return <Card/>; }",
        ),
        (
            "src/components/Card.tsx",
            "export function Card(){ return <div>Card</div>; }",
        ),
        ("src/unrelated.ts", "this file should remain unread"),
    ]);
    let first = analyze(&mut plugin, &host, &catalog, "src/App.tsx");
    let paths = source_paths(&first);
    assert!(paths.contains("src/App.tsx"));
    assert!(paths.contains("src/components/Card.tsx"), "{paths:?}");
    assert!(
        paths.contains("tsconfig.json"),
        "configuration must retain source evidence"
    );
    assert!(!paths.contains("src/unrelated.ts"));
    let nodes = first["graph"]["nodes"].as_array().unwrap();
    let app = nodes.iter().find(|node| node["name"] == "App").unwrap();
    let card = nodes.iter().find(|node| node["name"] == "Card").unwrap();
    assert!(
        first["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["kind"] == "renders"
                && edge["from"] == app["id"]
                && edge["to"] == card["id"])
    );
    let cached = analyze(&mut plugin, &host, &first, "src/App.tsx");
    assert_eq!(cached["demandScope"]["cacheHit"], true);
    assert_eq!(cached["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert!(
        first["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|warning| !warning.as_str().unwrap_or("").contains("Cargo"))
    );
    assert!(host.requests().is_empty());
}

#[test]
fn alias_config_change_after_reload_invalidates_cache_and_replaces_dependency_target() {
    let (host, mut plugin, catalog) = setup(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@lib/*":["src/old/*"]}}}"#,
        ),
        (
            "src/main.ts",
            "import { value } from '@lib/value'; export function start(){ return value(); }",
        ),
        ("src/old/value.ts", "export function value(){ return 1; }"),
        ("src/new/value.ts", "export function value(){ return 2; }"),
    ]);
    let first = analyze(&mut plugin, &host, &catalog, "src/main.ts");
    assert!(source_paths(&first).contains("src/old/value.ts"));
    plugin.deactivate();
    host.add_file(
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@lib/*":["src/new/*"]}}}"#,
    );
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = request(&mut restarted, &host, "ready", json!({}));
    let fresh = analyze(&mut restarted, &host, &catalog, "src/main.ts");
    assert_eq!(fresh["demandScope"]["cacheHit"], false);
    assert_ne!(fresh["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert!(source_paths(&fresh).contains("src/new/value.ts"));
    assert!(!source_paths(&fresh).contains("src/old/value.ts"));
}

#[test]
fn typed_js_specifier_and_unsaved_editor_text_reach_graph_and_source_preview() {
    let (host, mut plugin, catalog) = setup(&[
        ("src/main.ts", "export function fromDisk() {}"),
        ("src/helper.ts", "export function helper(){ return 1; }"),
    ]);
    let unsaved =
        "import { helper } from './helper.js'; export function fromEditor(){ return helper(); }";
    host.open_editor(&format!("{ROOT}/src/main.ts"), "typescript", unsaved, &[]);
    let state = analyze(&mut plugin, &host, &catalog, "src/main.ts");
    assert!(source_paths(&state).contains("src/helper.ts"));
    let editor = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["name"] == "fromEditor")
        .unwrap();
    assert_eq!(editor["source"]["unsaved"], true);
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["name"] != "fromDisk")
    );
    let preview = request(
        &mut plugin,
        &host,
        "select-node",
        json!({"nodeId":editor["id"]}),
    );
    assert_eq!(preview["source"]["text"], unsaved);
    assert_eq!(preview["source"]["historical"], false);
}

#[test]
fn vue_and_html_follow_project_script_and_stylesheet_dependencies() {
    let (host, mut plugin, catalog) = setup(&[
        (
            "src/App.vue",
            "<script setup lang=\"ts\">import Child from './Child.vue';</script><template><Child/></template><style src=\"./theme.scss\"></style>",
        ),
        ("src/Child.vue", "<template><p>Child</p></template>"),
        (
            "src/theme.scss",
            "@import './base.scss'; .card { color: red; }",
        ),
        ("src/base.scss", "$spacing: 4px;"),
        (
            "index.html",
            "<html><head><link rel=\"stylesheet\" href=\"./src/theme.scss\"></head><body><script type=\"module\" src=\"./src/main.ts\"></script></body></html>",
        ),
        ("src/main.ts", "export const ready = true;"),
    ]);
    let vue = analyze(&mut plugin, &host, &catalog, "src/App.vue");
    let paths = source_paths(&vue);
    for path in [
        "src/App.vue",
        "src/Child.vue",
        "src/theme.scss",
        "src/base.scss",
    ] {
        assert!(paths.contains(path), "{path}: {paths:?}");
    }
    let html = analyze(&mut plugin, &host, &vue, "index.html");
    let paths = source_paths(&html);
    for path in [
        "index.html",
        "src/main.ts",
        "src/theme.scss",
        "src/base.scss",
    ] {
        assert!(paths.contains(path), "{path}: {paths:?}");
    }
}

#[test]
fn package_json_native_command_analyzes_script_directory_in_bounded_batches() {
    let (host, mut plugin, _) = setup(&[("src/start.ts", "export function start() {}")]);
    for n in 0..22 {
        host.add_file(
            &format!("src/module_{n:02}.ts"),
            &format!("export function item_{n}() {{ return {n}; }}"),
        );
    }
    host.select_paths(&[&format!("{ROOT}/package.json")]);
    plugin
        .run_command("analyze-current", &host.invocation(), None)
        .unwrap();
    let started = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(started["analysisTask"]["status"], "running");
    let finished = finish(&mut plugin, &host, &started);
    assert_eq!(finished["analysisTask"]["result"]["total"], 23);
    let paths = source_paths(&finished);
    for n in 0..22 {
        assert!(paths.contains(&format!("src/module_{n:02}.ts")));
    }
    assert!(paths.contains("src/start.ts"));
    assert!(!paths.iter().any(|path| path.ends_with(".rs")));
    assert!(host.requests().is_empty());
}

#[test]
fn full_project_task_counts_all_languages_and_keeps_source_anchors() {
    let (host, mut plugin, _) = setup(&[
        ("src/a.ts", "export function typed() {}"),
        ("src/b.js", "export function script() {}"),
        ("src/c.jsx", "export function Button(){return <button/>;}"),
        ("src/d.vue", "<template><div>Vue</div></template>"),
        ("index.html", "<main>Hello</main>"),
        ("src/e.css", ".card { color: red; }"),
        ("src/f.scss", "$space: 4px;"),
        ("src/g.less", "@space: 4px;"),
        ("src/h.styl", "body\n  color red"),
        ("src/lib.rs", "pub fn rust_function() {}"),
    ]);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let finished = finish(&mut plugin, &host, &started);
    assert_eq!(finished["analysisTask"]["result"]["total"], 10);
    assert_eq!(finished["graph"]["project"]["language"], "mixed");
    let paths = source_paths(&finished);
    for path in [
        "src/a.ts",
        "src/b.js",
        "src/c.jsx",
        "src/d.vue",
        "index.html",
        "src/e.css",
        "src/f.scss",
        "src/g.less",
        "src/h.styl",
        "src/lib.rs",
    ] {
        assert!(paths.contains(path), "{path}: {paths:?}");
    }
}

#[test]
fn stylesheet_events_invalidate_the_current_snapshot_and_stop_an_active_scan() {
    let (host, mut plugin, _) = setup(&[("src/app.css", ".card { color: red; }")]);
    for n in 0..20 {
        host.add_file(&format!("src/style_{n}.css"), ".x { margin: 0; }");
    }
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    host.add_file("src/app.css", ".card { color: blue; }");
    plugin.handle_events(
        &[Event::FilesChanged(FilesChanged {
            project: Some(ROOT.into()),
            modified: vec![format!("{ROOT}/src/app.css")],
            ..Default::default()
        })],
        &host.invocation(),
    );
    let state = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["analysisTask"]["status"], "failed");
    assert!(!host.timers().contains_key(&timer));
}

#[test]
fn native_editor_command_accepts_tsx_and_uses_the_current_editor_snapshot() {
    let (host, mut plugin, _) =
        setup(&[("src/Editor.tsx", "export function Disk(){return <div/>;}")]);
    let current = "export function EditorView(){ return <section>current</section>; }";
    host.open_editor(
        &format!("{ROOT}/src/Editor.tsx"),
        "typescriptreact",
        current,
        &[],
    );
    host.select_paths(&[]);
    plugin
        .run_command("analyze-editor-file", &host.invocation(), None)
        .unwrap();
    let state = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(state["pendingFileFocus"]["focusMode"], "file-relations");
    let nodes = state["graph"]["nodes"].as_array().unwrap();
    assert!(
        nodes
            .iter()
            .any(|node| node["name"] == "EditorView" && node["source"]["unsaved"] == true)
    );
    assert!(nodes.iter().all(|node| node["name"] != "Disk"));
}

#[test]
fn resumed_web_scan_rejects_offline_configuration_changes() {
    let (host, mut plugin, _) = setup(&[
        ("tsconfig.json", r#"{"compilerOptions":{"baseUrl":"."}}"#),
        ("src/start.ts", "export function start() {}"),
    ]);
    for n in 0..24 {
        host.add_file(&format!("src/item_{n:02}.ts"), "export function item() {}");
    }
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let partial = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(partial["analysisProgress"]["completed"], 8);
    plugin.deactivate();
    host.add_file("tsconfig.json", r#"{"compilerOptions":{"baseUrl":"src"}}"#);
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = request(&mut restarted, &host, "ready", json!({}));
    let before = host.view_messages().len();
    restarted.handle("atlas", ViewEvent::Message(json!({
        "requestId":"reject-config-resume", "type":"analysis-resume",
        "payload":{"projectId":catalog["projectId"],"projectRoot":ROOT,"expectedSnapshotId":catalog["graph"]["snapshotId"]}
    }).to_string()), &host.invocation()).unwrap();
    let reply: Value = host.view_messages()[before..]
        .iter()
        .map(|(_, raw)| serde_json::from_str::<Value>(raw).unwrap())
        .find(|reply| reply["requestId"] == "reject-config-resume")
        .unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["data"]["analysisProgress"]["completed"], 8);
    let resumed_timer = stable_id(
        "atlas-batch",
        reply["data"]["analysisTask"]["id"].as_str().unwrap(),
    );
    // Resume acknowledges immediately, then verifies at most one small input page per
    // timer. The changed configuration must fail before any new target is committed.
    for _ in 0..8 {
        let Some(event) = host.fire_timer(&resumed_timer) else {
            break;
        };
        restarted.handle_events(&[event], &host.invocation());
    }
    let failed = request(&mut restarted, &host, "ready", json!({}));
    assert_eq!(failed["analysisTask"]["status"], "failed", "{failed}");
    assert_eq!(failed["analysisTask"]["result"]["completed"], 8);
    assert_eq!(failed["analysisArchive"]["generation"], 1);
    assert_eq!(failed["analysisArchive"]["completed"], 8);
    assert!(!host.timers().contains_key(&resumed_timer));
}

#[test]
fn resumed_web_scan_validates_configuration_and_completes_the_remaining_prefix() {
    let config = r#"{"compilerOptions":{"baseUrl":"."}}"#;
    let (host, mut plugin, _) = setup(&[
        ("tsconfig.json", config),
        ("src/start.ts", "export function start() {}"),
    ]);
    for n in 0..24 {
        host.add_file(&format!("src/item_{n:02}.ts"), "export function item() {}");
    }
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    );
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let partial = request(&mut plugin, &host, "ready", json!({}));
    assert_eq!(partial["analysisProgress"]["completed"], 8);
    plugin.deactivate();
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    request(&mut restarted, &host, "ready", json!({}));
    let resumed = request(&mut restarted, &host, "analysis-resume", json!({}));
    let complete = finish(&mut restarted, &host, &resumed);
    assert_eq!(complete["analysisTask"]["result"]["completed"], 25);
    assert_eq!(complete["analysisTask"]["result"]["total"], 25);
    let nodes = complete["graph"]["nodes"].as_array().unwrap();
    assert_eq!(
        nodes.iter().filter(|node| node["kind"] == "file").count(),
        25
    );
    assert!(nodes.iter().any(|node| node["kind"] == "configuration"
        && node["source"]["path"] == "tsconfig.json"
        && node["source"]["contentHash"]
            == openidea_plugin_treedeep_atlas::model::content_hash(config)));
}

#[test]
fn directory_parse_errors_do_not_mark_script_or_configuration_inputs_complete() {
    for (source, config, diagnostic) in [
        ("export function broken(", "{}", "script-parse:"),
        ("export function valid() {}", "{", "script-config-parse:"),
    ] {
        let (host, mut plugin, _) = setup(&[("src/example.ts", source), ("tsconfig.json", config)]);
        host.add_dir("src");
        host.select_paths(&[&format!("{ROOT}/src")]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let running = request(&mut plugin, &host, "ready", json!({}));
        let timer = stable_id(
            "atlas-batch",
            running["analysisTask"]["id"].as_str().unwrap(),
        );
        plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
        let state = request(&mut plugin, &host, "ready", json!({}));
        assert_eq!(state["analysisTask"]["status"], "failed", "{state}");
        assert_eq!(state["analysisTask"]["result"]["completed"], 0, "{state}");
        assert!(
            state["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|warning| warning
                    .as_str()
                    .is_some_and(|line| line.contains(diagnostic))),
            "{state}"
        );
        assert!(!host.timers().contains_key(&timer));
        plugin.deactivate();
    }
}

#[test]
fn vue_inline_style_keeps_its_own_resolution_context_beside_same_named_script_imports() {
    for (source, script_import) in [
        (
            r#"<script setup lang="ts">import { theme } from './theme'; const value = theme();</script><template><div>{{ value }}</div></template><style lang="scss">@use './theme'; .card { color: red; }</style>"#,
            true,
        ),
        (
            r#"<template><div>static</div></template><style lang="scss">@use './theme'; .card { color: red; }</style>"#,
            false,
        ),
    ] {
        let (host, mut plugin, catalog) = setup(&[
            ("src/App.vue", source),
            ("src/theme.ts", "export function theme(){ return 'light'; }"),
            (
                "src/_theme.scss",
                "$accent: blue; .theme { color: $accent; }",
            ),
        ]);
        let state = analyze(&mut plugin, &host, &catalog, "src/App.vue");
        let paths = source_paths(&state);
        assert_eq!(paths.contains("src/theme.ts"), script_import, "{paths:?}");
        assert!(paths.contains("src/_theme.scss"), "{paths:?}");
        let style_id = file_id(&state, "src/_theme.scss");
        assert!(
            state["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["kind"] == "imports" && edge["to"] == style_id),
            "{}",
            state["graph"]
        );
        plugin.deactivate();
    }
}

#[test]
fn imported_neighbor_uses_its_own_package_and_nearest_alias_configuration() {
    let (host, mut plugin, catalog) = setup(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@feature/*":["wrong/*"]}}}"#,
        ),
        (
            "src/App.ts",
            "import { entry } from '../feature/entry'; export function app(){ return entry(); }",
        ),
        (
            "feature/package.json",
            r#"{"name":"feature-lib","version":"2.0.0"}"#,
        ),
        (
            "feature/tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@feature/*":["lib/*"]}}}"#,
        ),
        (
            "feature/entry.ts",
            "import { helper } from '@feature/util'; export function entry(){ return helper(); }",
        ),
        (
            "feature/lib/util.ts",
            "export function helper(){ return 7; }",
        ),
        (
            "wrong/util.ts",
            "export function helper(){ return 'wrong'; }",
        ),
    ]);
    let state = analyze(&mut plugin, &host, &catalog, "src/App.ts");
    let paths = source_paths(&state);
    for path in [
        "feature/package.json",
        "feature/tsconfig.json",
        "feature/lib/util.ts",
    ] {
        assert!(paths.contains(path), "{path}: {paths:?}");
    }
    assert!(!paths.contains("wrong/util.ts"), "{paths:?}");
    let packages = state["graph"]["packages"].as_array().unwrap();
    let package = packages
        .iter()
        .find(|package| package["name"] == "feature-lib")
        .unwrap();
    let nodes = state["graph"]["nodes"].as_array().unwrap();
    let helper = nodes
        .iter()
        .find(|node| node["name"] == "helper" && node["kind"] == "function")
        .unwrap();
    let entry = nodes
        .iter()
        .find(|node| node["name"] == "entry" && node["kind"] == "function")
        .unwrap();
    assert_eq!(helper["packageId"], package["id"]);
    assert!(
        state["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["kind"] == "calls"
                && edge["from"] == entry["id"]
                && edge["to"] == helper["id"])
    );
}

#[test]
fn vault_notes_follow_real_links_with_bidirectional_evidence() {
    let (host, mut plugin, catalog) = setup(&[
        (
            "首页.md",
            "# 我的文档库\n[笔记](笔记/第一篇笔记.md#摘要) · [[日记/索引|日志]]\n[附件][a]\n\n[a]: 附件/说明%20A.markdown\n\n`[代码](忽略.md)`\n```\n[[忽略]]\n```\n[外站](https://example.org/忽略.md)\n[越界](../忽略.md)\n[[重名]]\n[锁定](密文.md.oivault)",
        ),
        ("笔记/第一篇笔记.md", "## 摘要\n[返回首页](../首页.md)"),
        ("日记/索引.md", "[[第一篇笔记#摘要]]"),
        ("附件/说明 A.markdown", "附件"),
        ("甲/重名.md", "a"),
        ("乙/重名.md", "b"),
        ("忽略.md", "not linked"),
        ("密文.md.oivault", "never read"),
    ]);
    let state = analyze(&mut plugin, &host, &catalog, "首页.md");
    let paths = source_paths(&state);
    assert_eq!(paths.len(), 4, "{paths:?}");
    let edges: Vec<_> = state["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "references")
        .collect();
    let home = file_id(&state, "首页.md");
    let note = file_id(&state, "笔记/第一篇笔记.md");
    assert!(
        edges.iter().any(|e| e["from"] == home
            && e["to"] == note
            && e["source"]["excerpt"]
                .as_str()
                .unwrap()
                .contains("第一篇笔记.md#摘要")),
        "{edges:?}"
    );
    assert!(edges.iter().any(|e| e["from"] == note && e["to"] == home));
    assert_eq!(edges.len(), 5, "{edges:?}");
    assert!(host.requests().is_empty());
}

#[test]
fn vault_metadata_connects_shared_tags_and_unique_aliases() {
    let (host, mut plugin, _) = setup(&[
        (
            "首页.md",
            "---\ntags: [项目, 读书]\n---\n[[阅读记录]]\n[[歧义]]",
        ),
        (
            "笔记/一.md",
            "---\ntitle: 读书笔记\ndate: 2026-12-18\naliases: [阅读记录, 歧义]\ntags:\n  - 读书\n---\n正文",
        ),
        ("笔记/二.md", "---\naliases: [歧义]\n---\n正文"),
    ]);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let state = finish(&mut plugin, &host, &started);
    let notes = state["graph"]["nodes"].as_array().unwrap();
    let tag = notes.iter().find(|n| n["name"] == "#读书").expect("tag");
    let first = file_id(&state, "笔记/一.md");
    let home = file_id(&state, "首页.md");
    let summary = notes.iter().find(|n| n["id"] == first).unwrap()["summary"]
        .as_str()
        .unwrap();
    assert!(summary.contains("2026-12-18") && summary.contains("读书笔记"));
    let edges: Vec<_> = state["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "references")
        .collect();
    assert_eq!(edges.iter().filter(|e| e["to"] == tag["id"]).count(), 2);
    assert!(
        edges.iter().any(|e| e["from"] == home && e["to"] == first),
        "{edges:?}"
    );
    assert_eq!(edges.len(), 4);
}
