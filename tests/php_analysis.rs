use openidea_plugin_treedeep_atlas::{
    analysis::{
        RelationPartition, analyze, analyze_batch, analyze_batch_partition, analyze_demand_file,
    },
    model::{Graph, GraphNode, InputFile, ProjectInput},
};
use std::collections::BTreeSet;
fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/work/php".into(),
        project_id: "php-test".into(),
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
fn edges(g: &Graph, from: &str, to: &str, kind: &str) -> usize {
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
fn php_declarations_inheritance_traits_and_typed_calls() {
    let g=analyze(&input(vec![file("App.php",r#"<?php
namespace Demo;
interface Named { public function title(): string; }
trait Audit { public function trace(): void {} }
class Base {}
class Repository { public function save(): void {} }
/** Order service documentation. */
class Service extends Base implements Named {
    use Audit;
    private Repository $repository;
    public function __construct(Repository $repository) { $this->repository = $repository; }
    public function title(): string { return 'service'; }
    public function run(Repository $typed): void { $typed->save(); $this->repository->save(); $this->trace(); }
}
enum Status { case Ready; case Done; }
function helper(): void {}
helper();
"#)] )).unwrap();
    valid(&g);
    for (name, kind) in [
        ("Demo", "namespace"),
        ("Named", "interface"),
        ("Audit", "trait"),
        ("Service", "class"),
        ("repository", "property"),
        ("__construct", "constructor"),
        ("Status", "enum"),
        ("Ready", "variant"),
        ("helper", "function"),
    ] {
        node(&g, name, kind);
    }
    assert!(
        node(&g, "Service", "class")
            .documentation
            .contains("Order service")
    );
    assert_eq!(edges(&g, "Service", "Base", "extends"), 1);
    assert_eq!(edges(&g, "Service", "Named", "implements"), 1);
    assert_eq!(edges(&g, "Service", "Audit", "uses-type"), 1);
    assert_eq!(edges(&g, "run", "save", "calls"), 2);
    assert_eq!(edges(&g, "run", "trace", "calls"), 1);
    assert_eq!(edges(&g, "Demo", "helper", "calls"), 1);
}
#[test]
fn php_group_alias_function_imports_and_cross_file_constructors() {
    let g=analyze(&input(vec![
        file("lib/Worker.php",r#"<?php namespace Lib; class Worker { public function __construct(int $n=0) {} public static function start() {} public function work() {} } function launch() {}"#),
        file("app/Main.php",r#"<?php namespace App; use Lib\{Worker as Job}; use function Lib\launch as begin;
class Main { public function run(Job $job) { $job->work(); Job::start(); begin(); $local = new Job(1); $local->work(); } }"#),
    ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "Main.php", "Worker", "imports"), 1);
    assert_eq!(edges(&g, "Main.php", "launch", "imports"), 1);
    assert_eq!(edges(&g, "run", "work", "calls"), 2);
    assert_eq!(edges(&g, "run", "start", "calls"), 1);
    assert_eq!(edges(&g, "run", "launch", "calls"), 1);
    assert_eq!(edges(&g, "run", "__construct", "calls"), 1);
}
#[test]
fn php_dynamic_receivers_strings_and_comments_do_not_invent_edges() {
    let g = analyze(&input(vec![file(
        "Main.php",
        r#"<?php
// class Fake { function forged() {} }
class Worker { public static function work() {} }
class Main { public function run($unknown,$callback) {
    $text='Worker::work(); class Phantom {}';
    $unknown->work(); $callback(); $type='Worker'; $type::work();
    $typed=new Worker(); $typed->work(); $typed=unknown(); $typed->work();
}}
"#,
    )]))
    .unwrap();
    valid(&g);
    assert!(
        !g.nodes
            .iter()
            .any(|n| matches!(n.name.as_str(), "Fake" | "forged" | "Phantom"))
    );
    assert_eq!(edges(&g, "run", "work", "calls"), 1);
}
#[test]
fn php_namespace_aliases_do_not_leak_between_bracketed_blocks() {
    let g = analyze(&input(vec![file(
        "Main.php",
        r#"<?php
namespace Library { class Worker { public static function work(){} } }
namespace One { use Library\Worker as Alias; function run(){ Alias::work(); } }
namespace Two { function other(){ Alias::work(); } }
"#,
    )]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "work", "calls"), 1);
    assert_eq!(edges(&g, "other", "work", "calls"), 0);
}
#[test]
fn php_includes_and_global_function_calls_are_static_candidates() {
    let g = analyze(&input(vec![
        file("src/util.php", "<?php function helper() {}"),
        file(
            "src/main.php",
            "<?php require_once 'util.php'; function run(){ helper(); }",
        ),
    ]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "main.php", "util.php", "imports"), 1);
    assert_eq!(edges(&g, "run", "helper", "calls"), 1);
}
#[test]
fn php_overlapping_declarations_remain_ambiguous() {
    let g = analyze(&input(vec![
        file(
            "A.php",
            "<?php namespace App; class Duplicate { public static function work(){} }",
        ),
        file(
            "B.php",
            "<?php namespace App; class Duplicate { public static function work(){} }",
        ),
        file(
            "Main.php",
            "<?php namespace App; function run(){ Duplicate::work(); }",
        ),
    ]))
    .unwrap();
    valid(&g);
    assert_eq!(edges(&g, "run", "work", "calls"), 0);
}
#[test]
fn php_unicode_ranges_stable_ids_and_batch_context() {
    let source = "<?php /* 中文 😀 */ function run(Worker $worker) { $worker->work(); }";
    let input = input(vec![
        file("Main.php", source),
        file(
            "Worker.php",
            "<?php class Worker { public function work(){ $this->hidden(); } public function hidden(){} }",
        ),
    ]);
    let full = analyze(&input).unwrap();
    let batch = analyze_batch(&input, &["Main.php".into()]).unwrap();
    let demand = analyze_demand_file(&input, "Main.php").unwrap();
    valid(&full);
    valid(&batch);
    let method = node(&full, "run", "function");
    assert_eq!(method.id, node(&batch, "run", "function").id);
    assert_eq!(method.id, node(&demand, "run", "function").id);
    assert_eq!(
        method.source.as_ref().unwrap().range.start.character,
        source[..source.find("function run").unwrap()]
            .encode_utf16()
            .count() as u32
    );
    assert_eq!(edges(&batch, "run", "work", "calls"), 1);
    assert_eq!(edges(&batch, "work", "hidden", "calls"), 0);
    assert!(node(&batch, "Worker.php", "file").analysis_context_only);
}
#[test]
fn php_invalid_source_is_explicitly_incomplete() {
    let g = analyze(&input(vec![file(
        "Broken.php",
        "<?php class Broken { function broken( {",
    )]))
    .unwrap();
    assert!(
        g.coverage
            .errors
            .iter()
            .any(|e| e.starts_with("php-parse:"))
    );
    assert!(g.coverage.truncated);
    assert_eq!(g.coverage.files_analyzed, 0);
}
#[test]
fn php_dir_includes_and_interpolated_calls_are_syntax_candidates() {
    let g=analyze(&input(vec![
        file("src/helper.php","<?php class Worker { public function work(){} }"),
        file("src/main.php",r#"<?php require __DIR__ . '/helper.php'; function run(Worker $worker){ echo "{$worker->work()}"; }"#),
    ])).unwrap();
    valid(&g);
    assert_eq!(edges(&g, "main.php", "helper.php", "imports"), 1);
    assert_eq!(edges(&g, "run", "work", "calls"), 1);
}
#[test]
fn php_relation_partitions_preserve_calls() {
    let input = input(vec![file(
        "Main.php",
        "<?php function helper(){} function run(){ helper(); helper(); helper(); }",
    )]);
    let full = analyze_batch(&input, &["Main.php".into()]).unwrap();
    let expected: BTreeSet<_> = full
        .edges
        .iter()
        .filter(|e| e.kind == "calls")
        .map(|e| e.id.clone())
        .collect();
    let mut actual = BTreeSet::new();
    for bucket in 0..4 {
        let g = analyze_batch_partition(
            &input,
            &["Main.php".into()],
            RelationPartition {
                prefix: bucket,
                bits: 2,
            },
        )
        .unwrap();
        actual.extend(
            g.edges
                .into_iter()
                .filter(|e| e.kind == "calls")
                .map(|e| e.id),
        );
    }
    assert_eq!(actual, expected);
}
