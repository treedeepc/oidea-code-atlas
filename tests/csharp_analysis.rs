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
        root: "/work/csharp".into(),
        project_id: "csharp-test".into(),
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
#[test]
fn csharp_declarations_records_inheritance_and_typed_calls() {
    let g = analyze(&input(vec![file(
        "Main.cs",
        r#"namespace Demo;
interface Named { string Title(); }
class Base {}
class Repository { public void Save() {} }
record Order(string Name);
struct Point { public int X; }
enum Status { Ready, Done }
/// Service documentation.
class Service : Base, Named {
    Repository repository;
    public Repository Repository { get; set; }
    public Service(Repository value) { repository=value; }
    public string Title() => "service";
    public void Run(Repository typed) { typed.Save(); this.repository.Save(); }
}
"#,
    )]))
    .unwrap();
    valid(&g);
    for (name, kind) in [
        ("Demo", "namespace"),
        ("Named", "interface"),
        ("Service", "class"),
        ("Service", "constructor"),
        ("repository", "field"),
        ("Repository", "property"),
        ("Order", "record"),
        ("Name", "property"),
        ("Point", "struct"),
        ("Status", "enum"),
        ("Ready", "variant"),
    ] {
        node(&g, name, kind);
    }
    assert!(
        node(&g, "Service", "class")
            .documentation
            .contains("Service documentation")
    );
    assert_eq!(edges(&g, "Service", "Base", "extends"), 1);
    assert_eq!(edges(&g, "Service", "Named", "implements"), 1);
    assert_eq!(edges(&g, "Run", "Save", "calls"), 2);
}
#[test]
fn csharp_alias_namespace_and_static_imports_resolve_across_files() {
    let g=analyze(&input(vec![
        file("Lib/Worker.cs","namespace Lib; public class Worker { public Worker(int n=0){} public static void Start(){} public void Work(){} }"),
        file("App/Main.cs",r#"using Job = Lib.Worker;
using static Lib.Worker;
namespace App { class Main { void Run(Job worker){ worker.Work(); Job.Start(); Start(); var local=new Job(1); local.Work(); } } }"#),
    ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Main.cs", "Worker", "imports"), 2);
    assert_eq!(edges(&g, "Run", "Work", "calls"), 2);
    assert_eq!(edges(&g, "Run", "Start", "calls"), 2);
    assert_eq!(edges(&g, "Run", "Worker", "calls"), 1);
}
#[test]
fn csharp_partial_types_and_lexical_local_functions() {
    let g=analyze(&input(vec![
        file("A.cs","namespace Demo; partial class Worker { void Run(){ Step(); Local(); void Local(){ Step(); } } }"),
        file("B.cs","namespace Demo; partial class Worker { void Step(){} }"),
    ])).unwrap();
    valid(&g);
    node(&g, "Local", "function");
    assert_eq!(edges(&g, "Run", "Step", "calls"), 1);
    assert_eq!(edges(&g, "Run", "Local", "calls"), 1);
    assert_eq!(edges(&g, "Local", "Step", "calls"), 1);
}
#[test]
fn csharp_unknown_receivers_generics_and_shadowed_values_are_not_types() {
    let g = analyze(&input(vec![file(
        "Main.cs",
        r#"class T { public void Work(){} }
class Helper { public static void Work(){} }
class Main<T> {
    T value;
    void Generic(T param){ param.Work(); value.Work(); }
    void Dynamic(dynamic unknown){ unknown.Work(); }
    void Shadow(){ var Helper=Unknown(); Helper.Work(); }
    void Missing(){ this.Helper.Work(); }
}
"#,
    )]))
    .unwrap();
    valid(&g);
    for name in ["Generic", "Dynamic", "Shadow", "Missing"] {
        assert_eq!(edges(&g, name, "Work", "calls"), 0);
    }
    let t = node(&g, "T", "class");
    assert!(
        !g.edges
            .iter()
            .any(|e| e.to == t.id && e.kind == "uses-type")
    );
}
#[test]
fn csharp_same_arity_overloads_are_not_guessed() {
    let g = analyze(&input(vec![file(
        "Main.cs",
        r#"class Main {
    void Optional(int n=1){} void Over(int n){} void Over(string n){}
    void Run(){ Optional(); Optional(1); Over(1); }
}"#,
    )]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Run", "Optional", "calls"), 2);
    assert_eq!(edges(&g, "Run", "Over", "calls"), 0);
}
#[test]
fn csharp_using_namespaces_do_not_select_between_ambiguous_types() {
    let g = analyze(&input(vec![
        file(
            "One.cs",
            "namespace One { class Worker { public static void Work(){} } }",
        ),
        file(
            "Two.cs",
            "namespace Two { class Worker { public static void Work(){} } }",
        ),
        file(
            "Main.cs",
            "using One; using Two; class Main { void Run(){ Worker.Work(); } }",
        ),
    ]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Run", "Work", "calls"), 0);
}
#[test]
fn csharp_comments_strings_unicode_and_stable_identity() {
    let source =
        "/* 中文 😀 */ class Main { string text=\"class Fake { void Ghost(){} }\"; void Run(){} }";
    let input = input(vec![file("Main.cs", source)]);
    let full = analyze(&input).unwrap();
    let batch = analyze_batch(&input, &["Main.cs".into()]).unwrap();
    let demand = analyze_demand_file(&input, "Main.cs").unwrap();
    valid(&full);
    assert!(
        !full
            .nodes
            .iter()
            .any(|n| matches!(n.name.as_str(), "Fake" | "Ghost"))
    );
    let method = node(&full, "Run", "method");
    assert_eq!(method.id, node(&batch, "Run", "method").id);
    assert_eq!(method.id, node(&demand, "Run", "method").id);
    assert_eq!(
        method.source.as_ref().unwrap().range.start.character,
        source[..source.find("void Run").unwrap()]
            .encode_utf16()
            .count() as u32
    );
}
#[test]
fn csharp_batch_context_declares_without_internal_calls() {
    let input = input(vec![
        file(
            "Worker.cs",
            "class Worker { public void Work(){ Hidden(); } void Hidden(){} }",
        ),
        file(
            "Main.cs",
            "class Main { void Run(Worker worker){ worker.Work(); } }",
        ),
    ]);
    let g = analyze_batch(&input, &["Main.cs".into()]).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Run", "Work", "calls"), 1);
    assert_eq!(edges(&g, "Work", "Hidden", "calls"), 0);
    assert!(node(&g, "Worker.cs", "file").analysis_context_only);
}
#[test]
fn csharp_invalid_syntax_is_explicitly_incomplete() {
    let g = analyze(&input(vec![file(
        "Broken.cs",
        "class Broken { void Run( {",
    )]))
    .unwrap();
    assert!(
        g.coverage
            .errors
            .iter()
            .any(|e| e.starts_with("csharp-parse:"))
    );
    assert!(g.coverage.truncated);
    assert_eq!(g.coverage.files_analyzed, 0);
}
#[test]
fn csharp_null_safe_calls_global_imports_and_loop_shadowing() {
    let g=analyze(&input(vec![
        file("Imports.cs","global using Lib;"),
        file("Lib/Helper.cs","namespace Lib; class Helper { public void Work(){} public static void Static(){} }"),
        file("Main.cs","class Main { void Run(Helper value){ value?.Work(); } void Loop(object[] values){ foreach(var Helper in values){ Helper.Static(); } } }"),
    ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Run", "Work", "calls"), 1);
    assert_eq!(edges(&g, "Loop", "Static", "calls"), 0);
}
#[test]
fn csharp_interface_relations_survive_partition_kind_resolution() {
    let input = input(vec![file(
        "Main.cs",
        "interface A{} interface B{} class Base{} class Main:Base,A,B {}",
    )]);
    let full = analyze_batch(&input, &["Main.cs".into()]).unwrap();
    valid(&full);
    let expected: BTreeSet<_> = full
        .edges
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "extends" | "implements"))
        .map(|e| e.id.clone())
        .collect();
    assert_eq!(expected.len(), 3);
    let mut actual = BTreeSet::new();
    for prefix in 0..4 {
        let g = analyze_batch_partition(
            &input,
            &["Main.cs".into()],
            RelationPartition { prefix, bits: 2 },
        )
        .unwrap();
        actual.extend(
            g.edges
                .into_iter()
                .filter(|e| matches!(e.kind.as_str(), "extends" | "implements"))
                .map(|e| e.id),
        );
    }
    assert_eq!(actual, expected);
}
#[test]
fn csharp_relation_partition_union_preserves_calls() {
    let input = input(vec![file(
        "Main.cs",
        "class Main { void Helper(){} void Run(){ Helper(); Helper(); Helper(); } }",
    )]);
    let full = analyze_batch(&input, &["Main.cs".into()]).unwrap();
    let expected: BTreeSet<_> = full
        .edges
        .iter()
        .filter(|e| e.kind == "calls")
        .map(|e| e.id.clone())
        .collect();
    let mut actual = BTreeSet::new();
    for prefix in 0..4 {
        let g = analyze_batch_partition(
            &input,
            &["Main.cs".into()],
            RelationPartition { prefix, bits: 2 },
        )
        .unwrap();
        actual.extend(
            g.edges
                .into_iter()
                .filter(|e| e.kind == "calls")
                .map(|e| e.id),
        );
    }
    assert_eq!(actual, expected);
}
