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
fn classes_modules_inheritance_and_lexical_methods() {
    let graph = analyze(&input(vec![file(
        "app.rb",
        r#"
class Base
end
# Worker docs.
class Worker < Base
  def helper
    1
  end
  def run
    helper()
    self.helper
  end
  def self.build
    new()
  end
end
module Names
  def self.label
    "ok"
  end
end
"#,
    )]))
    .unwrap();
    valid(&graph);
    node(&graph, "Worker", "class");
    node(&graph, "Names", "module");
    node(&graph, "build", "method");
    assert!(
        node(&graph, "Worker", "class")
            .documentation
            .contains("Worker docs")
    );
    assert_eq!(count(&graph, "Worker", "Base", "extends"), 1);
    assert_eq!(count(&graph, "run", "helper", "calls"), 2);
}
#[test]
fn literal_require_relative_and_inferred_constructor_receivers_link_supplied_files() {
    let graph=analyze(&input(vec![
        file("helper.rb","class Helper\n  def work\n  end\n  def self.static_work\n  end\nend\n"),
        file("main.rb","require_relative 'helper'\ndef run\n  item = Helper.new\n  item.work\n  Helper.static_work\nend\n"),
    ])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "run", "static_work", "calls"), 1);
    assert_eq!(count(&graph, "main.rb", "helper.rb", "imports"), 1);
}
#[test]
fn dynamic_receivers_eval_and_unrequired_files_are_not_guessed() {
    let graph = analyze(&input(vec![
        file(
            "helper.rb",
            "class Helper\n def work; end\n def self.start; end\nend\n",
        ),
        file(
            "main.rb",
            "def run(value)\n value.work\n Helper.start\n eval('def fake; end')\nend\n",
        ),
    ]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 0);
    assert_eq!(count(&graph, "run", "start", "calls"), 0);
    assert!(!graph.nodes.iter().any(|n| n.name == "fake"));
}
#[test]
fn duplicate_method_definitions_are_not_arbitrarily_selected() {
    let graph = analyze(&input(vec![file(
        "app.rb",
        "class Worker\n def work; end\n def work; end\n def run; work(); end\nend\n",
    )]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 0);
}
#[test]
fn comments_strings_unicode_and_modes_keep_stable_anchors() {
    let source = "# class Fake; end\ntext = 'def bogus; end'\n# 中文 😀\ndef work\n  1\nend\ndef run\n  work()\nend\n";
    let input = input(vec![file("app.rb", source)]);
    let full = analyze(&input).unwrap();
    valid(&full);
    assert!(
        !full
            .nodes
            .iter()
            .any(|n| n.name == "Fake" || n.name == "bogus")
    );
    let demand = analyze_demand_file(&input, "app.rb").unwrap();
    let batch = analyze_batch(&input, &["app.rb".into()]).unwrap();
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
        3
    );
    assert_eq!(count(&full, "run", "work", "calls"), 1);
}
#[test]
fn ruby_batch_neighbors_only_supply_declarations() {
    let input = input(vec![
        file(
            "helper.rb",
            "class Helper\n def self.hidden; end\n def self.work; hidden(); end\nend\n",
        ),
        file(
            "main.rb",
            "require_relative 'helper'\ndef run; Helper.work(); end\n",
        ),
    ]);
    let graph = analyze_batch(&input, &["main.rb".into()]).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 0);
    assert!(node(&graph, "helper.rb", "file").analysis_context_only);
    assert_eq!(graph.coverage.files_analyzed, 1);
}
#[test]
fn invalid_ruby_has_an_incomplete_result() {
    let graph = analyze(&input(vec![file("bad.rb", "class Worker\n def run(\n")])).unwrap();
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("ruby-parse:"))
    );
}
