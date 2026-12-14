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
        root: "/work/go".into(),
        project_id: "go-test".into(),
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
fn structs_interfaces_aliases_functions_methods_and_embedded_types() {
    let graph = analyze(&input(vec![file(
        "main.go",
        r#"package main
type Base struct {}
// Worker handles work.
type Worker struct { Base; Value int }
type Runner interface { Run() }
type WorkerAlias = Worker
func helper() {}
func (w *Worker) Save() { helper() }
func run(w Worker) { w.Save() }
func main() { run(Worker{}) }
"#,
    )]))
    .unwrap();
    valid(&graph);
    for (name, kind) in [
        ("Base", "struct"),
        ("Worker", "struct"),
        ("Runner", "interface"),
        ("WorkerAlias", "type"),
        ("Save", "method"),
        ("Run", "method"),
        ("helper", "function"),
    ] {
        node(&graph, name, kind);
    }
    assert!(
        node(&graph, "Worker", "struct")
            .documentation
            .contains("handles work")
    );
    assert_eq!(count(&graph, "Save", "helper", "calls"), 1);
    assert_eq!(count(&graph, "run", "Save", "calls"), 1);
    assert_eq!(count(&graph, "main", "run", "calls"), 1);
    assert_eq!(count(&graph, "Worker", "Base", "uses-type"), 1);
    assert_eq!(count(&graph, "WorkerAlias", "Worker", "uses-type"), 1);
    assert!(node(&graph, "main", "function").entry_point);
}
#[test]
fn same_package_files_and_explicit_imports_link_real_declarations() {
    let graph=analyze(&input(vec![
        file("go.mod","module example.com/demo\n\ngo 1.24\n"),
        file("lib/worker.go","package worker\nfunc Work() {}\ntype Client struct{}\nfunc (c Client) Save() {}\n"),
        file("main.go","package main\nimport tools \"example.com/demo/lib\"\nfunc run(c tools.Client) { tools.Work(); c.Save(); helper() }\n"),
        file("helper.go","package main\nfunc helper() {}\n"),
    ])).unwrap();
    valid(&graph);
    for target in ["Work", "Save", "helper"] {
        assert_eq!(count(&graph, "run", target, "calls"), 1, "{target}");
    }
    assert_eq!(count(&graph, "main.go", "worker.go", "imports"), 1);
}
#[test]
fn default_import_binding_uses_declared_package_name() {
    let graph = analyze(&input(vec![
        file("go.mod", "module example.com/demo\n"),
        file("lib/v2/lib.go", "package worker\nfunc Work() {}\n"),
        file(
            "main.go",
            "package main\nimport \"example.com/demo/lib/v2\"\nfunc run(){ worker.Work() }\n",
        ),
    ]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "Work", "calls"), 1);
}
#[test]
fn local_variables_shadow_functions_and_imports_without_name_guessing() {
    let graph = analyze(&input(vec![
        file("go.mod", "module example.com/demo\n"),
        file("lib/lib.go", "package lib\nfunc Work() {}\n"),
        file(
            "main.go",
            r#"package main
import "example.com/demo/lib"
func helper() {}
type Client struct{}
func (c Client) Save(){}
func shadow(helper func()) { helper() }
func imported(lib any) { lib.Work() }
func unknown(value any) { value.Save() }
func inferred() { item := Client{}; item.Save() }
"#,
        ),
        file("other/other.go", "package other\nfunc unknownGlobal() {}\n"),
    ]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "shadow", "helper", "calls"), 0);
    assert_eq!(count(&graph, "imported", "Work", "calls"), 0);
    assert_eq!(count(&graph, "unknown", "Save", "calls"), 0);
    assert_eq!(count(&graph, "inferred", "Save", "calls"), 1);
}
#[test]
fn duplicate_build_variants_stay_ambiguous_and_conditions_are_retained() {
    let graph = analyze(&input(vec![
        file(
            "run_linux.go",
            "//go:build linux\n\npackage app\nfunc work() {}\n",
        ),
        file(
            "run_windows.go",
            "//go:build windows\n\npackage app\nfunc work() {}\n",
        ),
        file("main.go", "package app\nfunc run(){ work() }\n"),
    ]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 0);
    assert!(
        graph
            .nodes
            .iter()
            .filter(|n| n.name == "work")
            .all(|n| !n.conditions.is_empty())
    );
}
#[test]
fn comments_literals_unicode_and_modes_keep_stable_source_anchors() {
    let source = "package app\n// func Fake() {}\nvar text = \"func bogus() {}\"\n// 中文 😀\nfunc 工作() {}\nfunc run(){ 工作() }\n";
    let input = input(vec![file("unicode.go", source)]);
    let full = analyze(&input).unwrap();
    valid(&full);
    for absent in ["Fake", "bogus"] {
        assert!(!full.nodes.iter().any(|n| n.name == absent));
    }
    let demand = analyze_demand_file(&input, "unicode.go").unwrap();
    let batch = analyze_batch(&input, &["unicode.go".into()]).unwrap();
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
fn malformed_go_is_not_marked_analyzed() {
    let graph = analyze(&input(vec![file(
        "broken.go",
        "package app\nfunc broken( {",
    )]))
    .unwrap();
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|e| e.starts_with("go-parse:"))
    );
    assert!(graph.coverage.truncated);
    assert_eq!(graph.coverage.files_analyzed, 0);
}
#[test]
fn batch_context_files_do_not_emit_internal_relationships() {
    let input = input(vec![
        file("main.go", "package app\nfunc run(){ work() }\n"),
        file(
            "helper.go",
            "package app\nfunc hidden(){}\nfunc work(){hidden()}\n",
        ),
    ]);
    let graph = analyze_batch(&input, &["main.go".into()]).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "work", "calls"), 1);
    assert_eq!(count(&graph, "work", "hidden", "calls"), 0);
    assert!(node(&graph, "helper.go", "file").analysis_context_only);
}
#[test]
fn generic_type_parameters_do_not_bind_to_same_named_concrete_types() {
    let graph = analyze(&input(vec![file(
        "generic.go",
        r#"package app
type T struct{}
func (t T) Save(){}
func generic[T any](value T){value.Save()}
type Box[T any] struct{ Value T }
"#,
    )]))
    .unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "generic", "Save", "calls"), 0);
    assert_eq!(count(&graph, "generic", "T", "uses-type"), 0);
    assert_eq!(count(&graph, "Value", "T", "uses-type"), 0);
}

#[test]
fn imported_receiver_does_not_expose_unexported_methods() {
    let graph = analyze(&input(vec![
        file("go.mod", "module example.com/demo\n"),
        file("lib/lib.go", "package lib\ntype Client struct{}\nfunc (c Client) hidden(){}\nfunc (c Client) Save(){}\n"),
        file("main.go", "package main\nimport \"example.com/demo/lib\"\nfunc run(c lib.Client){ c.hidden(); c.Save() }\n"),
    ])).unwrap();
    valid(&graph);
    assert_eq!(count(&graph, "run", "hidden", "calls"), 0);
    assert_eq!(count(&graph, "run", "Save", "calls"), 1);
}
