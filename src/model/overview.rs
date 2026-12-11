//! 总览架构图是带证据的 AI 推断；所有坐标与 SVG 都由 Atlas 生成。
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureModule {
    pub id: String,
    pub name: String,
    pub responsibility: String,
    /// 0：入口与交互；1：核心业务；2：支撑与基础设施。
    pub layer: u8,
    pub source_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureDependency {
    pub from: String,
    pub to: String,
    pub label: String,
    pub source_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureDiagram {
    pub modules: Vec<ArchitectureModule>,
    pub dependencies: Vec<ArchitectureDependency>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureCoverage {
    pub files_analyzed: usize,
    pub files_discovered: usize,
    pub source_files: usize,
    pub evidence_files: usize,
    pub sampled: bool,
    pub truncated: bool,
    /// 原分析若优先某文件/目录，在总览中明确说明，而不把 UI 聚焦当作项目边界。
    #[serde(default)]
    pub priority_scope: Option<String>,
    pub limitations: Vec<String>,
}

/// 只保存公开 API 配置指纹，节点解读选择哪个 IDE Agent 不影响此绑定。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureBinding {
    pub config_fingerprint: String,
    pub coverage: ArchitectureCoverage,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureEvidence {
    pub source_id: String,
    pub node_id: String,
    /// 指向同一 AnalysisRecord 的 anchors，避免重复保存和传输源码片段。
    pub anchor_index: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureOverview {
    pub schema_version: u32,
    pub project_id: String,
    pub graph_snapshot_id: String,
    pub config_fingerprint: String,
    pub generated_at: String,
    pub coverage: ArchitectureCoverage,
    pub diagram: ArchitectureDiagram,
    pub evidence: Vec<ArchitectureEvidence>,
}
