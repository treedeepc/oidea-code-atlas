//! 插件与地图界面共用的多语言数据契约；源码锚点保留版本证据。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

mod overview;
pub use overview::*;

pub const SCHEMA_VERSION: u32 = 1;
/// 手动布局与分析图的节点规模一致，坐标保留负值以允许向任意方向移动。
pub const MAX_NODE_POSITIONS: usize = 20_000;
pub const MAX_NODE_COORDINATE: f64 = 10_000_000.0;
pub const NAVIGATION_MIN_WIDTH: f64 = 220.0;
pub const NAVIGATION_MAX_WIDTH: f64 = 440.0;
pub const INSPECTOR_MIN_WIDTH: f64 = 300.0;
pub const INSPECTOR_MAX_WIDTH: f64 = 720.0;

pub fn stable_id(prefix: &str, value: &str) -> String {
    format!("{prefix}-{:x}", Sha256::digest(value.as_bytes()))
}
pub fn content_hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub line: u32,
    pub character: u32,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceRange {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackageIdentity {
    pub id: String,
    pub name: String,
    pub version: String,
    /// 优先保留 Cargo 的真实来源标识；相同版本号不能证明来自同一个包源。
    pub source: String,
    #[serde(default)]
    pub checksum: Option<String>,
    #[serde(default)]
    pub manifest_path: String,
    #[serde(default)]
    pub workspace: bool,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceAnchor {
    pub project_id: String,
    pub package: PackageIdentity,
    pub snapshot_id: String,
    /// 项目代码用项目相对路径；已解析的外部包保留真实源码路径。
    pub path: String,
    pub symbol: String,
    pub kind: String,
    pub range: SourceRange,
    pub content_hash: String,
    pub excerpt: String,
    #[serde(default)]
    pub git_commit: Option<String>,
    #[serde(default)]
    pub unsaved: bool,
    #[serde(default)]
    pub analysis_config: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub id: String,
    pub name: String,
    pub qualified_name: String,
    /// project | package | target | module | file | struct | enum | union | trait | impl | function | method | constant | type | macro
    pub kind: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub package_id: String,
    #[serde(default)]
    pub source: Option<SourceAnchor>,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub documentation: String,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub entry_point: bool,
    #[serde(default)]
    pub conditions: Vec<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    /// contains | declares-dependency | resolves-dependency | locks-dependency | calls | references | implements | uses-type
    pub kind: String,
    /// confirmed 表示证据已确认；candidate 仅为候选，语法扫描不能假报已解析的动态调用。
    pub confidence: String,
    pub evidence: String,
    #[serde(default)]
    pub source: Option<SourceAnchor>,
    #[serde(default)]
    pub conditions: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub files_discovered: usize,
    pub files_analyzed: usize,
    pub truncated: bool,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub id: String,
    pub root: String,
    pub name: String,
    pub language: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AnalysisConfig {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_nodes: usize,
    pub features: Vec<String>,
    pub target: String,
    pub exclude: Vec<String>,
    pub use_cargo_metadata: bool,
}
impl Default for AnalysisConfig {
    fn default() -> Self {
        Self {
            max_files: 800,
            max_file_bytes: 512 * 1024,
            max_nodes: 6000,
            features: vec![],
            target: String::new(),
            exclude: vec![
                ".atlas".into(),
                ".git".into(),
                "target".into(),
                "node_modules".into(),
            ],
            use_cargo_metadata: false,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    pub schema_version: u32,
    pub snapshot_id: String,
    pub project: ProjectInfo,
    pub config: AnalysisConfig,
    pub packages: Vec<PackageIdentity>,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub coverage: Coverage,
}
#[derive(Clone, Debug, Default)]
pub struct InputFile {
    pub path: String,
    pub text: String,
    pub unsaved: bool,
}
#[derive(Clone, Debug, Default)]
pub struct ProjectInput {
    pub root: String,
    pub project_id: String,
    pub files: Vec<InputFile>,
    pub cargo_metadata: Option<String>,
    pub git_commit: Option<String>,
    pub config: AnalysisConfig,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AiConfig {
    /// host-agent（默认）、compatible-api 或 disabled；不能在失败后悄悄切换模型后端。
    pub mode: String,
    pub provider_id: String,
    pub endpoint: String,
    pub model: String,
    pub secret_name: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AtlasConfig {
    pub schema_version: u32,
    pub project_id: String,
    pub analysis: AnalysisConfig,
    pub ai: AiConfig,
}
impl Default for AtlasConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            project_id: String::new(),
            analysis: AnalysisConfig::default(),
            ai: AiConfig {
                mode: "host-agent".into(),
                secret_name: "atlas-model-key".into(),
                ..Default::default()
            },
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRevision {
    pub id: String,
    pub body: String,
    pub created_at: String,
    #[serde(default)]
    pub origin: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBinding {
    pub id: String,
    pub anchor: SourceAnchor,
    pub revision_id: String,
    #[serde(default)]
    pub migrated_from: Option<String>,
    pub confirmed_at: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub author: String,
    /// library-source | project-usage
    pub scope: String,
    pub status: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub revisions: Vec<NoteRevision>,
    pub bindings: Vec<NoteBinding>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingRecord {
    pub id: String,
    pub title: String,
    pub question: String,
    pub anchors: Vec<SourceAnchor>,
    pub summary: String,
    #[serde(default)]
    pub candidate_changes: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub verification_clues: Vec<String>,
    #[serde(default)]
    pub questions: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisRecord {
    pub id: String,
    pub request_id: String,
    pub kind: String,
    pub title: String,
    pub markdown: String,
    pub anchors: Vec<SourceAnchor>,
    pub graph_snapshot_id: String,
    pub origin: String,
    /// draft | saved | historical
    pub status: String,
    pub created_at: String,
    /// 总览架构的独立缓存；旧解读记录缺省为 None，沿用同一个项目成果事务。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<ArchitectureOverview>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostAgentDelivery {
    pub task_id: String,
    pub mcp_available: bool,
    pub context_received: bool,
}
/// 尚未发送的兼容 API 请求只保存配置指纹；它不是权限授予，也不包含密钥。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiAuthorization {
    pub config_fingerprint: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRequest {
    pub id: String,
    pub project_id: String,
    pub kind: String,
    pub question: String,
    pub graph_snapshot_id: String,
    pub anchors: Vec<SourceAnchor>,
    /// pending | handed-off | streaming | completed | cancelled | failed
    pub status: String,
    /// 只记录公开宿主交接和实际 MCP 握手，不将其冒充为 Agent 执行状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_agent: Option<HostAgentDelivery>,
    /// 仅 pending 状态携带；发送前先持久化消耗，防止重复通知或重启造成二次发送。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_authorization: Option<ApiAuthorization>,
    /// 总览请求绑定公开 API 配置和取样覆盖；不保存或读取真实密钥。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview_binding: Option<ArchitectureBinding>,
    pub created_at: String,
    #[serde(default)]
    pub result_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}
/// 保存节点左上角的图坐标，不受当前视口平移或缩放影响。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NodePosition {
    pub x: f64,
    pub y: f64,
}
/// 保存桌面布局的偏好宽度；响应式临时收窄不应覆盖用户的偏好。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PanelWidths {
    pub navigation: f64,
    pub inspector: f64,
}
impl Default for PanelWidths {
    fn default() -> Self {
        Self {
            navigation: 260.0,
            inspector: 380.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ViewState {
    pub selected_node: Option<String>,
    pub focused_node: Option<String>,
    pub expanded: Vec<String>,
    pub pinned: Vec<String>,
    pub hidden: Vec<String>,
    pub path: Vec<String>,
    pub filters: Vec<String>,
    pub query: String,
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
    /// 仅记录手动移动的节点；旧视图缺省为空，格式化清除此表即可恢复自动布局。
    pub node_positions: BTreeMap<String, NodePosition>,
    /// 与阅读视图一起保存到项目 .atlas；缺省采用兼容旧视图的初始宽度。
    pub panel_widths: PanelWidths,
    pub tab: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceData {
    pub schema_version: u32,
    pub revision: u64,
    pub config: AtlasConfig,
    pub notes: Vec<Note>,
    pub readings: Vec<ReadingRecord>,
    pub analyses: Vec<AnalysisRecord>,
    pub requests: Vec<AiRequest>,
    pub view: ViewState,
}
