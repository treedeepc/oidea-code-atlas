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
        root: "/work/objc".into(),
        project_id: "objc-test".into(),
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
fn objc_classes_protocols_properties_selectors_and_c_functions() {
    let g = analyze(&input(vec![file(
        "Worker.m",
        r#"
@protocol Work
- (int)perform:(int)value with:(int)other;
@end
@interface Base
- (int)value;
@end
@interface Worker : Base <Work>
@property(nonatomic) int count;
+ (Worker *)make;
- (int)perform:(int)value with:(int)other;
@end
int helper(int value) { return value; }
@implementation Base
- (int)value { return 1; }
@end
@implementation Worker
+ (Worker *)make { return 0; }
- (int)perform:(int)value with:(int)other {
 Worker *peer = 0;
 [peer perform:value with:other];
 [self value];
 return helper(value);
}
@end
"#,
    )]))
    .unwrap();
    clean(&g);
    for (name, kind) in [
        ("Work", "interface"),
        ("Base", "class"),
        ("Worker", "class"),
        ("count", "property"),
        ("make", "method"),
        ("perform:with:", "method"),
        ("helper", "function"),
    ] {
        node(&g, name, kind);
    }
    assert_eq!(edges(&g, "extends", "Worker", "Base").len(), 1);
    assert_eq!(edges(&g, "implements", "Worker", "Work").len(), 1);
    assert_eq!(edges(&g, "calls", "perform:with:", "value").len(), 1);
    assert_eq!(
        edges(&g, "calls", "perform:with:", "perform:with:").len(),
        1
    );
    assert_eq!(edges(&g, "calls", "perform:with:", "helper").len(), 1);
    assert!(!edges(&g, "uses-type", "perform:with:", "Worker").is_empty());
    assert!(
        g.edges
            .iter()
            .filter(|e| e.kind == "calls")
            .all(|e| e.confidence == "candidate")
    );
}
#[test]
fn objc_headers_resolve_implementation_and_batch_neighbors_only_declare() {
    let data = input(vec![
        file("Worker.h", "@interface Worker\n+ (int)run;\n@end\n"),
        file(
            "Worker.m",
            "#import \"Worker.h\"\nstatic int helper(void) { return 1; }\n@implementation Worker\n+ (int)run { return helper(); }\n@end\n",
        ),
        file(
            "main.m",
            "#import \"Worker.h\"\nint main(void) { return [Worker run]; }\n",
        ),
    ]);
    let full = analyze(&data).unwrap();
    clean(&full);
    let calls = edges(&full, "calls", "main", "run");
    assert_eq!(calls.len(), 1);
    assert_eq!(
        full.nodes
            .iter()
            .find(|n| n.id == calls[0].to)
            .unwrap()
            .source
            .as_ref()
            .unwrap()
            .path,
        "Worker.m"
    );
    assert_eq!(
        full.nodes
            .iter()
            .filter(|n| n.kind == "file" && n.source.as_ref().is_some_and(|s| s.path == "Worker.h"))
            .count(),
        1
    );
    let demand = analyze_demand_file(&data, "main.m").unwrap();
    assert_eq!(edges(&demand, "calls", "main", "run").len(), 1);
    assert_eq!(
        node(&full, "main", "function").id,
        node(&demand, "main", "function").id
    );
    let batch = analyze_batch(&data, &["main.m".into()]).unwrap();
    assert_eq!(edges(&batch, "calls", "main", "run").len(), 1);
    assert!(edges(&batch, "calls", "run", "helper").is_empty());
}
#[test]
fn objc_unknown_receivers_and_mismatched_selectors_are_not_guessed() {
    let g = analyze(&input(vec![file(
        "main.m",
        r#"
@interface Worker
- (void)run:(int)value;
@end
@implementation Worker
- (void)run:(int)value {}
@end
void call(id unknown, Worker *worker) {
 [unknown run:1];
 [worker run:2];
 [worker nope:3];
 [worker run];
}
"#,
    )]))
    .unwrap();
    clean(&g);
    assert_eq!(edges(&g, "calls", "call", "run:").len(), 1);
}
#[test]
fn objc_ambiguous_category_implementations_do_not_choose_runtime_winner() {
    let g = analyze(&input(vec![
        file("Worker.h", "@interface Worker\n- (int)run;\n@end\n"),
        file(
            "first.m",
            "#import \"Worker.h\"\n@implementation Worker (First)\n- (int)run {return 1;}\n@end\n",
        ),
        file(
            "second.m",
            "#import \"Worker.h\"\n@implementation Worker (Second)\n- (int)run {return 2;}\n@end\n",
        ),
        file(
            "main.m",
            "#import \"Worker.h\"\nint call(Worker *worker) {return [worker run];}\n",
        ),
    ]))
    .unwrap();
    clean(&g);
    node(&g, "Worker(First)", "category");
    assert!(edges(&g, "calls", "call", "run").is_empty());
}
#[test]
fn objc_file_static_c_helpers_and_function_pointer_shadow_are_conservative() {
    let g=analyze(&input(vec![
 file("one.m","static int helper(void){return 1;}\nint one(void){return helper();}\n"),
 file("two.m","static int helper(void){return 2;}\nint two(void){return helper();}\nint indirect(int (*helper)(void)){return helper();}\n")
 ])).unwrap();
    clean(&g);
    for (caller, path) in [("one", "one.m"), ("two", "two.m")] {
        let call = edges(&g, "calls", caller, "helper");
        assert_eq!(call.len(), 1);
        assert_eq!(
            g.nodes
                .iter()
                .find(|n| n.id == call[0].to)
                .unwrap()
                .source
                .as_ref()
                .unwrap()
                .path,
            path
        );
    }
    assert!(edges(&g, "calls", "indirect", "helper").is_empty());
}
#[test]
fn objc_header_detection_ignores_comment_and_string_directives() {
    let g=analyze(&input(vec![
 file("plain.h","/* @interface Forged @end */\nconst char *text = \"@protocol Fake @end\";\nint helper(void);\n"),
 file("plain.c","#include \"plain.h\"\nint helper(void){return 1;}\n")
 ])).unwrap();
    clean(&g);
    assert!(
        !g.nodes
            .iter()
            .any(|n| n.name == "Forged" || n.name == "Fake")
    );
    assert_eq!(
        g.nodes
            .iter()
            .filter(|n| n.kind == "file" && n.source.as_ref().is_some_and(|s| s.path == "plain.h"))
            .count(),
        1
    );
}
#[test]
fn objc_unicode_ranges_strings_and_comments_are_precise() {
    let source = "/* 中文 😀 */ @interface Worker\n+ (void)run;\n@end\n@implementation Worker\n+ (void)run {}\n@end\nvoid call(void){ const char *s=\"[Worker run]\"; /* [Worker run] */ [Worker run]; }\n";
    let data = input(vec![file("unicode.m", source)]);
    let g = analyze(&data).unwrap();
    clean(&g);
    assert_eq!(
        node(&g, "Worker", "class")
            .source
            .as_ref()
            .unwrap()
            .range
            .start
            .character,
        "/* 中文 😀 */ ".encode_utf16().count() as u32
    );
    assert_eq!(edges(&g, "calls", "call", "run").len(), 1);
    let demand = analyze_demand_file(&data, "unicode.m").unwrap();
    assert_eq!(
        node(&g, "call", "function").id,
        node(&demand, "call", "function").id
    );
}
#[test]
fn objc_malformed_and_objcpp_template_syntax_report_incomplete_coverage() {
    for (path, source) in [
        ("broken.m", "@interface Broken\n- (void)bad(;\n"),
        (
            "mixed.mm",
            "template <typename T> T identity(T value) {return value;}\n@interface Worker\n@end\n",
        ),
    ] {
        let g = analyze(&input(vec![file(path, source)])).unwrap();
        assert!(
            g.coverage.errors.iter().any(|e| e.contains("objc-parse")),
            "{:?}",
            g.coverage.errors
        );
        assert!(g.coverage.truncated);
    }
}
#[test]
fn objcxx_objc_c_subset_is_accepted_without_claiming_cpp_analysis() {
    let g=analyze(&input(vec![file("subset.mm","@interface Worker\n+ (int)run;\n@end\n@implementation Worker\n+ (int)run {return 1;}\n@end\nint main(void){return [Worker run];}\n")])).unwrap();
    clean(&g);
    assert_eq!(edges(&g, "calls", "main", "run").len(), 1);
    assert!(
        g.coverage
            .limitations
            .iter()
            .any(|l| l.contains("objcxx-subset"))
    );
}

#[test]
fn focused_objective_c_header_keeps_priority_over_unrelated_c_budget() {
    let native: String = (0..40)
        .map(|i| format!("int helper_{i}(void) {{ return {i}; }}\n"))
        .collect();
    let mut project = input(vec![
        file("Focus.h", "@interface Focus\n- (int)value;\n@end\n"),
        file("Unrelated.c", &native),
    ]);
    project.config.max_nodes = 12;
    let graph = analyze_demand_file(&project, "Focus.h").unwrap();
    assert_eq!(
        node(&graph, "Focus", "class").source.as_ref().unwrap().path,
        "Focus.h"
    );
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
}
