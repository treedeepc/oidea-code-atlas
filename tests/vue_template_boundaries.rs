use openidea_plugin_treedeep_atlas::{analysis, model::*};

fn graph(app: &str) -> Graph {
    analysis::analyze(&ProjectInput {
        project_id: "vue-template-boundaries".into(),
        root: "/vue-template-boundaries".into(),
        files: [
            ("App.vue", app),
            ("Fake.vue", "<template><aside /></template>"),
            ("Real.vue", "<template><main /></template>"),
            ("logic.ts", "export function logic() { return 1; }"),
            ("theme.css", ".external { color: blue; }"),
        ]
        .into_iter()
        .map(|(path, text)| InputFile {
            path: path.into(),
            text: text.into(),
            unsaved: false,
        })
        .collect(),
        ..Default::default()
    })
    .unwrap()
}

const IMPORTS: &str = "<script setup lang=\"ts\">import Fake from './Fake.vue'; import Real from './Real.vue'; import Input from './Real.vue'; function actual() { return 1; }</script>";

fn has_element(graph: &Graph, name: &str) -> bool {
    graph
        .nodes
        .iter()
        .any(|node| node.kind == "element" && node.name == name)
}

fn renders(graph: &Graph, name: &str) -> bool {
    let component = graph
        .nodes
        .iter()
        .find(|node| node.kind == "component" && node.name == name)
        .unwrap();
    graph
        .edges
        .iter()
        .any(|edge| edge.kind == "renders" && edge.to == component.id)
}

fn assert_valid_edges(graph: &Graph) {
    let ids: std::collections::BTreeSet<_> = graph.nodes.iter().map(|node| &node.id).collect();
    assert!(graph.nodes.iter().all(|node| {
        node.parent_id
            .as_ref()
            .is_none_or(|parent| ids.contains(parent))
    }));
    assert!(
        graph
            .edges
            .iter()
            .all(|edge| ids.contains(&edge.from) && ids.contains(&edge.to))
    );
}

#[test]
fn interpolation_is_opaque_while_real_and_void_named_components_keep_structure() {
    let graph = graph(&format!(
        "<template><div>{{{{ '<Fake/>' }}}}</div><Real /><Input><span id=\"slot\">slot</span></Input></template>{IMPORTS}"
    ));
    assert!(!has_element(&graph, "Fake"));
    assert!(!renders(&graph, "Fake"));
    assert!(has_element(&graph, "Real"));
    assert!(renders(&graph, "Real"));
    let input = graph
        .nodes
        .iter()
        .find(|node| node.kind == "element" && node.name == "Input")
        .unwrap();
    let slot = graph
        .nodes
        .iter()
        .find(|node| node.kind == "element" && node.name == "span#slot")
        .unwrap();
    assert_eq!(slot.parent_id.as_deref(), Some(input.id.as_str()));
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
}

#[test]
fn interpolated_raw_text_and_sfc_tags_do_not_change_real_boundaries() {
    let app = [
        "<template>{{ '<script>' }}<Real />",
        "{{ '</template><script>function ghost() {}</script><template>' }}<Real />",
        "{{ '<!-- <Fake/> -->' }}</template>",
        IMPORTS,
    ]
    .concat();
    let graph = graph(&app);
    assert!(renders(&graph, "Real"));
    assert!(!renders(&graph, "Fake"));
    assert!(!has_element(&graph, "Fake"));
    assert!(
        graph
            .nodes
            .iter()
            .any(|node| node.kind == "function" && node.name == "actual")
    );
    assert!(!graph.nodes.iter().any(|node| node.name == "ghost"));
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|node| node.kind == "element" && node.name == "script")
            .count(),
        1
    );
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
}

#[test]
fn strings_escapes_comments_objects_and_template_literals_keep_their_delimiters() {
    let expressions = [
        r#"' }} <Fake/>'"#,
        r#"'it\'s }} <Fake/>'"#,
        r#"({ text: "}} <Fake/>", nested: { flag: true } }).text"#,
        "value /* }} <Fake/> */",
        "value // }} <Fake/>\r\n",
        r#"/[}]{2}/.test(value) ? '<Fake/>' : ''"#,
        r#"` }} <Fake/> ${ `nested ${ { x: '}} <Fake/>' }.x }` }`"#,
    ];
    for expression in expressions {
        let app = [
            "<template>{{ ",
            expression,
            " }}<Real /></template>",
            IMPORTS,
        ]
        .concat();
        let graph = graph(&app);
        assert!(!has_element(&graph, "Fake"), "{expression}");
        assert!(!renders(&graph, "Fake"), "{expression}");
        assert!(renders(&graph, "Real"), "{expression}");
        assert!(
            graph.coverage.errors.is_empty(),
            "{expression}: {:?}",
            graph.coverage.errors
        );
    }
}

#[test]
fn attribute_values_and_real_script_style_blocks_are_not_template_text() {
    let app = [
        r#"<template><div data-code="{{ '<Fake/>' }}" /><Real />"#,
        r#"<script>const marker = "{{"; const text = "<Ghost/>"; function nested() {}</script>"#,
        r#"<style>.inside::after { content: "{{ <Ghost/>"; }</style></template>"#,
        r#"<script setup lang="ts">import Real from './Real.vue'; const marker = "{{"; function actual() { return 1; }</script>"#,
        r#"<style>.outside::after { content: "{{ <Ghost/>"; }</style>"#,
    ].concat();
    let graph = graph(&app);
    assert!(renders(&graph, "Real"));
    assert!(!has_element(&graph, "Fake"));
    assert!(!has_element(&graph, "Ghost"));
    assert!(
        graph
            .nodes
            .iter()
            .any(|node| node.kind == "function" && node.name == "actual")
    );
    assert!(
        !graph
            .nodes
            .iter()
            .any(|node| node.kind == "function" && node.name == "nested")
    );
    for name in [".inside::after", ".outside::after"] {
        assert!(
            graph
                .nodes
                .iter()
                .any(|node| node.kind == "selector" && node.name == name),
            "{name}"
        );
    }
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
}

#[test]
fn unicode_crlf_and_interpolation_masking_preserve_original_source_anchors() {
    let app = [
        "<template>\r\n  汉😀{{ '}} <Fake/>' }}<Real />\r\n</template>\r\n",
        "<script setup lang=\"ts\">\r\nimport Real from './Real.vue';\r\nfunction actual() { return '汉😀'; }\r\n</script>\r\n",
        "<style>\r\n.box { --色: red; }\r\n</style>",
    ].concat();
    let graph = graph(&app);
    let real = graph
        .nodes
        .iter()
        .find(|node| node.kind == "component" && node.name == "Real")
        .unwrap();
    let relation = graph
        .edges
        .iter()
        .find(|edge| edge.kind == "renders" && edge.to == real.id)
        .unwrap();
    let source = relation.source.as_ref().unwrap();
    let line = app.lines().nth(1).unwrap();
    let character = line[..line.find("<Real />").unwrap()]
        .encode_utf16()
        .count() as u32;
    assert_eq!(source.path, "App.vue");
    assert_eq!(source.range.start, Position { line: 1, character });
    assert_eq!(source.excerpt, "<Real />");
    assert_eq!(source.content_hash, content_hash(&app));
    let actual = graph
        .nodes
        .iter()
        .find(|node| node.kind == "function" && node.name == "actual")
        .unwrap()
        .source
        .as_ref()
        .unwrap();
    assert_eq!(
        actual.range.start,
        Position {
            line: 5,
            character: 0
        }
    );
    assert_eq!(actual.excerpt, "function actual() { return '汉😀'; }");
    let variable = graph
        .nodes
        .iter()
        .find(|node| node.kind == "style-variable" && node.name == "--色")
        .unwrap()
        .source
        .as_ref()
        .unwrap();
    assert_eq!(
        variable.range.start,
        Position {
            line: 8,
            character: 7
        }
    );
    assert_eq!(variable.excerpt, "--色: red;");
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
}

#[test]
fn self_closing_vue_external_blocks_do_not_consume_following_template() {
    let graph = graph(
        "<script src=\"./logic.ts\" />\r\n<style src=\"./theme.css\" />\r\n<template><div id=\"alive\" /></template>",
    );
    assert!(has_element(&graph, "div#alive"));
    for path in ["logic.ts", "theme.css"] {
        let target = graph
            .nodes
            .iter()
            .find(|node| {
                node.kind == "file"
                    && node
                        .source
                        .as_ref()
                        .is_some_and(|source| source.path == path)
            })
            .unwrap();
        assert!(
            graph
                .edges
                .iter()
                .any(|edge| edge.kind == "imports" && edge.to == target.id),
            "{path}"
        );
    }
    assert!(
        graph.coverage.errors.is_empty(),
        "{:?}",
        graph.coverage.errors
    );
}

#[test]
fn unfinished_interpolation_reports_a_diagnostic_and_recovers_the_next_sfc_block() {
    let graph = graph(&format!("<template><div>{{{{ value </template>{IMPORTS}"));
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|error| error.contains("unclosed Vue template interpolation"))
    );
    assert!(
        graph
            .nodes
            .iter()
            .any(|node| node.kind == "function" && node.name == "actual")
    );
    assert_valid_edges(&graph);
}

#[test]
fn ordinary_html_keeps_double_braces_as_text_around_real_elements() {
    let graph = analysis::analyze(&ProjectInput {
        project_id: "html-braces".into(),
        root: "/html-braces".into(),
        files: vec![InputFile {
            path: "index.html".into(),
            text: "<div>{{ <section id=\"literal\" /> }}</div>".into(),
            unsaved: false,
        }],
        ..Default::default()
    })
    .unwrap();
    assert!(has_element(&graph, "section#literal"));
}

#[test]
fn interpolation_nesting_is_bounded_without_dangling_structure() {
    let app = [
        "<template>{{ ",
        &"(".repeat(256),
        "value",
        &")".repeat(256),
        " }}</template>",
        IMPORTS,
    ]
    .concat();
    let graph = graph(&app);
    assert!(graph.coverage.truncated);
    assert_valid_edges(&graph);
}
