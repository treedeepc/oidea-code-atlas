use super::*;
use crate::{
    analysis::{analyze, json_bytes},
    model::{InputFile, ProjectInput, content_hash},
    store::{AtlasStore, Files},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Default)]
struct MemoryFiles {
    files: RefCell<BTreeMap<String, String>>,
    reads: RefCell<Vec<String>>,
    fail: RefCell<Option<String>>,
    partial: RefCell<Option<String>>,
    after_write: RefCell<Option<String>>,
}
impl Files for MemoryFiles {
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        self.reads.borrow_mut().push(path.into());
        Ok(self.files.borrow().get(path).cloned())
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        if self
            .partial
            .borrow()
            .as_ref()
            .is_some_and(|pattern| path.contains(pattern))
        {
            self.files
                .borrow_mut()
                .insert(path.into(), "{truncated".into());
            return Err(format!("injected partial overwrite: {path}"));
        }
        if self
            .after_write
            .borrow()
            .as_ref()
            .is_some_and(|pattern| path.contains(pattern))
        {
            self.files.borrow_mut().insert(path.into(), text.into());
            return Err(format!("injected error after complete write: {path}"));
        }
        if self
            .fail
            .borrow()
            .as_ref()
            .is_some_and(|pattern| path.contains(pattern))
        {
            return Err(format!("injected write failure: {path}"));
        }
        self.files.borrow_mut().insert(path.into(), text.into());
        Ok(())
    }
}
fn working_config() -> AnalysisConfig {
    AnalysisConfig {
        max_files: 1000,
        max_total_bytes: 8 * 1024 * 1024,
        max_node_bytes: 8 * 1024 * 1024,
        max_edge_bytes: 4 * 1024 * 1024,
        max_graph_bytes: 12 * 1024 * 1024,
        ..AnalysisConfig::default()
    }
}
fn project(language: &str, target: &str) -> ProjectInput {
    let files: Vec<(&str, String)> = if language == "rust" {
        vec![
            (
                "Cargo.toml",
                "[package]\nname=\"archive-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n".into(),
            ),
            ("Cargo.lock", "version = 4\n".into()),
            (
                "src/lib.rs",
                "pub mod a;\npub mod b;\npub fn shared() {}\n".into(),
            ),
            (
                if target == "a" {
                    "src/a.rs"
                } else {
                    "src/b.rs"
                },
                format!("pub fn {target}() {{ crate::shared(); }}\n"),
            ),
        ]
    } else {
        vec![
            (
                "package.json",
                r#"{"name":"archive-demo","version":"1.0.0","type":"module"}"#.into(),
            ),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#.into(),
            ),
            ("src/index.ts", "export const shared = () => 1;\n".into()),
            (
                if target == "a" {
                    "src/a.ts"
                } else {
                    "src/b.ts"
                },
                format!(
                    "import {{shared}} from '@/index'; export function {target}() {{ return shared(); }}\n"
                ),
            ),
        ]
    };
    ProjectInput {
        project_id: "archive-project".into(),
        root: "/repo".into(),
        files: files
            .into_iter()
            .map(|(path, text)| InputFile {
                path: path.into(),
                text,
                unsaved: false,
            })
            .collect(),
        config: working_config(),
        ..Default::default()
    }
}
fn credentials(input: &ProjectInput) -> Vec<ArchiveInput> {
    input
        .files
        .iter()
        .map(|file| ArchiveInput {
            path: file.path.clone(),
            hash: content_hash(&file.text),
            unsaved: file.unsaved,
            bytes: file.text.len() as u64,
        })
        .collect()
}
fn batch<'a>(graph: &'a Graph, inputs: &'a [ArchiveInput], previous: u64) -> ArchiveBatch<'a> {
    ArchiveBatch {
        expected_generation: previous,
        config_hash: "saved-config".into(),
        graph,
        inputs,
        completed_files: None,
        progress: ArchiveProgress {
            completed: (previous + 1) as usize,
            retained: (previous + 1) as usize,
            total: 10,
            listing_hash: "fixed-listing".into(),
            discovery_limited: false,
        },
        limits: ArchiveLimits::from(&AnalysisConfig::default()),
    }
}
#[test]
fn context_only_batch_cannot_replace_a_fully_analyzed_file_index() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let input = project("typescript", "a");
    let credentials = credentials(&input);
    let targets = vec!["src/a.ts".to_owned()];
    let graph = crate::analysis::analyze_batch(&input, &targets).unwrap();
    let mut first = batch(&graph, &credentials, 0);
    first.completed_files = Some(&targets);
    store.append_archive_batch("run", &first).unwrap();
    assert!(
        store
            .archive_file("run", "src/index.ts", &working_config())
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .archive_file("run", "src/a.ts", &working_config())
            .unwrap()
            .is_some()
    );
    let shared = vec!["src/index.ts".to_owned()];
    let complete = crate::analysis::analyze_batch(&input, &shared).unwrap();
    let mut second = batch(&complete, &credentials, 1);
    second.completed_files = Some(&shared);
    store.append_archive_batch("run", &second).unwrap();
    let before = store
        .archive_file("run", "src/index.ts", &working_config())
        .unwrap()
        .unwrap();
    let mut third = batch(&graph, &credentials, 2);
    third.completed_files = Some(&targets);
    store.append_archive_batch("run", &third).unwrap();
    let after = store
        .archive_file("run", "src/index.ts", &working_config())
        .unwrap()
        .unwrap();
    assert_eq!(before.graph.edges.len(), after.graph.edges.len());
    assert!(after.graph.edges.iter().any(|edge| {
        edge.kind == "exports"
            && edge
                .source
                .as_ref()
                .is_some_and(|source| source.path == "src/index.ts")
    }));
}

fn append(store: &AtlasStore<'_>, input: &ProjectInput, previous: u64) -> ArchiveSummary {
    let graph = analyze(input).unwrap();
    store
        .append_archive_batch("run", &batch(&graph, &credentials(input), previous))
        .unwrap()
}

#[test]
fn real_rust_and_typescript_batches_reuse_unique_context_records() {
    for language in ["rust", "typescript"] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/repo");
        let a = project(language, "a");
        let b = project(language, "b");
        let ga = analyze(&a).unwrap();
        let gb = analyze(&b).unwrap();
        let first = store
            .append_archive_batch("run", &batch(&ga, &credentials(&a), 0))
            .unwrap();
        let second = store
            .append_archive_batch("run", &batch(&gb, &credentials(&b), 1))
            .unwrap();
        let node_ids: BTreeSet<_> = ga
            .nodes
            .iter()
            .chain(&gb.nodes)
            .map(|node| &node.id)
            .collect();
        let edge_ids: BTreeSet<_> = ga
            .edges
            .iter()
            .chain(&gb.edges)
            .map(|edge| &edge.id)
            .collect();
        assert!(first.node_count < ga.nodes.len() + gb.nodes.len());
        assert_eq!(second.node_count, node_ids.len(), "{language}");
        assert_eq!(second.edge_count, edge_ids.len(), "{language}");
        assert_eq!(second.input_files, 5);
        assert_eq!(
            second.input_bytes,
            credentials(&a).iter().map(|i| i.bytes).sum::<u64>()
                + credentials(&b).last().unwrap().bytes
        );
        let path = if language == "rust" {
            "src/a.rs"
        } else {
            "src/a.ts"
        };
        let page = store
            .archive_file("run", path, &working_config())
            .unwrap()
            .unwrap();
        assert_eq!(page.generation, 2);
        assert_eq!(page.graph.nodes.len(), ga.nodes.len());
        assert_eq!(page.graph.edges.len(), ga.edges.len());
        assert_eq!(page.inputs.len(), a.files.len());
        assert!(
            !page
                .inputs
                .iter()
                .any(|input| input.path.ends_with("/b.rs") || input.path.ends_with("/b.ts"))
        );
        assert!(
            page.graph
                .nodes
                .iter()
                .filter_map(|node| node.source.as_ref())
                .all(|source| source.snapshot_id == second.snapshot_id)
        );
        assert!(page.graph.coverage.truncated);
        assert!(second.graph_bytes > second.node_bytes + second.edge_bytes);
        assert!(second.physical_bytes >= second.graph_bytes);
    }
}

#[test]
fn repeated_batch_only_changes_progress_and_metadata_not_unique_usage() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let input = project("typescript", "a");
    let first = append(&store, &input, 0);
    let second = append(&store, &input, 1);
    assert_eq!(
        (
            first.input_files,
            first.input_bytes,
            first.node_count,
            first.edge_count,
            first.node_bytes,
            first.edge_bytes
        ),
        (
            second.input_files,
            second.input_bytes,
            second.node_count,
            second.edge_count,
            second.node_bytes,
            second.edge_bytes
        )
    );
    assert_eq!(first.shard_count, second.shard_count);
    assert_eq!(second.progress.completed, 2);
}

#[test]
fn input_revision_or_unsaved_state_change_requires_a_new_run() {
    for unsaved_only in [false, true] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/repo");
        let mut input = project("typescript", "a");
        let first = append(&store, &input, 0);
        if unsaved_only {
            input.files[0].unsaved = true;
        } else {
            input.files[0].text.push(' ');
        }
        let graph = analyze(&input).unwrap();
        let error = store
            .append_archive_batch("run", &batch(&graph, &credentials(&input), 1))
            .unwrap_err();
        assert!(error.starts_with("STATE_CHANGED:"), "{error}");
        assert_eq!(store.archive_summary("run").unwrap().unwrap(), first);
    }
}

#[test]
fn failed_head_and_manifest_writes_leave_the_previous_prefix_readable() {
    for failure in ["/head.json", "/manifests/"] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/repo");
        let a = project("rust", "a");
        let b = project("rust", "b");
        let first = append(&store, &a, 0);
        *files.fail.borrow_mut() = Some(failure.into());
        let graph = analyze(&b).unwrap();
        assert!(
            store
                .append_archive_batch("run", &batch(&graph, &credentials(&b), 1))
                .is_err()
        );
        *files.fail.borrow_mut() = None;
        assert_eq!(store.archive_summary("run").unwrap().unwrap(), first);
        assert!(
            store
                .archive_file("run", "src/a.rs", &working_config())
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .archive_file("run", "src/b.rs", &working_config())
                .unwrap()
                .is_none()
        );
        let second = append(&store, &b, 1);
        assert_eq!(second.generation, 2);
        assert_eq!(second.input_files, 5);
    }
}

#[test]
fn stale_generation_and_page_cursors_are_rejected() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let a = project("typescript", "a");
    append(&store, &a, 0);
    let first_inputs = store.archive_inputs("run", None, 1).unwrap().unwrap();
    let old_input_cursor = first_inputs.next_cursor.unwrap();
    let old_page_cursor = "run:1:batch:1";
    append(&store, &project("typescript", "b"), 1);
    for error in [
        store
            .archive_inputs("run", Some(&old_input_cursor), 1)
            .unwrap_err(),
        store
            .archive_page("run", Some(old_page_cursor), &working_config())
            .unwrap_err(),
        store
            .append_archive_batch("run", &batch(&analyze(&a).unwrap(), &credentials(&a), 1))
            .unwrap_err(),
    ] {
        assert!(error.starts_with("STATE_CHANGED:"), "{error}");
    }
}

#[test]
fn unique_input_ledger_pages_include_lock_files_without_source_nodes() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    append(&store, &project("rust", "a"), 0);
    append(&store, &project("rust", "b"), 1);
    let mut cursor = None;
    let mut paths = BTreeSet::new();
    loop {
        let page = store
            .archive_inputs("run", cursor.as_deref(), 2)
            .unwrap()
            .unwrap();
        assert!(page.inputs.len() <= 2);
        assert_eq!(page.generation, 2);
        for input in page.inputs {
            assert!(paths.insert(input.path));
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(paths.len(), 5);
    assert!(paths.contains("Cargo.lock"));
    let file = store
        .archive_file("run", "src/a.rs", &working_config())
        .unwrap()
        .unwrap();
    assert!(file.inputs.iter().any(|input| input.path == "Cargo.lock"));
}

#[test]
fn tampered_and_missing_data_shards_fail_integrity_checks() {
    for remove in [false, true] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/repo");
        append(&store, &project("typescript", "a"), 0);
        let path = files
            .files
            .borrow()
            .keys()
            .find(|path| path.contains("/data/"))
            .unwrap()
            .clone();
        if remove {
            files.files.borrow_mut().remove(&path);
        } else {
            files.files.borrow_mut().get_mut(&path).unwrap().push(' ');
        }
        let error = store
            .archive_page("run", None, &working_config())
            .unwrap_err();
        assert!(error.starts_with("INTEGRITY:"), "{error}");
    }
}

#[test]
fn cumulative_archive_can_exceed_a_page_budget_without_loading_whole_graph() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let a = project("typescript", "a");
    let first = append(&store, &a, 0);
    let second = append(&store, &project("typescript", "b"), 1);
    let page = store
        .archive_file("run", "src/a.ts", &working_config())
        .unwrap()
        .unwrap();
    let resident_size = json_bytes(&page.graph).unwrap() + 1024;
    assert!(second.graph_bytes > resident_size as u64);
    let mut working = working_config();
    working.max_graph_bytes = resident_size;
    files.reads.borrow_mut().clear();
    assert!(
        store
            .archive_file("run", "src/a.ts", &working)
            .unwrap()
            .is_some()
    );
    let reads = files.reads.borrow();
    assert_eq!(
        reads
            .iter()
            .filter(|path| path.contains("/batches/"))
            .count(),
        1
    );
    assert!(!reads.iter().any(|path| path.contains("/record-index/")));
    drop(reads);
    working.max_graph_bytes = 1;
    let error = store.archive_page("run", None, &working).unwrap_err();
    assert!(error.starts_with("WORKING_SET:"), "{error}");
    assert!(second.node_count > first.node_count);
}

#[test]
fn cumulative_budget_error_has_machine_readable_evidence_and_does_not_commit() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let a = project("typescript", "a");
    let graph = analyze(&a).unwrap();
    let inputs = credentials(&a);
    let mut request = batch(&graph, &inputs, 0);
    request.limits.max_total_bytes = 1;
    let error = store.append_archive_batch("run", &request).unwrap_err();
    let evidence: Vec<crate::model::BudgetExceeded> =
        serde_json::from_str(error.strip_prefix("ARCHIVE_BUDGET:").unwrap()).unwrap();
    assert!(
        evidence
            .iter()
            .any(|entry| entry.code == "maxTotalBytes" && entry.observed > 1)
    );
    assert!(store.archive_summary("run").unwrap().is_none());
}

#[test]
fn input_paths_and_anchor_credentials_are_checked_before_any_write() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let a = project("typescript", "a");
    let mut graph = analyze(&a).unwrap();
    let mut inputs = credentials(&a);
    inputs[0].path = "../outside".into();
    assert!(
        store
            .append_archive_batch("run", &batch(&graph, &inputs, 0))
            .unwrap_err()
            .starts_with("INTEGRITY:")
    );
    assert!(files.files.borrow().is_empty());
    inputs = credentials(&a);
    graph
        .nodes
        .iter_mut()
        .find_map(|node| node.source.as_mut())
        .unwrap()
        .content_hash = "0".repeat(64);
    assert!(
        store
            .append_archive_batch("run", &batch(&graph, &inputs, 0))
            .unwrap_err()
            .starts_with("INTEGRITY:")
    );
    assert!(files.files.borrow().is_empty());
    assert!(
        store
            .archive_summary("../outside")
            .unwrap_err()
            .starts_with("INTEGRITY:")
    );
}

#[test]
fn immutable_batch_versions_preserve_structural_summary_and_reject_identity_changes() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let input = project("typescript", "a");
    let mut graph = analyze(&input).unwrap();
    let inputs = credentials(&input);
    let root = graph
        .nodes
        .iter_mut()
        .find(|node| node.kind == "project")
        .unwrap();
    root.summary = "first batch".into();
    let first = store
        .append_archive_batch("run", &batch(&graph, &inputs, 0))
        .unwrap();
    graph
        .nodes
        .iter_mut()
        .find(|node| node.kind == "project")
        .unwrap()
        .summary = "second batch".into();
    let second = store
        .append_archive_batch("run", &batch(&graph, &inputs, 1))
        .unwrap();
    assert_eq!(first.node_count, second.node_count);
    let page = store
        .archive_page("run", None, &working_config())
        .unwrap()
        .unwrap();
    assert_eq!(
        page.graph
            .nodes
            .iter()
            .find(|node| node.kind == "project")
            .unwrap()
            .summary,
        "first batch"
    );
    let page = store
        .archive_page("run", page.next_cursor.as_deref(), &working_config())
        .unwrap()
        .unwrap();
    assert_eq!(
        page.graph
            .nodes
            .iter()
            .find(|node| node.kind == "project")
            .unwrap()
            .summary,
        "second batch"
    );
    graph
        .nodes
        .iter_mut()
        .find(|node| node.kind == "project")
        .unwrap()
        .name = "different identity".into();
    assert!(
        store
            .append_archive_batch("run", &batch(&graph, &inputs, 2))
            .unwrap_err()
            .starts_with("STATE_CHANGED:")
    );
}

#[test]
fn partial_analysis_errors_are_retained_bounded_and_deduplicated() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let input = project("typescript", "a");
    let mut graph = analyze(&input).unwrap();
    graph.coverage.errors = vec!["parse-error: broken.ts".into()];
    let inputs = credentials(&input);
    let first = store
        .append_archive_batch("run", &batch(&graph, &inputs, 0))
        .unwrap();
    let second = store
        .append_archive_batch("run", &batch(&graph, &inputs, 1))
        .unwrap();
    assert_eq!(first.error_count, 1);
    assert_eq!(second.error_count, 1);
    graph.coverage.errors = (0..300)
        .map(|i| format!("error {i}: {}", "中".repeat(1500)))
        .collect();
    let third = store
        .append_archive_batch("run", &batch(&graph, &inputs, 2))
        .unwrap();
    assert_eq!(third.errors.len(), 256);
    assert!(third.errors.iter().all(|error| error.len() <= 4096));
    assert!(
        third
            .errors
            .last()
            .unwrap()
            .starts_with("archive-error-limit:")
    );
}

#[test]
fn truncated_head_overwrite_recovers_only_the_previously_committed_generation() {
    for failure in ["/head.json", "/head.previous.json"] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/repo");
        let a = project("typescript", "a");
        let b = project("typescript", "b");
        let first = append(&store, &a, 0);
        *files.partial.borrow_mut() = Some(failure.into());
        let graph = analyze(&b).unwrap();
        assert!(
            store
                .append_archive_batch("run", &batch(&graph, &credentials(&b), 1))
                .is_err()
        );
        *files.partial.borrow_mut() = None;
        // Simulate a plugin restart: there is no in-memory transaction state.
        let reopened = AtlasStore::new(&files, "/repo");
        assert_eq!(reopened.archive_summary("run").unwrap().unwrap(), first);
        assert!(
            reopened
                .archive_file("run", "src/a.ts", &working_config())
                .unwrap()
                .is_some()
        );
        assert!(
            reopened
                .archive_file("run", "src/b.ts", &working_config())
                .unwrap()
                .is_none()
        );
        let second = append(&reopened, &b, 1);
        assert_eq!(second.generation, 2);
    }
}

#[test]
fn complete_head_bytes_are_committed_even_when_host_returns_a_late_error() {
    for failure in ["/head.json", "/head.previous.json"] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/repo");
        append(&store, &project("typescript", "a"), 0);
        *files.after_write.borrow_mut() = Some(failure.into());
        let second = append(&store, &project("typescript", "b"), 1);
        assert_eq!(second.generation, 2);
        assert_eq!(
            AtlasStore::new(&files, "/repo")
                .archive_summary("run")
                .unwrap()
                .unwrap(),
            second
        );
    }
}

#[test]
fn existing_valid_immutable_blobs_are_never_overwritten() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let input = project("typescript", "a");
    append(&store, &input, 0);
    // Every existing record index is unchanged in an identical input graph.
    *files.partial.borrow_mut() = Some("/record-index/".into());
    let second = append(&store, &input, 1);
    assert_eq!(second.generation, 2);
}

#[test]
fn recovery_retry_never_overwrites_the_only_valid_previous_head() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    append(&store, &project("typescript", "a"), 0);
    let b = project("typescript", "b");
    let graph = analyze(&b).unwrap();
    let inputs = credentials(&b);
    *files.partial.borrow_mut() = Some("/head.json".into());
    assert!(
        store
            .append_archive_batch("run", &batch(&graph, &inputs, 1))
            .is_err()
    );
    // The primary is corrupt; only the old backup remains valid. A retry must
    // not rewrite that valid backup, even when the host would truncate it.
    *files.partial.borrow_mut() = Some("/head.previous.json".into());
    let second = AtlasStore::new(&files, "/repo")
        .append_archive_batch("run", &batch(&graph, &inputs, 1))
        .unwrap();
    assert_eq!(second.generation, 2);
    assert!(
        store
            .archive_file("run", "src/a.ts", &working_config())
            .unwrap()
            .is_some()
    );
}

fn file_transaction_fixture() -> (ProjectInput, Graph, Graph, Graph) {
    let mut input = project("rust", "a");
    input
        .files
        .iter_mut()
        .find(|file| file.path == "src/a.rs")
        .unwrap()
        .text =
        "pub fn a() { crate::shared(); crate::shared(); crate::shared(); crate::shared(); }\n"
            .into();
    let targets = vec!["src/a.rs".into()];
    let graph = crate::analysis::analyze_batch(&input, &targets).unwrap();
    assert!(graph.coverage.budget_exceeded.is_empty());
    assert!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.kind == "calls")
            .count()
            >= 4
    );
    let mut first = graph.clone();
    let mut second = graph.clone();
    let nonstructural: BTreeSet<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind != "contains")
        .enumerate()
        .filter(|(index, _)| index % 2 == 0)
        .map(|(_, edge)| edge.id.clone())
        .collect();
    first
        .edges
        .retain(|edge| edge.kind == "contains" || nonstructural.contains(&edge.id));
    second
        .edges
        .retain(|edge| edge.kind == "contains" || !nonstructural.contains(&edge.id));
    (input, graph, first, second)
}

fn file_transaction_batch<'a>(
    graph: &'a Graph,
    inputs: &'a [ArchiveInput],
    targets: &'a [String],
    previous: u64,
    completed: usize,
) -> ArchiveBatch<'a> {
    let mut result = batch(graph, inputs, previous);
    result.completed_files = Some(targets);
    result.progress.completed = completed;
    result.progress.retained = completed;
    result
}

#[test]
fn file_transaction_publishes_all_parts_atomically_with_exact_unique_usage() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let (input, graph, first, second) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    let first_batch = file_transaction_batch(&first, &inputs, &targets, 0, 1);
    let second_batch = file_transaction_batch(&second, &inputs, &targets, 0, 1);
    let first_token = store
        .begin_archive_file_transaction("parts", &first_batch)
        .unwrap();
    assert!(store.archive_summary("parts").unwrap().is_none());
    assert!(
        store
            .archive_file("parts", "src/a.rs", &working_config())
            .unwrap()
            .is_none()
    );
    let roundtrip = serde_json::from_str(&serde_json::to_string(&first_token).unwrap()).unwrap();
    let last_token = store
        .stage_archive_file_transaction(&roundtrip, &second_batch)
        .unwrap();
    assert_eq!(
        last_token,
        store
            .stage_archive_file_transaction(&first_token, &second_batch)
            .unwrap()
    );
    assert!(store.archive_summary("parts").unwrap().is_none());
    let summary = store.commit_archive_file_transaction(&last_token).unwrap();
    assert_eq!(summary.generation, 2);
    assert_eq!(summary.progress.completed, 1);
    assert_eq!(summary.progress.retained, 1);
    assert_eq!(summary.node_count, graph.nodes.len());
    assert_eq!(summary.edge_count, graph.edges.len());
    assert_eq!(summary.input_files, inputs.len());
    assert_eq!(
        summary.input_bytes,
        inputs.iter().map(|input| input.bytes).sum::<u64>()
    );
    assert_eq!(
        summary,
        store.commit_archive_file_transaction(&last_token).unwrap()
    );
    let first_page = store
        .archive_file("parts", "src/a.rs", &working_config())
        .unwrap()
        .unwrap();
    assert_eq!((first_page.page_index, first_page.page_count), (1, 2));
    let second_page = store
        .archive_file_page(
            "parts",
            "src/a.rs",
            first_page.next_cursor.as_deref(),
            &working_config(),
        )
        .unwrap()
        .unwrap();
    assert_eq!((second_page.page_index, second_page.page_count), (2, 2));
    assert!(second_page.next_cursor.is_none());
    let edges: BTreeSet<_> = first_page
        .graph
        .edges
        .iter()
        .chain(second_page.graph.edges.iter())
        .map(|edge| &edge.id)
        .collect();
    assert_eq!(edges, graph.edges.iter().map(|edge| &edge.id).collect());
    for page in [first_page, second_page] {
        assert!(json_bytes(&page.graph.edges).unwrap() <= 4 * 1024 * 1024);
        assert!(json_bytes(&page.graph).unwrap() <= 12 * 1024 * 1024);
        let nodes: BTreeSet<_> = page.graph.nodes.iter().map(|node| &node.id).collect();
        assert!(
            page.graph
                .edges
                .iter()
                .all(|edge| nodes.contains(&edge.from) && nodes.contains(&edge.to))
        );
        assert!(
            page.graph
                .nodes
                .iter()
                .all(|node| node.parent_id.as_ref().is_none_or(|id| nodes.contains(id)))
        );
    }
}

#[test]
fn file_transaction_failed_stage_and_partial_commit_keep_the_old_file_prefix() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let prior_input = project("rust", "b");
    let prior_graph = analyze(&prior_input).unwrap();
    let prior_inputs = credentials(&prior_input);
    let prior = store
        .append_archive_batch("parts", &batch(&prior_graph, &prior_inputs, 0))
        .unwrap();
    let (input, _, first, second) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    let token = store
        .begin_archive_file_transaction(
            "parts",
            &file_transaction_batch(&first, &inputs, &targets, 1, 2),
        )
        .unwrap();
    *files.fail.borrow_mut() = Some("/batches/".into());
    assert!(
        store
            .stage_archive_file_transaction(
                &token,
                &file_transaction_batch(&second, &inputs, &targets, 1, 2)
            )
            .is_err()
    );
    assert_eq!(store.archive_summary("parts").unwrap().unwrap(), prior);
    assert!(
        store
            .archive_file("parts", "src/b.rs", &working_config())
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .archive_file("parts", "src/a.rs", &working_config())
            .unwrap()
            .is_none()
    );
    *files.fail.borrow_mut() = None;
    let token = store
        .stage_archive_file_transaction(
            &token,
            &file_transaction_batch(&second, &inputs, &targets, 1, 2),
        )
        .unwrap();
    *files.partial.borrow_mut() = Some("/head.json".into());
    assert!(store.commit_archive_file_transaction(&token).is_err());
    assert_eq!(store.archive_summary("parts").unwrap().unwrap(), prior);
    assert!(
        store
            .archive_file("parts", "src/a.rs", &working_config())
            .unwrap()
            .is_none()
    );
    *files.partial.borrow_mut() = None;
    let committed = store.commit_archive_file_transaction(&token).unwrap();
    assert_eq!((committed.generation, committed.progress.completed), (3, 2));
    assert_eq!(
        store
            .archive_file("parts", "src/a.rs", &working_config())
            .unwrap()
            .unwrap()
            .page_count,
        2
    );
}

#[test]
fn file_transaction_rejects_changed_credentials_and_stale_base_head() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let (input, _, first, second) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    let token = store
        .begin_archive_file_transaction(
            "parts",
            &file_transaction_batch(&first, &inputs, &targets, 0, 1),
        )
        .unwrap();
    let mut wrong = file_transaction_batch(&second, &inputs, &targets, 0, 1);
    wrong.config_hash = "changed-saved-config".into();
    assert!(
        store
            .stage_archive_file_transaction(&token, &wrong)
            .unwrap_err()
            .starts_with("STATE_CHANGED:")
    );
    assert!(store.archive_summary("parts").unwrap().is_none());
    let mut damaged = token.clone();
    damaged.state_hash = "0".repeat(64);
    assert!(store.commit_archive_file_transaction(&damaged).is_err());
    let other = project("rust", "b");
    let graph = analyze(&other).unwrap();
    let other_inputs = credentials(&other);
    let committed = store
        .append_archive_batch("parts", &batch(&graph, &other_inputs, 0))
        .unwrap();
    assert!(
        store
            .stage_archive_file_transaction(
                &token,
                &file_transaction_batch(&second, &inputs, &targets, 0, 1)
            )
            .unwrap_err()
            .starts_with("STATE_CHANGED:")
    );
    assert!(
        store
            .commit_archive_file_transaction(&token)
            .unwrap_err()
            .starts_with("STATE_CHANGED:")
    );
    assert_eq!(store.archive_summary("parts").unwrap().unwrap(), committed);
}

#[test]
fn file_page_cursors_bind_file_generation_and_complete_range() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let (input, _, first, second) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    let token = store
        .begin_archive_file_transaction(
            "parts",
            &file_transaction_batch(&first, &inputs, &targets, 0, 1),
        )
        .unwrap();
    let token = store
        .stage_archive_file_transaction(
            &token,
            &file_transaction_batch(&second, &inputs, &targets, 0, 1),
        )
        .unwrap();
    store.commit_archive_file_transaction(&token).unwrap();
    let cursor = store
        .archive_file("parts", "src/a.rs", &working_config())
        .unwrap()
        .unwrap()
        .next_cursor
        .unwrap();
    assert!(
        store
            .archive_file_page("parts", "src/lib.rs", Some(&cursor), &working_config())
            .is_err()
    );
    let before = format!("parts:2:file:{}:0", content_hash("src/a.rs"));
    let after = format!("parts:2:file:{}:3", content_hash("src/a.rs"));
    for cursor in [&before, &after] {
        assert!(
            store
                .archive_file_page("parts", "src/a.rs", Some(cursor), &working_config())
                .is_err()
        );
    }
    let mut extra = batch(&first, &inputs, 2);
    extra.progress.completed = 2;
    extra.progress.retained = 2;
    store.append_archive_batch("parts", &extra).unwrap();
    assert!(
        store
            .archive_file_page("parts", "src/a.rs", Some(&cursor), &working_config())
            .unwrap_err()
            .starts_with("STATE_CHANGED:")
    );
    let latest = store
        .archive_file("parts", "src/a.rs", &working_config())
        .unwrap()
        .unwrap();
    assert_eq!((latest.page_index, latest.page_count), (1, 1));
    assert!(latest.next_cursor.is_none());
}

#[test]
fn legacy_single_batch_file_index_needs_no_page_range_field() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let input = project("rust", "a");
    let graph = analyze(&input).unwrap();
    let inputs = credentials(&input);
    store
        .append_archive_batch("legacy", &batch(&graph, &inputs, 0))
        .unwrap();
    for (path, body) in files
        .files
        .borrow()
        .iter()
        .filter(|(path, _)| path.contains("/input-index/"))
    {
        assert!(!body.contains("\"first\""), "{path}");
    }
    let page = store
        .archive_file("legacy", "src/a.rs", &working_config())
        .unwrap()
        .unwrap();
    assert_eq!((page.page_index, page.page_count), (1, 1));
    assert!(page.next_cursor.is_none());
    let old: core::InputRecord =
        serde_json::from_value(serde_json::json!({"input":inputs[0],"latest":1})).unwrap();
    assert_eq!(old.first, None);
}

#[test]
fn file_transaction_first_head_failure_preserves_empty_prefix_and_allows_restart() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let (input, _, first, second) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    let first_batch = file_transaction_batch(&first, &inputs, &targets, 0, 1);
    let second_batch = file_transaction_batch(&second, &inputs, &targets, 0, 1);
    let token = store
        .begin_archive_file_transaction("parts", &first_batch)
        .unwrap();
    let token = store
        .stage_archive_file_transaction(&token, &second_batch)
        .unwrap();
    *files.partial.borrow_mut() = Some("/head.json".into());
    assert!(store.commit_archive_file_transaction(&token).is_err());
    assert!(store.archive_summary("parts").unwrap().is_none());
    assert!(
        store
            .archive_file("parts", "src/a.rs", &working_config())
            .unwrap()
            .is_none()
    );
    *files.partial.borrow_mut() = None;
    let restarted = store
        .begin_archive_file_transaction("parts", &first_batch)
        .unwrap();
    let restarted = store
        .stage_archive_file_transaction(&restarted, &second_batch)
        .unwrap();
    let summary = store.commit_archive_file_transaction(&restarted).unwrap();
    assert_eq!((summary.generation, summary.progress.completed), (2, 1));
    assert_eq!(
        store
            .archive_file("parts", "src/a.rs", &working_config())
            .unwrap()
            .unwrap()
            .page_count,
        2
    );
}

#[test]
fn empty_prefix_backup_requires_an_exact_run_and_root_identity() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    files
        .write(&core::head_path("parts"), "{truncated")
        .unwrap();
    for (run, root) in [("another", "/repo"), ("parts", "/elsewhere")] {
        files
            .write(
                &core::previous_head_path("parts"),
                &core::empty_head(run, root).unwrap(),
            )
            .unwrap();
        assert!(store.archive_summary("parts").is_err());
    }
    files
        .write(&core::previous_head_path("parts"), "{truncated")
        .unwrap();
    assert!(store.archive_summary("parts").is_err());
    files
        .write(
            &core::previous_head_path("parts"),
            &core::empty_head("parts", "/repo").unwrap(),
        )
        .unwrap();
    assert!(store.archive_summary("parts").unwrap().is_none());
}

#[test]
fn file_transaction_accounts_for_larger_rehydrated_source_snapshots_before_staging() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let (input, _, mut first, mut second) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    first.config.max_edge_bytes = json_bytes(&first.edges).unwrap() + 1;
    assert!(json_bytes(&first.edges).unwrap() <= first.config.max_edge_bytes);
    let error = store
        .begin_archive_file_transaction(
            "rehydrated",
            &file_transaction_batch(&first, &inputs, &targets, 0, 1),
        )
        .unwrap_err();
    assert!(error.starts_with("WORKING_SET:"));
    assert!(error.contains("projection"));
    assert!(files.files.borrow().is_empty());
    let sufficient = json_bytes(&first.edges)
        .unwrap()
        .max(json_bytes(&second.edges).unwrap())
        + 1024;
    first.config.max_edge_bytes = sufficient;
    second.config.max_edge_bytes = sufficient;
    let token = store
        .begin_archive_file_transaction(
            "rehydrated",
            &file_transaction_batch(&first, &inputs, &targets, 0, 1),
        )
        .unwrap();
    let token = store
        .stage_archive_file_transaction(
            &token,
            &file_transaction_batch(&second, &inputs, &targets, 0, 1),
        )
        .unwrap();
    store.commit_archive_file_transaction(&token).unwrap();
    let page = store
        .archive_file("rehydrated", "src/a.rs", &first.config)
        .unwrap()
        .unwrap();
    assert!(json_bytes(&page.graph.edges).unwrap() <= sufficient);
    let last = store
        .archive_file_page(
            "rehydrated",
            "src/a.rs",
            page.next_cursor.as_deref(),
            &first.config,
        )
        .unwrap()
        .unwrap();
    assert!(json_bytes(&last.graph.edges).unwrap() <= sufficient);
    assert!(last.next_cursor.is_none());
}

#[test]
fn file_transaction_reserves_projection_header_diagnostics_before_staging() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/repo");
    let (input, _, mut first, _) = file_transaction_fixture();
    let inputs = credentials(&input);
    let targets = vec!["src/a.rs".to_owned()];
    first.config.max_graph_bytes = json_bytes(&first).unwrap() + 16;
    assert!(json_bytes(&first).unwrap() <= first.config.max_graph_bytes);
    let error = store
        .begin_archive_file_transaction(
            "metadata",
            &file_transaction_batch(&first, &inputs, &targets, 0, 1),
        )
        .unwrap_err();
    assert!(error.starts_with("WORKING_SET:"));
    assert!(error.contains("projection"));
    assert!(files.files.borrow().is_empty());
}
