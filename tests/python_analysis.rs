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
        root: "/work/python".into(),
        project_id: "python-test".into(),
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
fn classes_functions_async_methods_docstrings_and_inheritance() {
    let g = analyze(&input(vec![file(
        "app.py",
        r#"
class Base:
    pass

class Worker(Base):
    """A worker with documentation."""
    def helper(self):
        return 1
    async def run(self, peer: Base) -> Base:
        self.helper()
        return peer

def main():
    return Worker()

type UserId = int
"#,
    )]))
    .unwrap();
    valid(&g);
    node(&g, "Base", "class");
    node(&g, "Worker", "class");
    node(&g, "run", "method");
    node(&g, "main", "function");
    node(&g, "UserId", "type");
    assert!(
        node(&g, "Worker", "class")
            .documentation
            .contains("worker with documentation")
    );
    assert_eq!(count(&g, "Worker", "Base", "extends"), 1);
    assert_eq!(count(&g, "run", "helper", "calls"), 1);
    assert_eq!(count(&g, "main", "Worker", "calls"), 1);
    assert!(count(&g, "run", "Base", "uses-type") >= 1);
}
#[test]
fn relative_and_aliased_imports_link_functions_and_typed_receivers() {
    let g=analyze(&input(vec![
        file("pyproject.toml","[project]\nname = 'demo'\nversion = '1.0'\n"),
        file("pkg/__init__.py",""),
        file("pkg/util.py","def work():\n    return 1\n\nclass Helper:\n    def save(self):\n        return work()\n"),
        file("pkg/main.py","from .util import work as start, Helper\nimport pkg.util as util\n\ndef run(helper: Helper):\n    start()\n    util.work()\n    helper.save()\n"),
    ])).unwrap();
    valid(&g);
    assert_eq!(count(&g, "run", "work", "calls"), 2);
    assert_eq!(count(&g, "run", "save", "calls"), 1);
    assert_eq!(count(&g, "main.py", "Helper", "imports"), 1);
}
#[test]
fn lexical_shadowing_and_unknown_receivers_are_not_guessed() {
    let g = analyze(&input(vec![file(
        "main.py",
        r#"
def work():
    return 1
class Helper:
    def save(self):
        pass
def shadow(work):
    work()
def dynamic(value):
    value.save()
def local_assignment():
    work = external()
    work()
def outer():
    def nested():
        return 1
    nested()
class Host:
    def explicit(self):
        self.work()
"#,
    )]))
    .unwrap();
    valid(&g);
    for from in ["shadow", "local_assignment"] {
        assert_eq!(count(&g, from, "work", "calls"), 0);
    }
    assert_eq!(count(&g, "dynamic", "save", "calls"), 0);
    assert_eq!(count(&g, "outer", "nested", "calls"), 1);
    assert_eq!(count(&g, "explicit", "work", "calls"), 0);
}
#[test]
fn duplicate_declarations_and_unimported_names_stay_unresolved() {
    let g=analyze(&input(vec![
        file("a.py","def work():\n    pass\n"),
        file("b.py","def work():\n    pass\n"),
        file("main.py","def run():\n    work()\n\ndef duplicate():\n    pass\ndef duplicate():\n    pass\ndef call_duplicate():\n    duplicate()\n")
    ])).unwrap();
    valid(&g);
    assert_eq!(count(&g, "run", "work", "calls"), 0);
    assert_eq!(count(&g, "call_duplicate", "duplicate", "calls"), 0);
}
#[test]
fn comments_strings_unicode_and_analysis_modes_preserve_real_identity() {
    let source = "# class Fake:\n#     def forged(): pass\ntext = 'def bogus(): pass'\n\ndef 工作():\n    \"\"\"中文 😀\"\"\"\n    return 1\n\ndef run():\n    工作()\n";
    let input = input(vec![file("unicode.py", source)]);
    let full = analyze(&input).unwrap();
    valid(&full);
    for absent in ["Fake", "forged", "bogus"] {
        assert!(!full.nodes.iter().any(|n| n.name == absent));
    }
    let demand = analyze_demand_file(&input, "unicode.py").unwrap();
    let batch = analyze_batch(&input, &["unicode.py".into()]).unwrap();
    assert_eq!(
        node(&full, "工作", "function").id,
        node(&demand, "工作", "function").id
    );
    assert_eq!(
        node(&full, "工作", "function").id,
        node(&batch, "工作", "function").id
    );
    assert_eq!(
        node(&full, "工作", "function")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .line,
        4
    );
    assert_eq!(count(&full, "run", "工作", "calls"), 1);
    assert!(
        full.edges
            .iter()
            .filter(|e| e.kind == "calls")
            .all(|e| e.confidence == "candidate")
    );
}
#[test]
fn batch_neighbors_only_supply_declarations() {
    let input = input(vec![
        file(
            "helper.py",
            "def hidden():\n    pass\ndef work():\n    hidden()\n",
        ),
        file(
            "main.py",
            "from helper import work\ndef run():\n    work()\n",
        ),
    ]);
    let graph = analyze_batch(&input, &["main.py".into()]).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 0);
    assert!(node(&graph, "helper.py", "file").analysis_context_only);
}
#[test]
fn malformed_python_is_explicitly_incomplete() {
    let graph = analyze(&input(vec![file("broken.py", "def broken(:\n    pass\n")])).unwrap();
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("python-parse:"))
    );
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
}
#[test]
fn instance_assignment_and_reexport_resolve_without_running_python() {
    let graph = analyze(&input(vec![
        file("pkg/__init__.py", "from .worker import Worker\n"),
        file(
            "pkg/worker.py",
            "class Worker:\n    def save(self):\n        pass\n",
        ),
        file(
            "main.py",
            "from pkg import Worker\ndef run():\n    item = Worker()\n    item.save()\n",
        ),
    ]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "Worker", "calls"), 1);
    assert_eq!(count(&graph, "run", "save", "calls"), 1);
}
#[test]
fn tiny_node_budget_is_not_reported_as_complete() {
    let mut input = input(vec![file(
        "many.py",
        "class A:\n    def first(self):\n        pass\n    def second(self):\n        pass\n",
    )]);
    input.config.max_nodes = 4;
    let graph = analyze(&input).unwrap();
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
}

#[test]
fn dotted_imports_support_namespace_packages_and_self_is_not_a_constructor() {
    let graph = analyze(&input(vec![
        file("pkg/util.py", "def work():\n    pass\n"),
        file("main.py", "import pkg.util\ndef run():\n    pkg.util.work()\n\nclass Worker:\n    def dynamic(self):\n        self()\n"),
    ])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "dynamic", "Worker", "calls"), 0);
}

#[test]
fn generic_annotations_shadow_same_named_global_classes() {
    let graph = analyze(&input(vec![file("generic.py", "class T:\n    def save(self):\n        pass\n\ndef generic[T](value: T) -> T:\n    value.save()\n    return value\n")])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "generic", "T", "uses-type"), 0);
    assert_eq!(count(&graph, "generic", "save", "calls"), 0);
}
