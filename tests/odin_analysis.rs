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
        root: "/work/procedural".into(),
        project_id: "procedural-test".into(),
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
fn edges<'a>(
    g: &'a Graph,
    kind: &str,
    from: &str,
    to: &str,
) -> Vec<&'a openidea_plugin_treedeep_atlas::model::GraphEdge> {
    g.edges
        .iter()
        .filter(|e| {
            e.kind == kind
                && g.nodes.iter().any(|n| n.id == e.from && n.name == from)
                && g.nodes.iter().any(|n| n.id == e.to && n.name == to)
        })
        .collect()
}
fn clean(g: &Graph) {
    assert!(g.coverage.errors.is_empty(), "{:?}", g.coverage.errors);
}

#[test]
fn odin_structs_unions_enums_procedures_and_types() {
    let g = analyze(&input(vec![file(
        "main.odin",
        r#"
package app
Item :: struct { value: int, }
Choice :: union { int, string, }
Status :: enum { Ready, Done, }
read :: proc(item: Item) -> int { return item.value }
main :: proc() { item: Item; read(item) }
"#,
    )]))
    .unwrap();
    clean(&g);
    for (name, kind) in [
        ("Item", "struct"),
        ("Choice", "union"),
        ("Status", "enum"),
        ("value", "field"),
        ("read", "function"),
        ("main", "function"),
    ] {
        node(&g, name, kind);
    }
    assert_eq!(edges(&g, "calls", "main", "read").len(), 1);
    assert!(!edges(&g, "uses-type", "read", "Item").is_empty());
    assert!(node(&g, "main", "function").entry_point);
}
#[test]
fn odin_same_package_siblings_and_literal_package_imports() {
    let data = input(vec![
        file(
            "app/main.odin",
            "package app\nimport service \"../service\"\nmain :: proc() { helper(); service.work() }\n",
        ),
        file("app/helper.odin", "package app\nhelper :: proc() {}\n"),
        file(
            "service/work.odin",
            "package service\nwork :: proc() { internal() }\ninternal :: proc() {}\n",
        ),
    ]);
    let g = analyze(&data).unwrap();
    clean(&g);
    assert_eq!(edges(&g, "calls", "main", "helper").len(), 1);
    assert_eq!(edges(&g, "calls", "main", "work").len(), 1);
    assert!(g.edges.iter().any(|e| e.kind == "imports"));
    let demand = analyze_demand_file(&data, "app/main.odin").unwrap();
    assert_eq!(edges(&demand, "calls", "main", "work").len(), 1);
    assert_eq!(
        node(&g, "main", "function").id,
        node(&demand, "main", "function").id
    );
    let batch = analyze_batch(&data, &["app/main.odin".into()]).unwrap();
    assert_eq!(edges(&batch, "calls", "main", "work").len(), 1);
    assert!(edges(&batch, "calls", "work", "internal").is_empty());
}
#[test]
fn odin_lexical_shadow_and_unknown_receivers_do_not_guess_calls() {
    let g = analyze(&input(vec![file(
        "main.odin",
        r#"
package app
run :: proc() {}
other :: proc() {}
main :: proc(run: proc()) {
    run()
    other()
    { other := run; other() }
}
"#,
    )]))
    .unwrap();
    clean(&g);
    assert!(edges(&g, "calls", "main", "run").is_empty());
    assert_eq!(edges(&g, "calls", "main", "other").len(), 1);
}
#[test]
fn odin_overload_groups_and_same_package_duplicates_remain_unresolved() {
    let g=analyze(&input(vec![
 file("main.odin","package app\na :: proc(x:int) {}\nb :: proc(x:string) {}\nchoose :: proc{a,b}\nmain :: proc() { choose(1); duplicate() }\n"),
 file("a.odin","package app\nduplicate :: proc() {}\n"),
 file("b.odin","package app\nduplicate :: proc() {}\n")
 ])).unwrap();
    clean(&g);
    assert!(edges(&g, "calls", "main", "a").is_empty());
    assert!(edges(&g, "calls", "main", "b").is_empty());
    assert!(edges(&g, "calls", "main", "duplicate").is_empty());
}
#[test]
fn odin_separate_package_directories_and_external_collections_do_not_cross_resolve() {
    let g=analyze(&input(vec![
 file("one/main.odin","package app\nimport fmt \"core:fmt\"\nmain :: proc(){ helper(); fmt.println(\"hello\") }\n"),
 file("two/helper.odin","package app\nhelper :: proc() {}\n")
 ])).unwrap();
    clean(&g);
    assert!(edges(&g, "calls", "main", "helper").is_empty());
}
#[test]
fn odin_comments_strings_unicode_and_stable_anchor() {
    let source = "package app\n/* 中文 😀 */ work :: proc() {}\nmain :: proc() { s := \"work(); fake :: proc() {}\"; /* work() */ work() }\n";
    let data = input(vec![file("main.odin", source)]);
    let g = analyze(&data).unwrap();
    clean(&g);
    assert_eq!(edges(&g, "calls", "main", "work").len(), 1);
    assert!(!g.nodes.iter().any(|n| n.name == "fake"));
    assert_eq!(
        node(&g, "work", "function")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .character,
        "/* 中文 😀 */ ".encode_utf16().count() as u32
    );
    let demand = analyze_demand_file(&data, "main.odin").unwrap();
    assert_eq!(
        node(&g, "work", "function").id,
        node(&demand, "work", "function").id
    );
}
#[test]
fn odin_oversized_import_package_is_reported_and_never_resolved_from_partial_index() {
    let mut files = vec![file(
        "main.odin",
        "package main\nimport service \"./service\"\nmain :: proc(){service.work()}\n",
    )];
    for i in 0..129 {
        files.push(file(
            &format!("service/file{i:03}.odin"),
            &format!("package service\nproc{i} :: proc() {{}}\n"),
        ));
    }
    files.push(file(
        "service/last.odin",
        "package service\nwork :: proc(){}\n",
    ));
    let graph = analyze(&input(files)).unwrap();
    clean(&graph);
    assert!(graph.coverage.truncated);
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.contains("procedural-package-window"))
    );
    assert!(edges(&graph, "calls", "main", "work").is_empty());
}
#[test]
fn odin_same_file_caller_does_not_override_package_wide_ambiguity() {
    let graph = analyze(&input(vec![
        file(
            "main.odin",
            "package app\nwork :: proc() {}\nrun :: proc() {work()}\n",
        ),
        file("helper.odin", "package app\nwork :: proc() {}\n"),
    ]))
    .unwrap();
    clean(&graph);
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|node| node.name == "work" && node.kind == "function")
            .count(),
        2
    );
    assert!(edges(&graph, "calls", "run", "work").is_empty());
}
#[test]
fn odin_invalid_syntax_reports_incomplete_coverage() {
    let g = analyze(&input(vec![file(
        "broken.odin",
        "package app\nbroken :: proc( {",
    )]))
    .unwrap();
    assert!(g.coverage.errors.iter().any(|e| e.contains("odin-parse")));
    assert!(g.coverage.truncated);
    assert!(!g.nodes.iter().any(|n| n.kind == "function"));
}
