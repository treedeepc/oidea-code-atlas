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
fn scala_declarations_packages_traits_objects_and_typed_calls() {
    let g = analyze(&input(vec![file(
        "Main.scala",
        r#"package demo
trait Named { def title(): String }
class Base
class Repo { def save(): Unit = {} }
class Service(val repo: Repo) extends Base with Named {
 def title(): String = "service"
 def run(value: Repo): Unit = { value.save(); repo.save() }
}
object Helpers { def help(): Unit = {} }
"#,
    )]))
    .unwrap();
    valid(&g);
    for (name, kind) in [
        ("demo", "namespace"),
        ("Named", "trait"),
        ("Base", "class"),
        ("Service", "constructor"),
        ("Helpers", "object"),
        ("run", "method"),
    ] {
        node(&g, name, kind);
    }
    assert_eq!(edges(&g, "Service", "Base", "extends"), 1);
    assert_eq!(edges(&g, "Service", "Named", "extends"), 1);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
}
#[test]
fn scala_import_aliases_objects_and_explicit_construction() {
    let g=analyze(&input(vec![
 file("lib/Repo.scala","package lib\nclass Repo { def save(): Unit = {} }\nobject Helpers { def help(): Unit = {} }"),
 file("app/Main.scala","package app\nimport lib.{Repo => Worker, Helpers}\nclass Main { def run(value: Worker): Unit = { value.save(); Helpers.help(); val local=new Worker(); local.save() } }"),
 ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
    assert_eq!(edges(&g, "run", "help", "calls"), 1);
    assert_eq!(edges(&g, "run", "Repo", "calls"), 1);
    assert_eq!(edges(&g, "Main.scala", "Repo", "imports"), 1);
}
#[test]
fn scala_ambiguous_overloads_and_unknown_receivers_stay_unresolved() {
    let g = analyze(&input(vec![file(
        "Main.scala",
        r#"class Worker { def work(): Unit = {} }
class Main {
 def over(n: Int): Unit = {}
 def over(n: String): Unit = {}
 def run(unknown: Any): Unit = { unknown.work(); over(1) }
}
"#,
    )]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "work", "calls"), 0);
    assert_eq!(edges(&g, "run", "over", "calls"), 0);
}
#[test]
fn scala_generics_local_functions_and_shadowing() {
    let g=analyze(&input(vec![file("Main.scala",r#"class T { def work(): Unit = {} }
object Utility { def work(): Unit = {} }
class Box[T] { def generic(value: T): Unit = { value.work() } }
object Main { def outer(): Unit = { def local(): Unit = {}; local(); val Utility=unknown(); Utility.work() } }
"#)])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "outer", "local", "calls"), 1);
    assert_eq!(edges(&g, "outer", "work", "calls"), 0);
    assert_eq!(edges(&g, "generic", "work", "calls"), 0);
}
#[test]
fn scala_batch_demand_and_partition_context_are_stable() {
    let input = input(vec![
        file(
            "Repo.scala",
            "class Repo { def save(): Unit = { hidden() }; def hidden(): Unit = {} }",
        ),
        file(
            "Main.scala",
            "class Main { def run(value: Repo): Unit = { value.save() } }",
        ),
    ]);
    let full = analyze(&input).unwrap();
    let batch = analyze_batch(&input, &["Main.scala".into()]).unwrap();
    let demand = analyze_demand_file(&input, "Main.scala").unwrap();
    valid(&batch);
    valid(&demand);
    assert_eq!(edges(&batch, "run", "save", "calls"), 1);
    assert_eq!(edges(&batch, "save", "hidden", "calls"), 0);
    assert!(node(&batch, "Repo.scala", "file").analysis_context_only);
    assert_eq!(
        node(&full, "run", "method").id,
        node(&batch, "run", "method").id
    );
    assert_eq!(
        node(&full, "run", "method").id,
        node(&demand, "run", "method").id
    );
    partitioned(&input, "Main.scala");
}
#[test]
fn scala_comments_unicode_parse_errors_and_budget_are_explicit() {
    let source = "/* 中文 😀 */ object Main { def run(): Unit = {} ; val text=\"class Fake { def ghost() {} }\" }";
    let g = analyze(&input(vec![file("Main.scala", source)])).unwrap();
    valid(&g);
    assert!(
        !g.nodes
            .iter()
            .any(|n| n.name == "Fake" || n.name == "ghost")
    );
    assert_eq!(
        node(&g, "run", "method")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .character,
        source[..source.find("def run").unwrap()]
            .encode_utf16()
            .count() as u32
    );
    let broken = analyze(&input(vec![file(
        "Broken.scala",
        "class Broken { def run( {",
    )]))
    .unwrap();
    assert!(broken.coverage.truncated);
    assert!(
        broken
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("scala-parse:"))
    );
    let mut limited = input(vec![file(
        "Main.scala",
        "object Main { def step(): Unit = {}; def run(): Unit = { step(); step(); step() } }",
    )]);
    limited.config.max_edges = 1;
    assert!(analyze(&limited).unwrap().coverage.truncated);
}
