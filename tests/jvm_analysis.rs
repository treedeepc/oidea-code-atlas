use openidea_plugin_treedeep_atlas::{
    analysis::{
        RelationPartition, analyze, analyze_batch, analyze_batch_partition, analyze_demand_file,
    },
    model::{Graph, InputFile, ProjectInput},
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
        root: "/projects/jvm".into(),
        project_id: "jvm-test".into(),
        files,
        ..Default::default()
    }
}
fn calls(graph: &Graph, from_path: &str, from: &str, to_path: &str, to: &str) -> usize {
    graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls")
        .filter(|edge| {
            graph.nodes.iter().any(|node| {
                node.id == edge.from
                    && node.name == from
                    && node
                        .source
                        .as_ref()
                        .is_some_and(|source| source.path == from_path)
            })
        })
        .filter(|edge| {
            graph.nodes.iter().any(|node| {
                node.id == edge.to
                    && node.name == to
                    && node
                        .source
                        .as_ref()
                        .is_some_and(|source| source.path == to_path)
            })
        })
        .count()
}
fn check(graph: &Graph) {
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let ids: BTreeSet<_> = graph.nodes.iter().map(|node| &node.id).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|edge| ids.contains(&edge.from) && ids.contains(&edge.to))
    );
}
fn fixture() -> ProjectInput {
    input(vec![
        file(
            "demo/JavaApi.java",
            "package demo; public class JavaApi { public int value(){ return 1; } }",
        ),
        file(
            "demo/KotlinApi.kt",
            "package demo\nclass KotlinApi { fun value(): Int { return 2 } }",
        ),
        file(
            "demo/GroovyApi.groovy",
            "package demo\nclass GroovyApi { int value() { return 3 } }",
        ),
        file(
            "demo/JavaClient.java",
            "package demo; class JavaClient { int fromKotlin(KotlinApi api){ return api.value(); } int fromGroovy(GroovyApi api){ return api.value(); } }",
        ),
        file(
            "demo/KotlinClient.kt",
            "package demo\nclass KotlinClient { fun fromJava(api: JavaApi): Int { return api.value() }\nfun fromGroovy(api: GroovyApi): Int { return api.value() } }",
        ),
        file(
            "demo/GroovyClient.groovy",
            "package demo\nclass GroovyClient { int fromJava(JavaApi api) { return api.value() }\nint fromKotlin(KotlinApi api) { return api.value() } }",
        ),
    ])
}
#[test]
fn all_six_typed_java_kotlin_groovy_call_directions_are_candidates() {
    let graph = analyze(&fixture()).unwrap();
    check(&graph);
    for (from_path, from, to_path) in [
        ("demo/JavaClient.java", "fromKotlin", "demo/KotlinApi.kt"),
        (
            "demo/JavaClient.java",
            "fromGroovy",
            "demo/GroovyApi.groovy",
        ),
        ("demo/KotlinClient.kt", "fromJava", "demo/JavaApi.java"),
        (
            "demo/KotlinClient.kt",
            "fromGroovy",
            "demo/GroovyApi.groovy",
        ),
        ("demo/GroovyClient.groovy", "fromJava", "demo/JavaApi.java"),
        (
            "demo/GroovyClient.groovy",
            "fromKotlin",
            "demo/KotlinApi.kt",
        ),
    ] {
        assert_eq!(
            calls(&graph, from_path, from, to_path, "value"),
            1,
            "{from_path}:{from} -> {to_path}; limits={:?}",
            graph.coverage.limitations
        );
    }
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls")
            .all(|edge| edge.confidence == "candidate")
    );
}
#[test]
fn java_to_kotlin_inheritance_and_inherited_method_calls_resolve() {
    let graph = analyze(&input(vec![
        file(
            "demo/Base.kt",
            "package demo\nopen class Base { fun work(): Int { return 1 } }",
        ),
        file(
            "demo/Child.java",
            "package demo; class Child extends Base { int run(){ return super.work(); } }",
        ),
    ]))
    .unwrap();
    check(&graph);
    assert_eq!(
        calls(&graph, "demo/Child.java", "run", "demo/Base.kt", "work"),
        1
    );
    assert!(graph.edges.iter().any(|edge| {
        edge.kind == "extends"
            && graph
                .nodes
                .iter()
                .any(|node| node.id == edge.from && node.name == "Child")
            && graph
                .nodes
                .iter()
                .any(|node| node.id == edge.to && node.name == "Base")
    }));
}
#[test]
fn kotlin_alias_import_resolves_the_exact_java_type() {
    let graph = analyze(&input(vec![
        file("one/JavaApi.java", "package one; public class JavaApi { public int value(){ return 1; } }"),
        file("two/JavaApi.java", "package two; public class JavaApi { public int value(){ return 2; } }"),
        file("demo/Client.kt", "package demo\nimport one.JavaApi as Backend\nclass Client { fun run(api: Backend): Int { return api.value() } }"),
    ])).unwrap();
    check(&graph);
    assert_eq!(
        calls(&graph, "demo/Client.kt", "run", "one/JavaApi.java", "value"),
        1
    );
    assert_eq!(
        calls(&graph, "demo/Client.kt", "run", "two/JavaApi.java", "value"),
        0
    );
}
#[test]
fn cross_language_same_arity_overloads_remain_ambiguous() {
    let graph = analyze(&input(vec![
        file("demo/Overloads.kt", "package demo\nclass Overloads { fun work(value: Int): Int { return 1 }\nfun work(value: String): Int { return 2 } }"),
        file("demo/Caller.java", "package demo; class Caller { int run(Overloads target){ return target.work(1); } }"),
    ])).unwrap();
    check(&graph);
    assert_eq!(
        calls(
            &graph,
            "demo/Caller.java",
            "run",
            "demo/Overloads.kt",
            "work"
        ),
        0
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("jvm-reference-unresolved:"))
    );
}
#[test]
fn duplicate_jvm_types_in_main_and_test_roots_are_not_guessed() {
    let graph = analyze(&input(vec![
        file(
            "src/main/kotlin/demo/Api.kt",
            "package demo\nclass Api { fun work(): Int { return 1 } }",
        ),
        file(
            "src/test/kotlin/demo/Api.kt",
            "package demo\nclass Api { fun work(): Int { return 2 } }",
        ),
        file(
            "src/main/java/demo/Caller.java",
            "package demo; class Caller { int run(Api target){ return target.work(); } }",
        ),
    ]))
    .unwrap();
    check(&graph);
    assert_eq!(
        calls(
            &graph,
            "src/main/java/demo/Caller.java",
            "run",
            "src/main/kotlin/demo/Api.kt",
            "work"
        ),
        0
    );
    assert_eq!(
        calls(
            &graph,
            "src/main/java/demo/Caller.java",
            "run",
            "src/test/kotlin/demo/Api.kt",
            "work"
        ),
        0
    );
}
#[test]
fn non_jvm_class_names_cannot_satisfy_a_jvm_type() {
    let graph = analyze(&input(vec![
        file("Pretend.ts", "export class Pretend { work(){ return 1; } }"),
        file(
            "Caller.java",
            "class Caller { int run(Pretend target){ return target.work(); } }",
        ),
    ]))
    .unwrap();
    check(&graph);
    assert_eq!(calls(&graph, "Caller.java", "run", "Pretend.ts", "work"), 0);
    assert!(!graph.edges.iter().any(|edge| {
        edge.kind == "uses-type"
            && graph
                .nodes
                .iter()
                .any(|node| node.id == edge.to && node.name == "Pretend")
    }));
}
#[test]
fn jvm_batch_keeps_target_calls_and_only_referenced_neighbor_declarations() {
    let project = fixture();
    let full = analyze(&project).unwrap();
    let batch = analyze_batch(&project, &["demo/JavaClient.java".into()]).unwrap();
    check(&batch);
    assert_eq!(
        calls(
            &batch,
            "demo/JavaClient.java",
            "fromKotlin",
            "demo/KotlinApi.kt",
            "value"
        ),
        1
    );
    assert_eq!(
        calls(
            &batch,
            "demo/KotlinClient.kt",
            "fromJava",
            "demo/JavaApi.java",
            "value"
        ),
        0
    );
    for node in batch
        .nodes
        .iter()
        .filter(|node| matches!(node.kind.as_str(), "class" | "method"))
    {
        let original = full
            .nodes
            .iter()
            .find(|original| original.id == node.id)
            .expect("stable node identity");
        assert_eq!(original.qualified_name, node.qualified_name);
    }
}
#[test]
fn jvm_focused_graph_keeps_cross_language_endpoints_and_anchors() {
    let project = fixture();
    let graph = analyze_demand_file(&project, "demo/JavaClient.java").unwrap();
    check(&graph);
    assert_eq!(
        calls(
            &graph,
            "demo/JavaClient.java",
            "fromGroovy",
            "demo/GroovyApi.groovy",
            "value"
        ),
        1
    );
    for edge in graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls" && edge.evidence.starts_with("JVM source"))
    {
        let source = edge.source.as_ref().expect("source anchor");
        assert!(
            source.path.ends_with(".java")
                || source.path.ends_with(".kt")
                || source.path.ends_with(".groovy")
        );
        assert!(!source.content_hash.is_empty());
        assert!(source.range.end.line >= source.range.start.line);
    }
}
#[test]
fn kotlin_top_level_functions_resolve_without_filename_facade_guessing() {
    let graph = analyze(&input(vec![
        file(
            "demo/Arbitrary.kt",
            "package demo\nfun helper(value: Int): Int { return value }",
        ),
        file(
            "demo/Caller.kt",
            "package demo\nfun run(): Int { return helper(1) }",
        ),
    ]))
    .unwrap();
    check(&graph);
    assert_eq!(
        calls(
            &graph,
            "demo/Caller.kt",
            "run",
            "demo/Arbitrary.kt",
            "helper"
        ),
        1
    );
}
#[test]
fn kotlin_default_parameters_do_not_create_unproven_java_overloads() {
    let graph = analyze(&input(vec![
        file("demo/Api.kt", "package demo\nclass Api { fun work(value: Int = 1): Int { return value }\nfun internal(): Int { return work() } }"),
        file("demo/Caller.java", "package demo; class Caller { int run(Api target){ return target.work(); } }"),
    ])).unwrap();
    check(&graph);
    assert_eq!(
        calls(&graph, "demo/Api.kt", "internal", "demo/Api.kt", "work"),
        1
    );
    assert_eq!(
        calls(&graph, "demo/Caller.java", "run", "demo/Api.kt", "work"),
        0
    );
}

#[test]
fn normalized_cross_language_inheritance_is_complete_across_relation_pages() {
    let declarations = (0..8)
        .map(|index| format!("class Derived{index} : Base {{ constructor() : super() }}"))
        .collect::<Vec<_>>()
        .join("\n");
    let project = input(vec![
        file(
            "demo/Base.java",
            "package demo; public class Base { public Base(){} }",
        ),
        file(
            "demo/Contract.java",
            "package demo; public interface Contract {}",
        ),
        file(
            "demo/Types.kt",
            &format!(
                "package demo\n{declarations}\nclass Impl : Contract\ninterface Sub : Contract"
            ),
        ),
    ]);
    let targets = vec!["demo/Types.kt".to_string()];
    let full = analyze_batch(&project, &targets).unwrap();
    check(&full);
    assert!(
        full.edges
            .iter()
            .filter(|edge| edge.kind == "extends")
            .count()
            >= 8
    );
    assert!(full.edges.iter().any(|edge| edge.kind == "implements"));
    let expected: BTreeSet<_> = full
        .edges
        .iter()
        .filter(|edge| edge.kind != "contains")
        .map(|edge| edge.id.clone())
        .collect();
    let mut actual = BTreeSet::new();
    for prefix in 0..16 {
        let page =
            analyze_batch_partition(&project, &targets, RelationPartition { prefix, bits: 4 })
                .unwrap();
        check(&page);
        for edge in page.edges.iter().filter(|edge| edge.kind != "contains") {
            assert!(
                actual.insert(edge.id.clone()),
                "relation emitted by more than one page: {}",
                edge.id
            );
        }
    }
    assert_eq!(
        actual, expected,
        "normalizing implements to extends must preserve the complete page union"
    );
}

#[test]
fn property_references_do_not_bind_to_methods_but_method_references_do() {
    let graph = analyze(&input(vec![
        file("demo/Api.kt", "package demo\nclass Api { fun value(): Int { return 1 } }"),
        file("demo/Client.java", "package demo; class Client { int bad(Api api){ return api.value; } Object good(Api api){ return api::value; } }"),
    ])).unwrap();
    check(&graph);
    let node = |path: &str, name: &str| {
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
            .unwrap()
    };
    let target = &node("demo/Api.kt", "value").id;
    let bad = &node("demo/Client.java", "bad").id;
    let good = &node("demo/Client.java", "good").id;
    assert!(
        !graph
            .edges
            .iter()
            .any(|edge| edge.from == *bad && edge.to == *target)
    );
    assert!(
        graph
            .edges
            .iter()
            .any(|edge| edge.from == *good && edge.to == *target && edge.kind == "references")
    );
}

#[test]
fn class_receivers_require_static_members_across_jvm_languages() {
    let graph = analyze(&input(vec![
        file("demo/JavaApi.java", "package demo; class JavaApi { int value(){ return 1; } static int shared(){ return 2; } }"),
        file("demo/KotlinApi.kt", "package demo\nclass KotlinApi { fun value(): Int { return 1 } }\nobject Singleton { fun shared(): Int { return 2 } }"),
        file("demo/GroovyApi.groovy", "package demo\nclass GroovyApi { int value(){ return 1 }\nstatic int shared(){ return 2 } }"),
        file("demo/JavaClient.java", "package demo; class JavaClient { int badK(){ return KotlinApi.value(); } int badG(){ return GroovyApi.value(); } int goodG(){ return GroovyApi.shared(); } int badObject(){ return Singleton.shared(); } }"),
        file("demo/KotlinClient.kt", "package demo\nclass KotlinClient { fun badJ(): Int { return JavaApi.value() }\nfun badG(): Int { return GroovyApi.value() }\nfun goodJ(): Int { return JavaApi.shared() }\nfun goodG(): Int { return GroovyApi.shared() }\nfun goodObject(): Int { return Singleton.shared() } }"),
        file("demo/GroovyClient.groovy", "package demo\nclass GroovyClient { int badJ(){ return JavaApi.value() }\nint badK(){ return KotlinApi.value() }\nint goodJ(){ return JavaApi.shared() } }"),
    ])).unwrap();
    check(&graph);
    for (source, method, target) in [
        ("demo/JavaClient.java", "badK", "demo/KotlinApi.kt"),
        ("demo/JavaClient.java", "badG", "demo/GroovyApi.groovy"),
        ("demo/KotlinClient.kt", "badJ", "demo/JavaApi.java"),
        ("demo/KotlinClient.kt", "badG", "demo/GroovyApi.groovy"),
        ("demo/GroovyClient.groovy", "badJ", "demo/JavaApi.java"),
        ("demo/GroovyClient.groovy", "badK", "demo/KotlinApi.kt"),
    ] {
        assert_eq!(
            calls(&graph, source, method, target, "value"),
            0,
            "{source}:{method}"
        );
    }
    assert_eq!(
        calls(
            &graph,
            "demo/JavaClient.java",
            "badObject",
            "demo/KotlinApi.kt",
            "shared"
        ),
        0
    );
    for (source, method, target) in [
        ("demo/JavaClient.java", "goodG", "demo/GroovyApi.groovy"),
        ("demo/KotlinClient.kt", "goodJ", "demo/JavaApi.java"),
        ("demo/KotlinClient.kt", "goodG", "demo/GroovyApi.groovy"),
        ("demo/GroovyClient.groovy", "goodJ", "demo/JavaApi.java"),
        ("demo/KotlinClient.kt", "goodObject", "demo/KotlinApi.kt"),
    ] {
        assert_eq!(
            calls(&graph, source, method, target, "shared"),
            1,
            "{source}:{method}"
        );
    }
}
