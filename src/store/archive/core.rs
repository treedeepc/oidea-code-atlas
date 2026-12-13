use super::*;
use crate::{
    analysis::json_bytes,
    model::{BudgetExceeded, GraphEdge, GraphNode, content_hash, stable_id},
    store::AtlasStore,
};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;

pub(super) const FORMAT: u32 = 1;
pub(super) const TARGET_CHUNK: usize = 2 * 1024 * 1024;
pub(super) const MAX_CHUNK: usize = 4 * 1024 * 1024;
pub(super) const MAX_INDEX: usize = 2 * 1024 * 1024;
pub(super) const MAX_MANIFEST: usize = 4 * 1024 * 1024;
pub(super) const MAX_BATCH: usize = 12 * 1024 * 1024;
pub(super) const BATCH_PAGE: u64 = 128;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Blob {
    pub h: String,
    pub b: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Head {
    pub format: u32,
    pub manifest: Blob,
}

// An initial commit also needs a recoverable prefix. This marker represents
// exactly the empty archive for one run/root, never an arbitrary damaged head.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyHead {
    format: u32,
    kind: String,
    run: String,
    root: String,
}

pub(super) fn empty_head(run: &str, root: &str) -> Result<String, String> {
    bounded_json(
        &EmptyHead {
            format: FORMAT,
            kind: "empty-prefix".into(),
            run: run.into(),
            root: root.into(),
        },
        8192,
    )
}

fn is_empty_head(raw: &str, run: &str, root: &str) -> bool {
    raw.len() <= 8192
        && serde_json::from_str::<EmptyHead>(raw).is_ok_and(|head| {
            head.format == FORMAT
                && head.kind == "empty-prefix"
                && head.run == run
                && head.root == root
        })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Chunk {
    pub blob: Blob,
    pub records: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Locator {
    pub c: u32,
    pub o: u32,
    pub h: String,
    pub b: u64,
}

pub(super) type RecordIndex = BTreeMap<String, Locator>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InputRecord {
    pub input: ArchiveInput,
    pub latest: Option<u64>,
    /// First page of a complete multi-page file. Missing in legacy single batches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<u64>,
}
pub(super) type InputIndex = BTreeMap<String, InputRecord>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub format: u32,
    pub summary: ArchiveSummary,
    pub limits: ArchiveLimits,
    pub records: BTreeMap<String, Blob>,
    pub inputs: BTreeMap<String, Blob>,
    pub batches: BTreeMap<u64, Blob>,
    pub chunks: Vec<Chunk>,
    pub batch_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BatchRecord {
    pub ordinal: u64,
    pub header: Graph,
    pub nodes: Vec<Locator>,
    pub edges: Vec<Locator>,
    pub inputs: Vec<ArchiveInput>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", content = "d")]
pub(super) enum Record {
    #[serde(rename = "n")]
    Node(GraphNode),
    #[serde(rename = "e")]
    Edge(GraphEdge),
}

pub(super) fn integrity(error: impl std::fmt::Display) -> String {
    format!("INTEGRITY: {error}")
}
pub(super) fn changed(error: impl std::fmt::Display) -> String {
    format!("STATE_CHANGED: {error}")
}
pub(super) fn working(error: impl std::fmt::Display) -> String {
    format!("WORKING_SET: {error}")
}
pub(super) fn add(total: u64, bytes: u64) -> Result<u64, String> {
    total
        .checked_add(bytes)
        .ok_or_else(|| integrity("archive counter overflow"))
}
pub(super) fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(super) fn validate_run(run: &str) -> Result<(), String> {
    if run.is_empty()
        || run.len() > 128
        || !run
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(integrity("invalid archive run id"));
    }
    Ok(())
}
pub(super) fn validate_input(input: &ArchiveInput) -> Result<(), String> {
    if input.path.is_empty()
        || input.path.len() > 4096
        || input.path.contains(['\0', '\\', ':'])
        || input.path.starts_with('/')
        || input.path.split('/').any(|p| matches!(p, "" | "." | ".."))
        || !valid_hash(&input.hash)
    {
        return Err(integrity("invalid archive input identity"));
    }
    Ok(())
}
pub(super) fn bucket(key: &str) -> String {
    content_hash(key)[..3].into()
}
pub(super) fn record_key(node: bool, id: &str) -> String {
    format!("{}:{id}", if node { "n" } else { "e" })
}
pub(super) fn head_path(run: &str) -> String {
    format!(".atlas/cache/archive/{run}/head.json")
}
pub(super) fn previous_head_path(run: &str) -> String {
    format!(".atlas/cache/archive/{run}/head.previous.json")
}
fn blob_path(run: &str, kind: &str, hash: &str) -> String {
    format!(".atlas/cache/archive/{run}/{kind}/{hash}.json")
}
pub(super) fn bounded_json<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<String, String> {
    let bytes = json_bytes(value).map_err(integrity)?;
    if bytes > limit {
        return Err(working(format!(
            "archive record/page has {bytes} bytes, limit {limit}"
        )));
    }
    serde_json::to_string(value).map_err(integrity)
}
pub(super) fn canonical_node(node: &GraphNode) -> GraphNode {
    let mut node = node.clone();
    if let Some(source) = &mut node.source {
        source.snapshot_id.clear();
    }
    node
}
pub(super) fn canonical_edge(edge: &GraphEdge) -> GraphEdge {
    let mut edge = edge.clone();
    if let Some(source) = &mut edge.source {
        source.snapshot_id.clear();
    }
    edge
}

pub(super) fn budget(summary: &ArchiveSummary, limits: &ArchiveLimits) -> Result<(), String> {
    let items: Vec<_> = [
        (
            "maxFiles",
            limits.max_files as u64,
            summary.input_files as u64,
            "files",
        ),
        (
            "maxFileBytes",
            limits.max_file_bytes,
            summary.max_file_bytes,
            "bytes",
        ),
        (
            "maxTotalBytes",
            limits.max_total_bytes,
            summary.input_bytes,
            "bytes",
        ),
        (
            "maxNodes",
            limits.max_nodes as u64,
            summary.node_count as u64,
            "nodes",
        ),
        (
            "maxEdges",
            limits.max_edges as u64,
            summary.edge_count as u64,
            "edges",
        ),
        (
            "maxNodeBytes",
            limits.max_node_bytes,
            summary.node_bytes,
            "bytes",
        ),
        (
            "maxEdgeBytes",
            limits.max_edge_bytes,
            summary.edge_bytes,
            "bytes",
        ),
        (
            "maxGraphBytes",
            limits.max_graph_bytes,
            summary.graph_bytes,
            "bytes",
        ),
    ]
    .into_iter()
    .filter(|(_, limit, observed, _)| observed > limit)
    .map(|(code, limit, observed, unit)| BudgetExceeded {
        code: code.into(),
        limit: usize::try_from(limit).unwrap_or(usize::MAX),
        observed: usize::try_from(observed).unwrap_or(usize::MAX),
        unit: unit.into(),
    })
    .collect();
    if items.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "ARCHIVE_BUDGET:{}",
            serde_json::to_string(&items).map_err(integrity)?
        ))
    }
}

impl AtlasStore<'_> {
    pub(super) fn archive_read_blob(
        &self,
        run: &str,
        kind: &str,
        blob: &Blob,
        limit: usize,
    ) -> Result<String, String> {
        if !valid_hash(&blob.h) || blob.b > limit as u64 {
            return Err(integrity("invalid archive blob reference"));
        }
        let path = blob_path(run, kind, &blob.h);
        let text = self
            .files
            .read(&path)?
            .ok_or_else(|| integrity(format!("missing archive blob {kind}/{}", blob.h)))?;
        if text.len() as u64 != blob.b || text.len() > limit || content_hash(&text) != blob.h {
            return Err(integrity("archive blob size/hash mismatch"));
        }
        Ok(text)
    }
    pub(super) fn archive_read_json<T: DeserializeOwned>(
        &self,
        run: &str,
        kind: &str,
        blob: &Blob,
        limit: usize,
    ) -> Result<T, String> {
        serde_json::from_str(&self.archive_read_blob(run, kind, blob, limit)?).map_err(integrity)
    }
    pub(super) fn archive_write_blob(
        &self,
        run: &str,
        kind: &str,
        text: &str,
        limit: usize,
    ) -> Result<Blob, String> {
        if text.len() > limit {
            return Err(working("archive blob exceeds write limit"));
        }
        let blob = Blob {
            h: content_hash(text),
            b: text.len() as u64,
        };
        let path = blob_path(run, kind, &blob.h);
        if let Some(existing) = self.files.read(&path)? {
            if existing == text {
                return Ok(blob);
            }
            return Err(integrity(
                "existing immutable blob is damaged; refusing to overwrite it",
            ));
        }
        if let Err(error) = self.files.write(&path, text) {
            // Some hosts can report an error after completing a write. Accept only
            // the exact intended complete bytes; partial files remain uncommitted.
            if self.files.read(&path)?.as_deref() != Some(text) {
                return Err(error);
            }
        }
        Ok(blob)
    }
    pub(super) fn archive_load(&self, run: &str) -> Result<Option<(String, Manifest)>, String> {
        validate_run(run)?;
        let mut failure = None;
        for path in [head_path(run), previous_head_path(run)] {
            let raw = match self.files.read(&path) {
                Ok(Some(raw)) => raw,
                Ok(None) => continue,
                Err(error) => {
                    failure.get_or_insert(error);
                    continue;
                }
            };
            if path == previous_head_path(run) && is_empty_head(&raw, run, &self.project_root) {
                return Ok(None);
            }
            match self.archive_manifest_for_head(run, &raw) {
                Ok(manifest) => return Ok(Some((raw, manifest))),
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(None),
        }
    }

    fn archive_manifest_for_head(&self, run: &str, raw: &str) -> Result<Manifest, String> {
        if raw.len() > 4096 {
            return Err(integrity("archive head exceeds 4 KiB"));
        }
        let head: Head = serde_json::from_str(raw).map_err(integrity)?;
        if head.format != FORMAT {
            return Err(integrity("unsupported archive format"));
        }
        let manifest: Manifest =
            self.archive_read_json(run, "manifests", &head.manifest, MAX_MANIFEST)?;
        if manifest.format != FORMAT
            || manifest.summary.run_id != run
            || manifest.summary.generation == 0
            || manifest.summary.root != self.project_root
            || manifest.summary.project_id.is_empty()
            || manifest.summary.progress.completed > manifest.summary.progress.total
            || manifest.summary.progress.retained > manifest.summary.progress.completed
            || manifest.summary.errors.len() > 256
            || manifest
                .summary
                .errors
                .iter()
                .any(|error| error.len() > 4096)
            || manifest.summary.error_count < manifest.summary.errors.len()
            || (manifest.summary.error_count != 0 && manifest.summary.errors.is_empty())
            || manifest
                .records
                .keys()
                .chain(manifest.inputs.keys())
                .any(|key| key.len() != 3 || !key.bytes().all(|b| b.is_ascii_hexdigit()))
            || manifest
                .batches
                .keys()
                .any(|page| *page > (manifest.summary.generation - 1) / BATCH_PAGE)
        {
            return Err(integrity("invalid archive manifest identity/layout"));
        }
        budget(&manifest.summary, &manifest.limits)?;
        Ok(manifest)
    }
    pub(super) fn archive_batch_record(
        &self,
        run: &str,
        manifest: &Manifest,
        ordinal: u64,
    ) -> Result<BatchRecord, String> {
        if ordinal == 0 || ordinal > manifest.summary.generation {
            return Err(integrity("invalid archive batch ordinal"));
        }
        let page = (ordinal - 1) / BATCH_PAGE;
        let offset = ((ordinal - 1) % BATCH_PAGE) as usize;
        let reference = manifest
            .batches
            .get(&page)
            .ok_or_else(|| integrity("archive batch page missing"))?;
        let refs: Vec<Blob> = self.archive_read_json(run, "batch-pages", reference, MAX_INDEX)?;
        if refs.len() > BATCH_PAGE as usize {
            return Err(integrity("archive batch page too long"));
        }
        let reference = refs
            .get(offset)
            .ok_or_else(|| integrity("archive batch reference missing"))?;
        let batch: BatchRecord = self.archive_read_json(run, "batches", reference, MAX_MANIFEST)?;
        if batch.ordinal != ordinal
            || !batch.header.nodes.is_empty()
            || !batch.header.edges.is_empty()
            || batch.header.project.id != manifest.summary.project_id
            || batch
                .header
                .project
                .root
                .trim_end_matches('/')
                .replace('\\', "/")
                != manifest.summary.root
        {
            return Err(integrity("archive batch identity mismatch"));
        }
        Ok(batch)
    }
}

pub(super) fn archive_snapshot(manifest: &Manifest) -> String {
    stable_id(
        "archive-snapshot",
        &format!(
            "{}\0{}\0{}\0{}",
            manifest.summary.project_id,
            manifest.summary.run_id,
            manifest.summary.generation,
            manifest.summary.config_hash
        ),
    )
}

pub(super) struct RecordReader {
    chunk: Option<u32>,
    text: String,
    starts: Vec<usize>,
}
impl RecordReader {
    pub fn new() -> Self {
        Self {
            chunk: None,
            text: String::new(),
            starts: Vec::new(),
        }
    }
    pub fn read(
        &mut self,
        store: &AtlasStore<'_>,
        run: &str,
        manifest: &Manifest,
        locator: &Locator,
    ) -> Result<Record, String> {
        let chunk = manifest
            .chunks
            .get(locator.c as usize)
            .ok_or_else(|| integrity("archive record chunk missing"))?;
        if locator.o >= chunk.records || !valid_hash(&locator.h) {
            return Err(integrity("archive record locator invalid"));
        }
        if self.chunk != Some(locator.c) {
            self.text = store.archive_read_blob(run, "data", &chunk.blob, MAX_CHUNK)?;
            self.starts = std::iter::once(0)
                .chain(self.text.match_indices('\n').map(|(at, _)| at + 1))
                .collect();
            if self.starts.last() != Some(&self.text.len())
                || self.starts.len() != chunk.records as usize + 1
            {
                return Err(integrity("archive record count mismatch"));
            }
            self.chunk = Some(locator.c);
        }
        let start = self.starts[locator.o as usize];
        let end = self.starts[locator.o as usize + 1] - 1;
        let record: Record = serde_json::from_str(&self.text[start..end]).map_err(integrity)?;
        let body = match &record {
            Record::Node(value) => bounded_json(value, MAX_CHUNK)?,
            Record::Edge(value) => bounded_json(value, MAX_CHUNK)?,
        };
        if body.len() as u64 != locator.b || content_hash(&body) != locator.h {
            return Err(integrity("archive record hash/length mismatch"));
        }
        Ok(record)
    }
}
