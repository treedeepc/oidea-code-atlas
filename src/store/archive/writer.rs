use super::{core::*, *};
use crate::{
    analysis::json_bytes,
    model::{GraphEdge, GraphNode, SourceAnchor, content_hash},
    store::AtlasStore,
};
use std::collections::{BTreeMap, BTreeSet};

enum Incoming<'a> {
    Node(&'a GraphNode),
    Edge(&'a GraphEdge),
}

struct ChunkWriter {
    text: String,
    records: u32,
}
impl ChunkWriter {
    fn new() -> Self {
        Self {
            text: String::new(),
            records: 0,
        }
    }
    fn flush(
        &mut self,
        store: &AtlasStore<'_>,
        run: &str,
        manifest: &mut Manifest,
    ) -> Result<(), String> {
        if self.text.is_empty() {
            return Ok(());
        }
        let blob = store.archive_write_blob(run, "data", &self.text, MAX_CHUNK)?;
        manifest.summary.physical_bytes = add(manifest.summary.physical_bytes, blob.b)?;
        manifest.chunks.push(Chunk {
            blob,
            records: self.records,
        });
        self.text.clear();
        self.records = 0;
        Ok(())
    }
    fn push(
        &mut self,
        store: &AtlasStore<'_>,
        run: &str,
        manifest: &mut Manifest,
        record: &Record,
        body: &str,
    ) -> Result<Locator, String> {
        let line = bounded_json(record, MAX_CHUNK - 1)?;
        if !self.text.is_empty() && self.text.len().saturating_add(line.len() + 1) > TARGET_CHUNK {
            self.flush(store, run, manifest)?;
        }
        let locator = Locator {
            c: u32::try_from(manifest.chunks.len()).map_err(integrity)?,
            o: self.records,
            h: content_hash(body),
            b: body.len() as u64,
        };
        self.text.push_str(&line);
        self.text.push('\n');
        self.records = self
            .records
            .checked_add(1)
            .ok_or_else(|| integrity("record count overflow"))?;
        Ok(locator)
    }
}

fn source_identity(left: &SourceAnchor, right: &SourceAnchor) -> bool {
    // A batch can use a different resident budget. Both exact config fingerprints
    // are retained in immutable versions; the saved run config is checked separately.
    let mut left = left.clone();
    let mut right = right.clone();
    left.snapshot_id.clear();
    right.snapshot_id.clear();
    left.analysis_config.clear();
    right.analysis_config.clear();
    left == right
}

fn compatible_node(old: &GraphNode, new: &GraphNode) -> bool {
    if old.id != new.id
        || old.kind != new.kind
        || old.name != new.name
        || old.qualified_name != new.qualified_name
        || old.parent_id != new.parent_id
        || old.package_id != new.package_id
        || old.external != new.external
        || old.pending_source != new.pending_source
    {
        return false;
    }
    let structural = matches!(
        old.kind.as_str(),
        "project" | "package" | "target" | "module" | "file"
    );
    let source_ok = match (&old.source, &new.source) {
        (Some(old), Some(new)) => source_identity(old, new),
        (None, None) => true,
        _ => structural,
    };
    let same_or_empty = |a: &str, b: &str| a == b || a.is_empty() || b.is_empty();
    source_ok
        && same_or_empty(&old.signature, &new.signature)
        && same_or_empty(&old.documentation, &new.documentation)
        && same_or_empty(&old.visibility, &new.visibility)
        && (structural || old.summary == new.summary)
        && old.conditions == new.conditions
}

fn compatible_edge(old: &GraphEdge, new: &GraphEdge) -> bool {
    let source_ok = match (&old.source, &new.source) {
        (Some(old), Some(new)) => source_identity(old, new),
        (None, None) => true,
        _ => false,
    };
    old.id == new.id
        && old.from == new.from
        && old.to == new.to
        && old.kind == new.kind
        && old.confidence == new.confidence
        && old.evidence == new.evidence
        && old.conditions == new.conditions
        && source_ok
}

fn header(graph: &Graph) -> Graph {
    Graph {
        schema_version: graph.schema_version,
        snapshot_id: graph.snapshot_id.clone(),
        project: graph.project.clone(),
        config: graph.config.clone(),
        packages: graph.packages.clone(),
        nodes: Vec::new(),
        edges: Vec::new(),
        coverage: graph.coverage.clone(),
    }
}

fn validate_anchor(
    source: &SourceAnchor,
    project: &str,
    inputs: &BTreeMap<&str, &ArchiveInput>,
) -> Result<(), String> {
    let Some(input) = inputs.get(source.path.as_str()) else {
        return Err(integrity(format!(
            "anchor has no batch input credential: {}",
            source.path
        )));
    };
    if source.project_id != project
        || source.content_hash != input.hash
        || source.unsaved != input.unsaved
    {
        return Err(integrity(format!(
            "anchor does not match batch input: {}",
            source.path
        )));
    }
    Ok(())
}

fn validate_batch(batch: &ArchiveBatch<'_>, root: &str) -> Result<(), String> {
    if batch.graph.schema_version != crate::model::SCHEMA_VERSION
        || batch.graph.project.id.is_empty()
        || batch
            .graph
            .project
            .root
            .trim_end_matches('/')
            .replace('\\', "/")
            != root
        || batch.config_hash.is_empty()
        || batch.config_hash.len() > 256
        || batch.progress.listing_hash.is_empty()
        || batch.progress.listing_hash.len() > 256
        || batch.progress.completed > batch.progress.total
        || batch.progress.retained > batch.progress.completed
    {
        return Err(integrity("invalid archive batch identity/progress"));
    }
    let bytes = json_bytes(batch.graph).map_err(integrity)?;
    if bytes > MAX_BATCH {
        return Err(working(format!(
            "batch graph has {bytes} bytes, limit {MAX_BATCH}"
        )));
    }
    if json_bytes(batch.inputs).map_err(integrity)? > MAX_INDEX {
        return Err(working("batch input credentials exceed 2 MiB"));
    }
    let mut inputs = BTreeMap::new();
    for input in batch.inputs {
        validate_input(input)?;
        if inputs
            .insert(input.path.as_str(), input)
            .is_some_and(|old| old != input)
        {
            return Err(changed("conflicting input versions in one batch"));
        }
    }
    if batch
        .completed_files
        .is_some_and(|paths| paths.iter().any(|path| !inputs.contains_key(path.as_str())))
    {
        return Err(integrity("completed file is not a supplied batch input"));
    }
    let mut ids = BTreeSet::new();
    for node in &batch.graph.nodes {
        if node.id.is_empty() || node.id.len() > 512 || !ids.insert(node.id.as_str()) {
            return Err(integrity("invalid or duplicate node id in batch"));
        }
        if let Some(source) = &node.source {
            validate_anchor(source, &batch.graph.project.id, &inputs)?;
        }
    }
    for node in &batch.graph.nodes {
        if node
            .parent_id
            .as_deref()
            .is_some_and(|parent| !ids.contains(parent))
        {
            return Err(integrity("batch node has a missing parent"));
        }
    }
    let mut edge_ids = BTreeSet::new();
    for edge in &batch.graph.edges {
        if edge.id.is_empty()
            || edge.id.len() > 512
            || !edge_ids.insert(edge.id.as_str())
            || !ids.contains(edge.from.as_str())
            || !ids.contains(edge.to.as_str())
        {
            return Err(integrity("invalid edge id or missing endpoint in batch"));
        }
        if let Some(source) = &edge.source {
            validate_anchor(source, &batch.graph.project.id, &inputs)?;
        }
    }
    Ok(())
}

fn retain_errors(summary: &mut ArchiveSummary, errors: &[String]) {
    const MARKER: &str = "archive-error-limit: additional distinct analysis errors were omitted";
    for error in errors {
        let mut end = error.len().min(4096);
        while !error.is_char_boundary(end) {
            end -= 1;
        }
        let error = error[..end].to_owned();
        if summary.errors.contains(&error) {
            continue;
        }
        if summary.errors.len() < 255 {
            summary.errors.push(error);
        } else if !summary.errors.iter().any(|s| s == MARKER) {
            summary.errors.push(MARKER.into());
        }
    }
    // Once the bounded distinct list fills, this is a lower bound, not an invented
    // exact total. The marker remains visible through every subsequent commit.
    summary.error_count = summary.errors.len();
}

fn graph_bytes(manifest: &Manifest) -> Result<u64, String> {
    let mut bytes = manifest.batch_bytes;
    for size in manifest
        .chunks
        .iter()
        .map(|chunk| chunk.blob.b)
        .chain(manifest.records.values().map(|blob| blob.b))
        .chain(manifest.inputs.values().map(|blob| blob.b))
        .chain(manifest.batches.values().map(|blob| blob.b))
    {
        bytes = add(bytes, size)?;
    }
    Ok(bytes)
}

impl AtlasStore<'_> {
    /// Writes immutable pages first, backs up the validated committed head, and publishes last.
    /// Existing host files may be truncated on failure. Readback and a previous-head
    /// fallback protect the committed prefix; no process lock or fsync is claimed.
    pub fn append_archive_batch(
        &self,
        run: &str,
        batch: &ArchiveBatch<'_>,
    ) -> Result<ArchiveSummary, String> {
        validate_run(run)?;
        validate_batch(batch, &self.project_root)?;
        let loaded = self.archive_load(run)?;
        let old_head = loaded.as_ref().map(|(head, _)| head.clone());
        let mut manifest = match loaded {
            Some((_, manifest)) => {
                if manifest.summary.generation != batch.expected_generation
                    || manifest.summary.project_id != batch.graph.project.id
                    || manifest.summary.config_hash != batch.config_hash
                    || manifest.limits != batch.limits
                    || manifest.summary.progress.total != batch.progress.total
                    || manifest.summary.progress.listing_hash != batch.progress.listing_hash
                    || manifest.summary.progress.discovery_limited
                        != batch.progress.discovery_limited
                    || manifest.summary.progress.completed > batch.progress.completed
                    || manifest.summary.progress.retained > batch.progress.retained
                {
                    return Err(changed(
                        "archive generation, configuration, listing or progress changed",
                    ));
                }
                manifest
            }
            None => {
                if batch.expected_generation != 0 {
                    return Err(changed("archive run is missing"));
                }
                Manifest {
                    format: FORMAT,
                    summary: ArchiveSummary {
                        run_id: run.into(),
                        project_id: batch.graph.project.id.clone(),
                        root: self.project_root.clone(),
                        config_hash: batch.config_hash.clone(),
                        ..Default::default()
                    },
                    limits: batch.limits.clone(),
                    records: BTreeMap::new(),
                    inputs: BTreeMap::new(),
                    batches: BTreeMap::new(),
                    chunks: Vec::new(),
                    batch_bytes: 0,
                }
            }
        };
        manifest.summary.generation = manifest
            .summary
            .generation
            .checked_add(1)
            .ok_or_else(|| integrity("generation overflow"))?;
        manifest.summary.progress = batch.progress.clone();
        manifest.summary.snapshot_id = archive_snapshot(&manifest);
        retain_errors(&mut manifest.summary, &batch.graph.coverage.errors);
        let ordinal = manifest.summary.generation;
        let input_map: BTreeMap<_, _> = batch
            .inputs
            .iter()
            .map(|input| (input.path.as_str(), input))
            .collect();
        let inputs: Vec<_> = input_map.values().map(|input| (*input).clone()).collect();
        let readable: BTreeSet<_> = batch
            .graph
            .nodes
            .iter()
            .filter_map(|node| {
                node.source
                    .as_ref()
                    .map(|source| source.path.as_str())
                    .or_else(|| {
                        node.pending_source
                            .as_ref()
                            .map(|source| source.path.as_str())
                    })
            })
            .filter(|path| {
                batch
                    .completed_files
                    .is_none_or(|targets| targets.iter().any(|target| target == path))
            })
            .collect();
        let mut input_groups = BTreeMap::<String, Vec<&ArchiveInput>>::new();
        for input in &inputs {
            input_groups
                .entry(bucket(&input.path))
                .or_default()
                .push(input);
        }
        for (key, additions) in input_groups {
            let mut index: InputIndex = match manifest.inputs.get(&key) {
                Some(blob) => self.archive_read_json(run, "input-index", blob, MAX_INDEX)?,
                None => BTreeMap::new(),
            };
            for input in additions {
                if let Some(old) = index.get_mut(&input.path) {
                    if old.input != *input {
                        return Err(changed(format!("input revision changed: {}", input.path)));
                    }
                    if readable.contains(input.path.as_str()) {
                        old.latest = Some(ordinal);
                    }
                } else {
                    manifest.summary.input_files = manifest
                        .summary
                        .input_files
                        .checked_add(1)
                        .ok_or_else(|| integrity("input count overflow"))?;
                    manifest.summary.input_bytes = add(manifest.summary.input_bytes, input.bytes)?;
                    manifest.summary.max_file_bytes =
                        manifest.summary.max_file_bytes.max(input.bytes);
                    index.insert(
                        input.path.clone(),
                        InputRecord {
                            input: input.clone(),
                            latest: readable.contains(input.path.as_str()).then_some(ordinal),
                        },
                    );
                }
            }
            budget(&manifest.summary, &manifest.limits)?;
            let text = bounded_json(&index, MAX_INDEX)?;
            let blob = self.archive_write_blob(run, "input-index", &text, MAX_INDEX)?;
            manifest.summary.physical_bytes = add(manifest.summary.physical_bytes, blob.b)?;
            manifest.inputs.insert(key, blob);
        }
        let mut groups = BTreeMap::<String, Vec<(String, Incoming<'_>)>>::new();
        for node in &batch.graph.nodes {
            let key = record_key(true, &node.id);
            groups
                .entry(bucket(&key))
                .or_default()
                .push((key, Incoming::Node(node)));
        }
        for edge in &batch.graph.edges {
            let key = record_key(false, &edge.id);
            groups
                .entry(bucket(&key))
                .or_default()
                .push((key, Incoming::Edge(edge)));
        }
        let mut descriptor = BatchRecord {
            ordinal,
            header: header(batch.graph),
            nodes: Vec::new(),
            edges: Vec::new(),
            inputs,
        };
        let mut chunks = ChunkWriter::new();
        let mut reader = RecordReader::new();
        for (group, additions) in groups {
            let mut index: RecordIndex = match manifest.records.get(&group) {
                Some(blob) => self.archive_read_json(run, "record-index", blob, MAX_INDEX)?,
                None => BTreeMap::new(),
            };
            for (key, value) in additions {
                let (record, body, is_node) = match value {
                    Incoming::Node(node) => {
                        let node = canonical_node(node);
                        let body = bounded_json(&node, MAX_CHUNK)?;
                        (Record::Node(node), body, true)
                    }
                    Incoming::Edge(edge) => {
                        let edge = canonical_edge(edge);
                        let body = bounded_json(&edge, MAX_CHUNK)?;
                        (Record::Edge(edge), body, false)
                    }
                };
                let hash = content_hash(&body);
                let old = index.get(&key);
                let locator = if let Some(old) = old.filter(|old| old.h == hash) {
                    old.clone()
                } else {
                    if let Some(old) = old {
                        let previous = reader.read(self, run, &manifest, old)?;
                        let compatible = match (&previous, &record) {
                            (Record::Node(old), Record::Node(new)) => compatible_node(old, new),
                            (Record::Edge(old), Record::Edge(new)) => compatible_edge(old, new),
                            _ => false,
                        };
                        if !compatible {
                            return Err(changed(format!("stable record identity changed: {key}")));
                        }
                    } else if is_node {
                        manifest.summary.node_count = manifest
                            .summary
                            .node_count
                            .checked_add(1)
                            .ok_or_else(|| integrity("node count overflow"))?;
                    } else {
                        manifest.summary.edge_count = manifest
                            .summary
                            .edge_count
                            .checked_add(1)
                            .ok_or_else(|| integrity("edge count overflow"))?;
                    }
                    let previous_bytes = old.map_or(0, |old| old.b);
                    let bytes = if is_node {
                        &mut manifest.summary.node_bytes
                    } else {
                        &mut manifest.summary.edge_bytes
                    };
                    *bytes = add(
                        bytes
                            .checked_sub(previous_bytes)
                            .ok_or_else(|| integrity("record byte accounting underflow"))?,
                        body.len() as u64,
                    )?;
                    budget(&manifest.summary, &manifest.limits)?;
                    chunks.push(self, run, &mut manifest, &record, &body)?
                };
                if is_node {
                    descriptor.nodes.push(locator.clone());
                } else {
                    descriptor.edges.push(locator.clone());
                }
                index.insert(key, locator);
            }
            let text = bounded_json(&index, MAX_INDEX)?;
            let blob = self.archive_write_blob(run, "record-index", &text, MAX_INDEX)?;
            manifest.summary.physical_bytes = add(manifest.summary.physical_bytes, blob.b)?;
            manifest.records.insert(group, blob);
        }
        chunks.flush(self, run, &mut manifest)?;
        let text = bounded_json(&descriptor, MAX_MANIFEST)?;
        let blob = self.archive_write_blob(run, "batches", &text, MAX_MANIFEST)?;
        manifest.batch_bytes = add(manifest.batch_bytes, blob.b)?;
        manifest.summary.physical_bytes = add(manifest.summary.physical_bytes, blob.b)?;
        let page_id = (ordinal - 1) / BATCH_PAGE;
        let mut page: Vec<Blob> = match manifest.batches.get(&page_id) {
            Some(blob) => self.archive_read_json(run, "batch-pages", blob, MAX_INDEX)?,
            None => Vec::new(),
        };
        if page.len() != ((ordinal - 1) % BATCH_PAGE) as usize {
            return Err(integrity("batch page is not a committed prefix"));
        }
        page.push(blob);
        let text = bounded_json(&page, MAX_INDEX)?;
        let blob = self.archive_write_blob(run, "batch-pages", &text, MAX_INDEX)?;
        manifest.summary.physical_bytes = add(manifest.summary.physical_bytes, blob.b)?;
        manifest.batches.insert(page_id, blob);
        manifest.summary.shard_count = manifest.chunks.len();

        // Account for the exact manifest/head bytes too. Decimal counter widths
        // stabilize after a handful of iterations; no cumulative Graph JSON exists.
        let base_graph = graph_bytes(&manifest)?;
        let base_physical = manifest.summary.physical_bytes;
        let mut committed = None;
        for _ in 0..12 {
            let text = bounded_json(&manifest, MAX_MANIFEST)?;
            let head = Head {
                format: FORMAT,
                manifest: Blob {
                    h: content_hash(&text),
                    b: text.len() as u64,
                },
            };
            let head_text = bounded_json(&head, 4096)?;
            let metadata_bytes = add(text.len() as u64, head_text.len() as u64)?;
            let graph_total = add(base_graph, metadata_bytes)?;
            let physical_total = add(base_physical, metadata_bytes)?;
            if manifest.summary.graph_bytes == graph_total
                && manifest.summary.physical_bytes == physical_total
            {
                committed = Some((text, head_text));
                break;
            }
            manifest.summary.graph_bytes = graph_total;
            manifest.summary.physical_bytes = physical_total;
        }
        budget(&manifest.summary, &manifest.limits)?;
        let (text, head_text) =
            committed.ok_or_else(|| integrity("manifest byte accounting failed to converge"))?;
        self.archive_write_blob(run, "manifests", &text, MAX_MANIFEST)?;
        if self.archive_load(run)?.map(|(head, _)| head) != old_head {
            return Err(changed("archive head changed before commit"));
        }
        if let Some(previous) = &old_head
            && self.files.read(&previous_head_path(run))?.as_deref() != Some(previous.as_str())
        {
            // If recovery is already using this exact backup, never overwrite the
            // only valid head. A new backup is needed only while the primary is valid.
            let result = self.files.write(&previous_head_path(run), previous);
            if self.files.read(&previous_head_path(run))?.as_deref() != Some(previous.as_str()) {
                return Err(result
                    .err()
                    .unwrap_or_else(|| integrity("previous head write was incomplete")));
            }
        }
        // A complete verified new head is committed even if the host reports an
        // error after writing it. A partial write falls back to the old validated head.
        let result = self.files.write(&head_path(run), &head_text);
        if self.files.read(&head_path(run))?.as_deref() != Some(head_text.as_str()) {
            return Err(result
                .err()
                .unwrap_or_else(|| integrity("archive head write was incomplete")));
        }
        Ok(manifest.summary)
    }
}
