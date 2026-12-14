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
fn zig_containers_methods_functions_and_type_references() {
    let g = analyze(&input(vec![file(
        "main.zig",
        r#"
const Item = struct {
    value: i32,
    pub fn read(self: Item) i32 { return self.value; }
};
const Status = enum { ready, done };
const Number = union { integer: i32, real: f64 };
fn take(item: Item) i32 { return item.read(); }
pub fn main() void { const item: Item = .{ .value = 1 }; _ = take(item); }
"#,
    )]))
    .unwrap();
    clean(&g);
    for (name, kind) in [
        ("Item", "struct"),
        ("Status", "enum"),
        ("Number", "union"),
        ("read", "method"),
        ("value", "field"),
        ("take", "function"),
        ("main", "function"),
    ] {
        node(&g, name, kind);
    }
    assert_eq!(edges(&g, "calls", "main", "take").len(), 1);
    assert_eq!(edges(&g, "calls", "take", "read").len(), 1);
    assert!(!edges(&g, "uses-type", "take", "Item").is_empty());
}
#[test]
fn zig_literal_file_import_alias_static_calls_and_public_visibility() {
    let data = input(vec![
        file(
            "main.zig",
            "const service = @import(\"service.zig\");\npub fn main() void { service.work(); service.hidden(); }\n",
        ),
        file(
            "service.zig",
            "pub fn work() void { hidden(); }\nfn hidden() void {}\n",
        ),
    ]);
    let g = analyze(&data).unwrap();
    clean(&g);
    assert_eq!(edges(&g, "calls", "main", "work").len(), 1);
    assert!(edges(&g, "calls", "main", "hidden").is_empty());
    assert!(g.edges.iter().any(|e| e.kind == "imports"));
    let demand = analyze_demand_file(&data, "main.zig").unwrap();
    assert_eq!(edges(&demand, "calls", "main", "work").len(), 1);
    assert_eq!(
        node(&g, "main", "function").id,
        node(&demand, "main", "function").id
    );
    let batch = analyze_batch(&data, &["main.zig".into()]).unwrap();
    assert_eq!(edges(&batch, "calls", "main", "work").len(), 1);
    assert!(edges(&batch, "calls", "work", "hidden").is_empty());
}
#[test]
fn zig_function_pointer_shadow_and_unknown_receiver_do_not_resolve() {
    let g = analyze(&input(vec![file(
        "main.zig",
        r#"
fn run() void {}
fn other() void {}
fn call(run: *const fn() void, unknown: anytype) void {
    run();
    other();
    unknown.other();
    { const other = run; other(); }
}
"#,
    )]))
    .unwrap();
    clean(&g);
    assert!(edges(&g, "calls", "call", "run").is_empty());
    assert_eq!(edges(&g, "calls", "call", "other").len(), 1);
}
#[test]
fn zig_comptime_returned_type_and_conditional_import_are_not_executed() {
    let g = analyze(&input(vec![
        file(
            "main.zig",
            r#"
fn Factory(comptime T: type) type { return struct { value: T }; }
const Dynamic = Factory(i32);
const svc = if (true) @import("one.zig") else @import("two.zig");
fn main() void { svc.work(); }
"#,
        ),
        file("one.zig", "pub fn work() void {}"),
        file("two.zig", "pub fn work() void {}"),
    ]))
    .unwrap();
    clean(&g);
    assert!(edges(&g, "calls", "main", "work").is_empty());
    assert!(
        !g.nodes
            .iter()
            .any(|n| n.name == "Dynamic" && n.kind == "struct")
    );
}
#[test]
fn zig_unimported_files_and_arity_mismatch_do_not_cross_resolve() {
    let g = analyze(&input(vec![
        file(
            "main.zig",
            "fn local(value: i32) void {}\nfn main() void { local(); hidden(); }",
        ),
        file("other.zig", "pub fn hidden() void {}"),
    ]))
    .unwrap();
    clean(&g);
    assert!(edges(&g, "calls", "main", "hidden").is_empty());
    assert!(edges(&g, "calls", "main", "local").is_empty());
}
#[test]
fn zig_comments_strings_unicode_and_stable_anchor() {
    let source = "const marker = \"中文 😀\"; fn work() void {}\nfn main() void { const s = \"work(); fn fake() void {}\";\n// work(); fn forged() void {}\nwork(); }";
    let data = input(vec![file("main.zig", source)]);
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
        "const marker = \"中文 😀\"; ".encode_utf16().count() as u32
    );
    let demand = analyze_demand_file(&data, "main.zig").unwrap();
    assert_eq!(
        node(&g, "work", "function").id,
        node(&demand, "work", "function").id
    );
}
#[test]
fn zig_private_nested_members_are_not_accessible_through_public_imports() {
    let data = input(vec![
        file(
            "main.zig",
            "const lib=@import(\"lib.zig\"); fn main() void {lib.Item.publicWork(); lib.Item.hidden(); lib.Item.Private.run();}",
        ),
        file(
            "lib.zig",
            "pub const Item=struct { pub fn publicWork() void {} fn hidden() void {} const Private=struct { pub fn run() void {} }; };",
        ),
    ]);
    let graph = analyze(&data).unwrap();
    clean(&graph);
    assert_eq!(edges(&graph, "calls", "main", "publicWork").len(), 1);
    assert!(edges(&graph, "calls", "main", "hidden").is_empty());
    assert!(edges(&graph, "calls", "main", "run").is_empty());
}
#[test]
fn zig_invalid_syntax_reports_incomplete_coverage() {
    let g = analyze(&input(vec![file("broken.zig", "fn broken( {")])).unwrap();
    assert!(g.coverage.errors.iter().any(|e| e.contains("zig-parse")));
    assert!(g.coverage.truncated);
    assert!(!g.nodes.iter().any(|n| n.kind == "function"));
}
