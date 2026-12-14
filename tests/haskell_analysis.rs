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
        root: "/work/new-language".into(),
        project_id: "new-language-test".into(),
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
                    .map(|n| (&n.name, &n.kind, &n.qualified_name))
                    .collect::<Vec<_>>()
            )
        })
}
fn count(g: &Graph, from: &str, to: &str, kind: &str) -> usize {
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
fn modules_types_constructors_classes_signatures_and_named_applications() {
    let graph = analyze(&input(vec![file(
        "Example.hs",
        r#"module Example where
data Item = Item Int
type Alias = Item
class Named a where
  label :: a -> String
helper :: Item -> Item
helper x = x
run x = helper x
"#,
    )]))
    .unwrap();
    valid(&graph);
    node(&graph, "Example", "module");
    node(&graph, "Item", "enum");
    node(&graph, "Item", "constructor");
    node(&graph, "Alias", "type");
    node(&graph, "Named", "trait");
    node(&graph, "label", "method");
    assert!(
        node(&graph, "helper", "function")
            .signature
            .contains("Item -> Item")
    );
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|n| n.name == "helper" && n.kind == "function")
            .count(),
        1
    );
    assert_eq!(count(&graph, "run", "helper", "calls"), 1);
    assert_eq!(count(&graph, "Alias", "Item", "uses-type"), 1);
}
#[test]
fn imports_qualified_aliases_and_export_visibility_are_respected() {
    let graph=analyze(&input(vec![
        file("Helper.hs","module Helper (work) where\nwork x = x\nhidden x = x\n"),
        file("Main.hs","module Main where\nimport qualified Helper as H\nrun x = H.work x\nunknown x = H.hidden x\n"),
    ])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1, "{graph:?}");
    assert_eq!(count(&graph, "unknown", "hidden", "calls"), 0);
    assert_eq!(count(&graph, "Main", "Helper", "imports"), 1);
}
#[test]
fn higher_order_parameters_and_ambiguous_unqualified_imports_are_not_guessed() {
    let graph=analyze(&input(vec![
        file("A.hs","module A where\nwork x = x\n"),
        file("B.hs","module B where\nwork x = x\n"),
        file("Main.hs","module Main where\nimport A\nimport B\nworkLocal x = x\napply workLocal x = workLocal x\nrun x = work x\n"),
    ])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "apply", "workLocal", "calls"), 0);
    assert_eq!(count(&graph, "run", "work", "calls"), 0);
}
#[test]
fn multiple_equations_are_one_callable_declaration() {
    let graph = analyze(&input(vec![file(
        "Match.hs",
        "module Match where\nchoose 0 = 1\nchoose x = x\nrun x = choose x\n",
    )]))
    .unwrap();
    valid(&graph);
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|n| n.name == "choose" && n.kind == "function")
            .count(),
        1
    );
    assert_eq!(count(&graph, "run", "choose", "calls"), 1);
}
#[test]
fn bird_literate_haskell_preserves_original_unicode_and_line_positions() {
    let source = "Narrative 中文 😀\n> module Bird where\n> work x = x\n> run x = work x\n";
    let input = input(vec![file("Bird.lhs", source)]);
    let full = analyze(&input).unwrap();
    valid(&full);
    let work = node(&full, "work", "function");
    assert_eq!(work.source.as_ref().unwrap().range.start.line, 2);
    assert_eq!(work.source.as_ref().unwrap().range.start.character, 2);
    assert!(work.source.as_ref().unwrap().excerpt.starts_with("work"));
    assert_eq!(count(&full, "run", "work", "calls"), 1);
    let demand = analyze_demand_file(&input, "Bird.lhs").unwrap();
    assert_eq!(work.id, node(&demand, "work", "function").id);
}
#[test]
fn latex_literate_haskell_ignores_narrative_code_lookalikes() {
    let source = "fake x = forged x\n\\begin{code}\nmodule Latex where\nwork x = x\nrun x = work x\n\\end{code}\nphantom x = 1\n";
    let graph = analyze(&input(vec![file("Latex.lhs", source)])).unwrap();
    valid(&graph);
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.name == "fake" || n.name == "phantom")
    );
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
}
#[test]
fn haskell_batch_neighbors_only_supply_declarations() {
    let input = input(vec![
        file(
            "Helper.hs",
            "module Helper where\nhidden x = x\nwork x = hidden x\n",
        ),
        file(
            "Main.hs",
            "module Main where\nimport Helper\nrun x = work x\n",
        ),
    ]);
    let graph = analyze_batch(&input, &["Main.hs".into()]).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 0);
    assert!(node(&graph, "Helper.hs", "file").analysis_context_only);
    assert_eq!(graph.coverage.files_analyzed, 1);
}
#[test]
fn malformed_haskell_reports_incomplete_coverage() {
    let graph = analyze(&input(vec![file(
        "Broken.hs",
        "module Broken where\nrun =",
    )]))
    .unwrap();
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("haskell-parse:"))
    );
}
