use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_demand_file, analyze_directory, analyze_file},
    model::{Graph, GraphNode, InputFile, ProjectInput, content_hash},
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
        root: "/projects/web".into(),
        project_id: "web-test".into(),
        files,
        ..Default::default()
    }
}
fn node<'a>(graph: &'a Graph, name: &str, kind: &str) -> &'a GraphNode {
    graph
        .nodes
        .iter()
        .find(|node| node.name == name && node.kind == kind)
        .unwrap_or_else(|| {
            panic!(
                "missing {kind} {name}; nodes={:?}; errors={:?}",
                graph
                    .nodes
                    .iter()
                    .map(|node| (&node.name, &node.kind))
                    .collect::<Vec<_>>(),
                graph.coverage.errors
            )
        })
}
fn edges(graph: &Graph, from: &str, to: &str, kind: &str) -> usize {
    graph
        .edges
        .iter()
        .filter(|edge| edge.kind == kind)
        .filter(|edge| {
            graph
                .nodes
                .iter()
                .any(|node| node.id == edge.from && node.name == from)
                && graph
                    .nodes
                    .iter()
                    .any(|node| node.id == edge.to && node.name == to)
        })
        .count()
}
#[test]
fn typescript_extracts_declarations_types_imports_and_calls() {
    let graph=analyze(&input(vec![
        file("package.json",r#"{"name":"web","version":"1.0.0"}"#),
        file("src/types.ts","export interface Person { name: string }\nexport type Name = Person['name'];\nexport enum Status { Ready, Done }\n"),
        file("src/helper.ts","/** Say hello. */\nexport function greet(person: string) { return person; }\n"),
        file("src/main.ts","import { greet as hello } from './helper.js';\nimport type { Person } from './types';\nexport class Service implements Person { name = 'demo'; run() { return hello(this.name); } }\nexport const boot = (user: Person) => hello(user.name);\n"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    node(&graph, "Person", "interface");
    node(&graph, "Name", "type");
    node(&graph, "Status", "enum");
    node(&graph, "Service", "class");
    node(&graph, "run", "method");
    node(&graph, "boot", "function");
    assert_eq!(edges(&graph, "run", "greet", "calls"), 1);
    assert_eq!(edges(&graph, "boot", "greet", "calls"), 1);
    assert_eq!(edges(&graph, "Service", "Person", "implements"), 1);
    assert!(edges(&graph, "boot", "Person", "uses-type") > 0);
    assert!(
        node(&graph, "greet", "function")
            .documentation
            .contains("Say hello")
    );
}
#[test]
fn react_tsx_and_jsx_components_hooks_and_props_are_linked() {
    let graph=analyze(&input(vec![
        file("package.json",r#"{"name":"react-demo","dependencies":{"react":"^19.0.0"}}"#),
        file("src/Button.tsx","export interface ButtonProps { title: string }\nexport default function Button(props: ButtonProps) { return <button>{props.title}</button>; }\n"),
        file("src/App.tsx","import { memo, useState } from 'react';\nimport Button from './Button';\nexport const App = memo(() => { const [count, setCount] = useState(0); return <Button title={String(count)} />; });\n"),
        file("src/Other.jsx","import Button from './Button'; export function Other(){return <><Button title='x'/></>; }"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    node(&graph, "Button", "component");
    node(&graph, "App", "component");
    node(&graph, "Other", "component");
    assert_eq!(edges(&graph, "App", "Button", "renders"), 1);
    assert_eq!(edges(&graph, "Other", "Button", "renders"), 1);
    assert!(edges(&graph, "App", "react", "calls") > 0);
    assert!(graph.nodes.iter().all(|node| node.name != "button"));
}
#[test]
fn explicit_default_named_namespace_and_star_reexports_resolve_without_global_guessing() {
    let graph=analyze(&input(vec![
        file("lib/math.mts","export function sum(a:number,b:number){return a+b;} export default function format(){return 'x';}"),
        file("lib/index.ts","export { sum as add, default as fmt } from './math.mjs';"),
        file("entry.js","import * as math from './lib'; export function run(){math.add(1,2);math.fmt();}"),
        file("unrelated.js","export function add(){return 1;}"),
    ])).unwrap();
    assert_eq!(edges(&graph, "run", "sum", "calls"), 1);
    assert_eq!(edges(&graph, "run", "format", "calls"), 1);
    assert_eq!(edges(&graph, "run", "add", "calls"), 0);
}
#[test]
fn lexical_shadowing_does_not_link_parameters_to_imported_or_global_functions() {
    let graph=analyze(&input(vec![
        file("api.ts","export function send(){}"),
        file("entry.ts","import { send } from './api'; function one(send:()=>void){send();} function two(){send();} function three(){ const send = 1; send(); }"),
    ])).unwrap();
    assert_eq!(edges(&graph, "one", "send", "calls"), 0);
    assert_eq!(edges(&graph, "two", "send", "calls"), 1);
    assert_eq!(edges(&graph, "three", "send", "calls"), 0);
}
#[test]
fn commonjs_namespace_destructuring_and_exports_are_supported() {
    let graph=analyze(&input(vec![
        file("lib.cjs","function work(){return 1;} exports.work = work;"),
        file("entry.cjs","const lib = require('./lib.cjs'); const { work: task }=require('./lib.cjs'); function run(){lib.work();task();} module.exports = run;"),
    ])).unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "run", "work", "calls"), 2);
    assert!(edges(&graph, "entry.cjs", "run", "exports") > 0);
}
#[test]
fn tsconfig_jsonc_aliases_and_unicode_anchors_are_exact() {
    let text = "// 🙂 中文\r\nexport function 数据(){ return 'ok'; }\r\n";
    let mut src = file("src/util.ts", text);
    src.unsaved = true;
    let graph = analyze(&input(vec![
        file(
            "tsconfig.json",
            r#"{
            // TypeScript accepts comments, URLs remain string data.
            "compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"],},},
            "url":"https://example.test/path//value",
        }"#,
        ),
        src,
        file(
            "src/main.ts",
            "import { 数据 as load } from '@/util'; export const start = () => load();",
        ),
    ]))
    .unwrap();
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
    assert_eq!(edges(&graph, "start", "数据", "calls"), 1);
    let anchor = node(&graph, "数据", "function").source.as_ref().unwrap();
    assert_eq!(anchor.path, "src/util.ts");
    assert_eq!(anchor.range.start.line, 1);
    assert_eq!(anchor.content_hash, content_hash(text));
    assert!(anchor.unsaved);
    assert_eq!(anchor.excerpt, "function 数据(){ return 'ok'; }");
}
#[test]
fn parse_error_is_reported_without_losing_other_files() {
    let graph = analyze(&input(vec![
        file("broken.ts", "export function broken( {"),
        file("valid.ts", "export function valid(){return 1;}"),
    ]))
    .unwrap();
    node(&graph, "valid", "function");
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|error| error.starts_with("script-parse: broken.ts"))
    );
    assert!(graph.coverage.truncated);
}
#[test]
fn all_script_extensions_are_admitted_with_deterministic_output() {
    let source = input(
        ["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"]
            .into_iter()
            .enumerate()
            .map(|(index, ext)| {
                file(
                    &format!("src/f{index}.{ext}"),
                    &format!("function f{index}(){{return {index};}}"),
                )
            })
            .collect(),
    );
    let a = analyze(&source).unwrap();
    let b = analyze(&source).unwrap();
    assert_eq!(a.coverage.files_analyzed, 8);
    assert_eq!(a.project.language, "mixed");
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );
    for index in 0..8 {
        node(&a, &format!("f{index}"), "function");
    }
}
#[test]
fn file_directory_and_demand_modes_use_the_same_symbol_identity() {
    let source = input(vec![
        file("src/a.ts", "export function a(){}"),
        file(
            "src/b.ts",
            "import {a} from './a';export function b(){a();}",
        ),
    ]);
    let full = analyze(&source).unwrap();
    for graph in [
        analyze_file(&source, "src/b.ts").unwrap(),
        analyze_demand_file(&source, "src/b.ts").unwrap(),
        analyze_directory(&source, "src").unwrap(),
    ] {
        assert_eq!(
            node(&full, "b", "function").id,
            node(&graph, "b", "function").id
        );
        assert_eq!(edges(&graph, "b", "a", "calls"), 1);
    }
}
#[test]
fn mixed_rust_and_typescript_projects_retain_both_languages() {
    let graph = analyze(&input(vec![
        file(
            "Cargo.toml",
            "[package]\nname='backend'\nversion='0.1.0'\nedition='2024'\n",
        ),
        file("src/lib.rs", "pub fn backend() {}"),
        file(
            "frontend/package.json",
            r#"{"name":"frontend","version":"1.0.0"}"#,
        ),
        file("frontend/src/main.ts", "export function frontend() {}"),
    ]))
    .unwrap();
    node(&graph, "backend", "function");
    node(&graph, "frontend", "function");
    assert_eq!(graph.project.language, "mixed");
    assert!(
        graph
            .nodes
            .iter()
            .any(|node| node.kind == "package" && node.name == "frontend")
    );
}
#[test]
fn graph_limits_remain_enforced_and_input_exclusions_apply() {
    let mut source = input(vec![
        file("src/main.ts", "export function main(){return 1;}"),
        file("node_modules/evil/index.js", "export function ignored(){}"),
        file("../escape.js", "export function escaped(){}"),
    ]);
    source.config.max_nodes = 4;
    let graph = analyze(&source).unwrap();
    assert!(graph.nodes.len() <= 4);
    assert!(
        !graph
            .nodes
            .iter()
            .any(|node| matches!(node.name.as_str(), "ignored" | "escaped"))
    );
    for edge in &graph.edges {
        assert!(graph.nodes.iter().any(|node| node.id == edge.from));
        assert!(graph.nodes.iter().any(|node| node.id == edge.to));
    }
}

#[test]
fn default_react_wrappers_and_object_private_methods_are_readable() {
    let graph=analyze(&input(vec![
        file("Widget.tsx","export default function Widget(){return <button/>;}"),
        file("Default.tsx","import {memo} from 'react'; import Widget from './Widget'; export default memo(()=> <Widget/>);"),
        file("api.js","const api = { work(){return 1;}, arrow:()=>2 }; function start(){api.work();api.arrow();} class Service { #helper(){} run(){this.#helper();} }"),
    ])).unwrap();
    node(&graph, "default", "component");
    node(&graph, "work", "method");
    node(&graph, "arrow", "method");
    node(&graph, "#helper", "method");
    assert_eq!(edges(&graph, "default", "Widget", "renders"), 1);
    assert_eq!(edges(&graph, "start", "work", "calls"), 1);
    assert_eq!(edges(&graph, "start", "arrow", "calls"), 1);
    assert_eq!(edges(&graph, "run", "#helper", "calls"), 1);
}
#[test]
fn json_root_validation_and_unclosed_comments_are_reported() {
    let graph = analyze(&input(vec![
        file("package.json", "[]"),
        file("tsconfig.json", "{} /* unfinished"),
        file("src/main.ts", "export function main(){}"),
    ]))
    .unwrap();
    node(&graph, "main", "function");
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|error| error.starts_with("package-parse:"))
    );
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|error| error.starts_with("script-config-parse:"))
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|value| value.starts_with("configuration-anchor-limit:"))
    );
}
#[test]
fn root_baseurl_and_language_specific_extension_precedence_agree() {
    let graph = analyze(&input(vec![
        file(
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
        ),
        file("src/theme.ts", "export const unrelated = 1;"),
        file("src/_theme.scss", "$color: red;"),
        file("src/theme.css", ".theme { color: blue; }"),
        file("src/main.scss", "@use '@/theme';"),
        file("styles.js", "import './src/_theme.scss';"),
        file(
            "App.vue",
            "<template><div /></template><style lang='scss'>@use '@/theme';</style>",
        ),
        file("utils/shared.ts", "export function fromTs(){}"),
        file("utils/shared.js", "export function fromJs(){}"),
        file(
            "typed.ts",
            "import {fromTs} from 'utils/shared'; export function typed(){fromTs();}",
        ),
        file(
            "plain.js",
            "import {fromJs} from 'utils/shared'; export function plain(){fromJs();}",
        ),
    ]))
    .unwrap();
    assert_eq!(edges(&graph, "typed", "fromTs", "calls"), 1);
    assert_eq!(edges(&graph, "plain", "fromJs", "calls"), 1);
    assert_eq!(edges(&graph, "main.scss", "_theme.scss", "imports"), 1);
    assert_eq!(edges(&graph, "style", "_theme.scss", "imports"), 1);
    assert_eq!(edges(&graph, "styles.js", "_theme.scss", "imports"), 1);
    assert_eq!(edges(&graph, "main.scss", "theme.ts", "imports"), 0);
    assert_eq!(edges(&graph, "style", "theme.ts", "imports"), 0);
}
#[test]
fn named_function_expression_recursion_keeps_its_lexical_alias() {
    let graph = analyze(&input(vec![file(
        "fn.js",
        "export const run = function inner(){ inner(); }; function outer(){inner();}",
    )]))
    .unwrap();
    assert_eq!(edges(&graph, "run", "run", "calls"), 1);
    assert_eq!(edges(&graph, "outer", "run", "calls"), 0);
}

#[test]
fn vue_options_static_component_aliases_resolve() {
    let graph=analyze(&input(vec![
        file("Child.vue","<template><span>child</span></template>"),
        file("Parent.vue","<template><alias-card /></template><script lang='ts'>import {defineComponent} from 'vue';import Child from './Child.vue';export default defineComponent({components:{AliasCard:Child}});</script>"),
        file("Plain.vue","<template><Alias /></template><script>import Child from './Child.vue';export default {components:{Alias:Child}};</script>"),
    ])).unwrap();
    assert_eq!(edges(&graph, "Parent", "Child", "renders"), 1);
    assert_eq!(edges(&graph, "Plain", "Child", "renders"), 1);
}
