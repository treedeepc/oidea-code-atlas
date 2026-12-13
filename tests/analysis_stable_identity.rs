//! 分批输入中的语言清单可变化，同一源码与项目节点的归档身份必须保持稳定。
use openidea_plugin_treedeep_atlas::{
    analysis::{analyze_batch, analyze_demand_batch},
    model::{AnalysisConfig, Graph, GraphNode, InputFile, ProjectInput, content_hash},
    store::{
        AtlasStore, Files,
        archive::{ArchiveBatch, ArchiveInput, ArchiveLimits, ArchiveProgress},
    },
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

const ROOT: &str = "/mixed-identity-workspace";
const SHARED: &str = "web/shared.ts";
const CARGO: &str = "[package]\nname = 'native-engine'\nversion = '0.1.0'\nedition = '2024'\n";
const UNNAMED_NPM: &str = r#"{"version":"1.0.0","type":"module"}"#;
const NAMED_NPM: &str = r#"{"name":"browser-app","version":"2.3.4","type":"module"}"#;

fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}

fn pair(manifest: Option<&str>) -> (ProjectInput, ProjectInput) {
    let shared = file(SHARED, "export function shared() { return 7; }");
    let mut mixed = vec![
        file("Cargo.toml", CARGO),
        file("src/lib.rs", "pub fn native_entry() {}"),
        file(
            "web/main.ts",
            "import { shared } from './shared'; export function main() { return shared(); }",
        ),
        shared.clone(),
    ];
    let mut script_only = vec![
        file(
            "web/next.ts",
            "import { shared } from './shared'; export function next() { return shared(); }",
        ),
        shared,
    ];
    if let Some(manifest) = manifest {
        mixed.push(file("package.json", manifest));
        script_only.push(file("package.json", manifest));
    }
    let input = |files| ProjectInput {
        root: ROOT.into(),
        project_id: "stable-identity-project".into(),
        files,
        ..Default::default()
    };
    (input(mixed), input(script_only))
}

fn analyze(input: &ProjectInput, targets: &[&str], demand: bool) -> Graph {
    let targets: Vec<_> = targets.iter().map(|path| (*path).to_owned()).collect();
    let graph = if demand {
        analyze_demand_batch(input, &targets)
    } else {
        analyze_batch(input, &targets)
    }
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert!(graph.coverage.budget_exceeded.is_empty());
    graph
}

fn graphs(manifest: Option<&str>, demand: bool) -> (Graph, Graph) {
    let (mixed, script_only) = pair(manifest);
    (
        analyze(&mixed, &["src/lib.rs", "web/main.ts"], demand),
        analyze(&script_only, &["web/next.ts"], demand),
    )
}

fn source_node<'a>(graph: &'a Graph, path: &str, name: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|node| {
            node.name == name
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == path)
        })
        .unwrap_or_else(|| panic!("missing {path}::{name}"))
}

fn project_node(graph: &Graph) -> &GraphNode {
    graph
        .nodes
        .iter()
        .find(|node| node.kind == "project")
        .expect("project node")
}

fn identity(graph: &Graph) -> Value {
    let shared = source_node(graph, SHARED, "shared");
    let project = project_node(graph);
    json!({
        "projectHeader": {"id": graph.project.id, "name": graph.project.name},
        "projectNode": {"id": project.id, "name": project.name, "qualifiedName": project.qualified_name},
        "sharedSymbol": {
            "id": shared.id, "packageId": shared.package_id,
            "sourcePackage": shared.source.as_ref().unwrap().package
        }
    })
}

fn report(label: &str, demand: bool, mixed: &Graph, script_only: &Graph) {
    println!(
        "IDENTITY {label} demand={demand} {}",
        json!({
            "mixed": identity(mixed), "scriptOnly": identity(script_only)
        })
    );
}

fn assert_shared_identity(mixed: &Graph, script_only: &Graph) {
    let left = source_node(mixed, SHARED, "shared");
    let right = source_node(script_only, SHARED, "shared");
    assert_eq!(
        left.id, right.id,
        "the same source symbol cannot get a new ID from another batch's language"
    );
    assert_eq!(left.package_id, right.package_id);
    assert_eq!(
        left.source.as_ref().unwrap().package,
        right.source.as_ref().unwrap().package,
        "a stable symbol ID cannot carry conflicting package identity when Cargo leaves the input window"
    );
}

#[test]
fn script_fallback_identity_survives_mixed_and_script_only_batches() {
    for demand in [false, true] {
        let (mixed, script_only) = graphs(None, demand);
        report("script-fallback", demand, &mixed, &script_only);
        assert_shared_identity(&mixed, &script_only);
    }
}

#[test]
fn root_npm_manifest_without_name_has_stable_fallback_identity() {
    for demand in [false, true] {
        let (mixed, script_only) = graphs(Some(UNNAMED_NPM), demand);
        report("unnamed-root-npm", demand, &mixed, &script_only);
        assert_shared_identity(&mixed, &script_only);
        let package = &source_node(&mixed, SHARED, "shared")
            .source
            .as_ref()
            .unwrap()
            .package;
        assert_eq!(package.manifest_path, "package.json");
        assert!(!package.name.is_empty());
    }
}

#[test]
fn project_node_identity_is_independent_of_batch_language_manifests() {
    for demand in [false, true] {
        let (mixed, script_only) = graphs(None, demand);
        report("project-node", demand, &mixed, &script_only);
        let left = project_node(&mixed);
        let right = project_node(&script_only);
        assert_eq!(left.id, right.id);
        assert_eq!(
            left.name, right.name,
            "the same project node cannot change its name with the current batch"
        );
        assert_eq!(left.qualified_name, right.qualified_name);
        assert_eq!(left.package_id, right.package_id);
    }
}

#[test]
fn explicit_npm_and_cargo_package_names_remain_authoritative() {
    for demand in [false, true] {
        let (mixed, script_only) = graphs(Some(NAMED_NPM), demand);
        report("explicit-packages", demand, &mixed, &script_only);
        assert_shared_identity(&mixed, &script_only);
        let npm = &source_node(&mixed, SHARED, "shared")
            .source
            .as_ref()
            .unwrap()
            .package;
        assert_eq!(npm.name, "browser-app");
        assert_eq!(npm.version, "2.3.4");
        assert_eq!(npm.manifest_path, "package.json");
        let cargo = &source_node(&mixed, "src/lib.rs", "native_entry")
            .source
            .as_ref()
            .unwrap()
            .package;
        assert_eq!(cargo.name, "native-engine");
        assert_eq!(cargo.version, "0.1.0");
        assert_eq!(cargo.manifest_path, format!("{ROOT}/Cargo.toml"));
    }
}

#[derive(Default)]
struct MemoryFiles(RefCell<BTreeMap<String, String>>);
impl Files for MemoryFiles {
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.0.borrow().get(path).cloned())
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        self.0.borrow_mut().insert(path.into(), text.into());
        Ok(())
    }
}

fn credentials(input: &ProjectInput) -> Vec<ArchiveInput> {
    input
        .files
        .iter()
        .map(|file| ArchiveInput {
            path: file.path.clone(),
            hash: content_hash(&file.text),
            unsaved: file.unsaved,
            bytes: file.text.len() as u64,
        })
        .collect()
}

fn batch<'a>(
    graph: &'a Graph,
    inputs: &'a [ArchiveInput],
    targets: &'a [String],
    previous: u64,
    completed: usize,
) -> ArchiveBatch<'a> {
    ArchiveBatch {
        expected_generation: previous,
        config_hash: content_hash(&serde_json::to_string(&graph.config).unwrap()),
        graph,
        inputs,
        completed_files: Some(targets),
        progress: ArchiveProgress {
            completed,
            retained: completed,
            total: 3,
            listing_hash: content_hash("src/lib.rs\nweb/main.ts\nweb/next.ts"),
            discovery_limited: false,
        },
        limits: ArchiveLimits::from(&AnalysisConfig::default()),
    }
}

#[test]
fn archive_accepts_mixed_then_script_only_batch_with_shared_sources() {
    for (label, manifest) in [
        ("fallback", None),
        ("unnamed", Some(UNNAMED_NPM)),
        ("explicit", Some(NAMED_NPM)),
    ] {
        for demand in [false, true] {
            let files = MemoryFiles::default();
            let store = AtlasStore::new(&files, ROOT);
            let (mixed_input, script_input) = pair(manifest);
            let mixed = analyze(&mixed_input, &["src/lib.rs", "web/main.ts"], demand);
            let script_only = analyze(&script_input, &["web/next.ts"], demand);
            report(&format!("archive-{label}"), demand, &mixed, &script_only);
            let first_inputs = credentials(&mixed_input);
            let second_inputs = credentials(&script_input);
            let first_targets = vec!["src/lib.rs".into(), "web/main.ts".into()];
            let second_targets = vec!["web/next.ts".into()];
            let first = store
                .append_archive_batch(
                    "mixed-run",
                    &batch(&mixed, &first_inputs, &first_targets, 0, 2),
                )
                .unwrap();
            assert_eq!(first.generation, 1);
            let second = store
                .append_archive_batch(
                    "mixed-run",
                    &batch(&script_only, &second_inputs, &second_targets, 1, 3),
                )
                .unwrap_or_else(|error| {
                    panic!("second archive commit failed ({label}, demand={demand}): {error}")
                });
            assert_eq!(second.generation, 2);
            assert_eq!(second.progress.completed, 3);
            assert_eq!(second.progress.retained, 3);
            let ids: BTreeSet<_> = mixed
                .nodes
                .iter()
                .chain(&script_only.nodes)
                .map(|node| &node.id)
                .collect();
            assert_eq!(
                second.node_count,
                ids.len(),
                "shared IDs must be reused across commits"
            );
            for target in ["src/lib.rs", "web/main.ts", "web/next.ts"] {
                let page = store
                    .archive_file("mixed-run", target, &AnalysisConfig::default())
                    .unwrap()
                    .expect("each committed target remains readable");
                assert_eq!(page.generation, 2);
                assert!(page.graph.nodes.iter().any(|node| {
                    !node.analysis_context_only
                        && node
                            .source
                            .as_ref()
                            .is_some_and(|source| source.path == target)
                }));
            }
            let first_page = store
                .archive_file("mixed-run", "web/main.ts", &AnalysisConfig::default())
                .unwrap()
                .unwrap();
            let second_page = store
                .archive_file("mixed-run", "web/next.ts", &AnalysisConfig::default())
                .unwrap()
                .unwrap();
            assert_shared_identity(&first_page.graph, &second_page.graph);
        }
    }
}
