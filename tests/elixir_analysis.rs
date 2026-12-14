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
fn modules_functions_clauses_default_arity_and_docs() {
    let graph = analyze(&input(vec![file(
        "demo.ex",
        r#"
defmodule Demo do
  @doc "Run documentation"
  def run(x), do: helper(x)
  defp helper(x), do: x
  def choose(0), do: :zero
  def choose(x), do: x
  def optional(x \\ 1), do: x
  def start(), do: optional()
end
"#,
    )]))
    .unwrap();
    valid(&graph);
    node(&graph, "Demo", "module");
    node(&graph, "helper", "function");
    assert!(
        node(&graph, "run", "function")
            .documentation
            .contains("Run documentation")
    );
    assert_eq!(count(&graph, "run", "helper", "calls"), 1);
    assert_eq!(count(&graph, "start", "optional", "calls"), 1);
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|n| n.name == "choose" && n.kind == "function")
            .count(),
        1
    );
}
#[test]
fn aliases_imports_and_pipeline_preserve_function_arity() {
    let graph=analyze(&input(vec![
        file("lib/tools/helper.ex","defmodule Tools.Helper do\n def work(x), do: x\nend\n"),
        file("lib/demo.ex","defmodule Demo do\n alias Tools.Helper, as: H\n import Tools.Helper\n def run(x) do\n   H.work(x)\n   work(x)\n   x |> H.work()\n end\nend\n"),
    ])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 3);
}
#[test]
fn macros_quotes_and_anonymous_receivers_do_not_fabricate_calls_or_declarations() {
    let graph = analyze(&input(vec![file(
        "demo.ex",
        r#"
defmodule Demo do
  def work(x), do: x
  def run(fun, x), do: fun.(x)
  defmacro build do
    quote do
      def forged(), do: work(1)
    end
  end
end
"#,
    )]))
    .unwrap();
    valid(&graph);
    node(&graph, "build", "macro");
    assert!(!graph.nodes.iter().any(|n| n.name == "forged"));
    assert_eq!(count(&graph, "run", "work", "calls"), 0);
}
#[test]
fn remote_private_functions_remain_unresolved() {
    let graph = analyze(&input(vec![
        file(
            "helper.ex",
            "defmodule Helper do\n defp hidden(), do: 1\n def work(), do: hidden()\nend\n",
        ),
        file(
            "demo.ex",
            "defmodule Demo do\n def run(), do: Helper.hidden()\nend\n",
        ),
    ]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "hidden", "calls"), 0);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 1);
}
#[test]
fn same_file_remote_private_functions_remain_unresolved() {
    let graph=analyze(&input(vec![file("demo.ex",
        "defmodule Helper do\n defp hidden(), do: 1\n def work(), do: hidden()\n def remote(), do: Helper.hidden()\nend\ndefmodule Demo do\n import Helper\n def run(), do: Helper.hidden()\n def imported(), do: hidden()\nend\n")])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 1);
    for caller in ["run", "remote", "imported"] {
        assert_eq!(count(&graph, caller, "hidden", "calls"), 0);
    }
}
#[test]
fn source_ranges_and_modes_keep_stable_identity() {
    let source = "# 中文 😀\ndefmodule Demo do\n def work(), do: 1\n def run(), do: work()\nend\n";
    let input = input(vec![file("demo.ex", source)]);
    let full = analyze(&input).unwrap();
    valid(&full);
    let demand = analyze_demand_file(&input, "demo.ex").unwrap();
    let batch = analyze_batch(&input, &["demo.ex".into()]).unwrap();
    assert_eq!(
        node(&full, "work", "function").id,
        node(&demand, "work", "function").id
    );
    assert_eq!(
        node(&full, "work", "function").id,
        node(&batch, "work", "function").id
    );
    assert_eq!(
        node(&full, "work", "function")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .line,
        2
    );
    assert_eq!(count(&full, "run", "work", "calls"), 1);
}
#[test]
fn elixir_batch_neighbors_only_supply_declarations() {
    let input = input(vec![
        file(
            "helper.ex",
            "defmodule Helper do\n def hidden(), do: 1\n def work(), do: hidden()\nend\n",
        ),
        file(
            "demo.ex",
            "defmodule Demo do\n def run(), do: Helper.work()\nend\n",
        ),
    ]);
    let graph = analyze_batch(&input, &["demo.ex".into()]).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 0);
    assert!(node(&graph, "helper.ex", "file").analysis_context_only);
    assert_eq!(graph.coverage.files_analyzed, 1);
}
#[test]
fn malformed_elixir_is_not_marked_analyzed() {
    let graph = analyze(&input(vec![file(
        "broken.ex",
        "defmodule Broken do\n def run( do\n",
    )]))
    .unwrap();
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("elixir-parse:"))
    );
}
