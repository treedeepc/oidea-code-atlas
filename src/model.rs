//! 插件与地图界面共用的多语言数据契约；源码锚点保留版本证据。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

mod overview;
pub use overview::*;

pub const SCHEMA_VERSION: u32 = 1;
/// 当前项目配置迁移版本；与图/笔记格式版本分开，更新默认值不改变源码快照身份。
pub const CONFIG_VERSION: u32 = 1;
/// 手动布局与分析图的节点规模一致，坐标保留负值以允许向任意方向移动。
pub const MAX_NODE_POSITIONS: usize = 20_000;
pub const MAX_NODE_COORDINATE: f64 = 10_000_000.0;
pub const NAVIGATION_MIN_WIDTH: f64 = 220.0;
pub const NAVIGATION_MAX_WIDTH: f64 = 440.0;
pub const INSPECTOR_MIN_WIDTH: f64 = 300.0;
pub const INSPECTOR_MAX_WIDTH: f64 = 16384.0;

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

/// 文件清单中的待解析入口。它只说明真实路径，不是可引用的源码锚点。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingSource {
    pub path: String,
    /// file | directory；入口处按当前项目清单校验。
    pub kind: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub id: String,
    pub name: String,
    pub qualified_name: String,
    /// project | package | target | module | file | configuration | struct | enum | union | trait | impl |
    /// function | method | constant | type | macro | class | interface | component | element | selector | style-variable
    pub kind: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub package_id: String,
    #[serde(default)]
    pub source: Option<SourceAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_source: Option<PendingSource>,
    /// 原文取样节点不代表完成了源码符号或关系分析。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_evidence_only: bool,
    /// 分批邻居仅提供声明上下文，其内部关系尚未作为目标完整分析。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub analysis_context_only: bool,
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
    /// contains | declares-dependency | resolves-dependency | locks-dependency | calls | references |
    /// implements | uses-type | imports | exports | extends | renders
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
    /// Successfully admitted source parses, excluding non-source build inputs.
    /// Partial extraction and unresolved relationships still use the diagnostics below.
    #[serde(default)]
    pub source_files_analyzed: usize,
    pub truncated: bool,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
    /// 已知的预算触发证据；observed 是实际发现/尝试数量，分页发现时为下界。
    #[serde(default)]
    pub budget_exceeded: Vec<BudgetExceeded>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetExceeded {
    pub code: String,
    pub limit: usize,
    pub observed: usize,
    pub unit: String,
}
impl Coverage {
    pub fn record_budget(&mut self, code: &str, limit: usize, observed: usize, unit: &str) {
        self.truncated = true;
        let prefix = match code {
            "maxFiles" | "maxTotalBytes" => "input-limit",
            "maxFileBytes" => "file-size-limit",
            "maxNodes" => "node-limit",
            "maxEdges" => "edge-limit",
            "maxNodeBytes" | "maxEdgeBytes" => "graph-byte-limit",
            _ => "graph-json-limit",
        };
        let marker = format!("{prefix}: {code}=");
        self.limitations.retain(|line| !line.starts_with(&marker));
        self.limitations.push(format!(
            "{marker}{limit}; observed>={observed}; budget exceeded ({unit})"
        ));
        if let Some(item) = self
            .budget_exceeded
            .iter_mut()
            .find(|item| item.code == code)
        {
            item.observed = item.observed.max(observed);
        } else {
            self.budget_exceeded.push(BudgetExceeded {
                code: code.into(),
                limit,
                observed,
                unit: unit.into(),
            });
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub id: String,
    pub root: String,
    pub name: String,
    pub language: String,
}
// 用户可配置的累计计数上限；单批字节与宿主内存保护独立约束。
pub const MAX_ANALYSIS_FILES: usize = 100_000;
pub const MAX_ANALYSIS_NODES: usize = 500_000;
pub const MAX_ANALYSIS_EDGES: usize = 2_000_000;
pub const MAX_ANALYSIS_SOURCE_BYTES: usize = 1024 * 1024 * 1024;
pub const MAX_ANALYSIS_NODE_BYTES: usize = 600 * 1024 * 1024;
pub const MAX_ANALYSIS_EDGE_BYTES: usize = 500 * 1024 * 1024;
pub const MAX_ANALYSIS_GRAPH_BYTES: usize = 1536 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AnalysisConfig {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_total_bytes: usize,
    pub max_nodes: usize,
    pub max_edges: usize,
    pub max_node_bytes: usize,
    pub max_edge_bytes: usize,
    pub max_graph_bytes: usize,
    pub features: Vec<String>,
    pub target: String,
    pub exclude: Vec<String>,
    pub use_cargo_metadata: bool,
}
impl Default for AnalysisConfig {
    fn default() -> Self {
        Self {
            // 累计分析和磁盘归档预算；运行时工作图必须另行限制，不能整图驻留 Wasm。
            max_files: MAX_ANALYSIS_FILES,
            max_file_bytes: 4 * 1024 * 1024,
            max_total_bytes: 512 * 1024 * 1024,
            max_nodes: MAX_ANALYSIS_NODES,
            max_edges: MAX_ANALYSIS_EDGES,
            max_node_bytes: 256 * 1024 * 1024,
            max_edge_bytes: 256 * 1024 * 1024,
            max_graph_bytes: 768 * 1024 * 1024,
            features: vec![],
            target: String::new(),
            exclude: vec![
                ".atlas".into(),
                ".git".into(),
                "target".into(),
                "node_modules".into(),
                ".gradle".into(),
                "build".into(),
                "vendor".into(),
                ".venv".into(),
                "venv".into(),
                "__pycache__".into(),
                "obj".into(),
                // Root output only: Rust src/bin remains discoverable source.
                "bin/**".into(),
                ".dart_tool".into(),
                ".build".into(),
                "_build".into(),
                "deps".into(),
                ".stack-work".into(),
                ".bundle".into(),
                ".zig-cache".into(),
                "zig-out".into(),
            ],
            use_cargo_metadata: false,
        }
    }
}
impl AnalysisConfig {
    /// 只在加载当前工作区配置时迁移完整旧推荐组合，不能用于反序列化历史图。
    /// 早期只存三个预算字段；只有原文确实缺少其余字段时，才接受 serde 补齐的组合。
    /// 任一已保存预算偏离这些完整组合都视为自定义，不能逐字段替换。
    pub(crate) fn upgrade_legacy_budget_defaults(&mut self, original_three_fields: bool) -> bool {
        const MIB: usize = 1024 * 1024;
        let current = Self::default();
        let values = self.budget_values();
        if values == current.budget_values() {
            return false;
        }
        let legacy_profiles = [
            // 早期三字段配置分别经过两个旧版本保存后的混合组合。
            [
                800,
                512 * 1024,
                32 * MIB,
                6000,
                60_000,
                5 * MIB,
                2 * MIB,
                8 * MIB,
            ],
            [
                800,
                512 * 1024,
                64 * MIB,
                6000,
                100_000,
                12 * MIB,
                6 * MIB,
                24 * MIB,
            ],
            // 正式发布过的完整默认值，只迁移整组匹配的旧推荐。
            [
                2000,
                MIB,
                32 * MIB,
                12_000,
                60_000,
                5 * MIB,
                2 * MIB,
                8 * MIB,
            ],
            [
                5000,
                2 * MIB,
                64 * MIB,
                25_000,
                100_000,
                12 * MIB,
                6 * MIB,
                24 * MIB,
            ],
            [
                10_000,
                2 * MIB,
                128 * MIB,
                50_000,
                250_000,
                44 * MIB,
                16 * MIB,
                64 * MIB,
            ],
        ];
        let filled_three_field_profile = [
            800,
            512 * 1024,
            current.max_total_bytes,
            6000,
            current.max_edges,
            current.max_node_bytes,
            current.max_edge_bytes,
            current.max_graph_bytes,
        ];
        if !legacy_profiles.contains(&values)
            && !(original_three_fields && values == filled_three_field_profile)
        {
            return false;
        }
        self.max_files = current.max_files;
        self.max_file_bytes = current.max_file_bytes;
        self.max_total_bytes = current.max_total_bytes;
        self.max_nodes = current.max_nodes;
        self.max_edges = current.max_edges;
        self.max_node_bytes = current.max_node_bytes;
        self.max_edge_bytes = current.max_edge_bytes;
        self.max_graph_bytes = current.max_graph_bytes;
        true
    }

    fn budget_values(&self) -> [usize; 8] {
        [
            self.max_files,
            self.max_file_bytes,
            self.max_total_bytes,
            self.max_nodes,
            self.max_edges,
            self.max_node_bytes,
            self.max_edge_bytes,
            self.max_graph_bytes,
        ]
    }

    /// 数量与 UTF-8 字节预算共用一个契约；不修改旧配置的显式取值。
    pub fn validate_budgets(&self) -> Result<(), String> {
        for (name, value, min, max) in [
            ("maxFiles", self.max_files, 1, MAX_ANALYSIS_FILES),
            ("maxFileBytes", self.max_file_bytes, 1024, 8 * 1024 * 1024),
            (
                "maxTotalBytes",
                self.max_total_bytes,
                1024 * 1024,
                MAX_ANALYSIS_SOURCE_BYTES,
            ),
            ("maxNodes", self.max_nodes, 10, MAX_ANALYSIS_NODES),
            ("maxEdges", self.max_edges, 1, MAX_ANALYSIS_EDGES),
            (
                "maxNodeBytes",
                self.max_node_bytes,
                512 * 1024,
                MAX_ANALYSIS_NODE_BYTES,
            ),
            (
                "maxEdgeBytes",
                self.max_edge_bytes,
                256 * 1024,
                MAX_ANALYSIS_EDGE_BYTES,
            ),
            (
                "maxGraphBytes",
                self.max_graph_bytes,
                1024 * 1024,
                MAX_ANALYSIS_GRAPH_BYTES,
            ),
        ] {
            if !(min..=max).contains(&value) {
                return Err(format!("分析预算 {name}={value} 超出支持范围 {min}–{max}"));
            }
        }
        if self.max_node_bytes.saturating_add(self.max_edge_bytes) > self.max_graph_bytes {
            return Err("结构与关系字节预算之和不能超过地图 JSON 字节预算".into());
        }
        Ok(())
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
    /// 采集阶段的有界诊断在最终序列化前合入图；纯分析调用方可使用默认空值。
    pub initial_coverage: Coverage,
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
    /// 缺省为 0 的历史配置在首次打开项目时迁移；新建配置直接使用当前版本。
    #[serde(default)]
    pub config_version: u32,
    pub project_id: String,
    pub analysis: AnalysisConfig,
    pub ai: AiConfig,
}
impl Default for AtlasConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            config_version: CONFIG_VERSION,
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
    /// 范围身份独立于源码锚点；目录本身不是可跳转的源码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_binding: Option<AiScopeBinding>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiScope {
    pub node_id: String,
    pub kind: String,
    pub name: String,
    pub path: String,
    pub package_id: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiScopeBinding {
    pub scopes: Vec<AiScope>,
    pub selected_node_ids: Vec<String>,
    /// 已发现文件数；清单截断时仅为下界，limitations 会明确说明。
    pub files_discovered: usize,
    pub source_files: usize,
    #[serde(default)]
    pub analyzed_files: usize,
    pub evidence_files: usize,
    pub sampled: bool,
    pub limitations: Vec<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_binding: Option<AiScopeBinding>,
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
