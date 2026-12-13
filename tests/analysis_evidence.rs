use openidea_plugin_treedeep_atlas::{
    analysis::{analyze_demand_file, source_evidence},
    model::{GraphNode, InputFile, ProjectInput, content_hash},
};

fn file(path: &str, text: impl Into<String>) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/representative".into(),
        project_id: "representative".into(),
        files,
        ..Default::default()
    }
}

#[test]
fn raw_evidence_never_parses_language_syntax_or_reports_completed_analysis() {
    let rust = format!("fn broken() {{ {}", "mod nested {".repeat(180));
    let javascript = format!("import './cycle'; {}", "function invalid( {".repeat(250));
    let graph = source_evidence(&input(vec![
        file(
            "Cargo.toml",
            "[package]\nname='actual-rust'\nversion='1.2.3'",
        ),
        file("src/lib.rs", &rust),
        file(
            "web/package.json",
            r#"{"name":"actual-web","version":"2.3.4"}"#,
        ),
        file("web/cycle.js", &javascript),
        file("web/index.html", "<div><style>@@ not parsed</style>"),
    ]))
    .unwrap();
    let files: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == "file")
        .collect();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|node| node.source_evidence_only));
    assert_eq!(graph.coverage.files_analyzed, 0);
    assert!(graph.coverage.truncated);
    assert!(graph.edges.iter().all(|edge| edge.kind == "contains"));
    assert!(
        graph
            .nodes
            .iter()
            .all(|node| matches!(node.kind.as_str(), "project" | "package" | "file"))
    );
    assert!(
        !graph
            .coverage
            .errors
            .iter()
            .any(|error| error.contains("syntax") || error.contains("parse"))
    );
    assert_eq!(
        files
            .iter()
            .find(|node| node.source.as_ref().unwrap().path == "src/lib.rs")
            .unwrap()
            .source
            .as_ref()
            .unwrap()
            .content_hash,
        content_hash(&rust)
    );
}

#[test]
fn representative_anchors_reuse_manifest_identity_and_keep_true_hashes() {
    let input = input(vec![
        file(
            "Cargo.toml",
            "[package]\nname='actual-rust'\nversion='1.2.3'",
        ),
        file("src/lib.rs", "pub fn entry() {}"),
        file(
            "web/package.json",
            r#"{"name":"actual-web","version":"2.3.4"}"#,
        ),
        file("web/index.ts", "export function entry() {}"),
    ]);
    let evidence = source_evidence(&input).unwrap();
    for path in ["src/lib.rs", "web/index.ts"] {
        let parsed = analyze_demand_file(&input, path).unwrap();
        let original = parsed
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .find(|anchor| anchor.path == path && anchor.kind == "file")
            .unwrap();
        let sample = evidence
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .find(|anchor| anchor.path == path && anchor.kind == "file")
            .unwrap();
        assert_eq!(sample.package, original.package);
        assert_eq!(sample.content_hash, original.content_hash);
        assert_eq!(sample.range, original.range);
        assert_ne!(sample.snapshot_id, original.snapshot_id);
    }
    let mut changed = input.clone();
    changed
        .files
        .iter_mut()
        .find(|file| file.path == "web/index.ts")
        .unwrap()
        .text
        .push_str("\n// changed");
    let changed = source_evidence(&changed).unwrap();
    assert_ne!(evidence.snapshot_id, changed.snapshot_id);
}

#[test]
fn evidence_limits_and_utf8_previews_are_enforced_without_synthetic_source() {
    let text = "证据".repeat(1500);
    let evidence = source_evidence(&input(vec![file("a.js", &text)])).unwrap();
    let source = evidence
        .nodes
        .iter()
        .find(|node| node.kind == "file")
        .unwrap()
        .source
        .as_ref()
        .unwrap();
    assert!(source.excerpt.len() <= 2048);
    assert!(text.starts_with(&source.excerpt));
    assert_eq!(source.content_hash, content_hash(&text));
    assert!(
        source_evidence(&input(
            (0..17).map(|i| file(&format!("file{i}.rs"), "")).collect()
        ))
        .is_err()
    );
    assert!(
        source_evidence(&input(vec![file(
            "file.rs",
            "a".repeat(2 * 1024 * 1024 + 1)
        )]))
        .is_err()
    );
    let mut excluded = input(vec![file("private/hidden.rs", "fn hidden() {}")]);
    excluded.config.exclude.push("private".into());
    assert!(source_evidence(&excluded).is_err());
}

#[test]
fn old_nodes_do_not_gain_a_serialized_evidence_flag() {
    let old = serde_json::to_value(GraphNode::default()).unwrap();
    assert!(old.get("sourceEvidenceOnly").is_none());
    assert!(old.get("analysisContextOnly").is_none());
    let node: GraphNode = serde_json::from_value(old).unwrap();
    assert!(!node.source_evidence_only);
    assert!(!node.analysis_context_only);
    let sample = serde_json::to_value(GraphNode {
        source_evidence_only: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(sample["sourceEvidenceOnly"], true);
}
