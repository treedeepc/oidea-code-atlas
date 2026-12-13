//! End-to-end dense-file archiving through real bridge timers and bounded view pages.
use openidea_plugin::{
    Event, Plugin,
    mock::MockHost,
    views::{ViewEvent, Views},
};
use openidea_plugin_treedeep_atlas::{
    Main,
    analysis::analyze_batch,
    model::{AnalysisConfig, Graph, InputFile, ProjectInput, stable_id},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

const ROOT: &str = "/relation-archive";
const DENSE: &str = "src/dense.rs";
const ENTRY: &str = "pub mod dense;\npub fn normal() {}\n";
const CARGO: &str = "[package]\nname='relation-archive'\nversion='0.1.0'\nedition='2024'\n";
const PROGRESS: &str = ".atlas/cache/analysis-progress.json";
static NEXT: AtomicUsize = AtomicUsize::new(1);

fn dense_source() -> String {
    let mut text = "fn helper() {}\npub fn dense() {\n".to_owned();
    for _ in 0..6500 {
        text.push_str("helper();\n");
    }
    text.push_str("}\n");
    text
}

struct Reference {
    all_edge_count: usize,
    dense_edges: BTreeSet<String>,
}

fn reference() -> &'static Reference {
    static REFERENCE: OnceLock<Reference> = OnceLock::new();
    REFERENCE.get_or_init(|| {
        let input = ProjectInput {
            root: ROOT.into(),
            project_id: stable_id("project", ROOT),
            files: vec![
                InputFile {
                    path: "Cargo.toml".into(),
                    text: CARGO.into(),
                    unsaved: false,
                },
                InputFile {
                    path: "src/lib.rs".into(),
                    text: ENTRY.into(),
                    unsaved: false,
                },
                InputFile {
                    path: DENSE.into(),
                    text: dense_source(),
                    unsaved: false,
                },
            ],
            config: AnalysisConfig {
                max_nodes: 6000,
                max_edges: 24_000,
                max_node_bytes: 6 * 1024 * 1024,
                max_edge_bytes: 32 * 1024 * 1024,
                max_graph_bytes: 40 * 1024 * 1024,
                ..Default::default()
            },
            ..Default::default()
        };
        let all = analyze_batch(&input, &["src/lib.rs".into(), DENSE.into()]).unwrap();
        let dense = analyze_batch(&input, &[DENSE.into()]).unwrap();
        for graph in [&all, &dense] {
            assert!(
                graph.coverage.budget_exceeded.is_empty(),
                "reference must be complete"
            );
            assert!(
                !graph
                    .coverage
                    .limitations
                    .iter()
                    .any(|line| line.starts_with("pending-relation-byte-limit:"))
            );
        }
        assert!(
            serde_json::to_vec(&dense.edges).unwrap().len() > 4 * 1024 * 1024,
            "fixture must exceed the actual relation working window"
        );
        assert_eq!(
            dense
                .edges
                .iter()
                .filter(|edge| edge.kind == "calls")
                .count(),
            6500
        );
        Reference {
            all_edge_count: all.edges.len(),
            dense_edges: dense.edges.into_iter().map(|edge| edge.id).collect(),
        }
    })
}

fn fixture() -> (MockHost, Main) {
    let host = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "events",
    ]);
    host.set_project_root(Some(ROOT));
    host.add_dir("src");
    host.add_file("Cargo.toml", CARGO);
    host.add_file("src/lib.rs", ENTRY);
    host.add_file(DENSE, &dense_source());
    let mut plugin = Main::default();
    plugin.activate(&host.context("treedeep.atlas")).unwrap();
    (host, plugin)
}

fn messages_since(host: &MockHost, before: usize) -> Vec<Value> {
    let mut decoded = Vec::new();
    let mut transfers = BTreeMap::<String, Vec<Option<String>>>::new();
    for (_, raw) in host.view_messages().into_iter().skip(before) {
        let message: Value = serde_json::from_str(&raw).unwrap();
        if message["type"] != "transport-chunk" {
            decoded.push(message);
            continue;
        }
        let data = &message["data"];
        let id = data["transferId"].as_str().unwrap().to_owned();
        let total = data["total"].as_u64().unwrap() as usize;
        let index = data["index"].as_u64().unwrap() as usize;
        let parts = transfers
            .entry(id.clone())
            .or_insert_with(|| vec![None; total]);
        parts[index] = Some(data["chunk"].as_str().unwrap().to_owned());
        if parts.iter().all(Option::is_some) {
            let text = transfers
                .remove(&id)
                .unwrap()
                .into_iter()
                .map(Option::unwrap)
                .collect::<String>();
            decoded.push(serde_json::from_str(&text).unwrap());
        }
    }
    assert!(
        transfers.is_empty(),
        "view transfer must finish within one callback"
    );
    decoded
}

fn request(plugin: &mut Main, host: &MockHost, op: &str, mut payload: Value) -> Value {
    if op != "ready" {
        payload["projectId"] = json!(stable_id("project", ROOT));
        payload["projectRoot"] = json!(ROOT);
    }
    let id = format!("relation-archive-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let before = host.view_messages().len();
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(json!({"requestId":id,"type":op,"payload":payload}).to_string()),
            &host.invocation(),
        )
        .unwrap();
    let messages = messages_since(host, before);
    let reply = messages
        .iter()
        .find(|message| message["requestId"] == id)
        .expect("reply");
    assert_eq!(reply["ok"], true, "{op}: {}", reply["error"]);
    reply["data"].clone()
}

fn timer(started: &Value) -> String {
    stable_id(
        "atlas-batch",
        started["analysisTask"]["id"].as_str().unwrap(),
    )
}

fn tick(plugin: &mut Main, host: &MockHost, id: &str) -> Value {
    let before = host.view_messages().len();
    plugin.handle_events(
        &[host.fire_timer(id).expect("task must keep its next timer")],
        &host.invocation(),
    );
    let messages = messages_since(host, before);
    messages
        .into_iter()
        .rev()
        .find_map(|message| {
            message["data"]["analysisTask"]
                .is_object()
                .then(|| message["data"].clone())
        })
        .expect("timer must report its task")
}

fn drain(plugin: &mut Main, host: &MockHost, started: &Value) -> Value {
    let id = timer(started);
    for _ in 0..128 {
        let data = tick(plugin, host, &id);
        match data["analysisTask"]["status"].as_str() {
            Some("completed") => return data,
            Some("running") => {}
            _ => panic!(
                "dense task stopped: {}, warnings={}",
                data["analysisTask"], data["warnings"]
            ),
        }
    }
    panic!("dense task did not complete within bounded retries");
}

fn assert_complete(done: &Value) {
    assert_eq!(done["analysisTask"]["status"], "completed");
    assert_eq!(done["analysisTask"]["result"]["completed"], 2);
    assert_eq!(done["analysisTask"]["result"]["retainedFiles"], 2);
    assert_eq!(done["analysisTask"]["result"]["unread"], 0);
    assert_eq!(done["analysisArchive"]["completed"], 2);
    assert_eq!(
        done["analysisArchive"]["usage"]["maxEdges"]
            .as_u64()
            .unwrap(),
        reference().all_edge_count as u64,
        "archive must count the unique full relation set, not only the final page or duplicated shards"
    );
    assert!(
        done["analysisArchive"]["usage"]["maxEdgeBytes"]
            .as_u64()
            .unwrap()
            > 4 * 1024 * 1024
    );
}

fn first_file_page(plugin: &mut Main, host: &MockHost) -> Value {
    let state = request(plugin, host, "ready", json!({}));
    let node = state["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["kind"] == "file"
                && (node["pendingSource"]["path"] == DENSE || node["source"]["path"] == DENSE)
        })
        .expect("dense file remains selectable");
    request(
        plugin,
        host,
        "analyze-current",
        json!({
            "nodeId":node["id"], "expectedSnapshotId":state["graph"]["snapshotId"]
        }),
    )
}

fn read_all_pages(plugin: &mut Main, host: &MockHost) {
    let mut state = first_file_page(plugin, host);
    let total = state["analysisArchive"]["filePage"]["totalPages"]
        .as_u64()
        .unwrap();
    assert!(
        total > 1,
        "an oversized file must expose multiple bounded reading pages"
    );
    let mut snapshots = BTreeSet::new();
    let mut edge_ids = BTreeSet::new();
    let mut semantic_ids = BTreeSet::new();
    for expected_page in 1..=total {
        let page = &state["analysisArchive"]["filePage"];
        assert_eq!(state["analysisArchive"]["loadedForReading"], true);
        assert_eq!(page["path"], DENSE);
        assert_eq!(page["page"], expected_page);
        assert_eq!(page["totalPages"], total);
        let graph: Graph = serde_json::from_value(state["graph"].clone()).unwrap();
        assert!(
            snapshots.insert(graph.snapshot_id.clone()),
            "different pages need different graph snapshots"
        );
        for source in graph
            .nodes
            .iter()
            .filter_map(|node| node.source.as_ref())
            .chain(graph.edges.iter().filter_map(|edge| edge.source.as_ref()))
        {
            assert_eq!(
                source.snapshot_id, graph.snapshot_id,
                "reading page must rebind every source anchor"
            );
            assert_eq!(source.project_id, stable_id("project", ROOT));
        }
        for edge in graph.edges {
            if edge.id.starts_with("catalog-contains-") {
                continue;
            }
            if edge.kind != "contains" {
                assert!(
                    semantic_ids.insert(edge.id.clone()),
                    "semantic relation duplicated across pages"
                );
            }
            edge_ids.insert(edge.id);
        }
        if expected_page == total {
            assert!(page["nextCursor"].is_null());
        } else {
            let cursor = page["nextCursor"]
                .as_str()
                .expect("remaining pages need a cursor")
                .to_owned();
            state = request(
                plugin,
                host,
                "archive-file-page",
                json!({
                    "path":DENSE, "cursor":cursor,
                    "expectedSnapshotId":state["graph"]["snapshotId"]
                }),
            );
        }
    }
    assert_eq!(
        edge_ids,
        reference().dense_edges,
        "all file pages must reconstruct the full high-budget reference"
    );
}

#[test]
fn dense_file_finishes_full_analysis_and_every_archived_relation_can_be_read() {
    let (host, mut plugin) = fixture();
    request(&mut plugin, &host, "ready", json!({}));
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let done = drain(&mut plugin, &host, &started);
    assert_complete(&done);
    read_all_pages(&mut plugin, &host);
}

#[test]
fn reload_during_an_unpublished_relation_page_resumes_from_the_committed_file_without_duplication()
{
    let (host, mut plugin) = fixture();
    request(&mut plugin, &host, "ready", json!({}));
    let started = request(&mut plugin, &host, "analyze-project", json!({}));
    let id = timer(&started);
    let mut committed_usage = None;
    let staged = (0..128)
        .find_map(|_| {
            let data = tick(&mut plugin, &host, &id);
            assert_eq!(
                data["analysisTask"]["status"], "running",
                "expected a staged page before completion"
            );
            if data["analysisArchive"]["completed"] == 1 {
                let usage = data["analysisArchive"]["usage"].clone();
                if let Some(previous) = &committed_usage {
                    assert_eq!(
                        &usage, previous,
                        "unpublished relation pages must not change committed usage"
                    );
                } else {
                    committed_usage = Some(usage);
                }
            }
            (data["analysisProgress"]["relationPages"]["saved"]
                .as_u64()
                .unwrap_or(0)
                > 0)
            .then_some(data)
        })
        .expect("fixture must stage at least one bounded page before publishing the dense file");
    assert_eq!(staged["analysisTask"]["result"]["completed"], 1);
    assert_eq!(staged["analysisArchive"]["completed"], 1);
    assert!(
        staged["analysisProgress"]["relationPages"]["pending"]
            .as_u64()
            .unwrap()
            > 0
    );
    let project = host.invocation().project().unwrap();
    let checkpoint = project.read_file(PROGRESS).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&checkpoint).unwrap()["cursor"],
        1
    );
    plugin.deactivate();
    assert!(!host.timers().contains_key(&id));

    let mut restarted = Main::default();
    restarted.activate(&host.context("treedeep.atlas")).unwrap();
    let tasks_before = host.tasks().len();
    let ready = request(&mut restarted, &host, "ready", json!({}));
    assert_eq!(
        host.tasks().len(),
        tasks_before,
        "ready must not automatically restart analysis"
    );
    assert_eq!(ready["analysisTask"]["status"], "cancelled");
    assert_eq!(ready["analysisResume"]["completed"], 1);
    assert!(ready["analysisProgress"].is_null());
    assert!(!host.timers().contains_key(&id));
    assert_eq!(project.read_file(PROGRESS).unwrap(), checkpoint);
    let resumed = request(&mut restarted, &host, "analysis-resume", json!({}));
    assert_eq!(resumed["analysisTask"]["status"], "running");
    assert_eq!(resumed["analysisProgress"]["completed"], 1);
    let before = host.view_messages().len();
    restarted.handle_events(&[Event::Timer(id)], &host.invocation());
    assert_eq!(
        host.view_messages().len(),
        before,
        "old queued timer must not enter the resumed transaction"
    );
    let done = drain(&mut restarted, &host, &resumed);
    assert_complete(&done);
    read_all_pages(&mut restarted, &host);
}

#[test]
fn dense_file_finishes_explicit_directory_analysis_with_the_same_complete_archive() {
    let (host, mut plugin) = fixture();
    let initial = request(&mut plugin, &host, "ready", json!({}));
    let directory = initial["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["pendingSource"]["kind"] == "directory" && node["pendingSource"]["path"] == "src"
        })
        .expect("src directory");
    let started = request(
        &mut plugin,
        &host,
        "analyze-scope",
        json!({
            "nodeId":directory["id"], "directoryAnalysis":true,
            "expectedSnapshotId":initial["graph"]["snapshotId"]
        }),
    );
    assert_eq!(started["analysisTask"]["mode"], "scope");
    let done = drain(&mut plugin, &host, &started);
    assert_complete(&done);
    read_all_pages(&mut plugin, &host);
}
