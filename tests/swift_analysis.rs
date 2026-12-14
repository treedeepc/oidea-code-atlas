use openidea_plugin_treedeep_atlas::{
    analysis::{
        RelationPartition, analyze, analyze_batch, analyze_batch_partition, analyze_demand_file,
    },
    model::{Graph, GraphNode, InputFile, ProjectInput},
};
use std::collections::BTreeSet;
fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/work/polyglot".into(),
        project_id: "polyglot-test".into(),
        files,
        ..Default::default()
    }
}
fn node<'a>(g: &'a Graph, name: &str, kind: &str) -> &'a GraphNode {
    g.nodes
        .iter()
        .find(|n| n.name == name && n.kind == kind)
        .unwrap_or_else(|| {
            panic!(
                "missing {kind} {name}; errors={:?}; nodes={:?}",
                g.coverage.errors,
                g.nodes
                    .iter()
                    .map(|n| (&n.name, &n.kind))
                    .collect::<Vec<_>>()
            )
        })
}
fn edges(g: &Graph, from: &str, to: &str, kind: &str) -> usize {
    g.edges
        .iter()
        .filter(|e| {
            e.kind == kind
                && g.nodes.iter().any(|n| n.id == e.from && n.name == from)
                && g.nodes.iter().any(|n| n.id == e.to && n.name == to)
        })
        .count()
}
fn valid(g: &Graph) {
    assert!(g.coverage.errors.is_empty(), "{:?}", g.coverage.errors);
}
fn partitioned(input: &ProjectInput, path: &str) {
    let full = analyze_batch(input, &[path.into()]).unwrap();
    valid(&full);
    let expected: BTreeSet<_> = full.edges.iter().map(|e| e.id.clone()).collect();
    let mut actual = BTreeSet::new();
    for prefix in 0..4 {
        let g =
            analyze_batch_partition(input, &[path.into()], RelationPartition { prefix, bits: 2 })
                .unwrap();
        actual.extend(g.edges.into_iter().map(|e| e.id));
    }
    assert_eq!(actual, expected);
}

#[test]
fn swift_protocols_types_properties_constructors_and_calls() {
    let g = analyze(&input(vec![file(
        "Main.swift",
        r#"protocol Named { func title() -> String }
class Base {}
class Repo { init() {}
 func save() {} }
struct Point { let x: Int }
enum Status { case ready, done }
class Service: Base, Named {
 let repo: Repo
 init(_ value: Repo) { self.repo=value }
 func title() -> String { return "service" }
 func run(_ value: Repo) { value.save(); self.repo.save() }
}
"#,
    )]))
    .unwrap();
    valid(&g);
    for (name, kind) in [
        ("Named", "interface"),
        ("Base", "class"),
        ("Point", "struct"),
        ("Status", "enum"),
        ("ready", "variant"),
        ("repo", "property"),
        ("init", "constructor"),
        ("run", "method"),
    ] {
        node(&g, name, kind);
    }
    assert_eq!(edges(&g, "Service", "Base", "extends"), 1);
    assert_eq!(edges(&g, "Service", "Named", "implements"), 1);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
}
#[test]
fn swift_module_imports_local_inference_and_free_functions() {
    let g=analyze(&input(vec![
 file("Sources/Lib/Repo.swift","public class Repo { public init() {}\n public func save() {}\n public static func start() {} }\npublic func help() {}"),
 file("Sources/App/Main.swift","import Lib\nfunc run(_ value: Repo) { value.save(); Repo.start(); help(); Lib.help(); let local=Repo(); local.save() }"),
 ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Main.swift", "Repo.swift", "imports"), 1);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
    assert_eq!(edges(&g, "run", "start", "calls"), 1);
    assert_eq!(edges(&g, "run", "help", "calls"), 2);
    assert_eq!(edges(&g, "run", "init", "calls"), 1);
}
#[test]
fn swift_unknown_receivers_overloads_and_other_modules_are_not_guessed() {
    let g = analyze(&input(vec![
        file(
            "Sources/Lib/Hidden.swift",
            "public class Hidden { public static func go() {} }",
        ),
        file(
            "Sources/App/Main.swift",
            r#"func over(_ n: Int) {}
func over(_ n: String) {}
func run(_ unknown: Any) { unknown.go(); over(1); Hidden.go() }
"#,
        ),
    ]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "go", "calls"), 0);
    assert_eq!(edges(&g, "run", "over", "calls"), 0);
}
#[test]
fn swift_local_functions_generics_and_shadowed_names() {
    let g = analyze(&input(vec![file(
        "Main.swift",
        r#"class T { func work() {} }
class Utility { static func work() {} }
class Box<T> { func generic(_ value: T) { value.work() } }
func outer() { func local() {}
 local(); let Utility=unknown(); Utility.work() }
"#,
    )]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "outer", "local", "calls"), 1);
    assert_eq!(edges(&g, "outer", "work", "calls"), 0);
    assert_eq!(edges(&g, "generic", "work", "calls"), 0);
}
#[test]
fn swift_batches_demand_and_partitions_keep_context_declarative() {
    let input = input(vec![
        file(
            "Repo.swift",
            "class Repo { func save(){ hidden() }; func hidden() {} }",
        ),
        file("Main.swift", "func run(_ value: Repo) { value.save() }"),
    ]);
    let full = analyze(&input).unwrap();
    let batch = analyze_batch(&input, &["Main.swift".into()]).unwrap();
    let demand = analyze_demand_file(&input, "Main.swift").unwrap();
    valid(&batch);
    valid(&demand);
    assert_eq!(edges(&batch, "run", "save", "calls"), 1);
    assert_eq!(edges(&batch, "save", "hidden", "calls"), 0);
    assert!(node(&batch, "Repo.swift", "file").analysis_context_only);
    assert_eq!(
        node(&full, "run", "function").id,
        node(&batch, "run", "function").id
    );
    assert_eq!(
        node(&full, "run", "function").id,
        node(&demand, "run", "function").id
    );
    partitioned(&input, "Main.swift");
}
#[test]
fn swift_comments_unicode_parse_errors_and_budget_are_explicit() {
    let source = "/* 中文 😀 */ func run() {} \nlet text=\"class Fake { func ghost() {} }\"";
    let g = analyze(&input(vec![file("Main.swift", source)])).unwrap();
    valid(&g);
    assert!(
        !g.nodes
            .iter()
            .any(|n| n.name == "Fake" || n.name == "ghost")
    );
    assert_eq!(
        node(&g, "run", "function")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .character,
        source[..source.find("func run").unwrap()]
            .encode_utf16()
            .count() as u32
    );
    let broken = analyze(&input(vec![file(
        "Broken.swift",
        "class Broken { func run( {",
    )]))
    .unwrap();
    assert!(broken.coverage.truncated);
    assert!(
        broken
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("swift-parse:"))
    );
    let mut limited = input(vec![file(
        "Main.swift",
        "func step() {} \nfunc run(){ step(); step(); step() }",
    )]);
    limited.config.max_edges = 1;
    assert!(analyze(&limited).unwrap().coverage.truncated);
}

#[test]
fn swift_trailing_closures_and_extension_dispatch_are_not_guessed() {
    let g = analyze(&input(vec![file(
        "Main.swift",
        r#"class Repo {}
extension Repo { func save() {} }
func work() {}
func work(_ action: () -> Void) {}
func run(_ value: Repo) { value.save(); work {} }
"#,
    )]))
    .unwrap();
    valid(&g);
    node(&g, "Repo", "extension");
    node(&g, "save", "method");
    assert_eq!(edges(&g, "run", "save", "calls"), 0);
    assert_eq!(edges(&g, "run", "work", "calls"), 0);
}
