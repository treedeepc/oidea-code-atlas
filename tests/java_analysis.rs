use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_batch, analyze_demand_file, analyze_file},
    model::{Graph, GraphNode, InputFile, ProjectInput, content_hash},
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
        root: "/projects/java".into(),
        project_id: "java-test".into(),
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
                "missing {kind} {name}; nodes={:?}; errors={:?}",
                graph
                    .nodes
                    .iter()
                    .map(|node| (&node.name, &node.kind))
                    .collect::<Vec<_>>(),
                graph.coverage.errors
            )
        })
}
fn edge_count(graph: &Graph, from: &str, to: &str, kind: &str) -> usize {
    graph
        .edges
        .iter()
        .filter(|edge| {
            edge.kind == kind
                && graph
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
fn clean(graph: &Graph) {
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let ids: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.as_str()).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|edge| ids.contains(edge.from.as_str()) && ids.contains(edge.to.as_str()))
    );
}
#[test]
fn java_class_interface_fields_constructors_inheritance_and_typed_calls() {
    let graph = analyze(&input(vec![
        file("src/demo/Api.java", "package demo; public interface Api { int work(); }"),
        file("src/demo/Base.java", "package demo; public class Base { protected int base(){ return 1; } }"),
        file("src/demo/Helper.java", "package demo; public class Helper { public int work(){ return 2; } public static int util(){ return 3; } }"),
        file("src/demo/Service.java", "package demo; /** Service docs. */ public class Service extends Base implements Api { private Helper helper; public Service(Helper helper){ this.helper = helper; } public int work(){ return helper.work() + Helper.util() + super.base(); } public Helper create(){ return new Helper(); } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(graph.project.language, "java");
    node(&graph, "Service", "class");
    node(&graph, "Api", "interface");
    node(&graph, "helper", "field");
    node(&graph, "Service", "constructor");
    assert_eq!(edge_count(&graph, "Service", "Base", "extends"), 1);
    assert_eq!(edge_count(&graph, "Service", "Api", "implements"), 1);
    assert_eq!(edge_count(&graph, "work", "util", "calls"), 1);
    assert_eq!(edge_count(&graph, "work", "base", "calls"), 1);
    assert!(edge_count(&graph, "work", "work", "calls") > 0);
    assert!(edge_count(&graph, "create", "Helper", "uses-type") > 0);
    assert!(
        node(&graph, "Service", "class")
            .documentation
            .contains("Service docs")
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind != "contains")
            .all(|edge| edge.confidence == "candidate")
    );
}
#[test]
fn java_records_annotations_enums_and_nested_classes_are_declared() {
    let graph = analyze(&input(vec![
        file("demo/Label.java", "package demo; public @interface Label { String value() default \"test\"; }"),
        file("demo/Pair.java", "package demo; @Label(\"pair\") public record Pair(String name, int value) { public Pair { } public int twice(){ return value * 2; } public static class Nested {} }"),
        file("demo/Status.java", "package demo; public enum Status { READY, DONE; public int code(){ return 1; } }"),
    ])).unwrap();
    clean(&graph);
    node(&graph, "Label", "annotation");
    node(&graph, "Pair", "record");
    node(&graph, "name", "field");
    node(&graph, "Pair", "constructor");
    node(&graph, "Nested", "class");
    node(&graph, "READY", "constant");
    assert_eq!(edge_count(&graph, "Pair", "Label", "uses-type"), 1);
    let nested = node(&graph, "Nested", "class");
    assert_eq!(nested.qualified_name, "demo.Pair.Nested");
    assert_eq!(
        nested.parent_id.as_deref(),
        Some(node(&graph, "Pair", "record").id.as_str())
    );
}
#[test]
fn imports_same_package_and_static_import_resolve_without_leaf_guessing() {
    let graph = analyze(&input(vec![
        file("demo/Main.java", "package demo; import tools.Helper; import static tools.Helper.work; class Main { static int run(){ return Helper.work() + Peer.value() + work(); } }"),
        file("tools/Helper.java", "package tools; public class Helper { public static int work(){ return 1; } }"),
        file("demo/Peer.java", "package demo; class Peer { static int value(){ return 2; } }"),
        file("wrong/Helper.java", "package wrong; public class Helper { public static int work(){ return 9; } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 2);
    assert_eq!(edge_count(&graph, "run", "value", "calls"), 1);
    for edge in graph.edges.iter().filter(|edge| edge.kind == "calls") {
        assert!(
            !graph
                .nodes
                .iter()
                .find(|node| node.id == edge.to)
                .unwrap()
                .qualified_name
                .starts_with("wrong.")
        );
    }
}
#[test]
fn receiver_shadowing_blocks_static_and_field_guessing() {
    let graph = analyze(&input(vec![
        file("demo/Helper.java", "package demo; class Helper { static void work() {} }"),
        file("demo/Main.java", "package demo; class Main { Helper helper; void good(){ helper.work(); } void bad(Object helper){ helper.work(); } void shadow(Object Helper){ Helper.work(); } void local(){ Object Helper = null; Helper.work(); } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "good", "work", "calls"), 1);
    for from in ["bad", "shadow", "local"] {
        assert_eq!(edge_count(&graph, from, "work", "calls"), 0, "{from}");
    }
}
#[test]
fn overloaded_methods_use_arity_and_retain_ambiguity() {
    let graph = analyze(&input(vec![
        file("Demo.java", "class Demo { void work(){} void work(int x){} void work(String x){} void work(int x, int y){} void run(){ work(); work(1); work(1,2); } }"),
    ])).unwrap();
    clean(&graph);
    let methods: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| node.name == "work")
        .collect();
    assert_eq!(methods.len(), 4);
    assert_eq!(
        methods
            .iter()
            .map(|node| &node.id)
            .collect::<BTreeSet<_>>()
            .len(),
        4
    );
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 2);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("java-reference-unresolved:"))
    );
}
#[test]
fn overloaded_local_method_does_not_fall_back_to_static_import() {
    let graph = analyze(&input(vec![
        file("Util.java", "class Util { static void work(Object x){} }"),
        file("Demo.java", "import static Util.work; class Demo { void work(int x){} void work(String x){} void run(){ work(null); } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 0);
}
#[test]
fn raw_unicode_javadoc_and_unsaved_offsets_preserve_original_source() {
    let text = "// 🙂 中文\r\n/** 文档 */ public class 数据 { public int 读取(){ return 1; } }\r\n";
    let mut source = file("数据.java", text);
    source.unsaved = true;
    let graph = analyze(&input(vec![source])).unwrap();
    clean(&graph);
    let method = node(&graph, "读取", "method").source.as_ref().unwrap();
    assert_eq!(method.path, "数据.java");
    assert_eq!(method.content_hash, content_hash(text));
    assert!(method.unsaved);
    assert_eq!(method.range.start.line, 1);
    let line = text.lines().nth(1).unwrap();
    assert_eq!(
        method.range.start.character as usize,
        line[..line.find("public int").unwrap()]
            .encode_utf16()
            .count()
    );
    assert_eq!(method.excerpt, "public int 读取(){ return 1; }");
}
#[test]
fn strings_comments_and_text_blocks_do_not_create_symbols() {
    let graph = analyze(&input(vec![file(
        "Real.java",
        r#"class Real {
        // class Fake { void ghost() {} }
        String value = "class Bogus { void lost() {} }";
        String text = """
            class Phantom { void missing() {} }
            """;
        void run() {}
    }"#,
    )]))
    .unwrap();
    clean(&graph);
    node(&graph, "Real", "class");
    node(&graph, "run", "method");
    for fake in ["Fake", "ghost", "Bogus", "lost", "Phantom", "missing"] {
        assert!(!graph.nodes.iter().any(|node| node.name == fake), "{fake}");
    }
}
#[test]
fn syntax_failures_keep_good_files_and_record_exact_path() {
    for invalid in [
        "class Broken { void run( {",
        "class Broken {} /* unfinished",
        "class Broken { String value = \"unterminated; }",
    ] {
        let graph = analyze(&input(vec![
            file("Broken.java", invalid),
            file("Good.java", "class Good { void work(){} }"),
        ]))
        .unwrap();
        node(&graph, "Good", "class");
        node(&graph, "work", "method");
        assert!(
            graph
                .coverage
                .errors
                .iter()
                .any(|error| error.starts_with("java-parse: Broken.java:"))
        );
        assert!(graph.coverage.truncated);
        assert_eq!(graph.coverage.files_analyzed, 1);
    }
}
#[test]
fn deeply_nested_and_long_expression_inputs_fail_before_recursive_parse() {
    let nested = format!(
        "class Deep {{ int run(){{ return {}1{}; }} }}",
        "(".repeat(65),
        ")".repeat(65)
    );
    let chain = format!(
        "class Long {{ int run(){{ return {}; }} }}",
        vec!["1"; 300].join("+")
    );
    let branch_chain = format!(
        "class Deep {{ void run(){{ {}{{}} }} }}",
        "if (true) {} else ".repeat(80)
    );
    let many_imports = format!("{} class Deep {{}}", "import demo.Type;".repeat(257));
    for source in [nested, chain, branch_chain, many_imports] {
        let graph = analyze(&input(vec![file("Deep.java", &source)])).unwrap();
        assert!(
            graph
                .coverage
                .errors
                .iter()
                .any(|error| error.starts_with("java-parse:"))
        );
        assert_eq!(graph.coverage.files_analyzed, 0);
    }
}
#[test]
fn identities_are_stable_across_full_focus_and_batch_and_whitespace_changes() {
    let mut project = input(vec![
        file(
            "demo/A.java",
            "package demo; class A { static int run(){ return B.work(); } }",
        ),
        file(
            "demo/B.java",
            "package demo; class B { static int work(){ return 1; } static int extra(){ return work(); } }",
        ),
    ]);
    let full = analyze(&project).unwrap();
    let focus = analyze_demand_file(&project, "demo/A.java").unwrap();
    let batch = analyze_batch(&project, &["demo/A.java".into()]).unwrap();
    for graph in [&focus, &batch] {
        assert_eq!(
            node(graph, "run", "method").id,
            node(&full, "run", "method").id
        );
        assert_eq!(
            node(graph, "work", "method").id,
            node(&full, "work", "method").id
        );
    }
    assert_eq!(edge_count(&batch, "extra", "work", "calls"), 0);
    assert_eq!(edge_count(&batch, "run", "work", "calls"), 1);
    project.files[0]
        .text
        .insert_str(0, "// comment and blank lines\n\n");
    let shifted = analyze(&project).unwrap();
    assert_eq!(
        node(&shifted, "run", "method").id,
        node(&full, "run", "method").id
    );
}
#[test]
fn generic_parameters_never_bind_to_same_named_concrete_type() {
    let graph = analyze(&input(vec![
        file("demo/T.java", "package demo; class T { void work(){} }"),
        file(
            "demo/Holder.java",
            "package demo; class Holder<T> { T value; void use(T item){ item.work(); } }",
        ),
    ]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "use", "work", "calls"), 0);
    assert_eq!(edge_count(&graph, "value", "T", "uses-type"), 0);
}
#[test]
fn lambdas_and_block_locals_respect_receiver_scope() {
    let graph = analyze(&input(vec![
        file("Helper.java", "class Helper { void work(){} }"),
        file("Main.java", "class Main { Helper value; void run(){ value.work(); { Object value = null; value.work(); } value.work(); java.util.function.Consumer<Object> fn = value -> value.work(); } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 2);
}
#[test]
fn module_info_and_compact_java_units_are_not_silently_empty() {
    let graph = analyze(&input(vec![
        file(
            "module-info.java",
            "module demo.app { requires java.base; exports demo; }",
        ),
        file("Hello.java", "void main(){ helper(); } void helper(){}"),
    ]))
    .unwrap();
    clean(&graph);
    node(&graph, "demo.app", "module");
    node(&graph, "Hello", "class");
    assert!(node(&graph, "main", "method").entry_point);
    assert_eq!(edge_count(&graph, "main", "helper", "calls"), 1);
}
#[test]
fn type_import_ambiguity_is_not_resolved_by_available_simple_name() {
    let graph = analyze(&input(vec![
        file(
            "A.java",
            "import one.Helper; import two.Helper; class A { void run(){ Helper.work(); } }",
        ),
        file(
            "one/Helper.java",
            "package one; public class Helper { public static void work(){} }",
        ),
    ]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 0);
}
#[test]
fn graph_budgets_have_no_dangling_edges_and_file_focus_reports_limits() {
    let mut project = input(vec![file(
        "Demo.java",
        "class Demo { void a(){} void b(){} void c(){} }",
    )]);
    project.config.max_nodes = 4;
    let graph = analyze(&project).unwrap();
    assert!(graph.coverage.truncated);
    let ids: BTreeSet<_> = graph.nodes.iter().map(|node| &node.id).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|edge| ids.contains(&edge.from) && ids.contains(&edge.to))
    );
    assert!(analyze_file(&project, "Demo.java").is_err());
}
#[test]
fn source_unicode_escapes_are_reported_instead_of_misparsed_as_other_symbols() {
    let graph = analyze(&input(vec![file("Escaped.java", r#"class \u0041 {}"#)])).unwrap();
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|error| error.starts_with("java-parse:") && error.contains("unicode-escape"))
    );
    assert!(!graph.nodes.iter().any(|node| node.kind == "class"));
}

#[test]
fn inherited_field_types_use_the_declaration_import_context() {
    let graph = analyze(&input(vec![
        file("one/Helper.java", "package one; public class Helper { public void work(){} }"),
        file("one/Base.java", "package one; public class Base { protected Helper helper; }"),
        file("two/Helper.java", "package two; public class Helper { public void work(){} }"),
        file("two/Child.java", "package two; import one.Base; public class Child extends Base { void run(){ helper.work(); } }"),
    ])).unwrap();
    clean(&graph);
    let calls: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls")
        .collect();
    assert_eq!(calls.len(), 1);
    let target = graph
        .nodes
        .iter()
        .find(|node| node.id == calls[0].to)
        .unwrap();
    assert_eq!(target.qualified_name, "one.Helper::work()");
}
#[test]
fn static_import_constants_and_explicit_this_do_not_share_resolution() {
    let graph = analyze(&input(vec![
        file("util/Util.java", "package util; public class Util { public static final int VALUE = 1; public static void work(){} }"),
        file("demo/Demo.java", "package demo; import static util.Util.VALUE; import static util.Util.work; class Demo { int run(){ work(); return VALUE; } void invalid(){ this.work(); } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 1);
    assert_eq!(edge_count(&graph, "run", "VALUE", "references"), 1);
    assert_eq!(edge_count(&graph, "invalid", "work", "calls"), 0);
}
#[test]
fn generic_field_receivers_remain_unresolved() {
    let graph = analyze(&input(vec![
        file("T.java", "class T { void work(){} }"),
        file(
            "Holder.java",
            "class Holder<T> { T value; void run(){ value.work(); } }",
        ),
    ]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 0);
}
#[test]
fn wildcard_imports_and_unbound_method_references_have_conservative_targets() {
    let graph = analyze(&input(vec![
        file("demo/Demo.java", "package demo; import one.*; class Demo { java.util.function.Consumer<Helper> action = Helper::work; void run(){ Helper value = new Helper(); value.work(); } }"),
        file("one/Helper.java", "package one; public class Helper { public void work(){} }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "action", "work", "references"), 1);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 1);
}
