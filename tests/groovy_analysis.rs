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
        root: "/work/groovy".into(),
        project_id: "groovy-test".into(),
        files,
        ..Default::default()
    }
}
fn node<'a>(graph: &'a Graph, name: &str, kind: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|node| node.name == name && node.kind == kind)
        .unwrap_or_else(|| {
            panic!(
                "missing {kind} {name}: errors={:?}; nodes={:?}",
                graph.coverage.errors,
                graph
                    .nodes
                    .iter()
                    .map(|node| (&node.name, &node.kind))
                    .collect::<Vec<_>>()
            )
        })
}
fn edges(graph: &Graph, from: &str, to: &str, kind: &str) -> usize {
    graph
        .edges
        .iter()
        .filter(|edge| edge.kind == kind)
        .filter(|edge| {
            graph
                .nodes
                .iter()
                .any(|node| node.id == edge.from && node.name == from)
                && graph
                    .nodes
                    .iter()
                    .any(|node| node.id == edge.to && node.name == to)
        })
        .count()
}

#[test]
fn groovy_classes_traits_properties_methods_and_script_functions_are_real_nodes() {
    let graph = analyze(&input(vec![file(
        "src/demo/Worker.groovy",
        r#"package demo
trait Named { String name() { 'worker' } }
class Base {}
/** Worker documentation. */
class Worker extends Base implements Named {
    String value
    Worker(String value) { this.value = value }
    def run(int count = 1) { helper(count) }
    private int helper(int count) { count + 1 }
}
def scriptFn(x) { x }
scriptFn 2
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    node(&graph, "Named", "trait");
    node(&graph, "Worker", "class");
    node(&graph, "Worker", "constructor");
    node(&graph, "value", "property");
    node(&graph, "scriptFn", "function");
    assert!(
        node(&graph, "Worker", "class")
            .documentation
            .contains("Worker documentation")
    );
    assert_eq!(edges(&graph, "Worker", "Base", "extends"), 1);
    assert_eq!(edges(&graph, "Worker", "Named", "implements"), 1);
    assert_eq!(edges(&graph, "run", "helper", "calls"), 1);
    assert_eq!(edges(&graph, "Worker.groovy", "scriptFn", "calls"), 1);
}

#[test]
fn typed_receiver_and_explicit_import_resolve_across_supplied_files() {
    let graph = analyze(&input(vec![
        file("src/util/Helper.groovy","package util\nclass Helper { void work() {} }"),
        file("src/app/Service.groovy","package app\nimport util.Helper as Worker\nclass Service { Worker helper; void run() { helper.work() } }"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "run", "work", "calls"), 1);
    assert_eq!(edges(&graph, "Service.groovy", "Helper", "imports"), 1);
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls")
            .all(|edge| edge.confidence == "candidate")
    );
}

#[test]
fn static_imports_and_constructors_preserve_callable_targets() {
    let graph = analyze(&input(vec![
        file("src/util/Helper.groovy","package util\nclass Helper { Helper(int n) {} static void work() {} }"),
        file("src/app/Main.groovy","package app\nimport util.Helper\nimport static util.Helper.work as start\nclass Main { void run() { start(); new Helper(1) } }"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "run", "work", "calls"), 1);
    assert_eq!(edges(&graph, "run", "Helper", "calls"), 1);
}

#[test]
fn dynamic_receivers_and_local_shadowing_do_not_become_static_calls() {
    let graph = analyze(&input(vec![file(
        "Main.groovy",
        r#"class Helper { static void work() {} }
class Main {
    void known(Helper typed) { typed.work() }
    void dynamic(def value) { value.work() }
    void shadow() { def Helper = unknown(); Helper.work() }
    void delegated() { with { work() } }
}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "known", "work", "calls"), 1);
    assert_eq!(edges(&graph, "dynamic", "work", "calls"), 0);
    assert_eq!(edges(&graph, "shadow", "work", "calls"), 0);
    assert_eq!(edges(&graph, "delegated", "work", "calls"), 0);
}

#[test]
fn default_parameters_are_candidates_but_same_arity_overloads_are_not_guessed() {
    let graph = analyze(&input(vec![file(
        "Main.groovy",
        r#"class Main {
    void optional(int count = 1) {}
    void over(int count) {}
    void over(String value) {}
    void run() { optional(); optional(1); over(1) }
}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "run", "optional", "calls"), 2);
    assert_eq!(edges(&graph, "run", "over", "calls"), 0);
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|node| node.name == "over")
            .count(),
        2
    );
}

#[test]
fn groovy_strings_comments_and_gstrings_do_not_fabricate_declarations() {
    let graph = analyze(&input(vec![file(
        "Main.groovy",
        r#"// class Fake { void forged() {} }
class Main {
    String text = 'class Ghost { void bogus() {} }'
    String template = "value: ${1 + 2}"
    String regex = /class Phantom \{\}/
    void run() {}
}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    for absent in ["Fake", "Ghost", "Phantom", "forged", "bogus"] {
        assert!(!graph.nodes.iter().any(|node| node.name == absent));
    }
    node(&graph, "run", "method");
}

#[test]
fn utf16_ranges_preserve_unicode_and_stable_ids_across_analysis_modes() {
    let source = "/* 中文 😀 */ class Main { void run() {} }";
    let input = input(vec![file("Main.groovy", source)]);
    let full = analyze(&input).unwrap();
    let demand = analyze_demand_file(&input, "Main.groovy").unwrap();
    let batch = analyze_batch(&input, &["Main.groovy".into()]).unwrap();
    let method = node(&full, "run", "method");
    assert_eq!(method.id, node(&demand, "run", "method").id);
    assert_eq!(method.id, node(&batch, "run", "method").id);
    assert_eq!(
        method.source.as_ref().unwrap().range.start.character,
        source[..source.find("void run").unwrap()]
            .encode_utf16()
            .count() as u32
    );
}

#[test]
fn invalid_syntax_has_an_explicit_incomplete_result() {
    let graph = analyze(&input(vec![file(
        "Broken.groovy",
        "class Broken { def run( {",
    )]))
    .unwrap();
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|error| error.starts_with("groovy-parse:"))
    );
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
}

#[test]
fn batch_context_symbols_do_not_emit_their_internal_calls() {
    let input = input(vec![
        file(
            "Helper.groovy",
            "class Helper { void work() { hidden() } void hidden() {} }",
        ),
        file(
            "Main.groovy",
            "class Main { void run(Helper helper) { helper.work() } }",
        ),
    ]);
    let graph = analyze_batch(&input, &["Main.groovy".into()]).unwrap();
    assert_eq!(edges(&graph, "run", "work", "calls"), 1);
    assert_eq!(edges(&graph, "work", "hidden", "calls"), 0);
    assert!(node(&graph, "Helper.groovy", "file").analysis_context_only);
}

#[test]
fn local_declarations_and_explicit_this_do_not_fall_back_to_static_imports() {
    let graph = analyze(&input(vec![
        file(
            "Util.groovy",
            "package lib\nclass Util { static void work(int n) {} static void missing() {} }",
        ),
        file(
            "Main.groovy",
            r#"import static lib.Util.work
import static lib.Util.missing
class Main {
    void work(int n) {}
    void work(String value) {}
    void ambiguous() { work(1) }
    void explicit() { this.missing() }
}
class PropertyOwner {
    def work = { value -> value }
    void shadowed() { work(1) }
}
"#,
        ),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "ambiguous", "work", "calls"), 0);
    assert_eq!(edges(&graph, "explicit", "missing", "calls"), 0);
    assert_eq!(edges(&graph, "shadowed", "work", "calls"), 0);
}

#[test]
fn generic_parameters_and_missing_this_fields_never_become_class_receivers() {
    let graph = analyze(&input(vec![file(
        "Main.groovy",
        r#"class T { void work() {} }
class M { void work() {} }
class Helper { static void work() {} }
class Host<T> {
    T value
    void generic(T param) { param.work(); value.work() }
    <M> void methodGeneric(M item) { item.work() }
    void absent() { this.Helper.work() }
}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    for method in ["generic", "methodGeneric", "absent"] {
        assert_eq!(edges(&graph, method, "work", "calls"), 0);
    }
    let generic_types: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == "class" && matches!(node.name.as_str(), "T" | "M"))
        .map(|node| &node.id)
        .collect();
    assert!(
        !graph
            .edges
            .iter()
            .any(|edge| edge.kind == "uses-type" && generic_types.contains(&edge.to))
    );
}

#[test]
fn class_receivers_preserve_static_constraints_in_native_and_cross_language_calls() {
    let graph = analyze(&input(vec![
        file("G.groovy", "class G { void instance() {} static void knownStatic() {} }"),
        file("J.java", "class J { void instance() {} static void knownStatic() {} }"),
        file("Main.groovy", "class Main { void run() { G.instance(); G.knownStatic(); J.instance(); J.knownStatic() } }"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "run", "instance", "calls"), 0);
    assert_eq!(edges(&graph, "run", "knownStatic", "calls"), 2);
    assert!(
        graph
            .nodes
            .iter()
            .filter(|node| node.name == "knownStatic")
            .all(|node| node
                .conditions
                .iter()
                .any(|condition| condition == "static"))
    );
}

#[test]
fn relation_partition_union_retains_all_calls_without_duplicates() {
    let source =
        "class Main { void helper() {} void run() { helper(); helper(); helper(); helper(); } }";
    let input = input(vec![file("Main.groovy", source)]);
    let all = analyze_batch(&input, &["Main.groovy".into()]).unwrap();
    let reference: BTreeSet<_> = all
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls")
        .map(|edge| edge.id.clone())
        .collect();
    assert_eq!(reference.len(), 4);
    let mut merged = BTreeSet::new();
    for partition in RelationPartition::default().split().unwrap() {
        let graph = analyze_batch_partition(&input, &["Main.groovy".into()], partition).unwrap();
        for edge in graph.edges.into_iter().filter(|edge| edge.kind == "calls") {
            assert!(merged.insert(edge.id));
        }
    }
    assert_eq!(merged, reference);
}
