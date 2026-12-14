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
fn dart_declarations_inheritance_fields_and_typed_calls() {
    let g = analyze(&input(vec![file(
        "main.dart",
        r#"class Base {}
abstract class Named { String title(); }
mixin Trace { void trace() {} }
class Repo { void save() {} }
enum Status { ready, done }
/// Service docs.
class Service extends Base with Trace implements Named {
 final Repo repo;
 Service(this.repo);
 String title() => "service";
 void run(Repo typed) { typed.save(); this.repo.save(); trace(); }
}
void helper() {}
"#,
    )]))
    .unwrap();
    valid(&g);
    for (name, kind) in [
        ("Base", "class"),
        ("Named", "class"),
        ("Trace", "mixin"),
        ("Status", "enum"),
        ("ready", "variant"),
        ("Service", "constructor"),
        ("repo", "field"),
        ("run", "method"),
        ("helper", "function"),
    ] {
        node(&g, name, kind);
    }
    assert_eq!(edges(&g, "Service", "Base", "extends"), 1);
    assert_eq!(edges(&g, "Service", "Named", "implements"), 1);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
    assert_eq!(edges(&g, "run", "trace", "calls"), 1);
}
#[test]
fn dart_static_relative_import_aliases_and_constructor_inference() {
    let g=analyze(&input(vec![
 file("lib/api.dart","class Repo { Repo(); Repo.named(int n); void save() {} static void start() {} } void help() {}"),
 file("lib/main.dart","import 'api.dart'; import 'api.dart' as api; void run(Repo value) { value.save(); Repo.start(); api.help(); final local=Repo(); local.save(); Repo.named(1); new Repo.named(2); }"),
 ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "main.dart", "api.dart", "imports"), 2);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
    assert_eq!(edges(&g, "run", "start", "calls"), 1);
    assert_eq!(edges(&g, "run", "help", "calls"), 1);
    assert_eq!(edges(&g, "run", "Repo", "calls"), 1);
    assert_eq!(edges(&g, "run", "Repo.named", "calls"), 2);
}
#[test]
fn dart_imports_are_library_scoped_and_ambiguity_is_not_guessed() {
    let g=analyze(&input(vec![
 file("one.dart","class Work { static void go() {} } void _hidden() {}"),
 file("two.dart","class Work { static void go() {} }"),
 file("main.dart","import 'one.dart'; import 'two.dart'; void run(dynamic value) { Work.go(); value.go(); _hidden(); }"),
 file("other.dart","void unrelated(){ Work.go(); }"),
 ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "go", "calls"), 0);
    assert_eq!(edges(&g, "run", "_hidden", "calls"), 0);
    assert_eq!(edges(&g, "unrelated", "go", "calls"), 0);
}
#[test]
fn dart_local_functions_generics_and_shadowing() {
    let g = analyze(&input(vec![file(
        "main.dart",
        r#"class T { void act() {} } class Utility { static void act() {} }
class Box<T> { void run(T value) { value.act(); } }
void outer() { void local() {} local(); final Utility=unknown(); Utility.act(); }
"#,
    )]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "outer", "local", "calls"), 1);
    assert_eq!(edges(&g, "outer", "act", "calls"), 0);
    assert_eq!(edges(&g, "run", "act", "calls"), 0);
}
#[test]
fn dart_batch_and_demand_preserve_identity_without_context_calls() {
    let input = input(vec![
        file(
            "api.dart",
            "class Repo { void save(){ hidden(); } void hidden(){} }",
        ),
        file(
            "main.dart",
            "import 'api.dart'; void run(Repo value){ value.save(); }",
        ),
    ]);
    let full = analyze(&input).unwrap();
    let batch = analyze_batch(&input, &["main.dart".into()]).unwrap();
    let demand = analyze_demand_file(&input, "main.dart").unwrap();
    valid(&batch);
    valid(&demand);
    assert_eq!(edges(&batch, "run", "save", "calls"), 1);
    assert_eq!(edges(&batch, "save", "hidden", "calls"), 0);
    assert!(node(&batch, "api.dart", "file").analysis_context_only);
    assert_eq!(
        node(&full, "run", "function").id,
        node(&batch, "run", "function").id
    );
    assert_eq!(
        node(&full, "run", "function").id,
        node(&demand, "run", "function").id
    );
    partitioned(&input, "main.dart");
}
#[test]
fn dart_comments_unicode_malformed_and_pending_budget() {
    let source = "/* 中文 😀 */ void run() {} final text='class Fake { void ghost() {} }';";
    let g = analyze(&input(vec![file("main.dart", source)])).unwrap();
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
        source[..source.find("void run").unwrap()]
            .encode_utf16()
            .count() as u32
    );
    let broken = analyze(&input(vec![file(
        "broken.dart",
        "class Broken { void run( {",
    )]))
    .unwrap();
    assert!(broken.coverage.truncated);
    assert!(
        broken
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("dart-parse:"))
    );
    let mut limited = input(vec![file(
        "main.dart",
        "void step(){} void run(){ step(); step(); step(); }",
    )]);
    limited.config.max_edges = 1;
    assert!(analyze(&limited).unwrap().coverage.truncated);
}
#[test]
fn dart_conditional_and_filtered_imports_do_not_invent_resolution() {
    let g=analyze(&input(vec![
 file("api.dart","void step() {}"),file("other.dart","void step() {}"),
 file("main.dart","import 'api.dart' if (dart.library.io) 'other.dart'; import 'api.dart' show other; void run(){ step(); }"),
 ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "step", "calls"), 0);
}
