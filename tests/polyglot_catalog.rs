//! Static package identities and unexecuted configuration evidence for the new languages.
use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_batch, analyze_demand_file, source_evidence},
    model::{Graph, InputFile, PackageIdentity, ProjectInput},
};
fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}

#[test]
fn literal_manifests_do_not_extract_declarations_from_comments_strings_or_heredocs() {
    for (language, extra) in [
        (
            "dart",
            "description: |\n  name: forged\n  dependencies:\n    forged: 9.9\n",
        ),
        (
            "swift",
            "let note = \"Package(name: \\\"forged\\\")\"\n// .package(url: \"https://example.com/forged\", from: \"9.9\")\n",
        ),
        (
            "elixir",
            "note = \"app: :forged, version: 9.9\"\n# {:forged, \"9.9\"}\n",
        ),
        (
            "scala",
            "val note = \"\"\"libraryDependencies += \"forged\" % \"forged\" % \"9.9\"\"\"\n",
        ),
        (
            "ruby",
            "note = <<~DOC\ngem \"forged\", \"9.9\"\nDOC\n# gem \"forged\"\n",
        ),
        (
            "zig",
            "// .name = .forged, .dependencies = .{ .forged = .{} }\n",
        ),
        ("objc", "# s.name = \"forged\"\n# s.dependency \"forged\"\n"),
    ] {
        let case = cases()
            .into_iter()
            .find(|c| c.language == language)
            .unwrap();
        let config = format!("{extra}{}", case.config);
        let graph = analyze(&input(vec![
            file(case.manifest, &config),
            file(case.path, case.source),
        ]))
        .unwrap();
        assert!(
            graph.coverage.errors.is_empty(),
            "{language}: {:?}",
            graph.coverage.errors
        );
        assert_eq!(owner(&graph, case.path).name, case.package, "{language}");
        assert!(
            !graph.packages.iter().any(|p| p.name.contains("forged")),
            "{language}: {:?}",
            graph.packages
        );
    }
}

#[test]
fn malformed_new_ecosystem_manifests_report_errors_in_full_and_evidence_modes() {
    for (language, invalid) in [
        ("dart", "name: [\n"),
        ("swift", "let package = Package(name: \n"),
        ("elixir", "defmodule Demo do\n"),
        ("haskell", "name: broken\nversion: nonsense\n"),
        ("scala", "name := \"unterminated\n"),
        ("ruby", "gem \"rack\"\nif true\n"),
        ("odin", "{\"collections\": ["),
        ("zig", ".{ .name = .broken,"),
        ("objc", "Pod::Spec.new do |s|\n"),
    ] {
        let case = cases()
            .into_iter()
            .find(|c| c.language == language)
            .unwrap();
        let project = input(vec![
            file(case.manifest, invalid),
            file(case.path, case.source),
        ]);
        for graph in [
            analyze(&project).unwrap(),
            source_evidence(&project).unwrap(),
        ] {
            assert!(graph.coverage.truncated, "{language}");
            assert!(
                graph
                    .coverage
                    .errors
                    .iter()
                    .any(|e| e.contains("-config-parse:")),
                "{language}: {:?}",
                graph.coverage
            );
            assert_eq!(owner(&graph, case.path).manifest_path, case.manifest);
        }
    }
}

#[test]
fn lock_and_auxiliary_manifests_preserve_declared_pins_without_claiming_resolution() {
    for (language, path, text, dependency, version) in [
        (
            "dart",
            "pubspec.lock",
            "packages:\n  http:\n    version: \"1.2.0\"\n",
            "http",
            "1.2.0",
        ),
        (
            "swift",
            "Package.resolved",
            r#"{"version":2,"pins":[{"identity":"helper","location":"https://example.com/Helper.git","state":{"version":"1.8.0","revision":"abc"}}]}"#,
            "helper",
            "1.8.0",
        ),
        (
            "elixir",
            "mix.lock",
            "%{\"jason\": {:hex, :jason, \"1.4.4\", \"checksum\", [:mix], [], \"hexpm\", \"checksum\"}}\n",
            "jason",
            "1.4.4",
        ),
        (
            "ruby",
            "Gemfile.lock",
            "GEM\n  remote: https://rubygems.org/\n  specs:\n    rack (3.1.0)\n\nDEPENDENCIES\n  rack (~> 3.0)\n",
            "rack",
            "3.1.0",
        ),
        (
            "haskell",
            "stack.yaml",
            "resolver: lts-22.0\npackages:\n- .\nextra-deps:\n- text-2.1.2\n",
            "text",
            "2.1.2",
        ),
        (
            "zig",
            "build.zig",
            "const std = @import(\"std\");\npub fn build(b: *std.Build) void { _ = b.dependency(\"declared\", .{}); }\n",
            "declared",
            "unspecified",
        ),
    ] {
        let case = cases()
            .into_iter()
            .find(|c| c.language == language)
            .unwrap();
        let graph = analyze(&input(vec![
            file(case.manifest, case.config),
            file(case.path, case.source),
            file(path, text),
        ]))
        .unwrap();
        assert!(
            graph.coverage.errors.is_empty(),
            "{language}: {:?}",
            graph.coverage.errors
        );
        let package = graph
            .packages
            .iter()
            .find(|p| p.name == dependency && p.version == version)
            .unwrap_or_else(|| panic!("{language}: {:?}", graph.packages));
        assert!(!package.resolved);
        assert!(
            graph.edges.iter().any(|e| e.kind == "declares-dependency"
                && e.source.as_ref().is_some_and(|s| s.path == path)),
            "{language}"
        );
        assert_eq!(
            owner(&graph, case.path).manifest_path,
            case.manifest,
            "{language}"
        );
    }
}

#[test]
fn swift_path_dependencies_and_xcode_bundle_roots_link_only_supplied_local_identities() {
    let graph=analyze(&input(vec![
        file("app/Package.swift","import PackageDescription\nlet package = Package(name: \"App\", dependencies: [.package(path: \"../helper\")])\n"),
        file("app/main.swift","func run() {}\n"),
        file("helper/Package.swift","import PackageDescription\nlet package = Package(name: \"Helper\")\n"),
        file("helper/helper.swift","func work() {}\n"),
        file("ios/Demo.xcodeproj/project.pbxproj",r#"// !$*UTF8*$!
{
 archiveVersion = 1;
 objects = {
  ABC = { isa = XCRemoteSwiftPackageReference; repositoryURL = "https://example.com/Network.git"; requirement = { kind = upToNextMajorVersion; minimumVersion = 1.2.3; }; };
  XYZ = { isa = XCBuildConfiguration; buildSettings = { MARKETING_VERSION = 2.3.4; }; };
 };
}
"#),
        file("ios/main.m","int run(void){return 1;}\n"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let app = owner(&graph, "app/main.swift");
    let helper = owner(&graph, "helper/helper.swift");
    assert!(graph.edges.iter().any(|e| {
        e.kind == "declares-dependency"
            && graph
                .nodes
                .iter()
                .any(|n| n.id == e.from && n.package_id == app.id)
            && graph
                .nodes
                .iter()
                .any(|n| n.id == e.to && n.package_id == helper.id)
    }));
    let native = owner(&graph, "ios/main.m");
    assert_eq!(native.manifest_path, "ios/Demo.xcodeproj/project.pbxproj");
    assert_eq!(native.name, "Demo");
    assert_eq!(native.version, "2.3.4");
    assert!(
        graph
            .packages
            .iter()
            .any(|p| p.name == "Network" && p.version == "1.2.3" && !p.resolved)
    );
}

#[test]
fn dynamic_manifest_expressions_are_not_mistaken_for_literal_identity() {
    for (manifest, source_path, source, config) in [
        (
            "Package.swift",
            "main.swift",
            "func run() {}\n",
            "import PackageDescription\nlet suffix = \"demo\"\nlet package = Package(name: \"prefix\" + suffix)\n",
        ),
        (
            "build.sbt",
            "Main.scala",
            "object Main {}\n",
            "val suffix = \"demo\"\nname := \"prefix\" + suffix\nversion := \"1.\" + suffix\n",
        ),
        (
            "Demo.podspec",
            "main.m",
            "int run(void){return 1;}\n",
            "Pod::Spec.new do |s|\n s.name = \"prefix\" + ENV['NAME']\n s.version = \"1.\" + ENV['VERSION']\nend\n",
        ),
    ] {
        let graph = analyze(&input(vec![
            file(manifest, config),
            file(source_path, source),
        ]))
        .unwrap();
        assert!(
            graph.coverage.errors.is_empty(),
            "{manifest}: {:?}",
            graph.coverage.errors
        );
        let package = owner(&graph, source_path);
        assert_ne!(package.name, "prefix");
        assert_eq!(package.version, "unversioned");
        assert!(
            graph
                .coverage
                .limitations
                .iter()
                .any(|line| line.contains("build-static"))
        );
    }
}

#[test]
fn manifest_dependency_limit_leaves_configuration_incomplete() {
    let config = (0..2050)
        .map(|i| format!("gem \"dependency_{i}\", \"1.0\"\n"))
        .collect::<String>();
    let graph = analyze(&input(vec![
        file("Gemfile", &config),
        file("main.rb", "def run\n 1\nend\n"),
    ]))
    .unwrap();
    assert!(graph.coverage.truncated);
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|line| line.contains("manifest-dependency-limit"))
    );
    assert_eq!(graph.coverage.files_analyzed, 1);
}

#[test]
fn ecosystem_exclusions_are_editable_and_preserve_nested_bin_sources() {
    let ignored = [
        "vendor",
        ".venv",
        "venv",
        "__pycache__",
        "obj",
        "bin",
        ".dart_tool",
        ".build",
        "_build",
        "deps",
        ".stack-work",
        ".bundle",
        ".zig-cache",
        "zig-out",
    ];
    let mut files: Vec<_> = ignored
        .iter()
        .map(|directory| {
            file(
                &format!("{directory}/generated.py"),
                "def generated():\n    pass\n",
            )
        })
        .collect();
    files.push(file("src/bin/main.py", "def run():\n    pass\n"));
    let mut project = input(files);
    let defaults = analyze(&project).unwrap();
    assert_eq!(defaults.coverage.files_analyzed, 1);
    assert!(defaults.nodes.iter().any(|n| n.name == "run"));
    project.config.exclude.clear();
    let explicit = analyze(&project).unwrap();
    assert_eq!(explicit.coverage.files_analyzed, ignored.len() + 1);
    for directory in ignored {
        let path = format!("{directory}/generated.py");
        assert!(
            explicit
                .nodes
                .iter()
                .any(|n| n.source.as_ref().is_some_and(|s| s.path == path)),
            "{path}"
        );
    }
}

fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/work/polyglot".into(),
        project_id: "polyglot-catalog".into(),
        files,
        ..Default::default()
    }
}
fn owner(graph: &Graph, path: &str) -> PackageIdentity {
    graph
        .nodes
        .iter()
        .find(|node| node.kind == "file" && node.source.as_ref().is_some_and(|s| s.path == path))
        .unwrap_or_else(|| panic!("missing {path}: {:?}", graph.coverage.errors))
        .source
        .as_ref()
        .unwrap()
        .package
        .clone()
}
struct Case {
    language: &'static str,
    manifest: &'static str,
    config: &'static str,
    path: &'static str,
    source: &'static str,
    package: &'static str,
    version: &'static str,
    dependency: &'static str,
    dependency_version: &'static str,
}
fn cases() -> Vec<Case> {
    vec![
        Case {
            language: "python",
            manifest: "pyproject.toml",
            config: "[project]\nname = 'python-demo'\nversion = '1.2.3'\ndependencies = ['requests>=2.31']\n",
            path: "main.py",
            source: "def run():\n    return 1\n",
            package: "python-demo",
            version: "1.2.3",
            dependency: "requests",
            dependency_version: ">=2.31",
        },
        Case {
            language: "go",
            manifest: "go.mod",
            config: "module example.com/go-demo\n\ngo 1.24\nrequire example.com/helper v1.2.3\n",
            path: "main.go",
            source: "package app\nfunc run(){}\n",
            package: "example.com/go-demo",
            version: "unversioned",
            dependency: "example.com/helper",
            dependency_version: "v1.2.3",
        },
        Case {
            language: "php",
            manifest: "composer.json",
            config: r#"{"name":"vendor/php-demo","version":"1.2.3","require":{"vendor/helper":"^2.0"}}"#,
            path: "main.php",
            source: "<?php function run() {}",
            package: "vendor/php-demo",
            version: "1.2.3",
            dependency: "vendor/helper",
            dependency_version: "^2.0",
        },
        Case {
            language: "csharp",
            manifest: "App.csproj",
            config: r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><AssemblyName>dotnet-demo</AssemblyName><Version>1.2.3</Version></PropertyGroup><ItemGroup><PackageReference Include="Example.Helper" Version="2.0.0"/></ItemGroup></Project>"#,
            path: "Main.cs",
            source: "class App { void Run() {} }",
            package: "dotnet-demo",
            version: "1.2.3",
            dependency: "Example.Helper",
            dependency_version: "2.0.0",
        },
        Case {
            language: "c",
            manifest: "CMakeLists.txt",
            config: "project(c-demo VERSION 1.2.3 LANGUAGES C)\nfind_package(ZLIB 1.2 REQUIRED)\n",
            path: "main.c",
            source: "int run(void) { return 1; }",
            package: "c-demo",
            version: "1.2.3",
            dependency: "ZLIB",
            dependency_version: "1.2",
        },
        Case {
            language: "cpp",
            manifest: "CMakeLists.txt",
            config: "project(cpp-demo VERSION 1.2.3 LANGUAGES CXX)\nfind_package(ZLIB 1.2 REQUIRED)\n",
            path: "main.cpp",
            source: "int run() { return 1; }",
            package: "cpp-demo",
            version: "1.2.3",
            dependency: "ZLIB",
            dependency_version: "1.2",
        },
        Case {
            language: "dart",
            manifest: "pubspec.yaml",
            config: "name: dart_demo\nversion: 1.2.3\ndependencies:\n  http: ^1.0.0\n",
            path: "main.dart",
            source: "void run() {}\n",
            package: "dart_demo",
            version: "1.2.3",
            dependency: "http",
            dependency_version: "^1.0.0",
        },
        Case {
            language: "swift",
            manifest: "Package.swift",
            config: "import PackageDescription\nlet package = Package(name: \"SwiftDemo\", dependencies: [.package(url: \"https://example.com/Helper.git\", from: \"1.0.0\")])\n",
            path: "main.swift",
            source: "func run() {}\n",
            package: "SwiftDemo",
            version: "unversioned",
            dependency: "Helper",
            dependency_version: ">=1.0.0",
        },
        Case {
            language: "elixir",
            manifest: "mix.exs",
            config: "defmodule Demo.MixProject do\n use Mix.Project\n def project do\n [app: :elixir_demo, version: \"1.2.3\", deps: deps()]\n end\n defp deps do\n [{:jason, \"~> 1.4\"}]\n end\nend\n",
            path: "main.ex",
            source: "defmodule Demo do\n def run(), do: 1\nend\n",
            package: "elixir_demo",
            version: "1.2.3",
            dependency: "jason",
            dependency_version: "~> 1.4",
        },
        Case {
            language: "haskell",
            manifest: "demo.cabal",
            config: "cabal-version: 3.0\nname: haskell-demo\nversion: 1.2.3\nlibrary\n  build-depends: base >=4.14 && <5,\n                 text ^>=2.0\n",
            path: "Main.hs",
            source: "module Main where\nrun x = x\n",
            package: "haskell-demo",
            version: "1.2.3",
            dependency: "text",
            dependency_version: "^>=2.0",
        },
        Case {
            language: "scala",
            manifest: "build.sbt",
            config: "name := \"scala-demo\"\nversion := \"1.2.3\"\nlibraryDependencies += \"org.example\" %% \"helper\" % \"2.0.0\"\n",
            path: "Main.scala",
            source: "object Main { def run(): Int = 1 }\n",
            package: "scala-demo",
            version: "1.2.3",
            dependency: "org.example:helper",
            dependency_version: "2.0.0",
        },
        Case {
            language: "ruby",
            manifest: "Gemfile",
            config: "source \"https://rubygems.org\"\ngem \"rack\", \"~> 3.0\"\n",
            path: "main.rb",
            source: "def run\n  1\nend\n",
            package: "polyglot",
            version: "unversioned",
            dependency: "rack",
            dependency_version: "~> 3.0",
        },
        Case {
            language: "odin",
            manifest: "ols.json",
            config: r#"{"collections":[{"name":"shared","path":"../shared"}]}"#,
            path: "main.odin",
            source: "package demo\nrun :: proc() {}\n",
            package: "polyglot",
            version: "unversioned",
            dependency: "shared",
            dependency_version: "unspecified",
        },
        Case {
            language: "zig",
            manifest: "build.zig.zon",
            config: ".{ .name = .zig_demo, .version = \"1.2.3\", .dependencies = .{ .helper = .{ .url = \"https://example.com/helper.tar.gz\", .hash = \"abc\" } } }\n",
            path: "main.zig",
            source: "pub fn run() void {}\n",
            package: "zig_demo",
            version: "1.2.3",
            dependency: "helper",
            dependency_version: "unspecified",
        },
        Case {
            language: "objc",
            manifest: "Demo.podspec",
            config: "Pod::Spec.new do |s|\n s.name = \"native-demo\"\n s.version = \"1.2.3\"\n s.dependency \"AFNetworking\", \"~> 4.0\"\nend\n",
            path: "main.m",
            source: "int run(void) { return 1; }\n",
            package: "native-demo",
            version: "1.2.3",
            dependency: "AFNetworking",
            dependency_version: "~> 4.0",
        },
    ]
}
#[test]
fn each_language_owns_its_manifest_and_preserves_declared_dependency_versions() {
    for case in cases() {
        let graph = analyze(&input(vec![
            file(case.manifest, case.config),
            file(case.path, case.source),
        ]))
        .unwrap();
        assert!(
            graph.coverage.errors.is_empty(),
            "{}: {:?}",
            case.language,
            graph.coverage.errors
        );
        let package = owner(&graph, case.path);
        assert_eq!(package.name, case.package, "{}", case.language);
        assert_eq!(package.version, case.version, "{}", case.language);
        assert_eq!(package.manifest_path, case.manifest);
        assert!(package.workspace && !package.resolved);
        assert!(
            graph.packages.iter().any(|p| p.name == case.dependency
                && p.version == case.dependency_version
                && !p.resolved),
            "{}: {:?}",
            case.language,
            graph.packages
        );
        assert!(graph.edges.iter().any(|edge| {
            edge.kind == "declares-dependency"
                && edge.confidence == "candidate"
                && edge
                    .source
                    .as_ref()
                    .is_some_and(|s| s.path == case.manifest)
        }));
        assert_eq!(
            graph.coverage.files_analyzed, 2,
            "{}: {:?}",
            case.language, graph.coverage
        );
    }
}
#[test]
fn source_evidence_never_parses_source_or_claims_analysis_complete() {
    for case in cases() {
        let graph = source_evidence(&input(vec![
            file(case.manifest, case.config),
            file(case.path, "unfinished source ( {"),
        ]))
        .unwrap();
        let package = owner(&graph, case.path);
        assert_eq!(package.name, case.package);
        assert_eq!(package.manifest_path, case.manifest);
        assert_eq!(graph.coverage.files_analyzed, 0, "{}", case.language);
        assert!(
            graph.coverage.errors.is_empty(),
            "{}: {:?}",
            case.language,
            graph.coverage.errors
        );
        assert!(
            graph
                .nodes
                .iter()
                .filter(|n| n.kind == "file")
                .all(|n| n.source_evidence_only)
        );
        assert!(
            graph
                .nodes
                .iter()
                .all(|n| !matches!(n.kind.as_str(), "function" | "method" | "class" | "struct"))
        );
        assert!(graph.edges.iter().all(|e| e.kind == "contains"));
    }
}
#[test]
fn full_focused_batch_and_evidence_keep_the_same_package_identity() {
    for case in cases() {
        let input = input(vec![
            file(case.manifest, case.config),
            file(case.path, case.source),
        ]);
        let full = analyze(&input).unwrap();
        let demand = analyze_demand_file(&input, case.path).unwrap();
        let batch = analyze_batch(&input, &[case.path.into()]).unwrap();
        let raw = source_evidence(&input).unwrap();
        let expected = owner(&full, case.path);
        for graph in [demand, batch, raw] {
            assert_eq!(owner(&graph, case.path), expected, "{}", case.language);
        }
    }
}
#[test]
fn sibling_modules_with_identical_names_have_distinct_source_identities() {
    for case in cases() {
        let first_manifest = format!("a/{}", case.manifest);
        let second_manifest = format!("b/{}", case.manifest);
        let first_source = format!("a/{}", case.path);
        let second_source = format!("b/{}", case.path);
        let graph = analyze(&input(vec![
            file(&first_manifest, case.config),
            file(&second_manifest, case.config),
            file(&first_source, case.source),
            file(&second_source, case.source),
        ]))
        .unwrap();
        assert!(
            graph.coverage.errors.is_empty(),
            "{}: {:?}",
            case.language,
            graph.coverage.errors
        );
        let a = owner(&graph, &first_source);
        let b = owner(&graph, &second_source);
        assert_eq!(a.manifest_path, first_manifest);
        assert_eq!(b.manifest_path, second_manifest);
        assert_ne!(a.id, b.id, "{}", case.language);
        let ids: std::collections::BTreeSet<_> = graph.nodes.iter().map(|n| &n.id).collect();
        assert_eq!(ids.len(), graph.nodes.len());
    }
}
#[test]
fn nearest_invalid_manifest_does_not_borrow_an_ancestor_identity() {
    for (manifest, valid, invalid, source, text, prefix) in [
        (
            "pyproject.toml",
            "[project]\nname='parent'\n",
            "[project\n",
            "main.py",
            "def run():\n    pass\n",
            "python",
        ),
        (
            "go.mod",
            "module example.com/parent\n",
            "require (\n example.com/x v1.0\n",
            "main.go",
            "package child\nfunc run(){}\n",
            "go",
        ),
        (
            "composer.json",
            r#"{"name":"parent/root"}"#,
            "{bad",
            "main.php",
            "<?php function run(){}",
            "php",
        ),
        (
            "App.csproj",
            "<Project><PropertyGroup><AssemblyName>Parent</AssemblyName></PropertyGroup></Project>",
            "<Project>",
            "Main.cs",
            "class App {}",
            "csharp",
        ),
        (
            "CMakeLists.txt",
            "project(parent)",
            "project(child",
            "main.cpp",
            "int run() {return 1;}",
            "native",
        ),
    ] {
        let child_manifest = format!("child/{manifest}");
        let child_source = format!("child/{source}");
        let source_input = input(vec![
            file(manifest, valid),
            file(&child_manifest, invalid),
            file(&child_source, text),
        ]);
        let graph = analyze(&source_input).unwrap();
        assert!(graph.coverage.truncated, "{prefix}");
        assert!(
            graph
                .coverage
                .errors
                .iter()
                .any(|e| e.starts_with(&format!("{prefix}-config-parse:"))),
            "{prefix}: {:?}",
            graph.coverage.errors
        );
        assert_eq!(owner(&graph, &child_source).manifest_path, child_manifest);
        assert_ne!(owner(&graph, &child_source).name, "parent");
        let evidence = source_evidence(&source_input).unwrap();
        assert_eq!(evidence.coverage.files_analyzed, 0);
    }
}
#[test]
fn configuration_families_do_not_steal_each_others_sources_in_a_mixed_root() {
    let graph = analyze(&input(vec![
        file("pyproject.toml", "[project]\nname='py'\n"),
        file("go.mod", "module example.com/go\n"),
        file("composer.json", r#"{"name":"vendor/php"}"#),
        file(
            "App.csproj",
            "<Project><PropertyGroup><AssemblyName>Dotnet</AssemblyName></PropertyGroup></Project>",
        ),
        file("CMakeLists.txt", "project(Native)"),
        file("app.py", "def run():\n    pass\n"),
        file("app.go", "package app\nfunc run(){}\n"),
        file("app.php", "<?php function run(){}"),
        file("App.cs", "class App {}"),
        file("app.c", "int run(void){return 1;}"),
        file("app.cpp", "int other(){return 1;}"),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    for (path, name) in [
        ("app.py", "py"),
        ("app.go", "example.com/go"),
        ("app.php", "vendor/php"),
        ("App.cs", "Dotnet"),
        ("app.c", "Native"),
        ("app.cpp", "Native"),
    ] {
        assert_eq!(owner(&graph, path).name, name);
    }
    assert_eq!(owner(&graph, "app.c").id, owner(&graph, "app.cpp").id);
    assert_eq!(graph.project.language, "mixed");
}
#[test]
fn dotnet_project_references_resolve_only_to_supplied_project_identities() {
    let graph=analyze(&input(vec![
        file("app/App.csproj",r#"<Project><ItemGroup><ProjectReference Include="../lib/Lib.csproj"/></ItemGroup></Project>"#),
        file("lib/Lib.csproj","<Project><PropertyGroup><AssemblyName>Library</AssemblyName></PropertyGroup></Project>"),
        file("app/App.cs","class App {}"),file("lib/Lib.cs","class Lib {}"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let library = owner(&graph, "lib/Lib.cs");
    assert!(graph.edges.iter().any(|e| {
        e.kind == "declares-dependency"
            && graph
                .nodes
                .iter()
                .any(|n| n.id == e.to && n.package_id == library.id)
    }));
    assert!(!graph.packages.iter().any(|p| p.name == "../lib/Lib.csproj"));
}
#[test]
fn auxiliary_manifests_are_static_evidence_without_becoming_source_files() {
    let graph = analyze(&input(vec![
        file("pyproject.toml", "[project]\nname='py'\n"),
        file("requirements.txt", "httpx>=0.27\n-r private.txt\n"),
        file("main.py", "def run():\n    pass\n"),
    ]))
    .unwrap();
    assert!(
        graph
            .packages
            .iter()
            .any(|p| p.name == "httpx" && p.version == ">=0.27")
    );
    assert!(
        graph
            .nodes
            .iter()
            .any(|n| n.kind == "configuration" && n.name == "requirements.txt")
    );
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.kind == "file" && n.name == "requirements.txt")
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|message| message.contains("python-build-static"))
    );
}
