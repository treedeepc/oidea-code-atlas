//! Bounded immutable graph records with a manifest commit point.
//! Cumulative disk budgets never become resident Graph budgets.
use crate::model::{AnalysisConfig, Graph};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveInput {
    pub path: String,
    pub hash: String,
    pub unsaved: bool,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveProgress {
    pub completed: usize,
    #[serde(default)]
    pub retained: usize,
    pub total: usize,
    pub listing_hash: String,
    pub discovery_limited: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveLimits {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_nodes: usize,
    pub max_edges: usize,
    pub max_node_bytes: u64,
    pub max_edge_bytes: u64,
    pub max_graph_bytes: u64,
}

impl From<&AnalysisConfig> for ArchiveLimits {
    fn from(config: &AnalysisConfig) -> Self {
        Self {
            max_files: config.max_files,
            max_file_bytes: config.max_file_bytes as u64,
            max_total_bytes: config.max_total_bytes as u64,
            max_nodes: config.max_nodes,
            max_edges: config.max_edges,
            max_node_bytes: config.max_node_bytes as u64,
            max_edge_bytes: config.max_edge_bytes as u64,
            max_graph_bytes: config.max_graph_bytes as u64,
        }
    }
}

pub struct ArchiveBatch<'a> {
    pub expected_generation: u64,
    pub config_hash: String,
    pub graph: &'a Graph,
    pub inputs: &'a [ArchiveInput],
    /// 仅完整处理的目标可更新文件读取索引；None 兼容非分批调用。
    pub completed_files: Option<&'a [String]>,
    pub progress: ArchiveProgress,
    pub limits: ArchiveLimits,
}

/// Opaque reference to an unpublished single-file archive transaction. Each stage
/// is immutable; dropping the token leaves the previously committed head intact.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveFileTransaction {
    run_id: String,
    state_hash: String,
    state_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveSummary {
    pub run_id: String,
    pub project_id: String,
    pub root: String,
    pub config_hash: String,
    pub generation: u64,
    pub snapshot_id: String,
    pub progress: ArchiveProgress,
    pub input_files: usize,
    pub input_bytes: u64,
    pub max_file_bytes: u64,
    pub node_count: usize,
    pub edge_count: usize,
    pub node_bytes: u64,
    pub edge_bytes: u64,
    pub graph_bytes: u64,
    /// Cumulative committed reference/write byte accounting upper bound, including
    /// superseded metadata and reused immutable references. This is not measured disk usage.
    /// Failed uncommitted writes can leave additional orphan files; no disk GC is implied.
    pub physical_bytes: u64,
    pub shard_count: usize,
    #[serde(default)]
    pub error_count: usize,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePage {
    pub graph: Graph,
    pub inputs: Vec<ArchiveInput>,
    pub next_cursor: Option<String>,
    pub generation: u64,
    #[serde(default = "single_page")]
    pub page_index: usize,
    #[serde(default = "single_page")]
    pub page_count: usize,
}

fn single_page() -> usize {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveInputsPage {
    pub inputs: Vec<ArchiveInput>,
    pub next_cursor: Option<String>,
    pub generation: u64,
}

mod core;
mod query;
#[cfg(test)]
mod tests;
mod writer;
