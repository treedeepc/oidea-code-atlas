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
        root: "/projects/kotlin".into(),
        project_id: "kotlin-test".into(),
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
    assert_eq!(graph.nodes.len(), ids.len());
}

#[test]
fn kotlin_classes_interfaces_objects_properties_and_inheritance_use_psi_nodes() {
    let graph = analyze(&input(vec![file(
        "demo/Types.kt",
        r#"package demo
interface Service { fun work(): Int }
open class Base()
/** Person API documentation. */
data class Person(val name: String, var age: Int) : Base(), Service {
    override fun work(): Int = age
    companion object Factory { fun create() = Person("A", 1) }
}
object Logger { fun log() {} }
sealed class Result
enum class Status { READY, DONE }
annotation class Label(val text: String)
typealias Alias = Person
"#,
    )]))
    .unwrap();
    clean(&graph);
    assert_eq!(graph.project.language, "kotlin");
    assert!(
        node(&graph, "Person", "class")
            .conditions
            .iter()
            .any(|c| c == "data")
    );
    assert!(
        node(&graph, "Result", "class")
            .conditions
            .iter()
            .any(|c| c == "sealed")
    );
    assert!(
        node(&graph, "Person", "class")
            .documentation
            .contains("Person API")
    );
    node(&graph, "Service", "interface");
    node(&graph, "name", "property");
    node(&graph, "age", "property");
    node(&graph, "Person", "constructor");
    node(&graph, "Factory", "object");
    node(&graph, "Logger", "object");
    node(&graph, "Status", "enum");
    node(&graph, "READY", "constant");
    node(&graph, "Label", "annotation");
    node(&graph, "Alias", "type");
    assert_eq!(edge_count(&graph, "Person", "Base", "extends"), 1);
    assert_eq!(edge_count(&graph, "Person", "Service", "implements"), 1);
    assert_eq!(edge_count(&graph, "create", "Person", "calls"), 1);
    assert_eq!(
        node(&graph, "Factory", "object").qualified_name,
        "demo.Person.Factory"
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
fn kotlin_secondary_constructors_default_arguments_and_varargs_are_candidates() {
    let graph = analyze(&input(vec![file(
        "demo/Calls.kt",
        r#"package demo
class Entry(val name: String, val count: Int) {
    constructor(name: String) : this(name, 1)
}
fun optional(value: Int = 1): Int = value
fun many(vararg values: Int): Int = 1
fun launch() { optional(); optional(2); many(); many(1, 2, 3); Entry("A") }
"#,
    )]))
    .unwrap();
    clean(&graph);
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|node| node.name == "Entry" && node.kind == "constructor")
            .count(),
        2
    );
    assert_eq!(edge_count(&graph, "launch", "optional", "calls"), 2);
    assert_eq!(edge_count(&graph, "launch", "many", "calls"), 2);
    assert_eq!(edge_count(&graph, "launch", "Entry", "calls"), 1);
    assert_eq!(edge_count(&graph, "Entry", "Entry", "calls"), 1);
}

#[test]
fn kotlin_explicit_import_aliases_and_top_level_functions_resolve_by_namespace() {
    let graph = analyze(&input(vec![
        file(
            "demo/Main.kt",
            r#"package demo
import tools.Helper as H
import tools.compute as calculate
class Main { fun run(helper: H): Int = helper.work() + calculate() + peer() }
"#,
        ),
        file(
            "tools/Arbitrary.kt",
            "package tools\nclass Helper { fun work(): Int = 2 }\nfun compute(): Int = 3",
        ),
        file("demo/Elsewhere.kt", "package demo\nfun peer(): Int = 1"),
        file(
            "other/Helper.kt",
            "package other\nclass Helper { fun wrong(): Int = 4 }",
        ),
    ]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 1);
    assert_eq!(edge_count(&graph, "run", "compute", "calls"), 1);
    assert_eq!(edge_count(&graph, "run", "peer", "calls"), 1);
    assert_eq!(edge_count(&graph, "Main.kt", "Helper", "imports"), 1);
    assert_eq!(edge_count(&graph, "Main.kt", "compute", "imports"), 1);
    assert_eq!(edge_count(&graph, "run", "wrong", "calls"), 0);
    assert_eq!(
        node(&graph, "compute", "function").qualified_name,
        "tools::compute()"
    );
}

#[test]
fn kotlin_missing_or_conflicting_explicit_imports_never_fall_back_to_local_leaf_names() {
    for imports in [
        "import missing.Helper",
        "import one.Helper\nimport missing.Helper",
    ] {
        let graph = analyze(&input(vec![
            file(
                "demo/Main.kt",
                &format!("package demo\n{imports}\nfun run(item: Helper) = item.work()"),
            ),
            file(
                "demo/Helper.kt",
                "package demo\nclass Helper { fun work() {} }",
            ),
            file(
                "one/Helper.kt",
                "package one\nclass Helper { fun work() {} }",
            ),
        ]))
        .unwrap();
        clean(&graph);
        assert_eq!(edge_count(&graph, "run", "work", "calls"), 0, "{imports}");
    }
}

#[test]
fn kotlin_overload_ambiguity_and_unknown_factory_receivers_remain_unknown() {
    let graph = analyze(&input(vec![file("demo/Calls.kt", r#"package demo
class Helper {
    fun work(value: Int) {}
    fun work(value: String) {}
}
fun produce(): Helper = Helper()
fun run(helper: Helper) { helper.work(1); val unknown = produce(); unknown.work(1); produce().work(1) }
"#)])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 0);
    assert_eq!(edge_count(&graph, "run", "produce", "calls"), 2);
}

#[test]
fn kotlin_generic_parameters_do_not_bind_concrete_same_named_types() {
    let graph = analyze(&input(vec![
        file("demo/T.kt", "package demo\nclass T { fun work() {} }"),
        file("demo/Holder.kt", "package demo\nclass Holder<T>(val value: T) { fun use(item: T) { value.work(); item.work() } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "use", "work", "calls"), 0);
    assert_eq!(edge_count(&graph, "value", "T", "uses-type"), 0);
}

#[test]
fn kotlin_local_and_lambda_bindings_shadow_outer_receiver_types() {
    let graph = analyze(&input(vec![file(
        "demo/Scopes.kt",
        r#"package demo
class Helper { fun work() {} }
fun run(value: Helper) {
    value.work()
    if (true) { val value: Any = 1; value.work() }
    value.work()
    val lambda = { value: Any -> value.work() }
}
"#,
    )]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 2);
}

#[test]
fn kotlin_local_functions_respect_block_scope_and_member_priority() {
    let graph = analyze(&input(vec![file(
        "demo/Scope.kt",
        r#"package demo
fun work() {}
class Service {
    fun work() {}
    fun run() { work() }
}
fun local() {
    if (true) { fun child() {}; child() }
    child()
}
"#,
    )]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 1);
    let call = graph
        .edges
        .iter()
        .find(|edge| edge.kind == "calls" && edge.from == node(&graph, "run", "method").id)
        .unwrap();
    let target = graph.nodes.iter().find(|node| node.id == call.to).unwrap();
    assert_eq!(
        target.parent_id.as_deref(),
        Some(node(&graph, "Service", "class").id.as_str())
    );
    assert_eq!(edge_count(&graph, "local", "child", "calls"), 1);
}

#[test]
fn kotlin_extension_calls_require_explicit_receiver_types_and_lexical_visibility() {
    let graph = analyze(&input(vec![
        file("tools/Text.kt", "package tools\nfun String.pretty(): String = this\nfun String.pretty(value: Int): String = this"),
        file("demo/Main.kt", r#"package demo
import tools.pretty
fun run(text: String, unknown: Any) { text.pretty(); "x".pretty(1); unknown.pretty(); pretty() }
"#),
        file("other/Text.kt", "package other\nfun String.pretty(): String = this"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "pretty", "calls"), 2);
    let targets: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "calls")
        .filter_map(|edge| graph.nodes.iter().find(|node| node.id == edge.to))
        .collect();
    assert!(
        targets
            .iter()
            .all(|node| node.qualified_name.starts_with("tools::"))
    );
}

#[test]
fn kotlin_strings_comments_and_raw_templates_do_not_declare_fake_symbols() {
    let graph = analyze(&input(vec![file(
        "Real.kt",
        r#"class Real {
    // class Fake { fun ghost() {} }
    val value = "class Bogus { fun lost() {} }"
    val raw = """class Phantom { fun missing() {} }"""
    fun run() {}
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
fn kotlin_crlf_unicode_and_unsaved_anchors_match_original_utf16_source() {
    let text = "// 🙂 中文\r\nclass 数据 { fun 读取(): String = \"🙂\" }\r\n";
    let mut source = file("数据.kt", text);
    source.unsaved = true;
    let graph = analyze(&input(vec![source])).unwrap();
    clean(&graph);
    let source = node(&graph, "读取", "method").source.as_ref().unwrap();
    assert!(source.unsaved);
    assert_eq!(source.content_hash, content_hash(text));
    assert_eq!(source.range.start.line, 1);
    assert_eq!(
        source.range.start.character as usize,
        "class 数据 { ".encode_utf16().count()
    );
    assert_eq!(source.excerpt, "fun 读取(): String = \"🙂\"");
    assert_eq!(
        source.range.end.character as usize,
        "class 数据 { fun 读取(): String = \"🙂\""
            .encode_utf16()
            .count()
    );
}

#[test]
fn kotlin_invalid_syntax_preserves_good_files_and_never_marks_bad_file_complete() {
    for invalid in [
        "class Broken { fun run( {",
        "class Broken {} /* unfinished",
        "val broken = \"unfinished",
    ] {
        let graph = analyze(&input(vec![
            file("Broken.kt", invalid),
            file("Good.kt", "class Good { fun work() {} }"),
        ]))
        .unwrap();
        node(&graph, "Good", "class");
        assert!(
            graph
                .coverage
                .errors
                .iter()
                .any(|error| error.starts_with("kotlin-parse: Broken.kt:")),
            "{:?}",
            graph.coverage.errors
        );
        assert!(graph.coverage.truncated);
        assert_eq!(graph.coverage.files_analyzed, 1);
    }
}

#[test]
fn kotlin_depth_and_expression_limits_apply_before_recursive_parser() {
    let nested = format!("fun run() = {}1{}", "(".repeat(65), ")".repeat(65));
    let chain = format!("fun run() = {}", vec!["1"; 300].join("+"));
    for text in [nested, chain] {
        let graph = analyze(&input(vec![file("Deep.kt", &text)])).unwrap();
        assert!(
            graph
                .coverage
                .errors
                .iter()
                .any(|error| error.starts_with("kotlin-parse:")),
            "{:?}",
            graph.coverage.errors
        );
        assert_eq!(graph.coverage.files_analyzed, 0);
    }
    let statements = format!(
        "fun work() {{}}\nfun run() {{\n{}\n}}",
        vec!["work()"; 80].join("\n")
    );
    let graph = analyze(&input(vec![file("Many.kt", &statements)])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "work", "calls"), 80);
}

#[test]
fn kotlin_identities_are_stable_in_full_focus_batch_and_whitespace_changes() {
    let mut project = input(vec![
        file(
            "demo/Main.kt",
            "package demo\nfun run(helper: Helper) = helper.work()",
        ),
        file(
            "demo/Helper.kt",
            "package demo\nclass Helper { fun work() {}; fun extra() { work() } }",
        ),
    ]);
    let full = analyze(&project).unwrap();
    let focused = analyze_demand_file(&project, "demo/Main.kt").unwrap();
    let batch = analyze_batch(&project, &["demo/Main.kt".into()]).unwrap();
    for graph in [&focused, &batch] {
        clean(graph);
        assert_eq!(
            node(graph, "run", "function").id,
            node(&full, "run", "function").id
        );
        assert_eq!(
            node(graph, "work", "method").id,
            node(&full, "work", "method").id
        );
        assert_eq!(edge_count(graph, "run", "work", "calls"), 1);
    }
    assert_eq!(edge_count(&batch, "extra", "work", "calls"), 0);
    project.files[0].text.insert_str(0, "// shifted source\n\n");
    let shifted = analyze(&project).unwrap();
    assert_eq!(
        node(&shifted, "run", "function").id,
        node(&full, "run", "function").id
    );
}

#[test]
fn kotlin_explicit_this_field_ignores_a_same_named_parameter() {
    let graph = analyze(&input(vec![file(
        "demo/Fields.kt",
        r#"package demo
class A { fun fromA() {} }
class B { fun fromB() {} }
class Host(val peer: A) { fun run(peer: B) { this.peer.fromA(); peer.fromB(); this.peer.fromB() } }
"#,
    )]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "fromA", "calls"), 1);
    assert_eq!(edge_count(&graph, "run", "fromB", "calls"), 1);
}

#[test]
fn kotlin_extension_receiver_import_context_prevents_same_leaf_false_edges() {
    let graph=analyze(&input(vec![
        file("one/Target.kt","package one\nclass Target"),
        file("two/Target.kt","package two\nclass Target"),
        file("ext/Extensions.kt","package ext\nimport one.Target\nfun Target.decorate() {}"),
        file("demo/Main.kt","package demo\nimport two.Target\nimport ext.decorate\nfun run(value: Target) { value.decorate() }"),
        file("demo/Valid.kt","package demo\nimport one.Target as One\nimport ext.decorate\nfun valid(value: One) { value.decorate() }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "run", "decorate", "calls"), 0);
    assert_eq!(edge_count(&graph, "valid", "decorate", "calls"), 1);
}

#[test]
fn kotlin_generic_static_style_and_receiverless_extensions_remain_unknown() {
    let graph = analyze(&input(vec![file(
        "demo/Generic.kt",
        r#"package demo
class T { companion object { fun work() {} } }
fun <T> T.decorate() {}
fun <T> generic(value: T) { T.work(); value.decorate() }
fun invalid() { T.decorate(); decorate() }
"#,
    )]))
    .unwrap();
    clean(&graph);
    assert_eq!(edge_count(&graph, "generic", "work", "calls"), 0);
    assert_eq!(edge_count(&graph, "generic", "decorate", "calls"), 0);
    assert_eq!(edge_count(&graph, "invalid", "decorate", "calls"), 0);
}

#[test]
fn kotlin_node_budget_and_file_focus_do_not_publish_dangling_edges() {
    let mut project = input(vec![file(
        "Demo.kt",
        "class Demo { fun a() {}; fun b() {}; fun c() {} }",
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
    assert!(analyze_file(&project, "Demo.kt").is_err());
}

#[test]
fn kotlin_scripts_are_sources_but_gradle_kts_files_are_configuration() {
    let graph = analyze(&input(vec![
        file(
            "hello.kts",
            "fun greet() {}\ngreet()\nval message = \"hello\"",
        ),
        file("settings.gradle.kts", "rootProject.name = \"scripts\""),
        file("build.gradle.kts", "group = \"demo\"\nversion = \"1.0\""),
    ]))
    .unwrap();
    clean(&graph);
    node(&graph, "greet", "function");
    node(&graph, "message", "property");
    assert_eq!(edge_count(&graph, "hello.kts", "greet", "calls"), 1);
    assert!(
        !graph
            .nodes
            .iter()
            .any(|node| node.kind == "file" && node.name.ends_with("gradle.kts"))
    );
    assert!(
        node(&graph, "greet", "function")
            .source
            .as_ref()
            .unwrap()
            .package
            .name
            .contains("scripts")
    );
}

#[test]
fn kotlin_java_and_groovy_share_package_identity_without_duplicate_symbols() {
    let graph = analyze(&input(vec![
        file("pom.xml", "<project><groupId>demo</groupId><artifactId>mixed</artifactId><version>1</version></project>"),
        file("demo/Service.kt", "package demo\nclass Service { fun work() {} }\nfun launch(helper: Helper) = helper.run()"),
        file("demo/Helper.java", "package demo; public class Helper { public void run(){} public void call(Service service){service.work();} }"),
        file("demo/Runner.groovy", "package demo\nclass Runner { void run(Service value) { value.work() } }"),
    ])).unwrap();
    clean(&graph);
    assert_eq!(graph.project.language, "mixed");
    assert_eq!(
        node(&graph, "Service", "class").package_id,
        node(&graph, "Helper", "class").package_id
    );
    assert_eq!(
        node(&graph, "Service", "class").package_id,
        node(&graph, "Runner", "class").package_id
    );
    assert_eq!(edge_count(&graph, "launch", "run", "calls"), 1);
    assert_eq!(edge_count(&graph, "call", "work", "calls"), 1);
}
