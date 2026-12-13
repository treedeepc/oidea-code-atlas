use super::{core::*, *};
use crate::{analysis::json_bytes, model::SourceAnchor, store::AtlasStore};
use std::collections::{BTreeMap, BTreeSet};

fn page_cursor(run: &str, generation: u64, ordinal: u64) -> String {
    format!("{run}:{generation}:batch:{ordinal}")
}
fn file_cursor(run: &str, generation: u64, path: &str, ordinal: u64) -> String {
    format!(
        "{run}:{generation}:file:{}:{ordinal}",
        crate::model::content_hash(path)
    )
}
fn input_cursor(run: &str, generation: u64, bucket: &str, offset: usize) -> String {
    format!("{run}:{generation}:inputs:{bucket}:{offset}")
}
fn cursor_parts<'a>(
    run: &str,
    generation: u64,
    cursor: &'a str,
    kind: &str,
    count: usize,
) -> Result<Vec<&'a str>, String> {
    if cursor.len() > 512 {
        return Err(integrity("archive cursor too long"));
    }
    let parts: Vec<_> = cursor.split(':').collect();
    if parts.len() != count || parts[0] != run || parts[2] != kind {
        return Err(integrity("invalid archive cursor"));
    }
    if parts[1].parse::<u64>().ok() != Some(generation) {
        return Err(changed("archive cursor belongs to a different generation"));
    }
    Ok(parts)
}

fn projection_anchor(
    source: &mut SourceAnchor,
    manifest: &Manifest,
    inputs: &BTreeMap<&str, &ArchiveInput>,
) -> Result<(), String> {
    let input = inputs
        .get(source.path.as_str())
        .ok_or_else(|| integrity("stored anchor is missing its batch input"))?;
    if source.project_id != manifest.summary.project_id
        || source.content_hash != input.hash
        || source.unsaved != input.unsaved
    {
        return Err(integrity("stored anchor input identity mismatch"));
    }
    source.snapshot_id = manifest.summary.snapshot_id.clone();
    Ok(())
}

impl AtlasStore<'_> {
    pub fn archive_summary(&self, run: &str) -> Result<Option<ArchiveSummary>, String> {
        Ok(self
            .archive_load(run)?
            .map(|(_, manifest)| manifest.summary))
    }

    fn archive_projection(
        &self,
        run: &str,
        manifest: &Manifest,
        ordinal: u64,
        working_config: &AnalysisConfig,
    ) -> Result<ArchivePage, String> {
        let batch = self.archive_batch_record(run, manifest, ordinal)?;
        if batch.nodes.len() > working_config.max_nodes
            || batch.edges.len() > working_config.max_edges
        {
            return Err(working(
                "archive batch exceeds resident record count budget",
            ));
        }
        let node_size = batch
            .nodes
            .iter()
            .try_fold(2u64, |sum, locator| add(sum, locator.b.saturating_add(1)))?;
        let edge_size = batch
            .edges
            .iter()
            .try_fold(2u64, |sum, locator| add(sum, locator.b.saturating_add(1)))?;
        if node_size > working_config.max_node_bytes as u64
            || edge_size > working_config.max_edge_bytes as u64
            || add(node_size, edge_size)? > working_config.max_graph_bytes.min(MAX_BATCH) as u64
        {
            return Err(working("archive batch exceeds resident JSON byte budget"));
        }
        let mut input_map = BTreeMap::new();
        for input in &batch.inputs {
            validate_input(input)?;
            if input_map.insert(input.path.as_str(), input).is_some() {
                return Err(integrity("duplicate stored input credential"));
            }
        }
        let mut graph = batch.header;
        graph.snapshot_id = manifest.summary.snapshot_id.clone();
        graph.config = working_config.clone();
        graph.coverage.truncated |= manifest.summary.generation > 1;
        graph.coverage.limitations.push(format!(
            "archive-page: batch {ordinal}/{}; this is a bounded projection, cumulative usage is reported by the archive summary",
            manifest.summary.generation
        ));
        let mut reader = RecordReader::new();
        let mut node_bytes = 2usize;
        let mut edge_bytes = 2usize;
        let mut nodes = batch.nodes;
        nodes.sort_by_key(|locator| (locator.c, locator.o));
        let mut ids = BTreeSet::new();
        for locator in nodes {
            let Record::Node(mut node) = reader.read(self, run, manifest, &locator)? else {
                return Err(integrity("node locator contains an edge"));
            };
            if node.id.is_empty() || !ids.insert(node.id.clone()) {
                return Err(integrity("duplicate or empty node id in stored batch"));
            }
            if let Some(source) = &mut node.source {
                projection_anchor(source, manifest, &input_map)?;
            }
            node_bytes =
                node_bytes.saturating_add(json_bytes(&node).map_err(integrity)?.saturating_add(1));
            if node_bytes > working_config.max_node_bytes
                || node_bytes > working_config.max_graph_bytes.min(MAX_BATCH)
            {
                return Err(working("archive nodes exceed resident JSON byte budget"));
            }
            graph.nodes.push(node);
        }
        for node in &graph.nodes {
            if node
                .parent_id
                .as_deref()
                .is_some_and(|id| !ids.contains(id))
            {
                return Err(integrity("stored node has a missing parent"));
            }
        }
        let mut edges = batch.edges;
        edges.sort_by_key(|locator| (locator.c, locator.o));
        let mut edge_ids = BTreeSet::new();
        for locator in edges {
            let Record::Edge(mut edge) = reader.read(self, run, manifest, &locator)? else {
                return Err(integrity("edge locator contains a node"));
            };
            if edge.id.is_empty()
                || !edge_ids.insert(edge.id.clone())
                || !ids.contains(&edge.from)
                || !ids.contains(&edge.to)
            {
                return Err(integrity(
                    "stored edge has a duplicate id or missing endpoint",
                ));
            }
            if let Some(source) = &mut edge.source {
                projection_anchor(source, manifest, &input_map)?;
            }
            edge_bytes =
                edge_bytes.saturating_add(json_bytes(&edge).map_err(integrity)?.saturating_add(1));
            if edge_bytes > working_config.max_edge_bytes
                || node_bytes.saturating_add(edge_bytes)
                    > working_config.max_graph_bytes.min(MAX_BATCH)
            {
                return Err(working("archive edges exceed resident JSON byte budget"));
            }
            graph.edges.push(edge);
        }
        graph.nodes.sort_by(|a, b| a.id.cmp(&b.id));
        graph.edges.sort_by(|a, b| a.id.cmp(&b.id));
        if json_bytes(&graph).map_err(integrity)? > working_config.max_graph_bytes.min(MAX_BATCH) {
            return Err(working(
                "archive projection metadata exceeds resident JSON byte budget",
            ));
        }
        Ok(ArchivePage {
            graph,
            inputs: batch.inputs,
            generation: manifest.summary.generation,
            page_index: 1,
            page_count: 1,
            next_cursor: (ordinal < manifest.summary.generation)
                .then(|| page_cursor(run, manifest.summary.generation, ordinal + 1)),
        })
    }

    fn archive_check_head(&self, run: &str, expected: &str) -> Result<(), String> {
        if self
            .archive_load(run)?
            .as_ref()
            .map(|(head, _)| head.as_str())
            != Some(expected)
        {
            return Err(changed("archive head changed during page read"));
        }
        Ok(())
    }

    /// Returns one committed batch, never reconstructing the whole cumulative graph.
    pub fn archive_page(
        &self,
        run: &str,
        cursor: Option<&str>,
        working_config: &AnalysisConfig,
    ) -> Result<Option<ArchivePage>, String> {
        let Some((head, manifest)) = self.archive_load(run)? else {
            return Ok(None);
        };
        let ordinal = match cursor {
            Some(cursor) => {
                let parts = cursor_parts(run, manifest.summary.generation, cursor, "batch", 4)?;
                parts[3].parse::<u64>().map_err(integrity)?
            }
            None => 1,
        };
        let page = self.archive_projection(run, &manifest, ordinal, working_config)?;
        self.archive_check_head(run, &head)?;
        Ok(Some(page))
    }

    /// Reads the first page of the latest complete analysis of a source file.
    /// Legacy one-batch files still return one page without a cursor.
    pub fn archive_file(
        &self,
        run: &str,
        path: &str,
        working_config: &AnalysisConfig,
    ) -> Result<Option<ArchivePage>, String> {
        self.archive_file_page(run, path, None, working_config)
    }

    /// Reads one bounded page of a completed file. Cursors bind the file and the
    /// committed archive generation, and never continue into another file.
    pub fn archive_file_page(
        &self,
        run: &str,
        path: &str,
        cursor: Option<&str>,
        working_config: &AnalysisConfig,
    ) -> Result<Option<ArchivePage>, String> {
        validate_input(&ArchiveInput {
            path: path.into(),
            hash: "0".repeat(64),
            ..Default::default()
        })?;
        let Some((head, manifest)) = self.archive_load(run)? else {
            return Ok(None);
        };
        let requested = match cursor {
            Some(cursor) => {
                let parts = cursor_parts(run, manifest.summary.generation, cursor, "file", 5)?;
                if parts[3] != crate::model::content_hash(path) {
                    return Err(integrity("archive file cursor belongs to another file"));
                }
                Some(parts[4].parse::<u64>().map_err(integrity)?)
            }
            None => None,
        };
        let Some(blob) = manifest.inputs.get(&bucket(path)) else {
            return Ok(None);
        };
        let index: InputIndex = self.archive_read_json(run, "input-index", blob, MAX_INDEX)?;
        let Some(record) = index.get(path) else {
            return Ok(None);
        };
        if record.input.path != path {
            return Err(integrity("input index path mismatch"));
        }
        let Some(last) = record.latest else {
            if record.first.is_some() {
                return Err(integrity("file page range is missing its final page"));
            }
            return Ok(None);
        };
        let first = record.first.unwrap_or(last);
        if first == 0 || first > last || last > manifest.summary.generation {
            return Err(integrity("invalid stored file page range"));
        }
        let ordinal = requested.unwrap_or(first);
        if ordinal < first || ordinal > last {
            return Err(integrity(
                "archive file cursor is outside its committed file range",
            ));
        }
        let mut page = self.archive_projection(run, &manifest, ordinal, working_config)?;
        if !page.inputs.iter().any(|input| input == &record.input)
            || !page.graph.nodes.iter().any(|node| {
                node.source
                    .as_ref()
                    .is_some_and(|source| source.path == path)
                    || node
                        .pending_source
                        .as_ref()
                        .is_some_and(|source| source.path == path)
            })
        {
            return Err(integrity(
                "file index points to a batch without that input/source",
            ));
        }
        page.next_cursor = (ordinal < last)
            .then(|| file_cursor(run, manifest.summary.generation, path, ordinal + 1));
        page.page_index = usize::try_from(ordinal - first + 1).map_err(integrity)?;
        page.page_count = usize::try_from(last - first + 1).map_err(integrity)?;
        self.archive_check_head(run, &head)?;
        Ok(Some(page))
    }

    /// Pages the unique input ledger to allow bounded source verification on resume.
    pub fn archive_inputs(
        &self,
        run: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Option<ArchiveInputsPage>, String> {
        let Some((head, manifest)) = self.archive_load(run)? else {
            return Ok(None);
        };
        let limit = limit.clamp(1, 512);
        let (start_bucket, mut offset) = match cursor {
            Some(cursor) => {
                let parts = cursor_parts(run, manifest.summary.generation, cursor, "inputs", 5)?;
                if !manifest.inputs.contains_key(parts[3]) {
                    return Err(integrity("input cursor bucket is missing"));
                }
                (
                    parts[3].to_owned(),
                    parts[4].parse::<usize>().map_err(integrity)?,
                )
            }
            None => (String::new(), 0),
        };
        let mut output = Vec::new();
        let mut next_cursor = None;
        let mut buckets = manifest.inputs.range(start_bucket..).peekable();
        while let Some((key, blob)) = buckets.next() {
            let index: InputIndex = self.archive_read_json(run, "input-index", blob, MAX_INDEX)?;
            if offset > index.len() {
                return Err(integrity("input cursor offset exceeds bucket"));
            }
            for (at, (path, record)) in index.iter().enumerate().skip(offset) {
                validate_input(&record.input)?;
                if path != &record.input.path
                    || bucket(path) != *key
                    || record.latest.is_some_and(|ordinal| {
                        ordinal == 0 || ordinal > manifest.summary.generation
                    })
                    || record.first.is_some_and(|first| {
                        first == 0 || record.latest.is_none_or(|last| first > last)
                    })
                {
                    return Err(integrity("invalid stored input index"));
                }
                output.push(record.input.clone());
                if output.len() == limit {
                    next_cursor = if at + 1 < index.len() {
                        Some(input_cursor(run, manifest.summary.generation, key, at + 1))
                    } else {
                        buckets
                            .peek()
                            .map(|(key, _)| input_cursor(run, manifest.summary.generation, key, 0))
                    };
                    break;
                }
            }
            if output.len() == limit {
                break;
            }
            offset = 0;
        }
        self.archive_check_head(run, &head)?;
        Ok(Some(ArchiveInputsPage {
            inputs: output,
            next_cursor,
            generation: manifest.summary.generation,
        }))
    }
}
