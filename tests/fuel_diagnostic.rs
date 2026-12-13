//! 手动诊断固定 0.1.27 输入的原生分析成本；默认跳过，不接触真实项目缓存。
use openidea_plugin_treedeep_atlas::{
    analysis,
    language::{CONTEXT_NAMES, is_entry_path},
    model::{AnalysisConfig, Coverage, InputFile, ProjectInput},
};
use quote::ToTokens;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::Write,
    process::Command,
    time::Instant,
};

const REVISION: &str = "5530ad00f0acfa9c5aeac47cd664038aeb53f4ac";

fn git(args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("git");
    assert!(out.status.success(), "git diagnostic input failed");
    String::from_utf8(out.stdout).unwrap()
}

fn round_robin(paths: Vec<String>, depth: usize) -> Vec<String> {
    let mut files = Vec::new();
    let mut branches = BTreeMap::<String, Vec<String>>::new();
    for path in paths {
        let parts: Vec<_> = path.split('/').collect();
        if parts.len() <= depth + 1 {
            files.push(path);
        } else {
            branches.entry(parts[depth].into()).or_default().push(path);
        }
    }
    files.sort();
    let mut queues: Vec<VecDeque<String>> = branches
        .into_values()
        .map(|paths| round_robin(paths, depth + 1).into())
        .collect();
    while queues.iter().any(|queue| !queue.is_empty()) {
        for queue in &mut queues {
            if let Some(path) = queue.pop_front() {
                files.push(path);
            }
        }
    }
    files
}

fn report(value: serde_json::Value) {
    println!("{value}");
    std::io::stdout().flush().unwrap();
}

#[test]
#[ignore = "固定已知版本的手动成本诊断；需 ATLAS_FUEL_DIAGNOSTIC_TARGETS=1..16"]
fn scope_batch_native_cost() {
    let count: usize = std::env::var("ATLAS_FUEL_DIAGNOSTIC_TARGETS")
        .expect("显式设置 ATLAS_FUEL_DIAGNOSTIC_TARGETS")
        .parse()
        .unwrap();
    let cursor: usize = std::env::var("ATLAS_FUEL_DIAGNOSTIC_CURSOR")
        .unwrap_or_else(|_| "4".into())
        .parse()
        .unwrap();
    assert!((1..=16).contains(&count));
    let edge_mib: usize = std::env::var("ATLAS_FUEL_DIAGNOSTIC_EDGE_MIB")
        .unwrap_or_else(|_| "2".into())
        .parse()
        .unwrap();
    assert!((1..=8).contains(&edge_mib));
    let graph_mib: usize = std::env::var("ATLAS_FUEL_DIAGNOSTIC_GRAPH_MIB")
        .unwrap_or_else(|_| "8".into())
        .parse()
        .unwrap();
    assert!(matches!(graph_mib, 8 | 12));
    let focus = std::env::var("ATLAS_FUEL_DIAGNOSTIC_FOCUS").unwrap_or_else(|_| "directory".into());
    assert!(matches!(focus.as_str(), "directory" | "file"));
    if focus == "file" {
        assert_eq!(count, 1);
    }
    let include_lock =
        std::env::var("ATLAS_FUEL_DIAGNOSTIC_LOCK").map_or(true, |value| value != "0");
    let source_paths: Vec<String> = git(&["ls-tree", "-r", "--name-only", REVISION, "--", "src"])
        .lines()
        .filter(|path| path.ends_with(".rs"))
        .map(str::to_owned)
        .collect();
    assert_eq!(source_paths.len(), 40);
    assert!(cursor + count <= source_paths.len());
    let ordered: Vec<_> = [true, false]
        .into_iter()
        .flat_map(|entry| {
            round_robin(
                source_paths
                    .iter()
                    .filter(|path| is_entry_path(path) == entry)
                    .cloned()
                    .collect(),
                0,
            )
        })
        .collect();
    let targets = &ordered[cursor..cursor + count];
    let known: BTreeSet<_> = source_paths
        .iter()
        .cloned()
        .chain(["Cargo.toml".into(), "Cargo.lock".into()])
        .collect();
    let mut directories = BTreeSet::from([String::new()]);
    for path in targets {
        let mut directory = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        while !directory.is_empty() {
            directories.insert(directory.to_owned());
            directory = directory.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }
    let mut selected: BTreeSet<String> = targets.iter().cloned().collect();
    for directory in directories {
        for name in CONTEXT_NAMES
            .iter()
            .copied()
            .filter(|name| name.ends_with(".rs") || matches!(*name, "Cargo.toml" | "Cargo.lock"))
        {
            let path = if directory.is_empty() {
                name.into()
            } else {
                format!("{directory}/{name}")
            };
            if known.contains(&path) {
                selected.insert(path);
            }
        }
        if !directory.is_empty() {
            let path = format!("{directory}.rs");
            if known.contains(&path) {
                selected.insert(path);
            }
        }
    }
    if !include_lock {
        selected.remove("Cargo.lock");
    }
    assert!(selected.iter().filter(|p| p.ends_with(".rs")).count() <= 32);
    let files: Vec<_> = selected
        .iter()
        .map(|path| InputFile {
            path: path.clone(),
            text: git(&["show", &format!("{REVISION}:{path}")]),
            unsaved: false,
        })
        .collect();
    let input = ProjectInput {
        root: std::env::var("ATLAS_FUEL_DIAGNOSTIC_ROOT")
            .unwrap_or_else(|_| "/atlas-fuel-diagnostic".into()),
        project_id: std::env::var("ATLAS_FUEL_DIAGNOSTIC_PROJECT")
            .unwrap_or_else(|_| "atlas-fuel-diagnostic".into()),
        files,
        config: AnalysisConfig {
            max_files: 40,
            max_total_bytes: 8 * 1024 * 1024,
            max_nodes: 6000,
            max_edges: 24_000,
            max_node_bytes: 6 * 1024 * 1024,
            max_edge_bytes: edge_mib * 1024 * 1024,
            max_graph_bytes: graph_mib * 1024 * 1024,
            ..Default::default()
        },
        initial_coverage: Coverage {
            files_discovered: 40,
            truncated: true,
            ..Default::default()
        },
        ..Default::default()
    };
    report(json!({
        "stage":"input", "revision":REVISION, "cursor":cursor, "targetCount":count, "edgeMiB":edge_mib,
        "targets":targets, "inputs":selected, "focus":focus, "graphMiB":graph_mib,
        "bytes":input.files.iter().map(|f|f.text.len()).sum::<usize>()
    }));
    for file in input.files.iter().filter(|f| f.path.ends_with(".rs")) {
        let start = Instant::now();
        let ast = syn::parse_file(&file.text).unwrap();
        let parse = start.elapsed();
        let start = Instant::now();
        let tokens = ast.to_token_stream();
        let token_ms = start.elapsed().as_millis();
        report(json!({
            "stage":"parse-once", "path":file.path, "bytes":file.text.len(),
            "parseMs":parse.as_millis(), "tokenizeMs":token_ms, "items":ast.items.len()
        }));
        drop(tokens);
        drop(ast);
        proc_macro2::extra::invalidate_current_thread_spans();
    }
    report(json!({"stage":"analysis-start","cursor":cursor,"targetCount":count}));
    let start = Instant::now();
    let result = if focus == "file" {
        analysis::analyze_demand_file(&input, &targets[0])
    } else {
        analysis::analyze_demand_directory(&input, "src")
    };
    let analysis_ms = start.elapsed().as_millis();
    proc_macro2::extra::invalidate_current_thread_spans();
    match result {
        Ok(graph) => {
            let mut nodes_by_file = BTreeMap::<&str, usize>::new();
            let mut relations_by_file = BTreeMap::<&str, usize>::new();
            for node in &graph.nodes {
                if let Some(source) = &node.source {
                    *nodes_by_file.entry(&source.path).or_default() += 1;
                }
            }
            for edge in &graph.edges {
                if let Some(source) = &edge.source {
                    *relations_by_file.entry(&source.path).or_default() += 1;
                }
            }
            let start = Instant::now();
            let encoded = serde_json::to_vec(&graph).unwrap();
            report(json!({
                "stage":"analysis-finish","cursor":cursor,"targetCount":count,
                "analysisMs":analysis_ms,"serializeMs":start.elapsed().as_millis(),
                "graphBytes":encoded.len(),"nodes":graph.nodes.len(),"edges":graph.edges.len(),
                "nodeBytes":serde_json::to_vec(&graph.nodes).unwrap().len(),
                "edgeBytes":serde_json::to_vec(&graph.edges).unwrap().len(),
                "coverage":graph.coverage, "nodesByFile":nodes_by_file,
                "relationsByFile":relations_by_file, "focus":focus
            }));
        }
        Err(error) => report(json!({
            "stage":"analysis-error","cursor":cursor,"targetCount":count,
            "analysisMs":analysis_ms,"error":error
        })),
    }
}
