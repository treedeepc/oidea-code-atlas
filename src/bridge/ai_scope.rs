//! 为目录 AI 解读建立单次、有界的真实源码证据，不启动目录后台分析。
use super::*;

const DISCOVERY_LIMIT: usize = 256;
const SOURCE_BYTES: usize = 512 * 1024;
const FILE_BYTES: usize = 256 * 1024;
const MANIFEST_BYTES: usize = 64 * 1024;
const MANIFEST_FILES: usize = 8;

impl AtlasBridge {
    pub(super) fn prepare_ai_scope(
        &mut self,
        session: &mut Session,
        project: &Project,
        node_ids: &[String],
    ) -> Result<(Option<usize>, Vec<String>)> {
        if node_ids.is_empty() || node_ids.len() > 32 {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "一次最多选择 32 个节点",
            ));
        }
        let graph = self.current_graph(session)?;
        let mut directories = Vec::new();
        for id in node_ids {
            let node = graph
                .nodes
                .iter()
                .find(|node| &node.id == id)
                .ok_or_else(|| BridgeError::new("NODE_NOT_FOUND", "所选范围已更新"))?;
            if let Some(scope) =
                ai::scope::descriptor(node).filter(|scope| scope.kind == "directory")
            {
                directories.push(scope);
            }
        }
        if directories.is_empty() {
            return Ok((None, Vec::new()));
        }
        // 已读范围直接沿用当前快照。只有缺少真实证据的目录才读取代表源码。
        let unread = directories.iter().any(|scope| {
            !graph.nodes.iter().any(|node| {
                !node.external
                    && node.kind == "file"
                    && node
                        .source
                        .as_ref()
                        .is_some_and(|anchor| ai::scope::contains_path(&scope.path, &anchor.path))
            })
        });
        if !unread {
            return Ok((None, Vec::new()));
        }
        if session
            .analysis_task
            .as_ref()
            .is_some_and(|task| task.status == "running")
        {
            return Err(BridgeError::new(
                "ANALYSIS_BUSY",
                "请先停止当前分析，再准备目录 AI 解读；已完成的分析结果会保留",
            ));
        }
        if node_ids.len() != directories.len() {
            return Err(BridgeError::new(
                "AI_SCOPE_UNREAD",
                "请先单独解读尚未读取的目录，再与已有源码节点组合解读",
            ));
        }
        let task = host::begin_task("Atlas：准备目录解读证据", true);
        let mut paths: BTreeSet<_> = session
            .demand
            .known_paths()
            .into_iter()
            .filter(|path| {
                is_source_path(path)
                    && directories
                        .iter()
                        .any(|scope| ai::scope::contains_path(&scope.path, path))
            })
            .collect();
        let mut listing_limited = false;
        for scope in &directories {
            if task.is_cancelled() {
                return Err(Error::Cancelled.into());
            }
            let stat = project.stat(&scope.path)?;
            if stat.kind != FileKind::Directory {
                return Err(BridgeError::new(
                    "SOURCE_UNAVAILABLE",
                    "所选目录已不存在或不是普通目录",
                ));
            }
            // 查询只位于所选目录，目录循环由宿主文件查询边界与去重共同限制。
            let glob = if scope.path.is_empty() {
                "**/*".into()
            } else {
                format!("{}/**/*", scope.path)
            };
            let found = project.find_files(&glob, (DISCOVERY_LIMIT + 1) as u32)?;
            listing_limited |= found.len() > DISCOVERY_LIMIT;
            for raw in found.into_iter().take(DISCOVERY_LIMIT) {
                if let Some(path) = relative_path(&session.root, &raw)
                    && is_source_path(&path)
                    && !excluded(&path, &session.workspace.config.analysis)
                    && ai::scope::contains_path(&scope.path, &path)
                {
                    paths.insert(path);
                }
            }
        }
        if paths.is_empty() {
            return Err(BridgeError::new(
                "SOURCE_UNAVAILABLE",
                if listing_limited {
                    "本次有界清单未发现可读源码，请选择更小的子目录或先分析所需文件"
                } else {
                    "所选目录没有受支持且可读取的源码；空目录无法生成源码解读"
                },
            ));
        }
        let discovered = paths.len();
        let targets = representative_paths(paths, &directories);
        let (input, mut warnings) = scope_inputs(project, session, &targets, &task)?;
        if !input.files.iter().any(|file| is_source_path(&file.path)) {
            return Err(BridgeError::new(
                "SOURCE_UNAVAILABLE",
                format!(
                    "目录代表源码均未通过读取预算或权限校验。{}",
                    warnings
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            ));
        }
        // 只建立真实文件锚点，不调用语法解析器或依赖闭包，普通点击不会发起深层分析。
        let analyzed = analysis::source_evidence(&input);
        let graph = analyzed.map_err(|error| BridgeError::new("ANALYSIS_ERROR", error))?;
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        let read = targets
            .iter()
            .filter(|path| input.files.iter().any(|file| &file.path == *path))
            .count();
        let mut limitations = vec![format!(
            "目录解读读取 {} / 至少 {} 个文件的原文证据；本次未执行语法或关系分析，入口仅按路径识别，未读取实现和运行时行为保持未知。",
            read, discovered
        )];
        if listing_limited {
            limitations
                .push("目录文件发现达到单次 256 项边界；文件总数为下界，未遍历整个项目。".into());
        }
        limitations.extend(
            warnings
                .iter()
                .take(4)
                .map(|text| text.chars().take(256).collect()),
        );
        session.demand.register_ai_sources(&targets);
        session.demand.analysis_usage = Some(demand::measure_usage(&input, &graph)?);
        session.graph = Some(demand::attach_catalog(graph, session));
        // 不改 analysis_task / scope_run：AI 证据准备不是一次目录分析任务。
        session.analysis_mode = "on-demand".into();
        session.status = "partial".into();
        session.dirty = false;
        warnings.extend(limitations.clone());
        session.warnings = warnings;
        self.file_analysis_roots.remove(&session.root);
        // 后续配置/权限提示失败时，前端也必须知道真实快照已经切换。
        self.post(None, "state", self.state(session))?;
        Ok((Some(discovered), limitations))
    }
}

fn scope_inputs(
    project: &Project,
    session: &Session,
    targets: &[String],
    task: &host::Task,
) -> Result<(ProjectInput, Vec<String>)> {
    let mut config = demand::effective_config(&session.workspace.config.analysis);
    config.max_files = config
        .max_files
        .min(ai::scope::MAX_EVIDENCE + MANIFEST_FILES);
    config.max_file_bytes = config.max_file_bytes.min(FILE_BYTES);
    config.max_total_bytes = config.max_total_bytes.min(SOURCE_BYTES);
    let mut optional_manifests = BTreeSet::new();
    let mut admitted_manifests = BTreeSet::new();
    let mut requirements = BTreeMap::<String, Vec<String>>::new();
    let mut admitted_targets = Vec::new();
    let mut warnings = Vec::new();
    for target in targets.iter().take(ai::scope::MAX_EVIDENCE) {
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        if language::is_jvm_path(target) || language::is_polyglot_path(target) {
            let required = match demand::required_manifests(project, &config, target) {
                Ok(required) => required,
                Err(error) => {
                    warnings.push(format!("ai-source-identity: 未读取 {target}：无法确认必要构建清单：{}；未回退到祖先包或无清单身份。", error.message));
                    continue;
                }
            };
            let additional: Vec<_> = required
                .iter()
                .filter(|path| !admitted_manifests.contains(*path))
                .cloned()
                .collect();
            if admitted_manifests.len().saturating_add(additional.len()) > MANIFEST_FILES {
                warnings.push(format!("ai-source-identity: 未读取 {target}：其必要构建清单整体超过 {MANIFEST_FILES} 份清单预算；未回退到祖先包或无清单身份。"));
                continue;
            }
            let unavailable = required.iter().find(|path| {
                !project.stat(path).is_ok_and(|stat| {
                    stat.kind == FileKind::File
                        && stat.size <= config.max_file_bytes.min(MANIFEST_BYTES) as u64
                })
            });
            if let Some(manifest) = unavailable {
                warnings.push(format!("ai-source-identity: 未读取 {target}：必要构建清单 {manifest} 不是可访问的普通文件或超过 64 KiB / 当前单文件预算；未回退到祖先包或无清单身份。"));
                continue;
            }
            // 源码和完整清单组共同准入；后面仍以实际读取成功的清单再次核对。
            admitted_manifests.extend(additional);
            requirements.insert(target.clone(), required);
        } else {
            let mut directory = target.rsplit_once('/').map_or("", |(parent, _)| parent);
            for _ in 0..8 {
                for name in ["Cargo.toml", "package.json"] {
                    optional_manifests.insert(if directory.is_empty() {
                        name.into()
                    } else {
                        format!("{directory}/{name}")
                    });
                }
                if directory.is_empty() {
                    break;
                }
                directory = directory.rsplit_once('/').map_or("", |(parent, _)| parent);
            }
        }
        admitted_targets.push(target.clone());
    }
    optional_manifests.insert("Cargo.toml".into());
    optional_manifests.insert("package.json".into());
    let known = session.demand.known_paths();
    let mut optional_manifests: Vec<_> = optional_manifests.into_iter().collect();
    optional_manifests.sort_by_key(|path| {
        (
            !known.contains(path),
            path.matches('/').count(),
            path.clone(),
        )
    });
    for path in optional_manifests.into_iter().take(32) {
        if admitted_manifests.len() == MANIFEST_FILES {
            break;
        }
        if let Ok(stat) = project.stat(&path)
            && stat.kind == FileKind::File
            && stat.size <= config.max_file_bytes.min(MANIFEST_BYTES) as u64
        {
            admitted_manifests.insert(path);
        }
    }
    // 包身份先获得预算；必要清单未真正读取成功时，所属 JVM 源码也不准入。
    let mut paths: Vec<_> = admitted_manifests.into_iter().collect();
    paths.extend(admitted_targets);
    let open_paths: BTreeSet<_> = host::open_editors()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|editor| relative_path(&session.root, &editor.path))
        .collect();
    let mut files = Vec::<InputFile>::new();
    let mut bytes = 0usize;
    for (index, path) in paths.into_iter().take(config.max_files).enumerate() {
        if task.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        if let Some(required) = requirements.get(&path)
            && let Some(missing) = required
                .iter()
                .find(|required| !files.iter().any(|file| &file.path == *required))
        {
            warnings.push(format!("ai-source-identity: 未读取 {path}：必要构建清单 {missing} 未通过实际读取或总量预算；未回退到祖先包或无清单身份。"));
            continue;
        }
        task.report(index as u32, None, Some(&path));
        let stat = match project.stat(&path) {
            Ok(stat) if stat.kind == FileKind::File => stat,
            _ => {
                warnings.push(format!("未读取非普通文件或不可访问来源：{path}"));
                continue;
            }
        };
        let file_limit = if language::is_package_manifest(&path) {
            config.max_file_bytes.min(MANIFEST_BYTES)
        } else {
            config.max_file_bytes
        };
        if stat.size > file_limit as u64
            || stat.size > config.max_total_bytes.saturating_sub(bytes) as u64
        {
            warnings.push(format!(
                "AI 原文取样达到单文件或总量预算，未读取：{path}；可先显式分析此文件。"
            ));
            continue;
        }
        let text = match project.read_file(&path) {
            Ok(text) => text,
            Err(error) => {
                warnings.push(format!("目录证据读取失败：{path}：{error}"));
                continue;
            }
        };
        if text.len() > file_limit || text.len() > config.max_total_bytes.saturating_sub(bytes) {
            warnings.push(format!("当前编辑内容超过 AI 原文取样边界，未读取：{path}"));
            continue;
        }
        bytes += text.len();
        let unsaved = open_paths.contains(&path)
            && project.read_bytes(&path).map_or(true, |raw| {
                String::from_utf8_lossy(&raw).trim_start_matches('\u{feff}') != text
            });
        files.push(InputFile {
            path,
            text,
            unsaved,
        });
    }
    Ok((ProjectInput {
        root: session.root.clone(), project_id: session.workspace.config.project_id.clone(),
        files, cargo_metadata: None, git_commit: None, config,
        initial_coverage: Coverage {
            files_discovered: targets.len(), truncated: true,
            limitations: vec!["ai-source-sample: 仅选取原文及必要包清单，未执行语法解析、依赖递归或全目录分析。".into()],
            ..Default::default()
        },
    }, warnings))
}

fn representative_paths(paths: BTreeSet<String>, scopes: &[AiScope]) -> Vec<String> {
    let mut queues = BTreeMap::<String, std::collections::VecDeque<String>>::new();
    for path in analysis::schedule::ordered_paths(paths, |path| {
        u8::from(!analysis::schedule::is_entry(path))
    }) {
        let relative = scopes
            .iter()
            .filter(|scope| ai::scope::contains_path(&scope.path, &path))
            .max_by_key(|scope| scope.path.len())
            .map(|scope| {
                path.strip_prefix(&scope.path)
                    .unwrap_or(&path)
                    .trim_start_matches('/')
            })
            .unwrap_or(&path);
        let partition = relative.split_once('/').map_or("", |(first, _)| first);
        queues.entry(partition.into()).or_default().push_back(path);
    }
    let mut selected = Vec::new();
    while selected.len() < ai::scope::MAX_EVIDENCE && queues.values().any(|queue| !queue.is_empty())
    {
        for queue in queues.values_mut() {
            if let Some(path) = queue.pop_front() {
                selected.push(path);
            }
            if selected.len() == ai::scope::MAX_EVIDENCE {
                break;
            }
        }
    }
    selected
}
