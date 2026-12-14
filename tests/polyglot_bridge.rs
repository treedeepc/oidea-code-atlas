//! Mock-host coverage of discovery, demand context, caches and scheduled analysis for fifteen languages.
use openidea_plugin::{
    Event, FilesChanged, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    analysis::analyze_batch,
    model::{InputFile, ProjectInput, stable_id},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicUsize, Ordering},
};
const ROOT: &str = "/polyglot-project";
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
    let id = format!("polyglot-{}", NEXT.fetch_add(1, Ordering::Relaxed));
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
                || (node["source"]["path"] == path && node["kind"] == "file")
        })
        .unwrap_or_else(|| panic!("missing {path}: {state}"))["id"]
        .as_str()
        .unwrap()
        .into()
}
fn symbol<'a>(state: &'a Value, path: &str, name: &str) -> &'a Value {
    state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["source"]["path"] == path && node["name"] == name)
        .unwrap_or_else(|| panic!("missing {path}::{name}: {}", state["graph"]))
}
fn analyze(plugin: &mut Main, host: &MockHost, state: &Value, path: &str) -> Value {
    request(
        plugin,
        host,
        "analyze-scope",
        json!({"nodeId":file_id(state,path)}),
    )
}
fn finish(plugin: &mut Main, host: &MockHost, start: &Value) -> Value {
    let timer = stable_id("atlas-batch", start["analysisTask"]["id"].as_str().unwrap());
    for _ in 0..128 {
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
fn has_call(state: &Value, path: &str, from: &str, helper: &str, to: &str) -> bool {
    let nodes = state["graph"]["nodes"].as_array().unwrap();
    state["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|edge| {
            edge["kind"] == "calls"
                && nodes.iter().any(|node| {
                    node["id"] == edge["from"]
                        && node["source"]["path"] == path
                        && node["name"] == from
                })
                && nodes.iter().any(|node| {
                    node["id"] == edge["to"]
                        && node["source"]["path"] == helper
                        && node["name"] == to
                })
        })
}
struct Case {
    language: &'static str,
    manifest: &'static str,
    config: &'static str,
    path: &'static str,
    source: &'static str,
    helper: &'static str,
    helper_source: &'static str,
    run: &'static str,
    work: &'static str,
}
fn cases() -> Vec<Case> {
    vec![
        Case {
            language: "python",
            manifest: "pyproject.toml",
            config: "[project]\nname='poly-first'\nversion='1.0'\n",
            path: "src/main.py",
            source: "from .helper import work\ndef run():\n    work()\n",
            helper: "src/helper.py",
            helper_source: "def work():\n    pass\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "go",
            manifest: "go.mod",
            config: "module example.com/poly-first\n",
            path: "main.go",
            source: "package app\nfunc run(){ work() }\n",
            helper: "helper.go",
            helper_source: "package app\nfunc work(){}\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "php",
            manifest: "composer.json",
            config: r#"{"name":"vendor/poly-first","version":"1.0"}"#,
            path: "src/Main.php",
            source: "<?php namespace Demo; function run(){ work(); }",
            helper: "src/Helper.php",
            helper_source: "<?php namespace Demo; function work(){}",
            run: "run",
            work: "work",
        },
        Case {
            language: "csharp",
            manifest: "App.csproj",
            config: "<Project><PropertyGroup><AssemblyName>poly-first</AssemblyName><Version>1.0</Version></PropertyGroup></Project>",
            path: "src/Main.cs",
            source: "namespace Demo; class App { public void Run(){ Helper.Work(); } }",
            helper: "src/Helper.cs",
            helper_source: "namespace Demo; public static class Helper { public static void Work(){} }",
            run: "Run",
            work: "Work",
        },
        Case {
            language: "c",
            manifest: "CMakeLists.txt",
            config: "project(poly-first VERSION 1.0 LANGUAGES C)\n",
            path: "main.c",
            source: "#include \"helper.h\"\nint run(void){ return work(); }\n",
            helper: "helper.h",
            helper_source: "int work(void);\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "cpp",
            manifest: "CMakeLists.txt",
            config: "project(poly-first VERSION 1.0 LANGUAGES CXX)\n",
            path: "main.cpp",
            source: "#include \"helper.hpp\"\nint run(){ return util::work(); }\n",
            helper: "helper.hpp",
            helper_source: "namespace util { int work(); }\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "dart",
            manifest: "pubspec.yaml",
            config: "name: poly_first\nversion: 1.0.0\n",
            path: "lib/main.dart",
            source: "import 'helper.dart';\nvoid run(){ work(); }\n",
            helper: "lib/helper.dart",
            helper_source: "void work() {}\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "swift",
            manifest: "Package.swift",
            config: "import PackageDescription\nlet package = Package(name: \"poly-first\")\n",
            path: "Sources/main.swift",
            source: "func run(){ work() }\n",
            helper: "Sources/helper.swift",
            helper_source: "func work() {}\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "elixir",
            manifest: "mix.exs",
            config: "defmodule Demo.MixProject do\n use Mix.Project\n def project, do: [app: :poly_first, version: \"1.0.0\"]\nend\n",
            path: "lib/main.ex",
            source: "defmodule Demo do\n alias Helper\n def run(), do: Helper.work()\nend\n",
            helper: "lib/helper.ex",
            helper_source: "defmodule Helper do\n def work(), do: 1\nend\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "haskell",
            manifest: "demo.cabal",
            config: "cabal-version: 3.0\nname: poly-first\nversion: 1.0.0\n",
            path: "src/Main.hs",
            source: "module Main where\nimport Helper\nrun x = work x\n",
            helper: "src/Helper.hs",
            helper_source: "module Helper where\nwork x = x\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "scala",
            manifest: "build.sbt",
            config: "name := \"poly-first\"\nversion := \"1.0.0\"\n",
            path: "src/Main.scala",
            source: "object Main { def run(): Unit = Helper.work() }\n",
            helper: "src/Helper.scala",
            helper_source: "object Helper { def work(): Unit = {} }\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "ruby",
            manifest: "Gemfile",
            config: "source \"https://rubygems.org\"\ngem \"poly-first\"\n",
            path: "lib/main.rb",
            source: "require_relative 'helper'\ndef run\n work()\nend\n",
            helper: "lib/helper.rb",
            helper_source: "def work\n 1\nend\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "odin",
            manifest: "ols.json",
            config: r#"{"collections":[{"name":"poly-first","path":"../shared"}]}"#,
            path: "main.odin",
            source: "package app\nrun :: proc(){work()}\n",
            helper: "helper.odin",
            helper_source: "package app\nwork :: proc(){}\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "zig",
            manifest: "build.zig.zon",
            config: ".{ .name = .poly_first, .version = \"1.0.0\" }\n",
            path: "main.zig",
            source: "const helper=@import(\"helper.zig\"); pub fn run() void {helper.work();}\n",
            helper: "helper.zig",
            helper_source: "pub fn work() void {}\n",
            run: "run",
            work: "work",
        },
        Case {
            language: "objc",
            manifest: "Podfile",
            config: "target 'poly-first' do\n pod 'AFNetworking'\nend\n",
            path: "main.m",
            source: "#import \"Worker.h\"\nint run(void){return [Worker work];}\n",
            helper: "Worker.h",
            helper_source: "@interface Worker\n+ (int)work;\n@end\n",
            run: "run",
            work: "work",
        },
    ]
}
#[test]
fn discovery_admits_all_extensions_without_parsing_or_loading_generated_files() {
    let (_host, mut plugin, state) = setup(&[
        ("a.py", "unfinished"),
        ("a.pyi", "unfinished"),
        ("a.pyw", "unfinished"),
        ("a.go", "unfinished"),
        ("a.php", "unfinished"),
        ("a.cs", "unfinished"),
        ("a.c", "unfinished"),
        ("a.h", "unfinished"),
        ("a.cpp", "unfinished"),
        ("a.hpp", "unfinished"),
        ("a.cc", "unfinished"),
        ("a.cxx", "unfinished"),
        ("a.dart", "unfinished"),
        ("a.swift", "unfinished"),
        ("a.ex", "unfinished"),
        ("a.exs", "unfinished"),
        ("a.hs", "unfinished"),
        ("a.lhs", "unfinished"),
        ("a.scala", "unfinished"),
        ("a.sc", "unfinished"),
        ("a.rb", "unfinished"),
        ("a.rake", "unfinished"),
        ("a.gemspec", "unfinished"),
        ("a.odin", "unfinished"),
        ("a.zig", "unfinished"),
        ("a.m", "unfinished"),
        ("a.mm", "unfinished"),
        ("Rakefile", "unfinished"),
        ("vendor/third.php", "excluded"),
        (".venv/third.py", "excluded"),
        ("__pycache__/third.py", "excluded"),
        ("obj/Generated.cs", "excluded"),
        ("bin/Generated.cs", "excluded"),
        ("venv/third.py", "excluded"),
        (".dart_tool/generated.dart", "excluded"),
        (".build/Generated.swift", "excluded"),
        ("_build/generated.ex", "excluded"),
        ("deps/third.ex", "excluded"),
        (".stack-work/generated.hs", "excluded"),
        (".bundle/third.rb", "excluded"),
        (".zig-cache/generated.zig", "excluded"),
        ("zig-out/generated.zig", "excluded"),
        ("src/bin/tool.rs", "fn main() {}"),
    ]);
    for path in [
        "a.py",
        "a.pyi",
        "a.pyw",
        "a.go",
        "a.php",
        "a.cs",
        "a.c",
        "a.h",
        "a.cpp",
        "a.hpp",
        "a.cc",
        "a.cxx",
        "a.dart",
        "a.swift",
        "a.ex",
        "a.exs",
        "a.hs",
        "a.lhs",
        "a.scala",
        "a.sc",
        "a.rb",
        "a.rake",
        "a.gemspec",
        "a.odin",
        "a.zig",
        "a.m",
        "a.mm",
        "Rakefile",
        "src/bin/tool.rs",
    ] {
        assert!(!file_id(&state, path).is_empty());
    }
    let nodes = state["graph"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().all(|node| node["source"].is_null()));
    assert_eq!(state["graph"]["coverage"]["filesAnalyzed"], 0);
    for path in [
        "vendor/third.php",
        ".venv/third.py",
        "__pycache__/third.py",
        "obj/Generated.cs",
        "bin/Generated.cs",
        "venv/third.py",
        ".dart_tool/generated.dart",
        ".build/Generated.swift",
        "_build/generated.ex",
        "deps/third.ex",
        ".stack-work/generated.hs",
        ".bundle/third.rb",
        ".zig-cache/generated.zig",
        "zig-out/generated.zig",
    ] {
        assert!(
            !nodes.iter().any(|n| n["pendingSource"]["path"] == path),
            "unexpected {path}"
        );
    }
    plugin.deactivate();
}
#[test]
fn demand_analysis_loads_real_neighbor_declarations_and_reuses_each_language_cache() {
    for case in cases() {
        let (host, mut plugin, catalog) = setup(&[
            (case.manifest, case.config),
            (case.path, case.source),
            (case.helper, case.helper_source),
        ]);
        let first = analyze(&mut plugin, &host, &catalog, case.path);
        assert!(
            has_call(&first, case.path, case.run, case.helper, case.work),
            "{}: {}",
            case.language,
            first["graph"]
        );
        assert_eq!(
            symbol(&first, case.path, case.run)["source"]["package"]["manifestPath"],
            case.manifest
        );
        assert!(
            first["graph"]["coverage"]["filesAnalyzed"]
                .as_u64()
                .unwrap()
                >= 2,
            "{}: {first}",
            case.language
        );
        let cached = analyze(&mut plugin, &host, &first, case.path);
        assert_eq!(
            cached["demandScope"]["cacheHit"], true,
            "{}: {cached}",
            case.language
        );
        assert_eq!(cached["graph"]["snapshotId"], first["graph"]["snapshotId"]);
        assert!(host.requests().is_empty());
        plugin.deactivate();
    }
}
#[test]
fn batch_context_files_are_not_reported_as_completed_targets() {
    for case in cases() {
        let files = vec![
            (case.manifest, case.config),
            (case.path, case.source),
            (case.helper, case.helper_source),
        ];
        let input = ProjectInput {
            root: ROOT.into(),
            project_id: stable_id("project", ROOT),
            files: files
                .iter()
                .map(|(path, text)| InputFile {
                    path: (*path).into(),
                    text: (*text).into(),
                    unsaved: false,
                })
                .collect(),
            ..Default::default()
        };
        let graph = analyze_batch(&input, &[case.path.into()]).unwrap();
        let neighbor = graph
            .nodes
            .iter()
            .find(|n| n.kind == "file" && n.source.as_ref().is_some_and(|s| s.path == case.helper))
            .unwrap();
        assert!(neighbor.analysis_context_only, "{}", case.language);
        assert_eq!(
            graph.coverage.files_analyzed, 1,
            "{}: {:?}",
            case.language, graph.coverage
        );
        assert!(
            graph
                .edges
                .iter()
                .filter(|e| e.kind != "contains" && e.kind != "declares-dependency")
                .all(|e| e.source.as_ref().is_none_or(|s| s.path != case.helper))
        );
    }
}
#[test]
fn selecting_native_project_manifests_runs_the_correct_language_package() {
    for case in cases() {
        let (host, mut plugin, _) = setup(&[
            (case.manifest, case.config),
            (case.path, case.source),
            (case.helper, case.helper_source),
        ]);
        host.select_paths(&[&format!("{ROOT}/{}", case.manifest)]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let started = request(&mut plugin, &host, "ready", json!({}));
        let done = finish(&mut plugin, &host, &started);
        assert_eq!(
            done["analysisTask"]["result"]["total"], 2,
            "{}: {done}",
            case.language
        );
        assert_eq!(
            done["analysisTask"]["result"]["completed"], 2,
            "{}: {done}",
            case.language
        );
        assert!(
            has_call(&done, case.path, case.run, case.helper, case.work),
            "{}: {done}",
            case.language
        );
        assert!(host.requests().is_empty());
        plugin.deactivate();
    }
}
#[test]
fn manifest_changes_after_reload_invalidate_cached_source_identity() {
    for case in cases() {
        let (host, mut plugin, catalog) = setup(&[
            (case.manifest, case.config),
            (case.path, case.source),
            (case.helper, case.helper_source),
        ]);
        let first = analyze(&mut plugin, &host, &catalog, case.path);
        plugin.deactivate();
        host.add_file(
            case.manifest,
            &case
                .config
                .replace("poly-first", "poly-second")
                .replace("poly_first", "poly_second"),
        );
        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let catalog = request(&mut restarted, &host, "ready", json!({}));
        let fresh = analyze(&mut restarted, &host, &catalog, case.path);
        assert_eq!(
            fresh["demandScope"]["cacheHit"], false,
            "{}: {fresh}",
            case.language
        );
        assert_ne!(fresh["graph"]["snapshotId"], first["graph"]["snapshotId"]);
        // Gemfile and OLS have no package-name field; their file hash still invalidates the cache.
        if !matches!(case.language, "ruby" | "odin") {
            assert!(
                symbol(&fresh, case.path, case.run)["source"]["package"]["name"]
                    .as_str()
                    .unwrap()
                    .replace('_', "-")
                    .contains("poly-second"),
                "{}: {fresh}",
                case.language
            );
        }
        restarted.deactivate();
    }
}
#[test]
fn xcode_bundle_manifest_owns_external_sources_and_invalidates_demand_cache() {
    let path = "ios/main.m";
    let manifest = "ios/Demo.xcodeproj/project.pbxproj";
    let config = r#"// !$*UTF8*$!
{
 archiveVersion = 1;
 objects = {
  ABC = { isa = XCBuildConfiguration; buildSettings = { MARKETING_VERSION = 1.2.3; }; };
 };
}
"#;
    let (host, mut plugin, catalog) =
        setup(&[(manifest, config), (path, "int run(void){return 1;}\n")]);
    let first = analyze(&mut plugin, &host, &catalog, path);
    let package = &symbol(&first, path, "run")["source"]["package"];
    assert_eq!(package["manifestPath"], manifest);
    assert_eq!(package["name"], "Demo");
    assert_eq!(package["version"], "1.2.3");
    // Coverage includes the parsed static manifest as well as the source file.
    assert_eq!(first["graph"]["coverage"]["filesAnalyzed"], 2);

    let cached = analyze(&mut plugin, &host, &first, path);
    assert_eq!(cached["demandScope"]["cacheHit"], true);
    assert_eq!(cached["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    plugin.deactivate();

    // The manifest is outside the source's ancestors as a file, but must
    // participate in its demand input fingerprint and persisted-cache check.
    host.add_file(manifest, &config.replace("1.2.3", "2.3.4"));
    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let catalog = request(&mut restarted, &host, "ready", json!({}));
    let fresh = analyze(&mut restarted, &host, &catalog, path);
    assert_eq!(fresh["demandScope"]["cacheHit"], false);
    assert_ne!(fresh["graph"]["snapshotId"], first["graph"]["snapshotId"]);
    let package = &symbol(&fresh, path, "run")["source"]["package"];
    assert_eq!(package["manifestPath"], manifest);
    assert_eq!(package["name"], "Demo");
    assert_eq!(package["version"], "2.3.4");
    assert!(host.requests().is_empty());
    restarted.deactivate();
}

#[test]
fn newly_discovered_neighbor_invalidates_cached_missing_dependency() {
    for case in cases() {
        let (host, mut plugin, catalog) =
            setup(&[(case.manifest, case.config), (case.path, case.source)]);
        let first = analyze(&mut plugin, &host, &catalog, case.path);
        assert!(!has_call(
            &first,
            case.path,
            case.run,
            case.helper,
            case.work
        ));
        plugin.deactivate();
        host.add_file(case.helper, case.helper_source);
        let mut restarted = Main::default();
        restarted.activate(&host.context("treedeep.atlas")).unwrap();
        let catalog = request(&mut restarted, &host, "ready", json!({}));
        let fresh = analyze(&mut restarted, &host, &catalog, case.path);
        assert_eq!(
            fresh["demandScope"]["cacheHit"], false,
            "{}: {fresh}",
            case.language
        );
        assert!(
            has_call(&fresh, case.path, case.run, case.helper, case.work),
            "{}: {fresh}",
            case.language
        );
        restarted.deactivate();
    }
}
#[test]
fn manifest_file_events_invalidate_active_scheduled_analysis() {
    for case in cases() {
        let (host, mut plugin, _) = setup(&[
            (case.manifest, case.config),
            (case.path, case.source),
            (case.helper, case.helper_source),
        ]);
        let started = request(&mut plugin, &host, "analyze-project", json!({}));
        let timer = stable_id(
            "atlas-batch",
            started["analysisTask"]["id"].as_str().unwrap(),
        );
        host.add_file(
            case.manifest,
            &case
                .config
                .replace("poly-first", "poly-second")
                .replace("poly_first", "poly_second"),
        );
        plugin.handle_events(
            &[Event::FilesChanged(FilesChanged {
                project: Some(ROOT.into()),
                modified: vec![format!("{ROOT}/{}", case.manifest)],
                ..Default::default()
            })],
            &host.invocation(),
        );
        let state = request(&mut plugin, &host, "ready", json!({}));
        assert_eq!(
            state["analysisTask"]["status"], "failed",
            "{}: {state}",
            case.language
        );
        assert!(!host.timers().contains_key(&timer));
        plugin.deactivate();
    }
}
#[test]
fn mixed_project_scan_completes_every_language_file_once() {
    let fixtures = [
        ("python/main.py", "def run():\n    pass\n"),
        ("go/main.go", "package app\nfunc run(){}\n"),
        ("php/Main.php", "<?php function run(){}"),
        ("dotnet/Main.cs", "class App { void Run(){} }"),
        ("native/main.c", "int run(void){return 0;}"),
        ("native/main.cpp", "int other(){return 0;}"),
        ("dart/main.dart", "void run() {}\n"),
        ("swift/main.swift", "func run() {}\n"),
        (
            "elixir/main.ex",
            "defmodule Demo do\n def run(), do: 1\nend\n",
        ),
        ("haskell/Main.hs", "module Main where\nrun x = x\n"),
        ("scala/Main.scala", "object Main { def run(): Int = 1 }\n"),
        ("ruby/main.rb", "def run\n 1\nend\n"),
        ("odin/main.odin", "package demo\nrun :: proc() {}\n"),
        ("zig/main.zig", "pub fn run() void {}\n"),
        ("objc/main.m", "int run(void){return 1;}\n"),
    ];
    let (host, mut plugin, _) = setup(&fixtures);
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let done = finish(&mut plugin, &host, &started);
    assert_eq!(done["analysisTask"]["result"]["total"], 15);
    assert_eq!(done["analysisTask"]["result"]["completed"], 15);
    assert_eq!(done["graph"]["project"]["language"], "mixed");
    let paths: BTreeSet<_> = done["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "file")
        .filter_map(|n| {
            n["source"]["path"]
                .as_str()
                .or_else(|| n["pendingSource"]["path"].as_str())
        })
        .collect();
    assert_eq!(paths.len(), 15);
    for (path, _) in fixtures {
        assert!(paths.contains(path));
    }
    assert!(host.requests().is_empty());
    plugin.deactivate();
}
