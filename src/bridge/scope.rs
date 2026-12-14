//! 显式目录任务的严格输入计划；候选批次通过聚合验收后才提交游标和输入账本。
//! 普通目录展开不调用这里，清单与上下文都不能越界成全仓源码扫描。
use super::*;

pub(super) const SCOPE_BATCH_FILES: usize = batch_schedule::MAX_TARGETS;
const MAX_SOURCE_INPUTS: usize = batch_schedule::MAX_TARGETS;
const MAX_MANIFEST_INPUTS: usize = 8;
const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
struct InputIdentity {
    hash: String,
    unsaved: bool,
    bytes: usize,
    #[serde(skip)]
    disk_size: u64,
    #[serde(skip)]
    modified: Option<u64>,
}

#[derive(Clone, Debug)]
pub(super) struct ScopeRun {
    pub scope: AnalysisSelection,
    pub cursor: usize,
    pub total: usize,
    pub listing_hash: String,
    pub listing_truncated: bool,
    root: String,
    project_id: String,
    config: AnalysisConfig,
    targets: Vec<String>,
    known_paths: BTreeSet<String>,
    ledger: BTreeMap<String, InputIdentity>,
    invalidated: bool,
}

pub(super) struct ScopeBatch {
    pub input: ProjectInput,
    pub targets: Vec<String>,
    /// 已提交前缀，加上本批确实尝试读取的目标数；上下文不充当目录目标。
    pub attempted: usize,
    pub total: usize,
    pub next_cursor: usize,
    pub listing_hash: String,
    pub warnings: Vec<String>,
    pub budget_exceeded: Vec<BudgetExceeded>,
    #[cfg(test)]
    pub aggregate_snapshot_id: String,
    base_cursor: usize,
    base_snapshot_id: String,
    next_ledger: BTreeMap<String, InputIdentity>,
}

fn input_usage(ledger: &BTreeMap<String, InputIdentity>) -> Value {
    json!({
        "maxFiles": ledger.len(),
        "maxFileBytes": ledger.values().map(|entry| entry.bytes).max().unwrap_or(0),
        "maxTotalBytes": ledger.values().map(|entry| entry.bytes).sum::<usize>(),
    })
}

fn budget(code: &str, limit: usize, observed: usize) -> BudgetExceeded {
    BudgetExceeded {
        code: code.into(),
        limit,
        observed,
        unit: if code == "maxFiles" { "files" } else { "bytes" }.into(),
    }
}

pub(super) struct InputPlan {
    pub targets: Vec<String>,
    pub paths: Vec<String>,
    pub limitations: Vec<String>,
    pub required_manifests: BTreeSet<String>,
    pub context_requirements: BTreeMap<String, Vec<String>>,
}

// Directory, full scans and ordinary on-demand reads share the same bounded input contract.
// Select a target prefix using metadata first, then expand neighbours exactly once.
pub(super) fn planned_inputs(
    project: &Project,
    config: &AnalysisConfig,
    candidates: &[String],
    known_paths: &BTreeSet<String>,
) -> Result<InputPlan> {
    let mut targets = Vec::new();
    let mut manifests = BTreeSet::new();
    let mut sizes = BTreeMap::new();
    let byte_limit = config.max_total_bytes.min(MAX_BATCH_BYTES) as u64;
    for candidate in candidates.iter().take(SCOPE_BATCH_FILES) {
        let required = demand::required_manifests(project, config, candidate)?;
        let mut next_manifests = manifests.clone();
        next_manifests.extend(required);
        let mut paths: BTreeSet<_> = targets.iter().cloned().collect();
        paths.insert(candidate.clone());
        paths.extend(next_manifests.iter().cloned());
        let mut predicted = 0u64;
        for path in paths {
            let size = if let Some(size) = sizes.get(&path) {
                *size
            } else {
                let size = project.stat(&path)?.size;
                sizes.insert(path, size);
                size
            };
            predicted = predicted.saturating_add(size);
        }
        if !targets.is_empty()
            && (targets.len() + 1 > MAX_SOURCE_INPUTS
                || next_manifests.len() > MAX_MANIFEST_INPUTS
                || predicted > byte_limit)
        {
            break;
        }
        if next_manifests.len() > MAX_MANIFEST_INPUTS {
            return Err(BridgeError::new(
                "WORKING_SET_LIMIT",
                format!(
                    "目标 {candidate:?} 的必要包/配置清单超过单批边界（limit={MAX_MANIFEST_INPUTS}，observed={}）；未省略身份配置或猜测包归属，已提交结果保留",
                    next_manifests.len()
                ),
            ));
        }
        targets.push(candidate.clone());
        manifests = next_manifests;
        // A single target/required input may itself exceed a saved or physical byte budget.
        // Keep it for the actual reader to report accurate evidence, without parsing neighbours.
        if predicted > byte_limit {
            break;
        }
    }
    if targets.is_empty() {
        return Ok(InputPlan {
            targets,
            paths: Vec::new(),
            limitations: Vec::new(),
            required_manifests: BTreeSet::new(),
            context_requirements: BTreeMap::new(),
        });
    }
    let required: Vec<_> = manifests.into_iter().collect();
    let contexts = demand::context_paths(project, config, &targets, known_paths, &required)?;
    let mut paths = targets.clone();
    paths.extend(required.iter().cloned());
    paths.extend(contexts.manifests);
    paths.extend(contexts.sources);
    let mut seen = BTreeSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    Ok(InputPlan {
        targets,
        paths,
        limitations: contexts.limitations,
        required_manifests: required.into_iter().collect(),
        context_requirements: contexts.requirements,
    })
}

fn list_targets(
    project: &Project,
    root: &str,
    config: &AnalysisConfig,
    scope: &AnalysisSelection,
) -> Result<(Vec<String>, bool, String)> {
    let prefix = if scope.path.is_empty() {
        String::new()
    } else {
        format!("{}/", scope.path)
    };
    let mut raw = Vec::new();
    let mut clipped = false;
    for glob in language::SOURCE_GLOBS {
        let suffix = if scope.kind == "layer" {
            glob.strip_prefix("**/").unwrap_or(glob)
        } else {
            glob
        };
        let found = project.find_files(
            &format!("{prefix}{suffix}"),
            config.max_files.saturating_add(1) as u32,
        )?;
        clipped |= discovery_query_saturated(found.len(), config.max_files);
        raw.extend(found);
    }
    let mut paths: BTreeSet<_> = raw
        .into_iter()
        .filter_map(|path| relative_path(root, &path))
        .filter(|path| is_source_path(path) && scope.contains_path(path) && !excluded(path, config))
        .collect();
    if scope.kind == "layer" && !scope.path.is_empty() {
        let sibling = format!("{}.rs", scope.path);
        if !excluded(&sibling, config) && project.exists(&sibling)? {
            paths.insert(sibling);
        }
    }
    // 尚未写盘的项目编辑器文件也属于真实输入，但其它目录的编辑器不能扩大范围。
    for editor in host::open_editors().unwrap_or_default() {
        if let Some(path) = relative_path(root, &editor.path)
            && is_source_path(&path)
            && scope.contains_path(&path)
            && !excluded(&path, config)
        {
            paths.insert(path);
        }
    }
    clipped |= paths.len() > config.max_files;
    let mut ordered = analysis::schedule::ordered_paths(paths, |path| {
        u8::from(!analysis::schedule::is_entry(path))
    });
    // 额外一项仅用于发现触限；任务总数始终落在合法配置范围内。
    ordered.truncate(config.max_files);
    let signature = stable_id(
        "scope-listing",
        &format!("{clipped}\0{}", ordered.join("\0")),
    );
    Ok((ordered, clipped, signature))
}

fn parent_path_for_manifest(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

impl ScopeRun {
    pub(super) fn new(
        project: &Project,
        root: &str,
        config: &AtlasConfig,
        selection: &AnalysisSelection,
        mut known_paths: BTreeSet<String>,
    ) -> Result<Self> {
        validate_analysis_config(&config.analysis)?;
        let root = normalize_root(root);
        if normalize_root(&project.root()?) != root {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "目录任务属于另一个项目",
            ));
        }
        if !matches!(selection.kind.as_str(), "directory" | "package" | "layer") {
            return Err(BridgeError::new(
                "INVALID_SCOPE",
                "后台目录分析必须选择真实目录",
            ));
        }
        let path = if selection.path.is_empty() {
            String::new()
        } else {
            relative_path(&root, &selection.path)
                .ok_or_else(|| BridgeError::new("INVALID_SCOPE", "目录分析范围不在当前项目中"))?
        };
        if excluded(&path, &config.analysis) {
            return Err(BridgeError::new("INVALID_SCOPE", "目录分析范围已被排除"));
        }
        if !path.is_empty() && project.stat(&path)?.kind != FileKind::Directory {
            return Err(BridgeError::new(
                "INVALID_SCOPE",
                "所选路径不是真实目录；不会跟随符号链接",
            ));
        }
        let scope = AnalysisSelection {
            path,
            ..selection.clone()
        };
        let listing_config = if scope.kind == "layer" {
            demand::cumulative_config(&config.analysis)
        } else {
            config.analysis.clone()
        };
        let (targets, listing_truncated, listing_hash) =
            list_targets(project, &root, &listing_config, &scope)?;
        if targets.is_empty() {
            return Err(BridgeError::new(
                "SOURCE_UNAVAILABLE",
                "所选目录没有可读取的源码文件",
            ));
        }
        known_paths.extend(targets.iter().cloned());
        Ok(Self {
            scope: scope.clone(),
            cursor: 0,
            total: targets.len(),
            listing_hash,
            listing_truncated,
            root,
            project_id: config.project_id.clone(),
            // 与单文件按需结果使用相同的物理预算和图契约，便于跨层复用。
            config: if scope.kind == "layer" {
                demand::cumulative_config(&config.analysis)
            } else {
                config.analysis.clone()
            },
            targets,
            known_paths,
            ledger: BTreeMap::new(),
            invalidated: false,
        })
    }

    pub(super) fn input_usage(&self) -> Value {
        input_usage(&self.ledger)
    }

    fn snapshot_with(&self, cursor: usize, ledger: &BTreeMap<String, InputIdentity>) -> String {
        stable_id(
            "scope-snapshot",
            &json!({
                "version":"multilanguage-direct-inputs-v3",
                "projectId":self.project_id,"root":self.root,"scope":self.scope,
                "config":self.config,"listing":self.listing_hash,"cursor":cursor,"inputs":ledger,
            })
            .to_string(),
        )
    }

    pub(super) fn snapshot_id(&self) -> String {
        self.snapshot_with(self.cursor, &self.ledger)
    }

    /// 宿主路径/编辑事件用于捕获旧批次的同大小改动；不反复读入全部历史源码。
    pub(super) fn invalidate_path(&mut self, path: &str) -> bool {
        let Some(path) = relative_path(&self.root, path) else {
            return false;
        };
        let mut affected = self.scope.contains_path(&path) || self.ledger.contains_key(&path);
        let mut directory = self.scope.path.as_str();
        while !affected {
            affected = (language::is_named_manifest(&path)
                && parent_path_for_manifest(&path) == directory)
                || language::CONTEXT_NAMES.iter().copied().any(|name| {
                    path == if directory.is_empty() {
                        name.into()
                    } else {
                        format!("{directory}/{name}")
                    }
                })
                || (!directory.is_empty() && path == format!("{directory}.rs"));
            if affected || directory.is_empty() {
                break;
            }
            directory = directory.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
        self.invalidated |= affected;
        affected
    }

    fn validate_current(&self, project: &Project) -> Result<()> {
        if self.invalidated {
            return Err(BridgeError::new(
                "SCOPE_SOURCE_CHANGED",
                "目录或已读取上下文已变化；已提交结果保留，请重新分析该目录",
            ));
        }
        if normalize_root(&project.root()?) != self.root {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "目录任务的项目目录已变化",
            ));
        }
        let (_, truncated, signature) =
            list_targets(project, &self.root, &self.config, &self.scope)?;
        if signature != self.listing_hash || truncated != self.listing_truncated {
            return Err(BridgeError::new(
                "SCOPE_LISTING_CHANGED",
                "目录清单已变化；已提交结果保留，请重新分析该目录",
            ));
        }
        // 元数据只作提前拒绝；同大小/同秒内容变化仍由路径事件和重复输入全文哈希约束。
        for (path, old) in &self.ledger {
            let stat = project.stat(path).map_err(|_| {
                BridgeError::new("SCOPE_SOURCE_CHANGED", "已读取文件已移除或不可访问")
            })?;
            if stat.kind != FileKind::File
                || stat.size != old.disk_size
                || (old.modified.is_some()
                    && stat.modified.is_some()
                    && old.modified != stat.modified)
            {
                return Err(BridgeError::new(
                    "SCOPE_SOURCE_CHANGED",
                    "已读取文件已变化；旧目录任务未继续合并",
                ));
            }
        }
        Ok(())
    }

    fn planned_paths(&self, project: &Project, max_targets: usize) -> Result<InputPlan> {
        let count = max_targets
            .clamp(1, SCOPE_BATCH_FILES)
            .min(self.total.saturating_sub(self.cursor));
        planned_inputs(
            project,
            &self.config,
            &self.targets[self.cursor..self.cursor + count],
            &self.known_paths,
        )
    }

    #[cfg(test)]
    pub(super) fn next_batch(&self, project: &Project, task: &host::Task) -> Result<ScopeBatch> {
        self.next_batch_bounded(project, task, batch_schedule::INITIAL_TARGETS)
    }

    pub(super) fn next_batch_bounded(
        &self,
        project: &Project,
        task: &host::Task,
        max_targets: usize,
    ) -> Result<ScopeBatch> {
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        self.validate_current(project)?;
        if self.cursor >= self.total {
            return Err(BridgeError::new("SCOPE_COMPLETE", "所选目录清单已处理完成"));
        }
        let InputPlan {
            targets: planned_targets,
            paths,
            limitations,
            required_manifests,
            context_requirements,
        } = self.planned_paths(project, max_targets)?;
        let target_set: BTreeSet<_> = planned_targets.iter().map(String::as_str).collect();
        let open_paths: BTreeSet<_> = host::open_editors()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|editor| relative_path(&self.root, &editor.path))
            .collect();
        let mut ledger = self.ledger.clone();
        let mut files = Vec::new();
        let mut targets = Vec::new();
        let mut attempted = self.cursor;
        let mut batch_bytes = 0usize;
        let mut total_bytes = ledger.values().map(|entry| entry.bytes).sum::<usize>();
        let mut evidence = Vec::new();
        let mut warnings = limitations;
        if self.listing_truncated {
            warnings.push(
                "目录发现达到上限；total 是当前已发现目标的下界，不能视为全目录总数。".into(),
            );
        }
        for (index, path) in paths.iter().enumerate() {
            if task.is_cancelled() {
                return Err(Error::Cancelled.into());
            }
            if target_set.contains(path.as_str()) {
                attempted += 1;
            }
            let optional =
                !target_set.contains(path.as_str()) && !required_manifests.contains(path);
            if optional && !demand::context_is_available(path, &context_requirements, &files) {
                warnings.push(demand::context_warning(
                    &planned_targets,
                    "configuration-unavailable",
                    path,
                    0,
                    1,
                ));
                continue;
            }
            task.report(index as u32, Some(paths.len() as u32), Some(path));
            let stat = match project.stat(path) {
                Ok(stat) => stat,
                Err(_) if optional => {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "source-unavailable",
                        path,
                        0,
                        1,
                    ));
                    continue;
                }
                Err(error) if required_manifests.contains(path) => {
                    return Err(demand::required_context_error(path, error));
                }
                Err(error) => return Err(error.into()),
            };
            if stat.kind != FileKind::File {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "source-not-file",
                        path,
                        0,
                        1,
                    ));
                    continue;
                }
                return Err(BridgeError::new(
                    "SOURCE_UNAVAILABLE",
                    format!(
                        "目录目标或其必要包/配置 {path:?} 不是普通文件；未回退到其它身份或配置"
                    ),
                ));
            }
            if stat.size > self.config.max_file_bytes as u64 {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "source-bytes",
                        path,
                        self.config.max_file_bytes as u64,
                        stat.size,
                    ));
                    continue;
                }
                evidence.push(budget(
                    "maxFileBytes",
                    self.config.max_file_bytes,
                    stat.size as usize,
                ));
                break;
            }
            if !ledger.contains_key(path) && ledger.len() >= self.config.max_files {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "admitted-input-files",
                        path,
                        self.config.max_files as u64,
                        ledger.len() as u64 + 1,
                    ));
                    continue;
                }
                evidence.push(budget("maxFiles", self.config.max_files, ledger.len() + 1));
                break;
            }
            if batch_bytes.saturating_add(stat.size as usize) > MAX_BATCH_BYTES {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "input-bytes",
                        path,
                        MAX_BATCH_BYTES as u64,
                        (batch_bytes as u64).saturating_add(stat.size),
                    ));
                    continue;
                }
                evidence.push(budget(
                    "batchMaxTotalBytes",
                    MAX_BATCH_BYTES,
                    batch_bytes.saturating_add(stat.size as usize),
                ));
                break;
            }
            let text = match project.read_file(path) {
                Ok(text) => text,
                Err(_) if optional => {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "source-unavailable",
                        path,
                        0,
                        1,
                    ));
                    continue;
                }
                Err(error) if required_manifests.contains(path) => {
                    return Err(demand::required_context_error(path, error));
                }
                Err(error) => return Err(error.into()),
            };
            let hash = content_hash(&text);
            let unsaved = open_paths.contains(path)
                && project.read_bytes(path).map_or(true, |bytes| {
                    String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}') != text
                });
            if let Some(previous) = self.ledger.get(path)
                && (previous.hash != hash
                    || previous.unsaved != unsaved
                    || previous.bytes != text.len())
            {
                return Err(BridgeError::new(
                    "SCOPE_SOURCE_CHANGED",
                    "重复读取的源码或包/配置上下文已变化；旧目录任务未继续合并",
                ));
            }
            if text.len() > self.config.max_file_bytes {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "source-bytes",
                        path,
                        self.config.max_file_bytes as u64,
                        text.len() as u64,
                    ));
                    continue;
                }
                evidence.push(budget(
                    "maxFileBytes",
                    self.config.max_file_bytes,
                    text.len(),
                ));
                break;
            }
            if batch_bytes.saturating_add(text.len()) > MAX_BATCH_BYTES {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "input-bytes",
                        path,
                        MAX_BATCH_BYTES as u64,
                        batch_bytes.saturating_add(text.len()) as u64,
                    ));
                    continue;
                }
                evidence.push(budget(
                    "batchMaxTotalBytes",
                    MAX_BATCH_BYTES,
                    batch_bytes.saturating_add(text.len()),
                ));
                break;
            }
            let added = if ledger.contains_key(path) {
                0
            } else {
                text.len()
            };
            if total_bytes.saturating_add(added) > self.config.max_total_bytes {
                if optional {
                    warnings.push(demand::context_warning(
                        &planned_targets,
                        "admitted-input-bytes",
                        path,
                        self.config.max_total_bytes as u64,
                        total_bytes.saturating_add(added) as u64,
                    ));
                    continue;
                }
                evidence.push(budget(
                    "maxTotalBytes",
                    self.config.max_total_bytes,
                    total_bytes.saturating_add(added),
                ));
                break;
            }
            batch_bytes += text.len();
            total_bytes += added;
            ledger.insert(
                path.clone(),
                InputIdentity {
                    hash,
                    unsaved,
                    bytes: text.len(),
                    disk_size: stat.size,
                    modified: stat.modified,
                },
            );
            if target_set.contains(path.as_str()) {
                targets.push(path.clone());
            }
            files.push(InputFile {
                path: path.clone(),
                text,
                unsaved,
            });
        }
        let next_cursor = self.cursor + targets.len();
        let discovered = self
            .known_paths
            .iter()
            .chain(ledger.keys())
            .collect::<BTreeSet<_>>()
            .len();
        #[cfg(test)]
        let snapshot = self.snapshot_with(next_cursor, &ledger);
        let mut coverage = Coverage {
            files_discovered: discovered,
            truncated: true,
            limitations: vec![format!(
                "directory-input-scope: 只读取所选目录 {:?} 的本批目标及必要包清单、配置与祖先上下文；未提供源码仍为未知",
                self.scope.path
            )],
            ..Default::default()
        };
        coverage.limitations.extend(warnings.iter().cloned());
        Ok(ScopeBatch {
            input: ProjectInput {
                root: self.root.clone(),
                project_id: self.project_id.clone(),
                files,
                cargo_metadata: None,
                git_commit: None,
                config: demand::effective_config(&self.config),
                initial_coverage: coverage,
            },
            targets,
            attempted,
            total: self.total,
            next_cursor,
            listing_hash: self.listing_hash.clone(),
            warnings,
            budget_exceeded: evidence,
            #[cfg(test)]
            aggregate_snapshot_id: snapshot,
            base_cursor: self.cursor,
            base_snapshot_id: self.snapshot_id(),
            next_ledger: ledger,
        })
    }

    pub(super) fn commit(&mut self, batch: &ScopeBatch) -> Result<()> {
        if self.invalidated
            || batch.base_cursor != self.cursor
            || batch.base_snapshot_id != self.snapshot_id()
            || batch.listing_hash != self.listing_hash
            || !batch.budget_exceeded.is_empty()
            || batch.targets.is_empty()
            || batch.next_cursor != self.cursor + batch.targets.len()
        {
            return Err(BridgeError::new(
                "STALE_SCOPE_BATCH",
                "候选批次失效或触及预算，未推进已提交目录结果",
            ));
        }
        self.cursor = batch.next_cursor;
        self.ledger = batch.next_ledger.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    const ROOT: &str = "/scope-project";
    fn setup(count: usize, bytes: usize) -> (MockHost, AtlasConfig, BTreeSet<String>) {
        let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
        host.set_project_root(Some(ROOT));
        host.add_dir("src/chosen");
        host.add_file(
            "Cargo.toml",
            "[package]\nname=\"scope-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        );
        host.add_file(
            "Cargo.lock",
            "version=3\n[[package]]\nname=\"scope-demo\"\nversion=\"0.1.0\"\n",
        );
        host.add_file("src/lib.rs", "pub mod chosen; pub mod untouched;\n");
        host.add_file("src/chosen/mod.rs", "// Real module entry\n");
        for index in 0..count {
            host.add_file(
                &format!("src/chosen/file_{index:02}.rs"),
                &format!("// {}\npub fn item_{index}() {{}}\n", "x".repeat(bytes)),
            );
        }
        host.add_file("src/chosen_peer/never.rs", "unrelated sibling source");
        host.add_file("src/untouched/mod.rs", "unrelated module source");
        host.add_file("other/Cargo.toml", "unrelated manifest");
        host.add_file("other/src/lib.rs", "unrelated package source");
        let project = host.invocation().project().unwrap();
        let mut known: BTreeSet<_> = project
            .find_files("**/*.rs", 1000)
            .unwrap()
            .into_iter()
            .collect();
        known.extend(["Cargo.toml".into(), "other/Cargo.toml".into()]);
        let config = AtlasConfig {
            project_id: "scope-project-id".into(),
            ..Default::default()
        };
        (host, config, known)
    }
    fn selection() -> AnalysisSelection {
        AnalysisSelection {
            kind: "directory".into(),
            path: "src/chosen".into(),
            label: "chosen".into(),
        }
    }
    fn run(host: &MockHost, config: &AtlasConfig, known: BTreeSet<String>) -> ScopeRun {
        ScopeRun::new(
            &host.invocation().project().unwrap(),
            ROOT,
            config,
            &selection(),
            known,
        )
        .unwrap()
    }

    #[test]
    fn unavailable_nearest_configuration_cannot_fall_back_to_an_ancestor() {
        let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
        host.set_project_root(Some(ROOT));
        host.add_dir("web");
        host.add_file(
            "web/main.ts",
            "import { value } from '@own/value'; export const selected = value;\n",
        );
        host.add_file(
            "tsconfig.json",
            "{\"compilerOptions\":{\"paths\":{\"@own/*\":[\"wrong/*\"]}}}",
        );
        // SDK mock byte-only files are invisible to exists/stat. A same-name directory
        // faithfully represents a visible configuration path that cannot be read as a file.
        host.add_dir("web/tsconfig.json");
        let project = host.invocation().project().unwrap();
        assert!(project.exists("web/tsconfig.json").unwrap());
        assert_eq!(
            project.stat("web/tsconfig.json").unwrap().kind,
            FileKind::Directory
        );
        assert!(project.read_file("web/tsconfig.json").is_err());
        let config = AtlasConfig {
            project_id: "unreadable-config".into(),
            ..Default::default()
        };
        let run = ScopeRun::new(
            &project,
            ROOT,
            &config,
            &AnalysisSelection {
                kind: "directory".into(),
                path: "web".into(),
                label: "web".into(),
            },
            BTreeSet::from(["web/main.ts".into()]),
        )
        .unwrap();
        let task = host::begin_task("scope configuration fixture", true);
        let error = run
            .next_batch(&project, &task)
            .err()
            .expect("nearest configuration must be readable");
        assert!(error.message.contains("web/tsconfig.json"));
        assert!(error.message.contains("必要包/配置"));
        assert_eq!(run.cursor, 0);
        assert_eq!(run.input_usage()["maxFiles"], 0);
    }

    #[test]
    fn input_plan_retains_nested_ancestor_manifests_without_substituting_root() {
        let (host, config, mut known) = setup(0, 0);
        host.add_file(
            "workspace/Cargo.toml",
            "[workspace]\nmembers=[\"crates/member\"]\n[workspace.package]\nversion=\"1.2.3\"\n",
        );
        host.add_file(
            "workspace/crates/member/Cargo.toml",
            "[package]\nname=\"member\"\nversion.workspace=true\n",
        );
        let target = "workspace/crates/member/src/lib.rs".to_string();
        host.add_file(&target, "pub fn member() {}\n");
        known.insert(target.clone());
        let plan = planned_inputs(
            &host.invocation().project().unwrap(),
            &config.analysis,
            std::slice::from_ref(&target),
            &known,
        )
        .unwrap();
        assert_eq!(plan.targets, vec![target]);
        for required in [
            "Cargo.toml",
            "workspace/Cargo.toml",
            "workspace/crates/member/Cargo.toml",
        ] {
            assert!(plan.paths.iter().any(|path| path == required), "{required}");
        }
    }

    #[test]
    fn a_single_target_does_not_guess_identity_when_required_manifests_exceed_the_window() {
        let (host, config, _) = setup(0, 0);
        let mut directory = String::new();
        for index in 0..8 {
            if !directory.is_empty() {
                directory.push('/');
            }
            directory.push_str(&format!("level_{index}"));
            host.add_file(
                &format!("{directory}/Cargo.toml"),
                &format!("[package]\nname=\"level-{index}\"\nversion=\"0.1.0\"\n"),
            );
        }
        let target = format!("{directory}/src/lib.rs");
        host.add_file(&target, "pub fn selected() {}\n");
        let error = planned_inputs(
            &host.invocation().project().unwrap(),
            &config.analysis,
            std::slice::from_ref(&target),
            &BTreeSet::from([target.clone()]),
        )
        .err()
        .expect("identity context must not be silently omitted");
        assert_eq!(error.code, "WORKING_SET_LIMIT");
        assert!(error.message.contains(&target));
        assert!(error.message.contains("limit=8"));
        assert!(error.message.contains("observed=9"));
    }

    #[test]
    fn scope_batches_only_read_the_target_tree_and_commit_unique_input_costs() {
        let batch_size = batch_schedule::INITIAL_TARGETS;
        let (host, config, known) = setup(40, 0);
        let project = host.invocation().project().unwrap();
        let mut run = run(&host, &config, known);
        assert_eq!(run.total, 41);
        let task = host::begin_task("scope fixture", true);
        let first = run.next_batch(&project, &task).unwrap();
        assert_eq!(
            run.cursor, 0,
            "collecting a candidate must not commit progress"
        );
        assert_eq!(run.input_usage()["maxFiles"], 0);
        assert_eq!(first.targets.len(), batch_size);
        assert_eq!(first.attempted, batch_size);
        assert!(
            first
                .targets
                .iter()
                .all(|path| path.starts_with("src/chosen/"))
        );
        assert!(
            first
                .input
                .files
                .iter()
                .all(|file| file.path.starts_with("src/chosen/")
                    || matches!(
                        file.path.as_str(),
                        "src/lib.rs" | "Cargo.toml" | "Cargo.lock"
                    ))
        );
        assert_eq!(
            serde_json::to_value(&first.input.config).unwrap(),
            serde_json::to_value(demand::effective_config(&config.analysis)).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&run.config).unwrap(),
            serde_json::to_value(&config.analysis).unwrap(),
            "the cumulative ledger retains the saved archive limits"
        );
        let mut unique: BTreeMap<_, _> = first
            .input
            .files
            .iter()
            .map(|file| (file.path.clone(), file.text.len()))
            .collect();
        run.commit(&first).unwrap();
        assert_eq!(run.cursor, batch_size);
        assert!(
            run.commit(&first).is_err(),
            "a delayed duplicate commit is stale"
        );
        let second = run.next_batch(&project, &task).unwrap();
        unique.extend(
            second
                .input
                .files
                .iter()
                .map(|file| (file.path.clone(), file.text.len())),
        );
        assert_eq!(second.attempted, batch_size * 2);
        assert!(
            first
                .targets
                .iter()
                .all(|path| !second.targets.contains(path))
        );
        assert_eq!(run.cursor, batch_size);
        run.commit(&second).unwrap();
        assert_eq!(run.input_usage()["maxFiles"], unique.len());
        assert_eq!(
            run.input_usage()["maxTotalBytes"],
            unique.values().sum::<usize>()
        );
        assert_ne!(first.aggregate_snapshot_id, second.aggregate_snapshot_id);
        assert_eq!(run.snapshot_id(), second.aggregate_snapshot_id);
        assert!(second.input.initial_coverage.files_discovered > run.total);
        assert!(host.requests().is_empty());
    }

    #[test]
    fn ledger_file_budget_rejects_the_whole_candidate_without_advancing_prefix() {
        let (host, mut config, known) = setup(40, 0);
        // Two target batches fit by count, but their unique ancestor inputs also
        // consume the cumulative ledger; the second candidate must be rejected.
        config.analysis.max_files = batch_schedule::INITIAL_TARGETS * 2;
        let project = host.invocation().project().unwrap();
        let mut run = run(&host, &config, known);
        let task = host::begin_task("scope fixture", true);
        let first = run.next_batch(&project, &task).unwrap();
        assert!(first.budget_exceeded.is_empty());
        run.commit(&first).unwrap();
        let usage = run.input_usage();
        let cursor = run.cursor;
        let blocked = run.next_batch(&project, &task).unwrap();
        let exceeded = blocked
            .budget_exceeded
            .first()
            .expect("second candidate exceeds the cumulative file budget");
        assert_eq!(exceeded.code, "maxFiles");
        assert_eq!(exceeded.limit, config.analysis.max_files);
        assert_eq!(exceeded.observed, config.analysis.max_files + 1);
        assert!(blocked.attempted > cursor);
        assert!(run.commit(&blocked).is_err());
        assert_eq!(run.cursor, cursor);
        assert_eq!(run.input_usage(), usage);
    }

    #[test]
    fn total_source_budget_is_cumulative_across_batches_and_context_is_deduplicated() {
        // Keep one target batch around 768 KiB for any initial batch size: one
        // batch fits the 1 MiB budget, while two batches exceed it cumulatively.
        let bytes_per_source = 768 * 1024 / batch_schedule::INITIAL_TARGETS;
        let (host, mut config, known) = setup(40, bytes_per_source);
        config.analysis.max_total_bytes = 1024 * 1024;
        let project = host.invocation().project().unwrap();
        let mut run = run(&host, &config, known);
        let task = host::begin_task("scope fixture", true);
        let first = run.next_batch(&project, &task).unwrap();
        assert!(first.budget_exceeded.is_empty());
        run.commit(&first).unwrap();
        let original = run.input_usage();
        let blocked = run.next_batch(&project, &task).unwrap();
        let exceeded = blocked
            .budget_exceeded
            .first()
            .expect("second candidate exceeds the cumulative source budget");
        assert_eq!(exceeded.code, "maxTotalBytes");
        assert!(exceeded.observed > config.analysis.max_total_bytes);
        assert!(run.commit(&blocked).is_err());
        assert_eq!(run.input_usage(), original);
    }

    #[test]
    fn batch_memory_boundary_shrinks_a_page_without_requiring_an_extra_click() {
        let (host, config, known) = setup(9, 1024 * 1024);
        let project = host.invocation().project().unwrap();
        let run = run(&host, &config, known);
        let task = host::begin_task("scope fixture", true);
        let batch = run.next_batch(&project, &task).unwrap();
        assert!(batch.budget_exceeded.is_empty());
        assert!(batch.targets.len() < run.total);
        assert!(
            batch
                .input
                .files
                .iter()
                .map(|file| file.text.len())
                .sum::<usize>()
                <= MAX_BATCH_BYTES
        );
        assert!(
            batch
                .input
                .files
                .iter()
                .filter(|file| is_source_path(&file.path))
                .count()
                <= MAX_SOURCE_INPUTS
        );
        assert!(
            batch
                .input
                .files
                .iter()
                .filter(|file| !is_source_path(&file.path))
                .count()
                <= MAX_MANIFEST_INPUTS
        );
    }

    #[test]
    fn listing_and_same_size_context_edits_stop_an_uncommitted_batch() {
        let (host, config, known) = setup(40, 0);
        let project = host.invocation().project().unwrap();
        let mut run = run(&host, &config, known);
        let task = host::begin_task("scope fixture", true);
        let first = run.next_batch(&project, &task).unwrap();
        run.commit(&first).unwrap();
        let snapshot = run.snapshot_id();
        host.add_file(
            "Cargo.toml",
            "[package]\nname=\"scope-demo\"\nversion=\"0.1.1\"\nedition=\"2024\"\n",
        );
        assert_eq!(
            run.next_batch(&project, &task).err().unwrap().code,
            "SCOPE_SOURCE_CHANGED"
        );
        assert_eq!(run.snapshot_id(), snapshot);
        host.add_file(
            "Cargo.toml",
            "[package]\nname=\"scope-demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        );
        host.add_file("src/chosen/new.rs", "pub fn added() {}");
        assert_eq!(
            run.next_batch(&project, &task).err().unwrap().code,
            "SCOPE_LISTING_CHANGED"
        );
        assert_eq!(run.cursor, first.targets.len());
    }

    #[test]
    fn unsaved_identity_changes_and_path_events_stop_the_old_source_snapshot() {
        let (host, config, known) = setup(40, 0);
        let project = host.invocation().project().unwrap();
        let editor = "pub mod chosen; pub mod unrelated;\n";
        host.open_editor(&format!("{ROOT}/src/lib.rs"), "rust", editor, &[]);
        let mut run = run(&host, &config, known);
        let task = host::begin_task("scope fixture", true);
        let first = run.next_batch(&project, &task).unwrap();
        assert!(
            first
                .input
                .files
                .iter()
                .find(|file| file.path == "src/lib.rs")
                .unwrap()
                .unsaved
        );
        run.commit(&first).unwrap();
        host.add_file("src/lib.rs", editor);
        assert_eq!(
            run.next_batch(&project, &task).err().unwrap().code,
            "SCOPE_SOURCE_CHANGED"
        );
        assert!(!run.invalidate_path("src/chosen_peer/never.rs"));
        assert!(!run.invalidate_path("/another-project/src/chosen/file_00.rs"));
        assert!(run.invalidate_path(&format!("{ROOT}/src/chosen/file_00.rs")));
        assert_eq!(
            run.next_batch(&project, &task).err().unwrap().code,
            "SCOPE_SOURCE_CHANGED"
        );
    }

    #[test]
    fn unrelated_directory_changes_do_not_widen_or_invalidate_scope() {
        let (host, config, known) = setup(4, 0);
        let project = host.invocation().project().unwrap();
        let mut run = run(&host, &config, known);
        host.add_file("src/chosen_peer/new.rs", "not selected");
        assert!(!run.invalidate_path("src/chosen_peer/new.rs"));
        let task = host::begin_task("scope fixture", true);
        let batch = run.next_batch(&project, &task).unwrap();
        assert_eq!(batch.targets.len(), 5);
        assert!(
            batch
                .input
                .files
                .iter()
                .all(|file| !file.path.contains("chosen_peer"))
        );
    }

    #[test]
    fn cancellation_and_invalid_directory_requests_do_not_advance_or_read_a_page() {
        let (host, config, known) = setup(4, 0);
        let project = host.invocation().project().unwrap();
        let mut wrong = selection();
        wrong.path = "src/chosen/file_00.rs".into();
        assert_eq!(
            ScopeRun::new(&project, ROOT, &config, &wrong, known.clone())
                .err()
                .unwrap()
                .code,
            "INVALID_SCOPE"
        );
        wrong.path = "../outside".into();
        assert!(ScopeRun::new(&project, ROOT, &config, &wrong, known.clone()).is_err());
        let run = run(&host, &config, known);
        let task = host::begin_task("scope fixture", true);
        host.cancel_tasks();
        assert_eq!(
            run.next_batch(&project, &task).err().unwrap().code,
            "CANCELLED"
        );
        assert_eq!(run.cursor, 0);
        assert_eq!(run.input_usage()["maxFiles"], 0);
    }

    #[test]
    fn open_unsaved_targets_stay_in_scope_and_discovery_sentinel_is_not_a_task_item() {
        let (host, mut config, known) = setup(4, 0);
        host.open_editor(
            &format!("{ROOT}/src/chosen/new_open.rs"),
            "rust",
            "pub fn unsaved_target() {}",
            &[],
        );
        let project = host.invocation().project().unwrap();
        let open_run = run(&host, &config, known.clone());
        assert_eq!(open_run.total, 6);
        let task = host::begin_task("scope fixture", true);
        let batch = open_run.next_batch(&project, &task).unwrap();
        assert!(
            batch
                .input
                .files
                .iter()
                .find(|file| file.path == "src/chosen/new_open.rs")
                .unwrap()
                .unsaved
        );
        config.analysis.max_files = 3;
        let limited = run(&host, &config, known);
        assert_eq!(limited.total, 3);
        assert!(limited.listing_truncated);
        assert_eq!(limited.targets.len(), 3);
    }

    #[test]
    fn catalog_roundtrip_keeps_the_real_project_root_as_a_directory_entry() {
        let (host, config, _) = setup(1, 0);
        let project = host.invocation().project().unwrap();
        let mut session = Session {
            root: ROOT.into(),
            workspace: WorkspaceData {
                config: config.clone(),
                ..Default::default()
            },
            graph: None,
            warnings: vec![],
            status: "empty".into(),
            dirty: true,
            settings_refresh_pending: false,
            runtime_view: crate::bridge::runtime_view::Cache::default(),
            progress: None,
            staging_graph: None,
            analysis_task: None,
            analysis_mode: "on-demand".into(),
            demand: demand::DemandState::default(),
            scope_analysis: None,
            archive: None,
        };
        let mut bridge = AtlasBridge::default();
        bridge.refresh_demand(&mut session, &project, true).unwrap();
        let root_id = stable_id("project-node", &config.project_id);
        let core = GraphNode {
            id: root_id.clone(),
            kind: "project".into(),
            name: "real package".into(),
            summary: "keep the real analysis summary".into(),
            ..Default::default()
        };
        let graph = Graph {
            project: ProjectInfo {
                id: config.project_id.clone(),
                root: ROOT.into(),
                ..Default::default()
            },
            nodes: vec![core.clone()],
            ..Default::default()
        };
        let attached = demand::attach_catalog(graph, &session);
        let root = attached
            .nodes
            .iter()
            .find(|node| node.id == root_id)
            .unwrap();
        assert_eq!(root.pending_source.as_ref().unwrap().kind, "directory");
        assert_eq!(root.pending_source.as_ref().unwrap().path, "");
        assert_eq!(root.summary, core.summary);
        assert_eq!(root.name, core.name);
        let detached = demand::detach_catalog(attached);
        assert_eq!(detached.nodes.len(), 1);
        assert_eq!(
            serde_json::to_value(&detached.nodes[0]).unwrap(),
            serde_json::to_value(core).unwrap()
        );
        assert!(detached.edges.is_empty());
    }

    #[test]
    fn detaching_catalog_preserves_real_project_and_source_nodes() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: "project".into(),
                    kind: "project".into(),
                    ..Default::default()
                },
                GraphNode {
                    id: "actual".into(),
                    kind: "file".into(),
                    ..Default::default()
                },
                GraphNode {
                    id: "pending".into(),
                    pending_source: Some(PendingSource {
                        path: "later.rs".into(),
                        kind: "file".into(),
                    }),
                    ..Default::default()
                },
            ],
            edges: vec![
                GraphEdge {
                    id: "actual-contains".into(),
                    from: "project".into(),
                    to: "actual".into(),
                    kind: "contains".into(),
                    ..Default::default()
                },
                GraphEdge {
                    id: "catalog-contains-placeholder".into(),
                    from: "project".into(),
                    to: "pending".into(),
                    kind: "contains".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let stripped = demand::detach_catalog(graph);
        assert_eq!(
            stripped
                .nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec!["project", "actual"]
        );
        assert_eq!(stripped.edges.len(), 1);
        assert_eq!(stripped.edges[0].id, "actual-contains");
    }
}
