//! Java host integration: source admission, demand context, native commands and archives.
use openidea_plugin::{
    Event, FilesChanged, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    analysis::{analyze as analyze_project, analyze_batch, analyze_demand_file, source_evidence},
    model::{AnalysisConfig, Graph, InputFile, ProjectInput, content_hash, stable_id},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicUsize, Ordering},
};

const ROOT: &str = "/java-project";
const POM: &str = "<project><modelVersion>4.0.0</modelVersion><groupId>com.example</groupId><artifactId>java-demo</artifactId><version>1.2.3</version></project>";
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
    let id = format!("java-bridge-{}", NEXT.fetch_add(1, Ordering::Relaxed));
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

fn symbol<'a>(state: &'a Value, path: &str, name: &str, kind: &str) -> &'a Value {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["source"]["path"] == path && node["name"] == name && node["kind"] == kind)
        .unwrap_or_else(|| panic!("missing {kind} {path}::{name}: {}", state["graph"]))
}

fn analyze(plugin: &mut Main, host: &MockHost, state: &Value, path: &str) -> Value {
    request(
        plugin,
        host,
        "analyze-scope",
        json!({"nodeId":file_id(state,path)}),
    )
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

fn add_many_java(host: &MockHost, count: usize) {
    for index in 0..count {
        host.add_file(
            &format!("src/main/java/demo/Item{index:02}.java"),
            &format!("package demo; public class Item{index:02} {{ public static int value() {{ return {index}; }} }}"),
        );
    }
}

fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: ROOT.into(),
        project_id: stable_id("project", ROOT),
        files,
        ..Default::default()
    }
}

fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}

#[test]
fn discovery_lists_java_without_parsing_or_admitting_generated_sources() {
    let path = "src/main/java/demo/App.java";
    let (_, _, state) = setup(&[
        ("pom.xml", POM),
        (
            path,
            "this is not valid Java and must not be parsed while listing",
        ),
        ("target/generated-sources/Generated.java", "excluded"),
        (".gradle/cache/Generated.java", "excluded"),
        ("build/generated/Generated.java", "excluded"),
        ("src/main/kotlin/Other.unsupported", "unsupported"),
    ]);
    assert!(!file_id(&state, path).is_empty());
    let nodes = state["graph"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().all(|node| node["source"].is_null()));
    assert_eq!(state["graph"]["coverage"]["filesAnalyzed"], 0);
    for excluded in [
        "target/generated-sources",
        ".gradle/cache",
        "build/generated",
        "Other.unsupported",
    ] {
        assert!(
            !state.to_string().contains(excluded),
            "unexpected {excluded}"
        );
    }
}

#[test]
fn demand_java_resolves_explicit_import_and_same_package_and_reuses_the_cache() {
    let app = "src/main/java/demo/App.java";
    let peer = "src/main/java/demo/Peer.java";
    let helper = "src/main/java/util/Helper.java";
    let (host, mut plugin, catalog) = setup(&[
        ("pom.xml", POM),
        (
            app,
            "package demo; import util.Helper; public class App { public static int run() { return Helper.work() + Peer.value(); } }",
        ),
        (
            peer,
            "package demo; public class Peer { public static int value() { return 2; } }",
        ),
        (
            helper,
            "package util; public class Helper { public static int work() { return 1; } }",
        ),
        (
            "src/main/java/other/Helper.java",
            "package other; public class Helper { public static int work() { return 3; } }",
        ),
    ]);
    let first = analyze(&mut plugin, &host, &catalog, app);
    let paths = source_paths(&first);
    for path in [app, peer, helper, "pom.xml"] {
        assert!(paths.contains(path), "{path}: {paths:?}");
    }
    assert!(
        !paths.contains("src/main/java/other/Helper.java"),
        "{paths:?}"
    );
    let run = symbol(&first, app, "run", "method");
    for (path, name) in [(peer, "value"), (helper, "work")] {
        let target = symbol(&first, path, name, "method");
        let edges = first["graph"]["edges"].as_array().unwrap();
        let edge = edges
            .iter()
            .find(|edge| {
                edge["kind"] == "calls" && edge["from"] == run["id"] && edge["to"] == target["id"]
            })
            .unwrap_or_else(|| panic!("missing call to {path}::{name}: {edges:?}"));
        assert_eq!(edge["confidence"], "candidate");
    }
    assert_eq!(
        symbol(&first, app, "App", "class")["source"]["package"]["manifestPath"],
        "pom.xml"
    );
    let cached = analyze(&mut plugin, &host, &first, app);
    assert_eq!(cached["demandScope"]["cacheHit"], true);
    assert_eq!(cached["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert!(host.requests().is_empty());
    plugin.deactivate();
}

#[test]
fn native_maven_and_gradle_manifest_commands_select_the_package() {
    for (manifest, text) in [
        ("pom.xml", POM),
        ("build.gradle", "group = 'com.example'\nversion = '1.2.3'\n"),
        (
            "build.gradle.kts",
            "group = \"com.example\"\nversion = \"1.2.3\"\n",
        ),
        ("settings.gradle", "rootProject.name = 'java-demo'\n"),
        ("settings.gradle.kts", "rootProject.name = \"java-demo\"\n"),
    ] {
        let (host, mut plugin, _) = setup(&[
            (manifest, text),
            (
                "src/main/java/demo/Api.java",
                "package demo; public class Api { public static int ping() { return 1; } }",
            ),
        ]);
        host.select_paths(&[&format!("{ROOT}/{manifest}")]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let started = request(&mut plugin, &host, "ready", json!({}));
        assert_eq!(
            started["analysisTask"]["status"], "running",
            "{manifest}: {started}"
        );
        let done = finish(&mut plugin, &host, &started);
        assert_eq!(done["analysisTask"]["result"]["total"], 1, "{manifest}");
        assert_eq!(done["analysisTask"]["result"]["completed"], 1, "{manifest}");
        symbol(&done, "src/main/java/demo/Api.java", "Api", "class");
        assert!(source_paths(&done).contains(manifest), "{manifest}");
        assert!(host.requests().is_empty());
        plugin.deactivate();
    }
}

#[test]
fn native_java_editor_uses_unsaved_source_dependencies_and_exact_preview() {
    let path = "src/main/java/demo/Editor.java";
    let current = "// 中文 🙂\r\npackage demo;\r\nimport util.Helper;\r\npublic class Editor { public int current() { return Helper.work(); } }\r\n";
    let (host, mut plugin, _) = setup(&[
        ("pom.xml", POM),
        (
            path,
            "package demo; public class Editor { public int fromDisk() { return 0; } }",
        ),
        (
            "src/main/java/util/Helper.java",
            "package util; public class Helper { public static int work() { return 1; } }",
        ),
    ]);
    host.open_editor(&format!("{ROOT}/{path}"), "java", current, &[]);
    host.select_paths(&[]);
    plugin
        .run_command("analyze-editor-file", &host.invocation(), None)
        .unwrap();
    let state = request(&mut plugin, &host, "ready", json!({}));
    let method = symbol(&state, path, "current", "method");
    assert_eq!(method["source"]["unsaved"], true);
    assert_eq!(method["source"]["contentHash"], content_hash(current));
    assert_eq!(method["source"]["range"]["start"]["line"], 3);
    assert!(
        state["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["name"] != "fromDisk")
    );
    assert!(source_paths(&state).contains("src/main/java/util/Helper.java"));
    let preview = request(
        &mut plugin,
        &host,
        "select-node",
        json!({"nodeId":method["id"]}),
    );
    assert_eq!(preview["source"]["text"], current);
    assert_eq!(preview["source"]["historical"], false);
    plugin.deactivate();
}

#[test]
fn java_project_resumes_and_finishes_more_than_one_batch_without_duplicates() {
    let (host, mut plugin, _) = setup(&[("pom.xml", POM)]);
    add_many_java(&host, 41);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = timer_id(&started);
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let partial = request(&mut plugin, &host, "ready", json!({}));
    let completed = partial["analysisProgress"]["completed"].as_u64().unwrap();
    assert!(completed > 0 && completed < 41, "{partial}");
    plugin.deactivate();
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    request(&mut restarted, &host, "ready", json!({}));
    let resumed = request(&mut restarted, &host, "analysis-resume", json!({}));
    let done = finish(&mut restarted, &host, &resumed);
    assert_eq!(done["analysisTask"]["result"]["total"], 41);
    assert_eq!(done["analysisTask"]["result"]["completed"], 41);
    assert_eq!(done["graph"]["project"]["language"], "java");
    let mut paths = BTreeMap::<String, usize>::new();
    for node in done["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "file")
    {
        // The resident reading window may contain catalog placeholders for archived files.
        let path = node["source"]["path"]
            .as_str()
            .or_else(|| node["pendingSource"]["path"].as_str())
            .unwrap_or_else(|| panic!("file without source/catalog identity: {node}"));
        *paths.entry(path.into()).or_default() += 1;
    }
    assert_eq!(paths.len(), 41);
    assert!(paths.values().all(|count| *count == 1), "{paths:?}");
    assert!(host.requests().is_empty());
    restarted.deactivate();
}

#[test]
fn java_manifest_events_invalidate_an_active_scan() {
    for (manifest, text, changed) in [
        (
            "pom.xml",
            POM,
            "<project><groupId>com.example</groupId><artifactId>java-demo</artifactId><version>2.0.0</version></project>",
        ),
        (
            "build.gradle.kts",
            "group = \"com.example\"\nversion = \"1.0.0\"\n",
            "group = \"com.example\"\nversion = \"2.0.0\"\n",
        ),
    ] {
        let (host, mut plugin, _) = setup(&[(manifest, text)]);
        add_many_java(&host, 41);
        let started = request(&mut plugin, &host, "analyze-project", json!({}));
        let timer = timer_id(&started);
        plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
        host.add_file(manifest, changed);
        plugin.handle_events(
            &[Event::FilesChanged(FilesChanged {
                project: Some(ROOT.into()),
                modified: vec![format!("{ROOT}/{manifest}")],
                ..Default::default()
            })],
            &host.invocation(),
        );
        let state = request(&mut plugin, &host, "ready", json!({}));
        assert_eq!(
            state["analysisTask"]["status"], "failed",
            "{manifest}: {state}"
        );
        assert!(!host.timers().contains_key(&timer));
        plugin.deactivate();
    }
}

#[test]
fn resumed_java_scan_rejects_an_offline_manifest_change_before_advancing() {
    let (host, mut plugin, _) = setup(&[("pom.xml", POM)]);
    add_many_java(&host, 41);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let timer = timer_id(&started);
    plugin.handle_events(&[host.fire_timer(&timer).unwrap()], &host.invocation());
    let partial = request(&mut plugin, &host, "ready", json!({}));
    let completed = partial["analysisProgress"]["completed"].clone();
    assert!(completed.as_u64().unwrap() > 0);
    plugin.deactivate();
    host.add_file("pom.xml", &POM.replace("1.2.3", "2.0.0"));
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    request(&mut restarted, &host, "ready", json!({}));
    let resumed = request(&mut restarted, &host, "analysis-resume", json!({}));
    let timer = timer_id(&resumed);
    for _ in 0..16 {
        let Some(event) = host.fire_timer(&timer) else {
            break;
        };
        restarted.handle_events(&[event], &host.invocation());
    }
    let failed = request(&mut restarted, &host, "ready", json!({}));
    assert_eq!(failed["analysisTask"]["status"], "failed", "{failed}");
    assert_eq!(failed["analysisTask"]["result"]["completed"], completed);
    assert_eq!(failed["analysisArchive"]["completed"], completed);
    assert!(!host.timers().contains_key(&timer));
    restarted.deactivate();
}

#[test]
fn maven_manifest_change_after_reload_invalidates_demand_cache_and_package_identity() {
    let path = "src/main/java/demo/App.java";
    let (host, mut plugin, catalog) = setup(&[
        ("pom.xml", POM),
        (
            path,
            "package demo; public class App { public static int run() { return 1; } }",
        ),
    ]);
    let first = analyze(&mut plugin, &host, &catalog, path);
    assert_eq!(
        symbol(&first, path, "App", "class")["source"]["package"]["version"],
        "1.2.3"
    );
    plugin.deactivate();
    host.add_file("pom.xml", &POM.replace("1.2.3", "2.0.0"));
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = request(&mut restarted, &host, "ready", json!({}));
    let fresh = analyze(&mut restarted, &host, &catalog, path);
    assert_eq!(fresh["demandScope"]["cacheHit"], false);
    assert_ne!(fresh["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    assert_eq!(
        symbol(&fresh, path, "App", "class")["source"]["package"]["version"],
        "2.0.0"
    );
    assert!(source_paths(&fresh).contains("pom.xml"));
    restarted.deactivate();
}

#[test]
fn java_and_maven_parse_errors_never_mark_the_target_complete() {
    for (source, manifest, diagnostic) in [
        (
            "package demo; public class Broken { public void missing(",
            POM,
            "java-parse:",
        ),
        (
            "package demo; public class Broken {}",
            "<project><artifactId>broken",
            "java-config-parse:",
        ),
    ] {
        let (host, mut plugin, _) = setup(&[
            ("pom.xml", manifest),
            ("src/main/java/demo/Broken.java", source),
        ]);
        host.select_paths(&[&format!("{ROOT}/pom.xml")]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let running = request(&mut plugin, &host, "ready", json!({}));
        let timer = timer_id(&running);
        for _ in 0..8 {
            let Some(event) = host.fire_timer(&timer) else {
                break;
            };
            plugin.handle_events(&[event], &host.invocation());
        }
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
            "{diagnostic}: {state}"
        );
        assert!(!host.timers().contains_key(&timer));
        plugin.deactivate();
    }
}

#[test]
fn old_web_analysis_semantics_are_not_merged_into_a_new_java_scope() {
    let (host, mut plugin, catalog) = setup(&[
        ("package.json", r#"{"name":"web-demo","version":"1.0.0"}"#),
        ("legacy.ts", "export function legacy() { return 1; }"),
    ]);
    analyze(&mut plugin, &host, &catalog, "legacy.ts");
    let project = host.invocation().project().unwrap();
    let fragments = project
        .find_files(".atlas/cache/demand-*.json", 20)
        .unwrap();
    assert_eq!(fragments.len(), 1);
    let record: Value = serde_json::from_str(&project.read_file(&fragments[0]).unwrap()).unwrap();
    let mut old = record["graph"].clone();
    let config: AnalysisConfig = serde_json::from_value(old["config"].clone()).unwrap();
    let old_fingerprint = stable_id(
        "analysis-config",
        &format!(
            "atlas-multilanguage-oxc-0.162-v2\0{}",
            serde_json::to_string(&config).unwrap()
        ),
    );
    let mut marked = false;
    for field in ["nodes", "edges"] {
        for record in old[field].as_array_mut().unwrap() {
            if record["source"].is_object() {
                record["source"]["analysisConfig"] = json!(old_fingerprint);
            }
            if field == "nodes" && record["name"] == "legacy" {
                record["name"] = json!("old_semantics_marker");
                marked = true;
            }
        }
    }
    assert!(marked);
    let old_text = old.to_string();
    project
        .write_file(".atlas/cache/graph.json", &old_text)
        .unwrap();
    plugin.deactivate();
    host.add_file(
        "Fresh.java",
        "public class Fresh { public void current() {} }",
    );
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = request(&mut restarted, &host, "ready", json!({}));
    assert_eq!(
        project.read_file(".atlas/cache/graph.json").unwrap(),
        old_text
    );
    let fresh = analyze(&mut restarted, &host, &catalog, "Fresh.java");
    symbol(&fresh, "Fresh.java", "Fresh", "class");
    assert!(
        fresh["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["name"] != "old_semantics_marker")
    );
    restarted.deactivate();
}

#[test]
fn mixed_full_scan_retains_each_source_language_once() {
    let (host, mut plugin, _) = setup(&[
        ("pom.xml", POM),
        (
            "src/main/java/demo/App.java",
            "package demo; public class App {}",
        ),
        (
            "Cargo.toml",
            "[package]\nname='backend'\nversion='1.0.0'\nedition='2024'\n",
        ),
        ("src/lib.rs", "pub fn backend() {}"),
        (
            "web/package.json",
            r#"{"name":"frontend","version":"1.0.0"}"#,
        ),
        ("web/main.ts", "export function frontend() {}"),
    ]);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let done = finish(&mut plugin, &host, &started);
    assert_eq!(done["analysisTask"]["result"]["total"], 3);
    assert_eq!(done["graph"]["project"]["language"], "mixed");
    let nodes = done["graph"]["nodes"].as_array().unwrap();
    for path in ["src/main/java/demo/App.java", "src/lib.rs", "web/main.ts"] {
        assert_eq!(
            nodes
                .iter()
                .filter(|node| node["kind"] == "file" && node["source"]["path"] == path)
                .count(),
            1,
            "{path}"
        );
    }
    symbol(&done, "src/main/java/demo/App.java", "App", "class");
    symbol(&done, "src/lib.rs", "backend", "function");
    symbol(&done, "web/main.ts", "frontend", "function");
    plugin.deactivate();
}

fn java_identity(graph: &Graph, path: &str) -> Value {
    let class = graph
        .nodes
        .iter()
        .find(|node| {
            node.name == "Shared"
                && node.kind == "class"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == path)
        })
        .unwrap();
    json!({"id":class.id,"packageId":class.package_id,"package":class.source.as_ref().unwrap().package})
}

#[test]
fn java_identity_is_stable_between_mixed_batches_and_focused_analysis() {
    let path = "src/main/java/demo/Shared.java";
    for manifest in [None, Some(POM)] {
        let mut java_files = vec![file(
            path,
            "package demo; public class Shared { public static int value() { return 1; } }",
        )];
        if let Some(manifest) = manifest {
            java_files.push(file("pom.xml", manifest));
        }
        let java = input(java_files.clone());
        let mut mixed = java_files;
        mixed.extend([
            file(
                "Cargo.toml",
                "[package]\nname='a-different-workspace-display-name'\nversion='1.0.0'\n",
            ),
            file("src/lib.rs", "pub fn backend() {}"),
            file(
                "web/package.json",
                r#"{"name":"web-demo","version":"1.0.0"}"#,
            ),
            file("web/main.ts", "export function frontend() {}"),
        ]);
        let mixed = input(mixed);
        let full = analyze_project(&mixed).unwrap();
        let batch = analyze_batch(&java, &[path.into()]).unwrap();
        let focused = analyze_demand_file(&mixed, path).unwrap();
        assert_eq!(java_identity(&full, path), java_identity(&batch, path));
        assert_eq!(java_identity(&full, path), java_identity(&focused, path));
        for graph in [&full, &batch, &focused] {
            assert!(
                graph.coverage.errors.is_empty(),
                "{:?}",
                graph.coverage.errors
            );
            assert_eq!(
                graph
                    .nodes
                    .iter()
                    .filter(|node| node.kind == "file"
                        && node
                            .source
                            .as_ref()
                            .is_some_and(|source| source.path == path))
                    .count(),
                1
            );
        }
    }
}

#[test]
fn java_source_evidence_retains_build_identity_and_does_not_parse_java() {
    let path = "module/src/main/java/demo/Shared.java";
    let source = input(vec![
        file("module/pom.xml", POM),
        file(path, "package demo; public class Shared {}"),
        file(
            "package.json",
            r#"{"name":"unrelated-web","version":"9.9.9"}"#,
        ),
    ]);
    let parsed = analyze_demand_file(&source, path).unwrap();
    let evidence = source_evidence(&source).unwrap();
    let anchor = |graph: &Graph| {
        graph
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .find(|source| source.path == path && source.kind == "file")
            .unwrap()
            .clone()
    };
    assert_eq!(anchor(&evidence).package, anchor(&parsed).package);
    assert_eq!(anchor(&evidence).package.manifest_path, "module/pom.xml");
    assert_eq!(anchor(&evidence).content_hash, anchor(&parsed).content_hash);
    assert_eq!(evidence.coverage.files_analyzed, 0);
    assert!(
        evidence
            .nodes
            .iter()
            .filter(|node| node.kind == "file")
            .all(|node| node.source_evidence_only)
    );
    assert!(evidence.edges.iter().all(|edge| edge.kind == "contains"));

    let mut invalid = source;
    invalid
        .files
        .iter_mut()
        .find(|file| file.path == path)
        .unwrap()
        .text = "class Broken { void broken( ".repeat(100);
    let raw = source_evidence(&invalid).unwrap();
    assert_eq!(raw.coverage.files_analyzed, 0);
    assert!(
        raw.coverage
            .errors
            .iter()
            .all(|message| !message.starts_with("java-parse:"))
    );
    assert!(
        raw.nodes
            .iter()
            .all(|node| !matches!(node.kind.as_str(), "class" | "method"))
    );
}
