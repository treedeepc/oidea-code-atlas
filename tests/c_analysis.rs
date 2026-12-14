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
        root: "/work/native".into(),
        project_id: "c-test".into(),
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
                    .map(|n| (&n.name, &n.kind))
                    .collect::<Vec<_>>()
            )
        })
}
fn calls<'a>(
    graph: &'a Graph,
    from: &str,
    to: &str,
) -> Vec<&'a openidea_plugin_treedeep_atlas::model::GraphEdge> {
    graph
        .edges
        .iter()
        .filter(|edge| {
            edge.kind == "calls"
                && graph
                    .nodes
                    .iter()
                    .any(|n| n.id == edge.from && n.name == from)
                && graph.nodes.iter().any(|n| n.id == edge.to && n.name == to)
        })
        .collect()
}
#[test]
fn c_struct_union_enum_typedef_functions_and_type_references() {
    let graph = analyze(&input(vec![file(
        "main.c",
        r#"
struct Item { int value; };
union Number { int whole; double real; };
enum Status { OK, FAILED };
typedef struct Item Item;
int read_value(Item *item) { return item->value; }
int main(void) { Item item = { 1 }; return read_value(&item); }
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    for (name, kind) in [
        ("Item", "struct"),
        ("Item", "type"),
        ("Number", "union"),
        ("Status", "enum"),
        ("value", "field"),
        ("read_value", "function"),
        ("main", "function"),
    ] {
        node(&graph, name, kind);
    }
    assert_eq!(calls(&graph, "main", "read_value").len(), 1);
    assert!(node(&graph, "main", "function").entry_point);
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.kind == "uses-type" && e.from == node(&graph, "read_value", "function").id)
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == "calls")
            .all(|e| e.confidence == "candidate")
    );
}
#[test]
fn c_literal_include_prototype_resolves_unique_supplied_implementation() {
    let data = input(vec![
        file("api.h", "int process(int value);\n"),
        file(
            "api.c",
            "#include \"api.h\"\nint process(int value) { return value + 1; }\n",
        ),
        file(
            "main.c",
            "#include \"api.h\"\nint main(void) { return process(4); }\n",
        ),
    ]);
    let graph = analyze(&data).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    let call = calls(&graph, "main", "process");
    assert_eq!(call.len(), 1);
    assert_eq!(
        graph
            .nodes
            .iter()
            .find(|n| n.id == call[0].to)
            .unwrap()
            .source
            .as_ref()
            .unwrap()
            .path,
        "api.c"
    );
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.kind == "imports" && e.source.as_ref().is_some_and(|s| s.path == "main.c"))
    );
    let demand = analyze_demand_file(&data, "main.c").unwrap();
    assert_eq!(calls(&demand, "main", "process").len(), 1);
}
#[test]
fn file_static_functions_with_identical_names_never_cross_translation_units() {
    let graph = analyze(&input(vec![
        file(
            "one.c",
            "static int helper(void) { return 1; }\nint one(void) { return helper(); }\n",
        ),
        file(
            "two.c",
            "static int helper(void) { return 2; }\nint two(void) { return helper(); }\n",
        ),
    ]))
    .unwrap();
    for (caller, path) in [("one", "one.c"), ("two", "two.c")] {
        let edge = calls(&graph, caller, "helper");
        assert_eq!(edge.len(), 1);
        assert_eq!(
            graph
                .nodes
                .iter()
                .find(|n| n.id == edge[0].to)
                .unwrap()
                .source
                .as_ref()
                .unwrap()
                .path,
            path
        );
    }
}
#[test]
fn indirect_calls_macros_strings_and_comments_do_not_become_direct_calls() {
    let graph = analyze(&input(vec![file(
        "main.c",
        r#"
int run(int value) { return value; }
#define wrap(x) run(x)
int main(void) {
    int (*run)(int) = 0;
    const char *text = "int fake(void) { return run(5); }";
    // run(6); forged();
    wrap(1);
    return run(2);
}
"#,
    )]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert!(calls(&graph, "main", "run").is_empty());
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.name == "fake" || n.name == "forged")
    );
}
#[test]
fn duplicate_external_definitions_are_not_guessed() {
    let graph = analyze(&input(vec![
        file("api.h", "int calculate(int n);\n"),
        file(
            "one.c",
            "#include \"api.h\"\nint calculate(int n) { return n; }\n",
        ),
        file(
            "two.c",
            "#include \"api.h\"\nint calculate(int n) { return n + 1; }\n",
        ),
        file(
            "main.c",
            "#include \"api.h\"\nint main(void) { return calculate(1); }\n",
        ),
    ]))
    .unwrap();
    assert!(calls(&graph, "main", "calculate").is_empty());
}
#[test]
fn batch_neighbors_only_supply_declarations_and_ids_remain_stable() {
    let data = input(vec![
        file("api.h", "int helper(void);\nint service(void);\n"),
        file(
            "api.c",
            "#include \"api.h\"\nint helper(void) { return 1; }\nint service(void) { return helper(); }\n",
        ),
        file(
            "main.c",
            "#include \"api.h\"\nint main(void) { return service(); }\n",
        ),
    ]);
    let full = analyze(&data).unwrap();
    let batch = analyze_batch(&data, &["main.c".into()]).unwrap();
    assert_eq!(calls(&batch, "main", "service").len(), 1);
    assert!(calls(&batch, "service", "helper").is_empty());
    assert_eq!(
        node(&full, "main", "function").id,
        node(&batch, "main", "function").id
    );
}
#[test]
fn unicode_anchors_are_utf16_and_comments_do_not_shift_identity() {
    let source = "/* 中文 😀 */ int work(void) { return 1; }\n";
    let data = input(vec![file("unicode.c", source)]);
    let graph = analyze(&data).unwrap();
    let symbol = node(&graph, "work", "function");
    assert_eq!(
        symbol.source.as_ref().unwrap().range.start.character,
        source[..source.find("int work").unwrap()]
            .encode_utf16()
            .count() as u32
    );
    let demand = analyze_demand_file(&data, "unicode.c").unwrap();
    assert_eq!(symbol.id, node(&demand, "work", "function").id);
}
#[test]
fn syntax_errors_are_reported_and_not_marked_as_complete() {
    let graph = analyze(&input(vec![file("broken.c", "int broken( { return ;\n")])).unwrap();
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.contains("native-parse"))
    );
    assert!(graph.coverage.truncated);
    assert!(!graph.nodes.iter().any(|n| n.kind == "function"));
}
