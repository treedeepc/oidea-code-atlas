use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_batch, analyze_demand_file},
    model::{Graph, GraphNode, InputFile, ProjectInput},
};
fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/work/cpp".into(),
        project_id: "cpp-test".into(),
        files,
        ..Default::default()
    }
}
fn node<'a>(graph: &'a Graph, name: &str, kind: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|n| n.name == name && n.kind == kind)
        .unwrap_or_else(|| {
            panic!(
                "missing {kind} {name}; errors={:?}; nodes={:?}",
                graph.coverage.errors,
                graph
                    .nodes
                    .iter()
                    .map(|n| (&n.name, &n.kind, &n.qualified_name))
                    .collect::<Vec<_>>()
            )
        })
}
fn count(graph: &Graph, from: &str, to: &str, kind: &str) -> usize {
    graph
        .edges
        .iter()
        .filter(|e| {
            e.kind == kind
                && graph.nodes.iter().any(|n| n.id == e.from && n.name == from)
                && graph.nodes.iter().any(|n| n.id == e.to && n.name == to)
        })
        .count()
}
#[test]
fn cpp_namespace_types_inheritance_methods_and_typed_calls() {
    let graph = analyze(&input(vec![file(
        "main.cpp",
        r#"
namespace demo {
class Base {};
class Worker : public Base {
public:
    Worker() {}
    void work() {}
    void run() { this->work(); }
};
void execute(Worker& worker) { worker.work(); }
}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    for (name, kind) in [
        ("demo", "module"),
        ("Base", "class"),
        ("Worker", "class"),
        ("Worker", "constructor"),
        ("run", "method"),
        ("work", "method"),
        ("execute", "function"),
    ] {
        node(&graph, name, kind);
    }
    assert_eq!(count(&graph, "Worker", "Base", "extends"), 1);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "execute", "work", "calls"), 1);
}
#[test]
fn header_declarations_connect_to_out_of_line_implementations() {
    let data = input(vec![
        file(
            "worker.hpp",
            "namespace demo { class Worker { public: void work(); }; }\n",
        ),
        file(
            "worker.cpp",
            "#include \"worker.hpp\"\nvoid demo::Worker::work() {}\n",
        ),
        file(
            "main.cpp",
            "#include \"worker.hpp\"\nvoid run(demo::Worker& worker) { worker.work(); }\n",
        ),
    ]);
    let graph = analyze(&data).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    let edge = graph.edges.iter().find(|e| e.kind == "calls").unwrap();
    let target = graph.nodes.iter().find(|n| n.id == edge.to).unwrap();
    assert_eq!(target.source.as_ref().unwrap().path, "worker.cpp");
    assert_eq!(target.kind, "method");
    let demand = analyze_demand_file(&data, "main.cpp").unwrap();
    assert_eq!(count(&demand, "run", "work", "calls"), 1);
    let batch = analyze_batch(&data, &["main.cpp".into()]).unwrap();
    assert_eq!(count(&batch, "run", "work", "calls"), 1);
}
#[test]
fn overload_arity_can_distinguish_but_same_arity_types_remain_unresolved() {
    let graph = analyze(&input(vec![file(
        "main.cpp",
        r#"
void unique() {}
void unique(int n) {}
void ambiguous(int n) {}
void ambiguous(double n) {}
void main_task() { unique(); unique(1); ambiguous(2); }
"#,
    )]))
    .unwrap();
    assert_eq!(count(&graph, "main_task", "unique", "calls"), 2);
    assert_eq!(count(&graph, "main_task", "ambiguous", "calls"), 0);
}
#[test]
fn unknown_receivers_function_pointers_and_lambdas_are_not_guessed() {
    let graph = analyze(&input(vec![file(
        "main.cpp",
        r#"
struct Worker { void run() {} };
void callback() {}
void invoke(void (*callback)()) { callback(); }
template<class T> void dynamic(T& value) { value.run(); }
void lambda_task() { auto local = [](){ callback(); }; local(); }
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(count(&graph, "invoke", "callback", "calls"), 0);
    assert_eq!(count(&graph, "dynamic", "run", "calls"), 0);
    assert_eq!(count(&graph, "lambda_task", "callback", "calls"), 0);
}
#[test]
fn templates_aliases_and_type_references_preserve_declaration_nodes() {
    let graph = analyze(&input(vec![file(
        "main.cpp",
        r#"
struct Item {};
template<class T> class Box { public: T value; };
using ItemBox = Box<Item>;
void inspect(ItemBox& box) {}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    node(&graph, "Box", "class");
    node(&graph, "ItemBox", "type");
    assert!(graph.edges.iter().any(|e| e.kind == "uses-type"));
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.name == "T" && n.kind == "class")
    );
}
#[test]
fn h_headers_with_cpp_syntax_are_parsed_as_cpp_without_changing_source_identity() {
    let data = input(vec![
        file(
            "worker.h",
            "namespace demo { struct Worker { void work() {} }; }\n",
        ),
        file(
            "main.cpp",
            "#include \"worker.h\"\nvoid run(demo::Worker& worker) { worker.work(); }\n",
        ),
    ]);
    let graph = analyze(&data).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    node(&graph, "Worker", "struct");
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|s| s.contains("native-header-language"))
    );
}
#[test]
fn scopes_shadow_callables_without_affecting_sibling_functions() {
    let graph = analyze(&input(vec![file(
        "main.cpp",
        r#"
void work() {}
void first(void (*work)()) { work(); }
void second() { work(); }
void third() { { auto work = [](){}; work(); } work(); }
"#,
    )]))
    .unwrap();
    assert_eq!(count(&graph, "first", "work", "calls"), 0);
    assert_eq!(count(&graph, "second", "work", "calls"), 1);
    assert_eq!(count(&graph, "third", "work", "calls"), 1);
}
#[test]
fn raw_strings_comments_and_unicode_ranges_remain_source_faithful() {
    let source =
        "/* 中文 😀 */ void work() { auto text = R\"(class Fake { void ghost() {} };)\"; }\n";
    let graph = analyze(&input(vec![file("main.C", source)])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.name == "Fake" || n.name == "ghost")
    );
    assert_eq!(
        node(&graph, "work", "function")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .character,
        source[..source.find("void work").unwrap()]
            .encode_utf16()
            .count() as u32
    );
}
#[test]
fn malformed_cpp_does_not_create_fabricated_declarations() {
    let graph = analyze(&input(vec![file(
        "broken.cpp",
        "class Broken { void invalid( {",
    )]))
    .unwrap();
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.contains("native-parse"))
    );
    assert!(graph.coverage.truncated);
}
