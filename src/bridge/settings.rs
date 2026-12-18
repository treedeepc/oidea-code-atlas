//! 一次提交公开配置与可选密钥；密钥只传给宿主秘密服务，不进入任何持久化配置。
use super::*;

fn validate_model(config: &AiConfig) -> Result<()> {
    if !matches!(
        config.mode.as_str(),
        "host-agent" | "compatible-api" | "disabled"
    ) {
        return Err(BridgeError::new("AI_CONFIG", "未知 AI 后端"));
    }
    if (!config.secret_name.is_empty() && config.secret_name != ai::SECRET_NAME)
        || config.provider_id.len() > 200
        || config.model.len() > 200
        || config.endpoint.len() > 2048
        || [&config.provider_id, &config.model, &config.endpoint]
            .iter()
            .any(|value| value.chars().any(char::is_control))
    {
        return Err(BridgeError::new(
            "AI_CONFIG",
            "模型参数或密钥引用无效，请检查地址、模型名称与提供方 ID",
        ));
    }
    // Retained API drafts do not gate saving a different active backend.
    // Explicit secret updates are validated and stored independently below.
    if config.mode == "compatible-api" {
        ai::validate_config(config)?;
    }
    Ok(())
}

fn secret_value(payload: &Value) -> Result<Option<&str>> {
    match payload.get("secretValue") {
        None => Ok(None),
        Some(Value::String(value)) if value.is_empty() => Ok(None),
        Some(Value::String(value))
            if value.trim() != value
                || value.split_whitespace().next().is_some_and(|s| {
                    s.eq_ignore_ascii_case("bearer") || s.eq_ignore_ascii_case("authorization:")
                }) =>
        {
            Err(BridgeError::new(
                "INVALID_SECRET",
                "请仅填写 API Key，去掉首尾空格、Authorization 和 Bearer 前缀。",
            ))
        }
        Some(Value::String(value))
            if value.len() <= 16 * 1024
                && !value.trim().is_empty()
                && !value.chars().any(char::is_control) =>
        {
            Ok(Some(value.as_str()))
        }
        _ => Err(BridgeError::new(
            "INVALID_SECRET",
            "API 密钥必须为不超过 16 KiB 的单行文本；留空会保留已保存密钥",
        )),
    }
}
fn same_ai(left: &AiConfig, right: &AiConfig) -> bool {
    left.mode == right.mode
        && left.provider_id == right.provider_id
        && left.endpoint == right.endpoint
        && left.model == right.model
        && left.secret_name == right.secret_name
}
fn secret_failure_reason(error: &Error) -> &'static str {
    match error {
        Error::Denied(_) => "安全密钥服务未获授权，请在插件权限中允许 secrets",
        Error::NotFound(_) => "宿主未找到声明的密钥槽位，请更新插件后重试",
        Error::Cancelled => "安全密钥保存已取消",
        _ => "安全密钥服务未能完成写入，请检查宿主状态后重试",
    }
}

impl AtlasBridge {
    fn global_ai_update(
        &self,
        config: Option<&AiConfig>,
        configuration_saved: Option<bool>,
        secret_updated: bool,
        secret_status: &str,
    ) -> Value {
        let overview_api = config
            .ok_or_else(|| "模型配置状态尚未确认，请重新读取设置".to_owned())
            .and_then(ai::overview::api_config);
        let overview_secret = overview_api.is_ok() && host::secret_is_set(ai::SECRET_NAME);
        let overview_message = overview_api
            .as_ref()
            .err()
            .map(|message| {
                message
                    .split_once(": ")
                    .map_or_else(|| message.clone(), |(_, text)| text.to_owned())
            })
            .or_else(|| (!overview_secret).then(|| "请先保存 Atlas 工具 API 的密钥。".to_owned()));
        json!({
            "scope":"global", "config":config, "configurationSaved":configuration_saved,
            "secretUpdated":secret_updated, "secretStatus":secret_status,
            "apiSecretSet":self.grants.iter().any(|grant| grant == "secrets")
                .then(|| host::secret_is_set(ai::SECRET_NAME)),
            "overviewConfig":{"configReady":overview_api.is_ok() && overview_secret,
                "configurationMessage":overview_message},
        })
    }

    fn global_ai_response(&self, update: Value) -> Value {
        json!({
            "capabilities": {
                "backend":update["config"]["mode"], "apiSecretSet":update["apiSecretSet"],
                "granted":self.grants,
            },
            "globalAiUpdate":update,
        })
    }

    /// Public plugin settings can be read even when no project is open or its files are unavailable.
    pub(super) fn global_model_settings(&self) -> Result<Value> {
        if !self.grants.iter().any(|grant| grant == "storage") {
            return Err(BridgeError::new(
                "PERMISSION_DENIED",
                "读取全局模型配置需要插件存储权限",
            ));
        }
        let saved = global_ai::get()?;
        let config = saved.clone().unwrap_or_else(|| AtlasConfig::default().ai);
        Ok(self.global_ai_response(self.global_ai_update(
            Some(&config),
            Some(saved.is_some()),
            false,
            "unchanged",
        )))
    }

    fn global_ai_failure(
        &self,
        code: &str,
        message: impl Into<String>,
        config: Option<&AiConfig>,
        saved: Option<bool>,
        secret_status: &str,
    ) -> BridgeError {
        let mut error = BridgeError::new(code, message);
        let update = self.global_ai_update(config, saved, false, secret_status);
        // A failure notice still carries confirmed public state; no secret or project state is sent.
        if saved == Some(true) {
            let _ = self.post(
                None,
                "global-ai-config",
                self.global_ai_response(update.clone()),
            );
        }
        error.global_ai_update = Some(update);
        error
    }

    fn stop_superseded_model_requests(&mut self, config: &AiConfig) {
        for session in self.sessions.values() {
            if same_ai(&session.workspace.config.ai, config) {
                continue;
            }
            self.streams.cancel_project(&session.root);
            self.host_receivers
                .retain(|(root, _), _| root != &session.root);
            host::cancel_schedule(&ai::stream_timer(&session.workspace.config.project_id));
            host::cancel_schedule(&ai::host_result_timer(&session.workspace.config.project_id));
            for request in &session.workspace.requests {
                if matches!(
                    request.status.as_str(),
                    "pending" | "handed-off" | "streaming"
                ) {
                    self.cancelled_requests
                        .insert((session.root.clone(), request.id.clone()));
                }
            }
            // Keep the old in-memory model marker until with_session can persist cancellations.
            // Global saving itself never reads or writes a project's workspace or revision.
        }
    }

    /// This path intentionally has no Project/Session/revision/analysis dependency.
    pub(super) fn save_global_model_settings(&mut self, payload: &Value) -> Result<Value> {
        let mut config: AiConfig = decode(payload.get("ai").cloned().unwrap_or(Value::Null))?;
        let secret = secret_value(payload)?;
        config.provider_id = config.provider_id.trim().to_owned();
        config.endpoint = config.endpoint.trim().to_owned();
        config.model = config.model.trim().to_owned();
        validate_model(&config)?;
        config.secret_name = ai::SECRET_NAME.into();
        if !self.grants.iter().any(|grant| grant == "storage") {
            return Err(BridgeError::new(
                "PERMISSION_DENIED",
                "保存全局模型配置需要插件存储权限；配置与密钥均未更改",
            ));
        }

        // A corrupt prior global record can be repaired by replacing it with validated fields.
        // A failed write/read-back is checked again so the receipt never invents a transaction.
        if let Err(_error) = global_ai::set(&config) {
            match global_ai::get() {
                Ok(Some(actual)) if same_ai(&actual, &config) => {
                    self.stop_superseded_model_requests(&actual);
                    return Err(self.global_ai_failure("GLOBAL_CONFIG_SAVED_SECRET_UNCHANGED",
                        "全局模型参数已回读确认，但保存过程中出现异常；密钥未更改。可再次保存重试。",
                        Some(&actual), Some(true), "unchanged"));
                }
                Ok(actual) => return Err(self.global_ai_failure("GLOBAL_CONFIG_SAVE_FAILED",
                    "全局模型参数未能保存，密钥未更改。输入已保留，请检查插件存储后重试。",
                    actual.as_ref(), Some(false), "unchanged")),
                Err(_) => return Err(self.global_ai_failure("GLOBAL_CONFIG_SAVE_UNCONFIRMED",
                    "宿主未能确认全局模型参数是否写入，密钥未更改。输入已保留，请重新读取设置或重试。",
                    None, None, "unchanged")),
            }
        }

        self.stop_superseded_model_requests(&config);
        if let Some(value) = secret {
            if let Err(error) = host::secret_set(ai::SECRET_NAME, value) {
                return Err(self.global_ai_failure(
                    "GLOBAL_CONFIG_SAVED_SECRET_FAILED",
                    format!(
                        "全局模型参数已保存，但密钥未保存：{}。输入已保留，已有密钥未被清除。",
                        secret_failure_reason(&error)
                    ),
                    Some(&config),
                    Some(true),
                    "failed",
                ));
            }
            if !host::secret_is_set(ai::SECRET_NAME) {
                return Err(self.global_ai_failure(
                    "GLOBAL_CONFIG_SECRET_UNCONFIRMED",
                    "全局模型参数已保存，但宿主未确认密钥可用。输入已保留，请检查密钥服务后重试。",
                    Some(&config),
                    Some(true),
                    "unconfirmed",
                ));
            }
        }
        let data = self.global_ai_response(self.global_ai_update(
            Some(&config),
            Some(true),
            secret.is_some(),
            if secret.is_some() {
                "updated"
            } else {
                "unchanged"
            },
        ));
        let _ = self.post(None, "global-ai-config", data.clone());
        Ok(data)
    }
    fn settings_failure(
        &self,
        session: &Session,
        code: &str,
        message: String,
        secret_updated: bool,
        global_update: Option<Value>,
    ) -> BridgeError {
        let mut error = BridgeError::new(code, message);
        // 只同步公开设置和修订。保留表单中的草稿，同时让下一次重试使用新修订。
        error.settings_update = Some(json!({
            "projectId":session.workspace.config.project_id,
            "projectRoot":session.root,
            "revision":session.workspace.revision,
            "config":session.workspace.config,
            "status":if session.settings_refresh_pending { "stale" } else { session.status.as_str() },
            "settingsRefreshPending":session.settings_refresh_pending,
            "overview":self.overview_state(session),
            "secretUpdated":secret_updated,
            "settingsSave":{
                "configurationSaved":false, "analysisSaved":true,
                "globalModelSaved":global_update.as_ref()
                    .and_then(|update| update["configurationSaved"].as_bool()),
                "secretUpdated":secret_updated,
                "refreshCompleted":!session.settings_refresh_pending,
            },
            "cancelledRequestIds":session.workspace.requests.iter()
                .filter(|request| request.status == "cancelled")
                .map(|request| &request.id).collect::<Vec<_>>()
        }));
        if let Some(update) = &global_update
            && update["configurationSaved"] == true
        {
            let _ = self.post(
                None,
                "global-ai-config",
                self.global_ai_response(update.clone()),
            );
        }
        error.global_ai_update = global_update;
        error
    }

    fn settings_global_failure(
        &mut self,
        session: &mut Session,
        requested: &AiConfig,
    ) -> BridgeError {
        let (actual, saved, message) = match global_ai::get() {
            Ok(Some(actual)) => {
                let saved = same_ai(&actual, requested);
                let message = if saved {
                    "项目配置和全局模型参数已回读确认，但保存过程中出现异常；密钥未更改。输入已保留，可再次保存。"
                } else {
                    "项目分析配置已保存，但全局模型参数未按本次提交生效；当前模型使用回读确认的设置，密钥未更改。输入已保留，可再次保存。"
                };
                session.workspace.config.ai = actual.clone();
                self.stop_superseded_model_requests(&actual);
                (Some(actual), Some(saved), message)
            }
            Ok(None) => (
                None,
                Some(false),
                "项目分析配置已保存，但全局模型参数未能保存；当前没有已保存的全局模型参数，密钥未更改。输入已保留，可再次保存。",
            ),
            Err(_) => (
                None,
                None,
                "项目分析配置已保存，但宿主无法确认全局模型参数是否写入；密钥未更改。输入已保留，请重新读取设置或重试。",
            ),
        };
        let update = self.global_ai_update(actual.as_ref(), saved, false, "unchanged");
        self.settings_failure(
            session,
            "CONFIG_SAVED_GLOBAL_FAILED",
            message.into(),
            false,
            Some(update),
        )
    }

    pub(super) fn save_settings(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        let analysis_only = match payload.get("analysisOnly") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => {
                return Err(BridgeError::new(
                    "INVALID_MESSAGE",
                    "analysisOnly 必须为布尔值",
                ));
            }
        };
        let mut raw_config = payload.get("config").cloned().unwrap_or(Value::Null);
        if analysis_only && raw_config.is_object() {
            raw_config["ai"] = serde_json::to_value(&session.workspace.config.ai)
                .map_err(|_| BridgeError::new("AI_CONFIG", "当前模型参数无法读取"))?;
        }
        let mut config: AtlasConfig = decode(raw_config)?;
        if config.project_id != session.workspace.config.project_id
            || config.schema_version != SCHEMA_VERSION
        {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "配置不能改变当前项目标识或数据版本",
            ));
        }
        let expected_revision = revision(payload)?;
        if expected_revision != session.workspace.revision {
            return Err(BridgeError::new(
                "STALE_REVISION",
                "配置已被其它操作更新；请刷新后重试，输入仍保留",
            ));
        }
        let secret = if analysis_only {
            None
        } else {
            secret_value(payload)?
        };
        validate_analysis_config(&config.analysis)?;
        if !analysis_only {
            validate_model(&config.ai)?;
            config.ai.secret_name = ai::SECRET_NAME.into();
        }
        let old_ai = session.workspace.config.ai.clone();
        let backend_changed =
            serde_json::to_value(&config.ai).ok() != serde_json::to_value(&old_ai).ok();
        let analysis_changed = serde_json::to_value(&config.analysis).ok()
            != serde_json::to_value(&session.workspace.config.analysis).ok();
        let has_storage = self.grants.iter().any(|grant| grant == "storage");
        if !has_storage && !analysis_only {
            return Err(BridgeError::new(
                "PERMISSION_DENIED",
                "尚未获准保存全局模型配置，请在插件权限中授权存储后重试；本次未保存任何配置或密钥",
            ));
        }
        let mut next = session.workspace.clone();
        if backend_changed {
            for request in &mut next.requests {
                if matches!(
                    request.status.as_str(),
                    "pending" | "handed-off" | "streaming"
                ) {
                    request.status = "cancelled".into();
                    request.api_authorization = None;
                    request.error = Some("AI 配置已更改，旧请求停止接收。".into());
                }
            }
        }
        next.config = config;
        // 三种存储没有跨服务事务。按顺序写入，并在失败时准确回报已完成阶段。
        self.commit(session, project, next, expected_revision)?;
        if analysis_changed {
            session.dirty = true;
            session.status = "stale".into();
            session.settings_refresh_pending = true;
        }
        if backend_changed {
            self.streams.cancel_project(&session.root);
        }
        if !analysis_only {
            let config = session.workspace.config.ai.clone();
            if global_ai::set(&config).is_err() {
                return Err(self.settings_global_failure(session, &config));
            }
            self.stop_superseded_model_requests(&config);
        }
        if let Some(value) = secret
            && let Err(error) = host::secret_set(ai::SECRET_NAME, value)
        {
            let reason = secret_failure_reason(&error);
            return Err(self.settings_failure(session, "CONFIG_SAVED_SECRET_FAILED",
                format!("公开配置已保存，但密钥未保存：{reason}。输入已保留，再次点击保存配置即可重试；已保存密钥未被清除。"), false,
                Some(self.global_ai_update(Some(&session.workspace.config.ai), Some(true), false, "failed"))));
        }
        if secret.is_some() && !host::secret_is_set(ai::SECRET_NAME) {
            return Err(self.settings_failure(
                session,
                "CONFIG_SECRET_UNCONFIRMED",
                "公开配置已保存，但宿主未确认密钥可用。输入已保留，请检查密钥服务后重试。".into(),
                false,
                Some(self.global_ai_update(
                    Some(&session.workspace.config.ai),
                    Some(true),
                    false,
                    "unconfirmed",
                )),
            ));
        }
        let global_update = (!analysis_only).then(|| {
            self.global_ai_update(
                Some(&session.workspace.config.ai),
                Some(true),
                secret.is_some(),
                if secret.is_some() {
                    "updated"
                } else {
                    "unchanged"
                },
            )
        });
        if session.settings_refresh_pending
            && let Err(error) = self.refresh(session, project)
        {
            let saved = if secret.is_some() {
                "配置和密钥已保存"
            } else {
                "配置已保存，原密钥保持不变"
            };
            return Err(self.settings_failure(
                session,
                "CONFIG_SAVED_REFRESH_FAILED",
                format!(
                    "{saved}，但目录更新未完成（{}）；可关闭设置后重试更新目录。",
                    error.code
                ),
                secret.is_some(),
                global_update,
            ));
        }
        session.settings_refresh_pending = false;
        let mut state = self.state(session);
        state["settingsSave"] = json!({
            "configurationSaved":true, "analysisSaved":true,
            "globalModelSaved":!analysis_only, "secretUpdated":secret.is_some(), "refreshCompleted":true,
        });
        if let Some(update) = global_update {
            let _ = self.post(
                None,
                "global-ai-config",
                self.global_ai_response(update.clone()),
            );
            state["globalAiUpdate"] = update;
        }
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    const KEY: &str = "code-atlas/global-model/v1";
    const CAPS: &[&str] = &[
        "project.read",
        "project.write",
        "events",
        "storage",
        "secrets",
    ];
    const NO_STORAGE: &[&str] = &["project.read", "project.write", "events", "secrets"];

    fn fixture() -> (MockHost, AtlasBridge, Session, Project) {
        let host = MockHost::install().with_capabilities(CAPS);
        host.set_project_root(Some("/settings-receipt"));
        host.declare_secret(ai::SECRET_NAME);
        let mut bridge = AtlasBridge::default();
        bridge.activate(&host.context("treedeep.atlas")).unwrap();
        let project = host.invocation().project().unwrap();
        let root = bridge.bind(&project).unwrap();
        let session = bridge.sessions.remove(&root).unwrap();
        (host, bridge, session, project)
    }

    fn model(session: &Session, name: &str) -> AiConfig {
        let mut config = session.workspace.config.ai.clone();
        config.mode = "compatible-api".into();
        config.endpoint = "https://model.example/v1".into();
        config.model = name.into();
        config.secret_name = ai::SECRET_NAME.into();
        config
    }

    fn committed_draft(bridge: &AtlasBridge, session: &mut Session, project: &Project) -> AiConfig {
        let requested = model(session, "requested-model");
        let mut next = session.workspace.clone();
        next.config.ai = requested.clone();
        next.config.analysis.max_files = 7;
        let revision = session.workspace.revision;
        bridge.commit(session, project, next, revision).unwrap();
        session.settings_refresh_pending = true;
        session.status = "stale".into();
        requested
    }

    #[test]
    fn global_write_failure_reports_the_model_actually_read_back() {
        for written in [false, true] {
            let (host, mut bridge, mut session, project) = fixture();
            let requested = committed_draft(&bridge, &mut session, &project);
            let actual = if written {
                requested.clone()
            } else {
                model(&session, "previous-model")
            };
            global_ai::set(&actual).unwrap();
            let error = bridge.settings_global_failure(&mut session, &requested);
            assert_eq!(error.code, "CONFIG_SAVED_GLOBAL_FAILED");
            let update = error.global_ai_update.unwrap();
            assert_eq!(update["configurationSaved"], written);
            assert_eq!(update["config"]["model"], actual.model);
            assert_eq!(update["secretStatus"], "unchanged");
            assert_eq!(session.workspace.config.ai.model, actual.model);
            let project_update = error.settings_update.unwrap();
            assert_eq!(project_update["revision"], session.workspace.revision);
            assert_eq!(project_update["settingsSave"]["configurationSaved"], false);
            assert_eq!(project_update["settingsSave"]["analysisSaved"], true);
            assert_eq!(project_update["settingsSave"]["globalModelSaved"], written);
            assert_eq!(project_update["settingsSave"]["refreshCompleted"], false);
            assert!(!host::secret_is_set(ai::SECRET_NAME));
            let broadcast = host.view_messages().iter().any(|(_, raw)| {
                serde_json::from_str::<Value>(raw).unwrap()["type"] == "global-ai-config"
            });
            assert_eq!(broadcast, written);
        }
    }

    #[test]
    fn unreadable_global_write_receipts_never_invent_a_confirmed_model() {
        for unavailable in ["missing", "corrupt", "denied"] {
            let (host, mut bridge, mut session, project) = fixture();
            let requested = committed_draft(&bridge, &mut session, &project);
            if unavailable == "corrupt" {
                host::storage::set(KEY, "{broken-public-record").unwrap();
            }
            let host = if unavailable == "denied" {
                host.with_capabilities(NO_STORAGE)
            } else {
                host
            };
            let error = bridge.settings_global_failure(&mut session, &requested);
            let global = error.global_ai_update.unwrap();
            assert!(global["config"].is_null(), "{unavailable}");
            assert_eq!(
                global["configurationSaved"],
                if unavailable == "missing" {
                    json!(false)
                } else {
                    Value::Null
                }
            );
            assert_eq!(global["secretUpdated"], false);
            let project_update = error.settings_update.unwrap();
            assert_eq!(project_update["revision"], session.workspace.revision);
            assert_eq!(project_update["config"]["analysis"]["maxFiles"], 7);
            assert_eq!(
                project_update["settingsSave"]["globalModelSaved"],
                global["configurationSaved"]
            );
            assert_eq!(project_update["settingsSave"]["configurationSaved"], false);
            assert!(!host::secret_is_set(ai::SECRET_NAME));
            assert!(host.view_messages().is_empty());
        }
    }

    #[test]
    fn live_storage_revocation_reports_a_partial_project_save_and_skips_the_key() {
        let (host, mut bridge, mut session, project) = fixture();
        let previous = model(&session, "previous-model");
        global_ai::set(&previous).unwrap();
        let global_before = host.storage().get(KEY).cloned().unwrap();
        let mut config = session.workspace.config.clone();
        config.ai = model(&session, "requested-model");
        config.analysis.max_files = 7;
        let revision = session.workspace.revision;
        // Keep the invocation's grant snapshot while the mock storage service revokes access.
        let host = host.with_capabilities(NO_STORAGE);
        let error = bridge.save_settings(&mut session, &project,
            &json!({"config":config,"expectedRevision":revision,"secretValue":"must-not-be-saved"}))
            .unwrap_err();
        assert_eq!(error.code, "CONFIG_SAVED_GLOBAL_FAILED");
        let update = error.settings_update.unwrap();
        assert!(update["revision"].as_u64().unwrap() > revision);
        assert_eq!(update["config"]["analysis"]["maxFiles"], 7);
        assert_eq!(update["settingsSave"]["configurationSaved"], false);
        let global = error.global_ai_update.unwrap();
        assert!(global["config"].is_null());
        assert!(global["configurationSaved"].is_null());
        assert_eq!(global["secretStatus"], "unchanged");
        assert_eq!(host.storage().get(KEY), Some(&global_before));
        assert!(!host::secret_is_set(ai::SECRET_NAME));
        assert!(
            host.view_messages()
                .iter()
                .all(|(_, raw)| !raw.contains("must-not-be-saved"))
        );
    }
}
