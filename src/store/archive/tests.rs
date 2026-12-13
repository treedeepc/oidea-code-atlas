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
