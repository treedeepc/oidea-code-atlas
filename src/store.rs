//! 当前项目 .atlas 的版本化存储；只通过宿主授权的文本文件接口访问。
pub mod archive;

use crate::model::*;
use crate::notes::{validate_anchor, validate_note};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashSet;

const MANIFEST: &str = ".atlas/manifest.json";
const CONFIG: &str = ".atlas/config.toml";
const MAX_BYTES: usize = 8 * 1024 * 1024;
// 宿主单文件读写上限为 16 MiB；地图单列预算，不扩大成果记录预算。
const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_PART_BYTES: usize = 8 * 1024 * 1024;
const CACHE_FORMAT: &str = "atlas-graph-chunks-v1";
const MAX_RECORDS: usize = 10_000;
const DEFAULT_IGNORE: &str =
    "# Atlas 的项目阅读数据默认不纳入 Git；按团队约定显式选择共享内容。\n*\n";

/// serde 补齐后无法区分旧缺省值和用户明确保存的相同数值，必须核对原始字段。
fn has_original_three_budget_fields(config: &serde_json::Value) -> bool {
    let Some(analysis) = config
        .get("analysis")
        .and_then(serde_json::Value::as_object)
    else {
        return false;
    };
    ["maxFiles", "maxFileBytes", "maxNodes"]
        .iter()
        .all(|key| analysis.contains_key(*key))
        && [
            "maxTotalBytes",
            "maxEdges",
            "maxNodeBytes",
            "maxEdgeBytes",
            "maxGraphBytes",
        ]
        .iter()
        .all(|key| !analysis.contains_key(*key))
}

/// 路径始终相对当前绑定项目；NotFound 返回 None，权限/损坏等错误必须保留。
/// 宿主覆盖既有文件时可能先截断后写；不能假设单文件覆盖原子性、跨文件事务或跨进程锁。
/// archive 模块单独提供已提交 head 备份回退；既有记录存储不因此获得同等恢复保证。
pub trait Files {
    fn read(&self, path: &str) -> Result<Option<String>, String>;
    fn write(&self, path: &str, text: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordRef {
    path: String,
    sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    project_id: String,
    revision: u64,
    config: RecordRef,
    notes: Vec<RecordRef>,
    readings: Vec<RecordRef>,
    analyses: Vec<RecordRef>,
    requests: RecordRef,
    view: RecordRef,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChunkedGraphCache {
    format: String,
    sha256: String,
    bytes: usize,
    parts: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub imported: usize,
    pub skipped: usize,
    pub conflicts: usize,
    pub warnings: Vec<String>,
}

/// 纯加载只准备迁移，项目绑定后通过既有修订事务自动提交；失败时可明确提示并重试。
#[derive(Clone, Debug, Default)]
pub struct ConfigUpgrade {
    pub needs_save: bool,
    pub budget_defaults_upgraded: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    format: String,
    schema_version: u32,
    project_id: String,
    analysis_config: AnalysisConfig,
    notes: Vec<Note>,
    readings: Vec<ReadingRecord>,
    analyses: Vec<AnalysisRecord>,
}

pub struct AtlasStore<'a> {
    files: &'a dyn Files,
    project_root: String,
}

impl<'a> AtlasStore<'a> {
    pub fn new(files: &'a dyn Files, project_root: &str) -> Self {
        Self {
            files,
            project_root: project_root.trim_end_matches('/').replace('\\', "/"),
        }
    }

    fn read_bounded(&self, path: &str) -> Result<Option<String>, String> {
        let text = self.files.read(path)?;
        if text.as_ref().is_some_and(|text| text.len() > MAX_BYTES) {
            return Err(format!("{path} 超过 8 MiB 安全读取上限，原文件已保留"));
        }
        Ok(text)
    }

    fn manifest(&self) -> Result<(Option<String>, Option<Manifest>), String> {
        let raw = self.read_bounded(MANIFEST)?;
        let manifest = raw
            .as_deref()
            .map(|text| parse::<Manifest>(text, MANIFEST))
            .transpose()?;
        if let Some(m) = &manifest {
            schema(m.schema_version)?;
            if m.project_id.is_empty()
                || m.revision == 0
                || m.notes.len() + m.readings.len() + m.analyses.len() > MAX_RECORDS
            {
                return Err("Atlas 清单结构无效；不会覆盖现有数据".into());
            }
        }
        Ok((raw, manifest))
    }

    fn read_record<T: DeserializeOwned>(
        &self,
        record: &RecordRef,
        bucket: &str,
    ) -> Result<T, String> {
        self.read_record_budget(record, bucket, &mut 0)
    }

    fn read_record_budget<T: DeserializeOwned>(
        &self,
        record: &RecordRef,
        bucket: &str,
        consumed: &mut usize,
    ) -> Result<T, String> {
        // 清单或导入文件不能借路径字段访问项目源码及 .atlas 以外的文件。
        let expected = format!(".atlas/{bucket}/{}.json", record.sha256);
        if record.sha256.len() != 64
            || !record.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || record.path != expected
        {
            return Err("Atlas 清单包含不受支持的记录路径，原文件已保留".into());
        }
        let text = self
            .read_bounded(&record.path)?
            .ok_or_else(|| format!("Atlas 记录缺失：{}", record.path))?;
        // 先扣减共享预算再反序列化，不能等全部记录驻留内存后才发现总量超限。
        *consumed = consumed
            .checked_add(text.len())
            .ok_or("Atlas 记录累计大小溢出")?;
        if *consumed > MAX_BYTES {
            return Err("Atlas 记录累计超过 8 MiB 读取上限，原文件已保留".into());
        }
        if content_hash(&text) != record.sha256 {
            return Err(format!("Atlas 记录校验失败：{}", record.path));
        }
        parse(&text, &record.path)
    }

    fn write_record<T: Serialize>(&self, bucket: &str, value: &T) -> Result<RecordRef, String> {
        let text = json(value)?;
        let sha256 = content_hash(&text);
        let path = format!(".atlas/{bucket}/{sha256}.json");
        // 文件名由内容生成。失败后留下未引用文件也不会改变旧清单中的历史。
        match self.read_bounded(&path)? {
            Some(existing) if existing == text => {}
            Some(_) => return Err(format!("不可变记录内容不匹配：{path}")),
            None => self.files.write(&path, &text)?,
        }
        Ok(RecordRef { path, sha256 })
    }

    pub fn load(&self) -> Result<WorkspaceData, String> {
        self.load_with_budget_upgrade().map(|(data, _)| data)
    }

    /// 返回当前配置是否升级了整组旧默认预算，供宿主提示重新分析。
    /// 加载不写磁盘；正常保存流程负责提交新配置，历史图与不可变记录保持原样。
    pub fn load_with_budget_upgrade(&self) -> Result<(WorkspaceData, bool), String> {
        self.load_with_config_upgrade()
            .map(|(data, upgrade)| (data, upgrade.budget_defaults_upgraded))
    }

    /// 版本标记不进入 AnalysisConfig；仅补齐设置格式时，已归档源码快照仍可复用。
    pub fn load_with_config_upgrade(&self) -> Result<(WorkspaceData, ConfigUpgrade), String> {
        let (_, manifest) = self.manifest()?;
        let raw_config = self.read_bounded(CONFIG)?;
        // 清单被删时不能把已有学习成果误认为全新项目，标记也覆盖配置同时丢失的情形。
        if manifest.is_none()
            && (raw_config.is_some() || self.read_bounded(".atlas/initialized.json")?.is_some())
        {
            return Err("Atlas 清单缺失，已有数据已保留；请检查 .atlas/recovery.json 或导出备份后恢复，不能直接初始化空库".into());
        }
        let mut config = match raw_config.as_deref() {
            Some(text) => {
                let config: AtlasConfig = toml::from_str(text)
                    .map_err(|e| format!("Atlas 配置解析失败，原文件已保留：{e}"))?;
                validate_config(&config)?;
                config
            }
            None => match &manifest {
                Some(m) => self.read_record(&m.config, "local")?,
                None => AtlasConfig {
                    project_id: stable_id("project", &self.project_root),
                    ..Default::default()
                },
            },
        };
        validate_config(&config)?;
        let Some(m) = manifest else {
            return Ok((
                WorkspaceData {
                    schema_version: SCHEMA_VERSION,
                    config,
                    view: ViewState {
                        zoom: 1.0,
                        tab: "map".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                ConfigUpgrade::default(),
            ));
        };
        if m.project_id != config.project_id {
            return Err("配置与清单的项目身份不一致，请保留文件并恢复匹配的配置".into());
        }
        let committed_record: serde_json::Value = self.read_record(&m.config, "local")?;
        let committed_config: AtlasConfig = serde_json::from_value(committed_record.clone())
            .map_err(|error| format!("Atlas 清单配置解析失败，原文件已保留：{error}"))?;
        validate_config(&committed_config)?;
        if committed_config.project_id != m.project_id {
            return Err("清单中的项目配置身份不一致".into());
        }
        // 文件与已提交配置不同可能是用户的手工调整，不能把它当旧默认覆盖。
        // 同时避免迁移造成随后保存时的外部配置冲突检查失真。
        let matches_committed = equivalent(&config, &committed_config)?;
        let original_three_fields = match raw_config.as_deref().filter(|_| matches_committed) {
            Some(text) => {
                let raw_value: serde_json::Value = toml::from_str(text)
                    .map_err(|error| format!("Atlas 配置解析失败，原文件已保留：{error}"))?;
                has_original_three_budget_fields(&raw_value)
            }
            None => has_original_three_budget_fields(&committed_record),
        };
        let mut upgraded_config = committed_config.clone();
        let mut upgrade = ConfigUpgrade::default();
        if upgraded_config.config_version < CONFIG_VERSION {
            upgrade.budget_defaults_upgraded = upgraded_config
                .analysis
                .upgrade_legacy_budget_defaults(original_three_fields);
            upgraded_config.config_version = CONFIG_VERSION;
            // 上次写配置成功、写清单失败时，只重试同一确定迁移；手工改过的配置不覆盖。
            if matches_committed || equivalent(&config, &upgraded_config)? {
                config = upgraded_config;
                upgrade.needs_save = true;
            } else {
                upgrade = ConfigUpgrade::default();
            }
        }
        let mut consumed = 0;
        let data = WorkspaceData {
            schema_version: m.schema_version,
            revision: m.revision,
            config,
            notes: m
                .notes
                .iter()
                .map(|r| self.read_record_budget(r, "notes", &mut consumed))
                .collect::<Result<_, _>>()?,
            readings: m
                .readings
                .iter()
                .map(|r| self.read_record_budget(r, "reading", &mut consumed))
                .collect::<Result<_, _>>()?,
            analyses: m
                .analyses
                .iter()
                .map(|r| self.read_record_budget(r, "analysis", &mut consumed))
                .collect::<Result<_, _>>()?,
            requests: self.read_record_budget(&m.requests, "local", &mut consumed)?,
            view: self.read_record_budget(&m.view, "local", &mut consumed)?,
        };
        validate_workspace(&data)?;
        Ok((data, upgrade))
    }

    pub fn save(&self, data: &mut WorkspaceData, expected_revision: u64) -> Result<(), String> {
        self.save_prepared(data, expected_revision, None)
    }

    /// 新版明确保存的设置均记录当前迁移版本，用户手工选择的旧默认组合不会再次扩容。
    pub fn save_current(
        &self,
        data: &mut WorkspaceData,
        expected_revision: u64,
    ) -> Result<(), String> {
        validate_workspace(data)?;
        if data.config.config_version == CONFIG_VERSION {
            return self.save(data, expected_revision);
        }
        let mut prepared = data.clone();
        prepared.config.config_version = CONFIG_VERSION;
        self.save_prepared(&mut prepared, expected_revision, Some(&data.config))?;
        *data = prepared;
        Ok(())
    }

    fn save_prepared(
        &self,
        data: &mut WorkspaceData,
        expected_revision: u64,
        original_config: Option<&AtlasConfig>,
    ) -> Result<(), String> {
        validate_workspace(data)?;
        let (original_raw, previous) = self.manifest()?;
        let previous_revision = previous.as_ref().map_or(0, |m| m.revision);
        if previous_revision != expected_revision || data.revision != expected_revision {
            return Err(format!(
                "Atlas 保存冲突：当前修订为 {previous_revision}，请求基于 {expected_revision}；请刷新后合并"
            ));
        }
        let config_before = self.read_bounded(CONFIG)?;
        let prepared_hash = content_hash(&json(data)?);
        if previous.is_none() {
            match self.read_bounded(".atlas/initialized.json")? {
                Some(marker) => {
                    let value: serde_json::Value = parse(&marker, "初始化标记")?;
                    // 仅允许同一份首次未提交数据重试；旧 rev0 会话不能在清单丢失后重置已有库。
                    if value
                        .get("preparedRevision")
                        .and_then(serde_json::Value::as_u64)
                        != Some(1)
                        || value
                            .get("workspaceHash")
                            .and_then(serde_json::Value::as_str)
                            != Some(prepared_hash.as_str())
                        || value.get("projectId").and_then(serde_json::Value::as_str)
                            != Some(data.config.project_id.as_str())
                    {
                        return Err("Atlas 清单缺失，禁止由过期会话重新初始化；请先恢复清单".into());
                    }
                    if let Some(text) = &config_before {
                        let on_disk: AtlasConfig =
                            toml::from_str(text).map_err(|e| format!("配置解析失败：{e}"))?;
                        if !matches_prepared_config(&on_disk, &data.config, original_config)? {
                            return Err("首次保存重试的配置已改变，请保留数据并恢复清单".into());
                        }
                    }
                }
                None if config_before.is_some() => {
                    return Err("Atlas 清单缺失但配置已存在，不能覆盖为新工作区".into());
                }
                None => {}
            }
        }
        if let Some(m) = &previous {
            if m.project_id != data.config.project_id {
                return Err("不能改写现有 Atlas 项目身份".into());
            }
            let committed: AtlasConfig = self.read_record(&m.config, "local")?;
            if let Some(text) = &config_before {
                let on_disk: AtlasConfig =
                    toml::from_str(text).map_err(|e| format!("配置已损坏，保存已停止：{e}"))?;
                validate_config(&on_disk)?;
                if !equivalent(&on_disk, &committed)?
                    && !matches_prepared_config(&on_disk, &data.config, original_config)?
                {
                    return Err("config.toml 已被外部修改，请重新加载后保存，避免覆盖设置".into());
                }
            }
        } else if let Some(text) = &config_before {
            let on_disk: AtlasConfig =
                toml::from_str(text).map_err(|e| format!("配置已损坏，保存已停止：{e}"))?;
            if on_disk.project_id != data.config.project_id {
                return Err("现有配置属于另一个项目".into());
            }
        }
        let next_revision = expected_revision
            .checked_add(1)
            .ok_or("Atlas 修订号已达上限")?;
        if self.read_bounded(".atlas/.gitignore")?.is_none() {
            self.files.write(".atlas/.gitignore", DEFAULT_IGNORE)?;
        }
        self.files.write(
            ".atlas/initialized.json",
            &json(&serde_json::json!({
                "schemaVersion":SCHEMA_VERSION, "projectId":data.config.project_id,
                "preparedRevision":next_revision, "workspaceHash":prepared_hash
            }))?,
        )?;
        let next = Manifest {
            schema_version: SCHEMA_VERSION,
            project_id: data.config.project_id.clone(),
            revision: next_revision,
            config: self.write_record("local", &data.config)?,
            notes: data
                .notes
                .iter()
                .map(|n| self.write_record("notes", n))
                .collect::<Result<_, _>>()?,
            readings: data
                .readings
                .iter()
                .map(|r| self.write_record("reading", r))
                .collect::<Result<_, _>>()?,
            analyses: data
                .analyses
                .iter()
                .map(|a| self.write_record("analysis", a))
                .collect::<Result<_, _>>()?,
            requests: self.write_record("local", &data.requests)?,
            view: self.write_record("local", &data.view)?,
        };
        // 再次核对可检测大部分并发变更。宿主没有 compare-and-swap，
        // 所以最终两次单文件写入之间仍不能宣称跨窗口强事务。
        if self.read_bounded(MANIFEST)? != original_raw
            || self.read_bounded(CONFIG)? != config_before
        {
            return Err("保存期间 Atlas 已被其它窗口修改；旧数据保留，请刷新后重试".into());
        }
        let config_text = toml::to_string_pretty(&data.config).map_err(|e| e.to_string())?;
        let manifest_text = json(&next)?;
        // 已准备好的清单供人工恢复核对；它不等于成功提交，不会替代当前清单自动加载。
        self.files.write(".atlas/recovery.json", &manifest_text)?;
        if config_before.as_deref() != Some(&config_text) {
            self.files.write(CONFIG, &config_text)?;
        }
        self.files
            .write(MANIFEST, &manifest_text)
            .map_err(|e| format!("Atlas 清单未提交，旧阅读记录仍保留；配置可能已更新：{e}"))?;
        // 只有清单提交成功才推进内存修订，失败不能伪报已保存。
        data.revision = next_revision;
        Ok(())
    }

    pub fn cache_graph(&self, graph: &Graph) -> Result<(), String> {
        self.cache_graph_at(graph, "graph")
    }

    /// 分批分析只写 staging，正式缓存保留上次完整可读的关系图。
    pub fn cache_staging_graph(&self, graph: &Graph) -> Result<(), String> {
        self.cache_graph_at(graph, "staging")
    }

    fn cache_graph_at(&self, graph: &Graph, name: &str) -> Result<(), String> {
        schema(graph.schema_version)?;
        if graph.project.id.is_empty() || graph.snapshot_id.is_empty() {
            return Err("地图缺少项目或快照身份".into());
        }
        let text = serde_json::to_string(graph).map_err(|error| error.to_string())?;
        if text.len() > graph.config.max_graph_bytes.min(MAX_CACHE_BYTES) {
            return Err(format!(
                "graph-json-limit: maxGraphBytes={}; observed={}; 地图缓存超过字节预算",
                graph.config.max_graph_bytes.min(MAX_CACHE_BYTES),
                text.len()
            ));
        }
        if self.read_bounded(".atlas/.gitignore")?.is_none() {
            self.files.write(".atlas/.gitignore", DEFAULT_IGNORE)?;
        }
        // 单个宿主文件最多16MiB。超大图先写入不可变分片，最后一次写入索引作为提交点。
        if text.len() <= CACHE_PART_BYTES {
            return self
                .files
                .write(&format!(".atlas/cache/{name}.json"), &text);
        }
        let hash = content_hash(&text);
        let mut parts = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let mut end = (start + CACHE_PART_BYTES).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if end == start {
                return Err("地图缓存分片边界无效".into());
            }
            let path = format!(".atlas/cache/{name}-{}-{}.json.part", hash, parts.len());
            self.files.write(&path, &text[start..end])?;
            parts.push(path);
            start = end;
        }
        let pointer = ChunkedGraphCache {
            format: CACHE_FORMAT.into(),
            sha256: hash,
            bytes: text.len(),
            parts,
        };
        self.files
            .write(&format!(".atlas/cache/{name}.json"), &json(&pointer)?)
    }

    pub fn load_cached_graph(&self) -> Result<Option<Graph>, String> {
        self.load_cached_graph_at("graph")
    }

    pub fn load_staging_graph(&self) -> Result<Option<Graph>, String> {
        self.load_cached_graph_at("staging")
    }

    fn load_cached_graph_at(&self, name: &str) -> Result<Option<Graph>, String> {
        let cache_path = format!(".atlas/cache/{name}.json");
        let Some(raw) = self.files.read(&cache_path)? else {
            return Ok(None);
        };
        if raw.len() > MAX_CACHE_BYTES {
            return Err("地图缓存超过 64 MiB 安全读取上限，原文件已保留".into());
        }
        let header: serde_json::Value = parse(&raw, &cache_path)?;
        let text = if header.get("format").and_then(|v| v.as_str()) == Some(CACHE_FORMAT) {
            let pointer: ChunkedGraphCache = parse(&raw, &cache_path)?;
            if pointer.sha256.len() != 64
                || !pointer.sha256.bytes().all(|c| c.is_ascii_hexdigit())
                || pointer.bytes <= CACHE_PART_BYTES
                || pointer.bytes > MAX_CACHE_BYTES
                || (name == "staging" && pointer.bytes > 12 * 1024 * 1024)
                || pointer.parts.len() < 2
                || pointer.parts.len() > 9
            {
                return Err("地图缓存分片索引非法".into());
            }
            let mut combined = String::with_capacity(pointer.bytes);
            for (index, path) in pointer.parts.iter().enumerate() {
                if *path != format!(".atlas/cache/{name}-{}-{}.json.part", pointer.sha256, index) {
                    return Err("地图缓存分片路径不匹配".into());
                }
                let part = self.files.read(path)?.ok_or("地图缓存分片缺失")?;
                if part.is_empty()
                    || part.len() > CACHE_PART_BYTES
                    || combined.len().saturating_add(part.len()) > pointer.bytes
                {
                    return Err("地图缓存分片大小异常".into());
                }
                combined.push_str(&part);
            }
            if combined.len() != pointer.bytes || content_hash(&combined) != pointer.sha256 {
                return Err("地图缓存分片校验失败".into());
            }
            combined
        } else {
            raw
        };
        // 老版本可能留下大于 Wasm 可安全恢复体积的阶段缓存；
        // 在反序列化前拒绝，不让 JSON 文本、Graph 对象与新批次同时撑爆 256 MiB。
        if name == "staging" && text.len() > 12 * 1024 * 1024 {
            return Err(
                "阶段图缓存超过 12 MiB Wasm 安全恢复上限；请选择重新分析，原阶段文件已保留".into(),
            );
        }
        let graph: Graph = parse(&text, &cache_path)?;
        schema(graph.schema_version)?;
        Ok(Some(graph))
    }

    /// 导出可迁移的学习成果，保留版本和摘录；不导出模型凭据或可继续执行的 AI 请求。
    pub fn export(data: &WorkspaceData) -> Result<String, String> {
        validate_workspace(data)?;
        json(&Bundle {
            format: "treedeep-atlas-reading-bundle".into(),
            schema_version: SCHEMA_VERSION,
            project_id: data.config.project_id.clone(),
            analysis_config: data.config.analysis.clone(),
            notes: data.notes.clone(),
            readings: data.readings.clone(),
            analyses: data.analyses.clone(),
        })
    }

    /// 导入在副本上完成校验与合并；任一记录不合法时原工作区保持不变。
    pub fn import(current: &mut WorkspaceData, bundle: &str) -> Result<ImportReport, String> {
        if bundle.len() > MAX_BYTES {
            return Err("导入包超过 8 MiB 上限".into());
        }
        let incoming: Bundle = parse(bundle, "导入包")?;
        if incoming.format != "treedeep-atlas-reading-bundle" {
            return Err("不是 Atlas 阅读成果导出包".into());
        }
        schema(incoming.schema_version)?;
        let candidate = WorkspaceData {
            schema_version: SCHEMA_VERSION,
            config: AtlasConfig {
                project_id: incoming.project_id.clone(),
                analysis: incoming.analysis_config,
                ..Default::default()
            },
            notes: incoming.notes,
            readings: incoming.readings,
            analyses: incoming.analyses,
            ..Default::default()
        };
        validate_workspace(&candidate)?;
        let mut merged = current.clone();
        let mut report = ImportReport::default();
        if candidate.config.project_id != current.config.project_id {
            report.warnings.push("已保留原项目的版本锚点；第三方库笔记仅在源码完全匹配时复用，项目使用笔记需人工另存关联".into());
        }
        merge(
            &mut merged.notes,
            candidate.notes,
            |n| &n.id,
            |n, id| n.id = id,
            &mut report,
        )?;
        merge(
            &mut merged.readings,
            candidate.readings,
            |n| &n.id,
            |n, id| n.id = id,
            &mut report,
        )?;
        merge(
            &mut merged.analyses,
            candidate.analyses,
            |n| &n.id,
            |n, id| n.id = id,
            &mut report,
        )?;
        validate_workspace(&merged)?;
        *current = merged;
        Ok(report)
    }
}

fn merge<T: Serialize>(
    target: &mut Vec<T>,
    incoming: Vec<T>,
    id: impl Fn(&T) -> &String,
    set_id: impl Fn(&mut T, String),
    report: &mut ImportReport,
) -> Result<(), String> {
    for mut item in incoming {
        if let Some(existing) = target.iter().find(|n| id(n) == id(&item)) {
            if equivalent(existing, &item)? {
                report.skipped += 1;
                continue;
            }
            let conflict_id = stable_id("imported", &format!("{}:{}", id(&item), json(&item)?));
            set_id(&mut item, conflict_id);
            if let Some(existing) = target.iter().find(|n| id(n) == id(&item)) {
                if equivalent(existing, &item)? {
                    report.skipped += 1;
                    continue;
                }
                return Err("导入冲突副本标识也存在不一致内容，原数据未修改".into());
            }
            report.conflicts += 1;
        }
        target.push(item);
        report.imported += 1;
    }
    if report.conflicts > 0 && report.warnings.iter().all(|w| !w.starts_with("同标识")) {
        report
            .warnings
            .push("同标识的不同内容已保留为独立副本，未覆盖原记录".into());
    }
    Ok(())
}

fn schema(version: u32) -> Result<(), String> {
    if version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(format!("不支持 Atlas 数据版本 {version}；原文件已保留"))
    }
}
fn parse<T: DeserializeOwned>(text: &str, label: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|e| format!("{label} 解析失败，原文件已保留：{e}"))
}
fn json<T: Serialize>(value: &T) -> Result<String, String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    if text.len() > MAX_BYTES {
        return Err("Atlas 数据超过单次 8 MiB 上限，请分批归档".into());
    }
    Ok(text)
}
fn equivalent<T: Serialize>(a: &T, b: &T) -> Result<bool, String> {
    Ok(json(a)? == json(b)?)
}

fn matches_prepared_config(
    on_disk: &AtlasConfig,
    prepared: &AtlasConfig,
    original: Option<&AtlasConfig>,
) -> Result<bool, String> {
    Ok(equivalent(on_disk, prepared)?
        || original
            .map(|config| equivalent(on_disk, config))
            .transpose()?
            .unwrap_or(false))
}

pub fn validate_config(config: &AtlasConfig) -> Result<(), String> {
    schema(config.schema_version)?;
    if config.config_version > CONFIG_VERSION {
        return Err(format!(
            "配置版本 {} 高于当前支持的 {}，请更新 Atlas；原配置已保留",
            config.config_version, CONFIG_VERSION
        ));
    }
    if config.project_id.is_empty() || config.project_id.len() > 256 {
        return Err("Atlas 项目身份无效".into());
    }
    config.analysis.validate_budgets()?;
    if config.analysis.features.len() > 128 || config.analysis.exclude.len() > 128 {
        return Err("分析配置 features/exclude 超过 128 项上限".into());
    }
    if !matches!(
        config.ai.mode.as_str(),
        "host-agent" | "compatible-api" | "disabled"
    ) {
        return Err("未知 AI 连接模式".into());
    }
    if config.ai.endpoint.len() > 4096
        || config.ai.model.len() > 256
        || config.ai.provider_id.len() > 256
        || config.ai.secret_name.len() > 128
        || config
            .analysis
            .features
            .iter()
            .chain(&config.analysis.exclude)
            .any(|s| s.len() > 1024)
    {
        return Err("配置字段超出长度上限".into());
    }
    Ok(())
}

fn unique_ids<'a>(ids: impl Iterator<Item = &'a String>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.is_empty() || id.len() > 256 || !seen.insert(id) {
            return Err("记录标识为空、重复或过长".into());
        }
    }
    Ok(())
}

fn validate_workspace(data: &WorkspaceData) -> Result<(), String> {
    schema(data.schema_version)?;
    validate_config(&data.config)?;
    if data.notes.len() + data.readings.len() + data.analyses.len() + data.requests.len()
        > MAX_RECORDS
    {
        return Err("Atlas 记录超过 10000 条上限，请分批归档".into());
    }
    unique_ids(data.notes.iter().map(|v| &v.id))?;
    unique_ids(data.readings.iter().map(|v| &v.id))?;
    unique_ids(data.analyses.iter().map(|v| &v.id))?;
    unique_ids(data.requests.iter().map(|v| &v.id))?;
    for note in &data.notes {
        validate_note(note)?;
    }
    for record in &data.readings {
        if record.title.len() > 1024
            || record.summary.len() > 1024 * 1024
            || record.anchors.len() > 512
        {
            return Err("阅读记录内容超过上限".into());
        }
        for anchor in &record.anchors {
            validate_anchor(anchor)?;
        }
    }
    for record in &data.analyses {
        crate::ai::overview::validate_cache(record)?;
        crate::ai::scope::validate_record(record)?;
        if record.markdown.len() > 1024 * 1024 || record.anchors.len() > 128 {
            return Err("AI 解读内容超过上限".into());
        }
        for anchor in &record.anchors {
            validate_anchor(anchor)?;
        }
    }
    for request in &data.requests {
        crate::ai::overview::validate_request(request)?;
        crate::ai::scope::validate_request(request)?;
        if request.anchors.len() > 128 || request.question.len() > 256 * 1024 {
            return Err("AI 请求上下文超过上限".into());
        }
        for anchor in &request.anchors {
            validate_anchor(anchor)?;
        }
    }
    if !data.view.zoom.is_finite() || !data.view.pan_x.is_finite() || !data.view.pan_y.is_finite() {
        return Err("地图视图坐标无效".into());
    }
    // 手动位置属于视图状态，不改节点来源；拒绝异常值，避免载入后产生无界画布。
    if data.view.node_positions.len() > MAX_NODE_POSITIONS
        || data.view.node_positions.iter().any(|(id, position)| {
            id.is_empty()
                || id.len() > 256
                || !position.x.is_finite()
                || !position.y.is_finite()
                || position.x.abs() > MAX_NODE_COORDINATE
                || position.y.abs() > MAX_NODE_COORDINATE
        })
    {
        return Err("地图手动节点位置无效：标识、数量或坐标超出范围".into());
    }
    // 界面可以暂时响应式收窄，但持久化的偏好必须可用，不能使布局越界或消失。
    let panels = &data.view.panel_widths;
    if !panels.navigation.is_finite()
        || !panels.inspector.is_finite()
        || !(NAVIGATION_MIN_WIDTH..=NAVIGATION_MAX_WIDTH).contains(&panels.navigation)
        || !(INSPECTOR_MIN_WIDTH..=INSPECTOR_MAX_WIDTH).contains(&panels.inspector)
    {
        return Err(format!(
            "侧栏宽度无效：导航需为 {NAVIGATION_MIN_WIDTH}–{NAVIGATION_MAX_WIDTH}，详情需为 {INSPECTOR_MIN_WIDTH}–{INSPECTOR_MAX_WIDTH} 像素"
        ));
    }
    // 总量也有界，避免大量合法小记录组合后耗尽 WASM 内存或消息体。
    json(data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{NoteInput, save_note};
    use std::cell::RefCell;
    use std::collections::HashMap;
    #[derive(Default)]
    struct Memory {
        entries: RefCell<HashMap<String, String>>,
        fail_at: RefCell<Option<String>>,
    }
    impl Files for Memory {
        fn read(&self, path: &str) -> Result<Option<String>, String> {
            Ok(self.entries.borrow().get(path).cloned())
        }
        fn write(&self, path: &str, text: &str) -> Result<(), String> {
            if self.fail_at.borrow().as_deref() == Some(path) {
                return Err("模拟磁盘写入失败".into());
            }
            self.entries.borrow_mut().insert(path.into(), text.into());
            Ok(())
        }
    }
    fn with_note(store: &AtlasStore<'_>) -> WorkspaceData {
        let mut d = store.load().unwrap();
        let a = SourceAnchor {
            project_id: d.config.project_id.clone(),
            snapshot_id: "snap".into(),
            path: "src/lib.rs".into(),
            symbol: "lib::parse".into(),
            kind: "function".into(),
            content_hash: content_hash("fn parse() {}"),
            excerpt: "fn parse() {}".into(),
            analysis_config: "rust-default".into(),
            package: PackageIdentity {
                id: "lib".into(),
                name: "lib".into(),
                version: "1".into(),
                source: "path+file:///project".into(),
                workspace: true,
                ..Default::default()
            },
            ..Default::default()
        };
        save_note(
            &mut d,
            a,
            NoteInput {
                title: "阅读问题".into(),
                body: "保留证据".into(),
                ..Default::default()
            },
        )
        .unwrap();
        d
    }
    #[test]
    fn save_load_restores_notes_view_and_ignored_storage() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        d.view.query = "parse".into();
        store.save(&mut d, 0).unwrap();
        let restored = store.load().unwrap();
        assert_eq!(restored.revision, 1);
        assert_eq!(restored.notes[0].revisions[0].body, "保留证据");
        assert_eq!(restored.view.query, "parse");
        assert!(fs.entries.borrow()[".atlas/.gitignore"].contains("*"));
        assert!(fs.entries.borrow().keys().all(|p| p.starts_with(".atlas/")));
    }
    #[test]
    fn manual_layout_round_trip_and_reset_preserves_reading_data() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut data = with_note(&store);
        data.view.panel_widths = PanelWidths {
            navigation: 420.5,
            inspector: 680.25,
        };
        data.view.selected_node = Some("node-parse".into());
        data.view.filters = vec!["layout:compact-v2".into(), "kind:function".into()];
        data.view.path = vec!["node-parse".into()];
        data.view.node_positions.insert(
            "node-parse".into(),
            NodePosition {
                x: -120.5,
                y: 840.25,
            },
        );
        store.save(&mut data, 0).unwrap();
        let mut restored = store.load().unwrap();
        assert_eq!(restored.view.node_positions, data.view.node_positions);
        assert_eq!(restored.view.panel_widths, data.view.panel_widths);
        let original_notes = serde_json::to_value(&restored.notes).unwrap();
        // 格式化仅移除人工坐标，已经保存的笔记、选择和阅读路径不发生改变。
        restored.view.node_positions.clear();
        store.save(&mut restored, 1).unwrap();
        let formatted = store.load().unwrap();
        assert!(formatted.view.node_positions.is_empty());
        assert_eq!(formatted.view.panel_widths, data.view.panel_widths);
        assert_eq!(formatted.view.selected_node, data.view.selected_node);
        assert_eq!(formatted.view.filters, data.view.filters);
        assert_eq!(formatted.view.path, data.view.path);
        assert_eq!(
            serde_json::to_value(&formatted.notes).unwrap(),
            original_notes
        );
    }

    #[test]
    fn legacy_manifest_without_layout_preferences_loads_without_migration() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut data = with_note(&store);
        data.view.query = "parse".into();
        store.save(&mut data, 0).unwrap();
        let mut manifest: Manifest = serde_json::from_str(&fs.entries.borrow()[MANIFEST]).unwrap();
        let mut old_view: serde_json::Value =
            serde_json::from_str(&fs.entries.borrow()[&manifest.view.path]).unwrap();
        old_view.as_object_mut().unwrap().remove("nodePositions");
        old_view.as_object_mut().unwrap().remove("panelWidths");
        let old_text = json(&old_view).unwrap();
        let sha256 = content_hash(&old_text);
        let path = format!(".atlas/local/{sha256}.json");
        manifest.view = RecordRef {
            path: path.clone(),
            sha256,
        };
        fs.entries.borrow_mut().insert(path, old_text);
        fs.entries
            .borrow_mut()
            .insert(MANIFEST.into(), json(&manifest).unwrap());
        let restored = store.load().unwrap();
        assert!(restored.view.node_positions.is_empty());
        assert_eq!(restored.view.panel_widths, PanelWidths::default());
        assert_eq!(restored.view.query, "parse");
        assert_eq!(restored.notes[0].revisions[0].body, "保留证据");
        assert_eq!(restored.revision, 1);
    }

    #[test]
    fn invalid_manual_coordinates_cannot_change_committed_workspace() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut data = with_note(&store);
        store.save(&mut data, 0).unwrap();
        let committed = fs.entries.borrow()[MANIFEST].clone();
        for x in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            MAX_NODE_COORDINATE + 1.0,
        ] {
            let mut candidate = data.clone();
            candidate
                .view
                .node_positions
                .insert("node-parse".into(), NodePosition { x, y: 0.0 });
            assert!(
                store
                    .save(&mut candidate, 1)
                    .unwrap_err()
                    .contains("节点位置")
            );
            assert_eq!(fs.entries.borrow()[MANIFEST], committed);
        }
        for id in [String::new(), "n".repeat(257)] {
            let mut candidate = data.clone();
            candidate
                .view
                .node_positions
                .insert(id, NodePosition { x: 1.0, y: 2.0 });
            assert!(
                store
                    .save(&mut candidate, 1)
                    .unwrap_err()
                    .contains("节点位置")
            );
        }
        let mut candidate = data.clone();
        for index in 0..=MAX_NODE_POSITIONS {
            candidate
                .view
                .node_positions
                .insert(format!("node-{index}"), NodePosition::default());
        }
        assert!(
            store
                .save(&mut candidate, 1)
                .unwrap_err()
                .contains("节点位置")
        );
        assert_eq!(fs.entries.borrow()[MANIFEST], committed);
        assert_eq!(store.load().unwrap().notes[0].revisions[0].body, "保留证据");
    }

    #[test]
    fn panel_width_bounds_reject_invalid_preferences_before_manifest_commit() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut data = with_note(&store);
        // 有效边界可以往返；异常偏好不能改变此前提交的记录或版本。
        data.view.panel_widths = PanelWidths {
            navigation: NAVIGATION_MIN_WIDTH,
            inspector: INSPECTOR_MAX_WIDTH,
        };
        store.save(&mut data, 0).unwrap();
        assert_eq!(
            store.load().unwrap().view.panel_widths,
            data.view.panel_widths
        );
        let committed = fs.entries.borrow()[MANIFEST].clone();
        for (navigation, inspector) in [
            (f64::NAN, 380.0),
            (f64::INFINITY, 380.0),
            (NAVIGATION_MIN_WIDTH - 0.1, 380.0),
            (NAVIGATION_MAX_WIDTH + 0.1, 380.0),
            (260.0, f64::NAN),
            (260.0, f64::NEG_INFINITY),
            (260.0, INSPECTOR_MIN_WIDTH - 0.1),
            (260.0, INSPECTOR_MAX_WIDTH + 0.1),
        ] {
            let mut candidate = data.clone();
            candidate.view.panel_widths = PanelWidths {
                navigation,
                inspector,
            };
            assert!(
                store
                    .save(&mut candidate, 1)
                    .unwrap_err()
                    .contains("侧栏宽度")
            );
            assert_eq!(fs.entries.borrow()[MANIFEST], committed);
        }
        assert_eq!(store.load().unwrap().notes[0].revisions[0].body, "保留证据");
    }

    #[test]
    fn stale_save_cannot_overwrite_new_revision() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut a = with_note(&store);
        let mut b = a.clone();
        store.save(&mut a, 0).unwrap();
        b.notes.clear();
        assert!(store.save(&mut b, 0).unwrap_err().contains("冲突"));
        assert_eq!(store.load().unwrap().notes.len(), 1);
    }
    #[test]
    fn failed_manifest_commit_keeps_previous_history_and_revision() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        let old_manifest = fs.entries.borrow()[MANIFEST].clone();
        d.notes[0].title = "新标题".into();
        *fs.fail_at.borrow_mut() = Some(MANIFEST.into());
        assert!(store.save(&mut d, 1).is_err());
        assert_eq!(d.revision, 1);
        assert_eq!(fs.entries.borrow()[MANIFEST], old_manifest);
        assert_eq!(store.load().unwrap().notes[0].title, "阅读问题");
    }
    #[test]
    fn corrupted_or_newer_schema_manifest_is_never_reset() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        fs.entries
            .borrow_mut()
            .insert(MANIFEST.into(), "{broken".into());
        assert!(store.load().is_err());
        assert_eq!(fs.entries.borrow()[MANIFEST], "{broken");
        fs.entries.borrow_mut().clear();
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        let mut v: serde_json::Value =
            serde_json::from_str(&fs.entries.borrow()[MANIFEST]).unwrap();
        v["schemaVersion"] = 999.into();
        fs.entries
            .borrow_mut()
            .insert(MANIFEST.into(), v.to_string());
        assert!(store.load().unwrap_err().contains("999"));
    }
    #[test]
    fn record_paths_and_hashes_are_validated_before_reading() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        let mut v: serde_json::Value =
            serde_json::from_str(&fs.entries.borrow()[MANIFEST]).unwrap();
        v["notes"][0]["path"] = "../secrets".into();
        fs.entries
            .borrow_mut()
            .insert(MANIFEST.into(), v.to_string());
        assert!(store.load().unwrap_err().contains("路径"));
    }
    #[test]
    fn import_conflicts_preserve_both_and_repeat_is_idempotent() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let original = with_note(&store);
        let bundle = AtlasStore::export(&original).unwrap();
        let mut local = original.clone();
        local.notes[0].title = "本地的新标题".into();
        let report = AtlasStore::import(&mut local, &bundle).unwrap();
        assert_eq!((report.imported, report.conflicts), (1, 1));
        assert_eq!(local.notes.len(), 2);
        assert_eq!(local.notes[0].title, "本地的新标题");
        let again = AtlasStore::import(&mut local, &bundle).unwrap();
        assert_eq!((again.imported, again.skipped), (0, 1));
        assert_eq!(
            local.notes[1].bindings[0].anchor,
            original.notes[0].bindings[0].anchor
        );
    }
    #[test]
    fn invalid_import_is_all_or_nothing() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        let before = json(&d).unwrap();
        let mut v: serde_json::Value =
            serde_json::from_str(&AtlasStore::export(&d).unwrap()).unwrap();
        v["notes"][0]["bindings"][0]["revisionId"] = "missing".into();
        assert!(AtlasStore::import(&mut d, &v.to_string()).is_err());
        assert_eq!(json(&d).unwrap(), before);
    }
    #[test]
    fn cache_rebuild_does_not_touch_user_records() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        let manifest = fs.entries.borrow()[MANIFEST].clone();
        let graph = Graph {
            schema_version: SCHEMA_VERSION,
            snapshot_id: "new".into(),
            project: ProjectInfo {
                id: d.config.project_id.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        store.cache_graph(&graph).unwrap();
        assert_eq!(fs.entries.borrow()[MANIFEST], manifest);
        assert_eq!(
            store.load_cached_graph().unwrap().unwrap().snapshot_id,
            "new"
        );
        assert_eq!(store.load().unwrap().notes.len(), 1);
    }
    #[test]
    fn manual_config_changes_are_loaded_and_not_overwritten_by_stale_ui() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        let mut changed = d.config.clone();
        changed.analysis.max_files = 500;
        fs.entries
            .borrow_mut()
            .insert(CONFIG.into(), toml::to_string(&changed).unwrap());
        d.config.ai.model = "a-ui-change".into();
        assert!(store.save(&mut d, 1).unwrap_err().contains("外部修改"));
        let mut loaded = store.load().unwrap();
        assert_eq!(loaded.config.analysis.max_files, 500);
        store.save(&mut loaded, 1).unwrap();
        assert_eq!(loaded.revision, 2);
    }
    #[test]
    fn missing_manifest_never_turns_saved_workspace_into_an_empty_one() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        fs.entries.borrow_mut().remove(MANIFEST);
        assert!(store.load().unwrap_err().contains("清单缺失"));
        fs.entries.borrow_mut().remove(CONFIG);
        assert!(store.load().unwrap_err().contains("清单缺失"));
        assert!(fs.entries.borrow().contains_key(".atlas/recovery.json"));
    }

    #[test]
    fn load_checks_shared_budget_before_parsing_later_records() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        store.save(&mut d, 0).unwrap();
        let mut manifest: Manifest = serde_json::from_str(&fs.entries.borrow()[MANIFEST]).unwrap();
        // 每条记录自身合法且不足8MiB，但重复引用的总量仍必须在解析完前被拒绝。
        let text = json(&d.notes[0]).unwrap();
        let record = store.write_record("notes", &d.notes[0]).unwrap();
        let amount = MAX_BYTES / text.len() + 2;
        manifest.notes = vec![record; amount];
        fs.entries
            .borrow_mut()
            .insert(MANIFEST.into(), json(&manifest).unwrap());
        assert!(store.load().unwrap_err().contains("累计"));
    }

    #[test]
    fn stale_initial_session_cannot_recreate_a_lost_manifest() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut saved = with_note(&store);
        let mut stale = saved.clone();
        store.save(&mut saved, 0).unwrap();
        saved.notes[0].title = "后续修订".into();
        store.save(&mut saved, 1).unwrap();
        fs.entries.borrow_mut().remove(MANIFEST);
        assert!(store.save(&mut stale, 0).unwrap_err().contains("清单缺失"));
        assert!(!fs.entries.borrow().contains_key(MANIFEST));
    }

    #[test]
    fn identical_first_save_can_retry_after_manifest_write_failure() {
        let fs = Memory::default();
        let store = AtlasStore::new(&fs, "/project");
        let mut d = with_note(&store);
        *fs.fail_at.borrow_mut() = Some(MANIFEST.into());
        assert!(store.save(&mut d, 0).is_err());
        assert_eq!(d.revision, 0);
        *fs.fail_at.borrow_mut() = None;
        store.save(&mut d, 0).unwrap();
        assert_eq!(store.load().unwrap().notes.len(), 1);
    }
}
