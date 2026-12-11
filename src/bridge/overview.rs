//! 项目架构总览复用已有 AI 生命周期，只额外约束项目范围、API 配置与缓存身份。
use super::*;

impl AtlasBridge {
    pub(super) fn overview_state(&self, session: &Session) -> Value {
        let config = ai::overview::api_config(&session.workspace.config.ai);
        let fingerprint = config.as_ref().ok().map(ai::config_fingerprint);
        let secret_present = config.is_ok() && host::secret_is_set(ai::SECRET_NAME);
        let configuration_message = config
            .as_ref()
            .err()
            .map(|message| {
                message
                    .split_once(": ")
                    .map_or_else(|| message.clone(), |(_, text)| text.into())
            })
            .or_else(|| {
                (!secret_present)
                    .then(|| "请在 Atlas 设置中保存工具自己的 API 密钥，再生成项目架构图。".into())
            });
        let snapshot = session
            .graph
            .as_ref()
            .map(|graph| graph.snapshot_id.as_str());
        let records: Vec<_> = session
            .workspace
            .analyses
            .iter()
            .rev()
            .filter(|record| {
                record.kind == ai::overview::KIND
                    && matches!(record.status.as_str(), "saved" | "historical")
                    && record.overview.as_ref().is_some_and(|cache| {
                        cache.project_id == session.workspace.config.project_id
                    })
            })
            .collect();
        let cache = records
            .iter()
            .copied()
            .find(|record| {
                record.overview.as_ref().is_some_and(|overview| {
                    Some(overview.graph_snapshot_id.as_str()) == snapshot
                        && fingerprint.as_ref() == Some(&overview.config_fingerprint)
                })
            })
            .or_else(|| records.first().copied());
        let mut stale = Vec::new();
        if let Some(overview) = cache.and_then(|record| record.overview.as_ref()) {
            if session.dirty || Some(overview.graph_snapshot_id.as_str()) != snapshot {
                stale.push("source");
            }
            if fingerprint.as_ref() != Some(&overview.config_fingerprint) {
                stale.push("configuration");
            }
        }
        let request = session.workspace.requests.iter().rev().find(|request| {
            request.kind == ai::overview::KIND
                && request.project_id == session.workspace.config.project_id
        });
        json!({
            "analysisId":cache.map(|record| &record.id),
            "requestId":request.map(|request| &request.id),
            "configReady":config.is_ok() && secret_present,
            "configurationMessage":configuration_message,
            "staleReasons":stale
        })
    }

    pub(super) fn prepare_overview_request(
        &self,
        session: &Session,
        config: &AiConfig,
        created_at: &str,
    ) -> Result<AiRequest> {
        let graph = self.current_graph(session)?;
        let selection = self.file_analysis_roots.get(&session.root);
        let files: BTreeSet<_> = graph
            .nodes
            .iter()
            .filter(|node| node.kind == "file" && !node.external)
            .filter_map(|node| node.source.as_ref())
            .map(|source| source.path.as_str())
            .collect();
        if selection.is_some_and(|scope| {
            !scope.path.is_empty()
                && graph.coverage.truncated
                && !files.is_empty()
                && files.iter().all(|path| scope.contains_path(path))
        }) {
            return Err(BridgeError::new(
                "OVERVIEW_SOURCE_COVERAGE",
                "当前可用源码图只覆盖优先分析的文件或目录，不能据此生成项目架构。请先重新分析项目；已有架构缓存会保留。",
            ));
        }
        let priority = selection.map(|scope| format!("{}: {}", scope.kind, scope.path));
        ai::overview::make_request(
            graph,
            config,
            priority,
            created_at,
            session.workspace.requests.len(),
        )
        .map_err(BridgeError::from)
    }

    pub(super) fn overview_request(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        let config = ai::overview::api_config(&session.workspace.config.ai)?;
        let graph = self.current_graph(session)?;
        // 同一版本已有生成任务时复用它；重复点击刷新不能重复计费或创建第二条授权通知。
        if let Some(request) = session.workspace.requests.iter().rev().find(|request| {
            request.kind == ai::overview::KIND
                && request.project_id == graph.project.id
                && request.graph_snapshot_id == graph.snapshot_id
                && matches!(request.status.as_str(), "pending" | "streaming")
                && request.overview_binding.as_ref().is_some_and(|binding| {
                    binding.config_fingerprint == ai::config_fingerprint(&config)
                })
        }) {
            return Ok(
                json!({"request":request,"projectId":graph.project.id,"snapshotId":graph.snapshot_id,
                "delivery":if request.api_authorization.is_some() { "permission-required" } else { "streaming" },
                "reused":true,"overview":self.overview_state(session)}),
            );
        }
        let mut result = self.ai_request(
            session,
            project,
            &json!({
                "kind":ai::overview::KIND,"createdAt":time_text(payload)
            }),
        )?;
        result["overview"] = self.overview_state(session);
        Ok(result)
    }

    pub(super) fn overview_cache(
        &self,
        session: &Session,
        request: &AiRequest,
        result: &ai::AiResult,
        anchors: &[SourceAnchor],
        origin: &str,
    ) -> Result<Option<ArchitectureOverview>> {
        if request.kind != ai::overview::KIND {
            return Ok(None);
        }
        if origin != "compatible-api" {
            return Err(BridgeError::new(
                "OVERVIEW_AI_CONFIG",
                "项目架构图只接受 Atlas 工具 API 的结果。",
            ));
        }
        let config = ai::overview::api_config(&session.workspace.config.ai)?;
        let binding = request.overview_binding.as_ref().ok_or_else(|| {
            BridgeError::new("INVALID_ARCHITECTURE", "架构请求缺少公开配置绑定。")
        })?;
        if binding.config_fingerprint != ai::config_fingerprint(&config) {
            return Err(BridgeError::new(
                "AI_CONFIG_CHANGED",
                "Atlas API 配置已变化；旧架构图已保留，请重新生成。",
            ));
        }
        ai::overview::validate_result(result, request)?;
        let graph = self.current_graph(session)?;
        let mut evidence = Vec::new();
        for (anchor_index, anchor) in anchors.iter().enumerate() {
            let source_id = ai::anchor_key(anchor);
            let node = graph
                .nodes
                .iter()
                .find(|node| {
                    node.source
                        .as_ref()
                        .is_some_and(|source| ai::anchor_key(source) == source_id)
                })
                .ok_or_else(|| BridgeError::new("STALE_SOURCE", "架构证据节点不再属于当前图。"))?;
            evidence.push(ArchitectureEvidence {
                source_id,
                node_id: node.id.clone(),
                anchor_index,
            });
        }
        Ok(Some(ArchitectureOverview {
            schema_version: 1,
            project_id: request.project_id.clone(),
            graph_snapshot_id: request.graph_snapshot_id.clone(),
            config_fingerprint: binding.config_fingerprint.clone(),
            generated_at: time_text(&Value::Null),
            coverage: binding.coverage.clone(),
            diagram: result.architecture.clone().expect("validated architecture"),
            evidence,
        }))
    }
}
