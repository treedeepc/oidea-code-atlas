//! API 的逐域名授权通过宿主原生通知承接；网页消息只能显示通知，不能代替用户授权。
use super::*;
use openidea_plugin::{NotificationAction, NotificationLevel};

const CONTINUE_COMMAND: &str = "continue-api-request";
const PERMISSIONS_COMMAND: &str = "open-plugin-permissions";

impl AtlasBridge {
    /// 原生命令携带的参数只允许一个请求标识，不接收网页拼出的配置或源码。
    pub fn command_with_argument(
        &mut self,
        id: &str,
        ctx: &Invocation,
        argument: Option<&str>,
    ) -> std::result::Result<Option<String>, Error> {
        if id == PERMISSIONS_COMMAND {
            host::open_permissions()?;
            return Ok(None);
        }
        if id != CONTINUE_COMMAND {
            return self.command(id, ctx);
        }
        let request_id = argument
            .filter(|value| {
                value.strip_prefix("request-").is_some_and(|suffix| {
                    suffix.len() == 64
                        && suffix
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                })
            })
            .ok_or_else(|| {
                Error::Invalid("INVALID_REQUEST: 授权入口只接受 Atlas 请求标识".into())
            })?;
        host::reveal_view(VIEW_ID)?;
        let result = self.with_session(ctx, |this, session, project| {
            this.continue_api_request(session, project, request_id)
        });
        match result {
            Ok(value) => Ok(Some(if value["delivery"] == "permission-required" {
                "本次解读仍在等待网络授权，可在 Atlas 中打开插件权限或重新显示授权通知。".into()
            } else {
                "AI 解读已开始。".into()
            })),
            Err(error) => {
                let _ = self.post_error(None, id, &error);
                Err(error.into())
            }
        }
    }

    fn pending_api_request(&self, session: &Session, id: &str) -> Result<AiRequest> {
        let request = session
            .workspace
            .requests
            .iter()
            .find(|request| request.id == id)
            .cloned()
            .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "当前项目没有这个 AI 请求"))?;
        if request.project_id != session.workspace.config.project_id {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "AI 请求属于另一个项目",
            ));
        }
        if request.status == "cancelled"
            || self
                .cancelled_requests
                .contains(&(session.root.clone(), request.id.clone()))
        {
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "此请求已经取消，不能继续发送",
            ));
        }
        let authorization = request
            .api_authorization
            .as_ref()
            .filter(|_| request.status == "pending")
            .ok_or_else(|| {
                BridgeError::new("REQUEST_NOT_ACTIVE", "此请求不再等待授权；不会重复发送")
            })?;
        if request.result_id.is_some() || request.host_agent.is_some() {
            return Err(BridgeError::new(
                "REQUEST_NOT_ACTIVE",
                "此请求不属于等待授权的 API 解读",
            ));
        }
        let config = &session.workspace.config.ai;
        if config.mode != "compatible-api"
            || authorization.config_fingerprint != ai::config_fingerprint(config)
        {
            return Err(BridgeError::new(
                "AI_CONFIG_CHANGED",
                "AI 配置已变化，请重新发起解读",
            ));
        }
        ai::validate_config(config)?;
        Ok(request)
    }

    fn api_authorization_context(
        &self,
        session: &Session,
        project: &Project,
        request: &AiRequest,
    ) -> Result<Value> {
        let graph = self.current_graph(session)?;
        if request.graph_snapshot_id != graph.snapshot_id {
            return Err(BridgeError::new(
                "STALE_SOURCE",
                "源码图已更新，请重新发起解读",
            ));
        }
        for anchor in &request.anchors {
            self.verify_anchor(session, project, anchor)?;
        }
        ai::request_context(graph, request).map_err(BridgeError::from)
    }

    fn notify_api_authorization(
        &self,
        session: &Session,
        project: &Project,
        request: &AiRequest,
    ) -> Result<()> {
        let endpoint = ai::normalize_endpoint(&session.workspace.config.ai.endpoint)?;
        let host_name = ai::endpoint_host(&endpoint)?;
        // 使用绑定项目的公开通知 API；按钮是宿主原生 action，不从 WebMessage 执行 command。
        project.notify(
            NotificationLevel::Info,
            "Atlas：允许连接模型服务",
            &format!(
                "本次解读尚未发送，将连接 {host_name}。选择“授权并继续”后，由 IDE 按域名确认网络访问，再发送所选源码。\n若没有出现域名确认，请在“插件权限”中启用按域名询问网络访问（net:ask）。"
            ),
            &[
                NotificationAction::new("授权并继续", CONTINUE_COMMAND).argument(&request.id),
                NotificationAction::new("插件权限", PERMISSIONS_COMMAND),
            ],
        )?;
        Ok(())
    }

    pub(super) fn show_api_authorization_notice(
        &self,
        session: &Session,
        project: &Project,
        id: &str,
    ) -> Result<Value> {
        let request = self.pending_api_request(session, id)?;
        self.api_authorization_context(session, project, &request)?;
        self.notify_api_authorization(session, project, &request)?;
        Ok(json!({"shown":true,"requestId":id,"projectId":session.workspace.config.project_id}))
    }

    pub(super) fn await_api_permission(
        &mut self,
        session: &mut Session,
        project: &Project,
        request: &AiRequest,
        message: &str,
        show_notice: bool,
    ) -> Result<Value> {
        let mut next = session.workspace.clone();
        let item = next
            .requests
            .iter_mut()
            .find(|item| item.id == request.id)
            .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "AI 请求不存在"))?;
        if item.status != "pending" {
            return Err(BridgeError::new(
                "REQUEST_NOT_ACTIVE",
                "此请求已经结束，不能恢复为等待授权",
            ));
        }
        item.api_authorization = Some(ApiAuthorization {
            config_fingerprint: ai::config_fingerprint(&session.workspace.config.ai),
        });
        item.error = Some(message.into());
        let waiting = item.clone();
        self.commit(session, project, next, session.workspace.revision)?;
        if show_notice && let Err(error) = self.notify_api_authorization(session, project, &waiting)
        {
            session.warnings.push(format!(
                "授权通知暂不可用，可在请求卡片中重新显示：{}",
                error.message
            ));
        }
        self.post(None, "state", self.state(session))?;
        Ok(json!({
            "request":waiting,"projectId":session.workspace.config.project_id,
            "snapshotId":waiting.graph_snapshot_id,"delivery":"permission-required","hostTaskId":null
        }))
    }

    fn continue_api_request(
        &mut self,
        session: &mut Session,
        project: &Project,
        id: &str,
    ) -> Result<Value> {
        // 查找严格限于本次 invocation 的项目，不能从其它已打开项目寻找同名请求。
        let request = self.pending_api_request(session, id)?;
        if session.dirty {
            self.refresh(session, project)?;
        }
        let context = self.api_authorization_context(session, project, &request)?;
        if !host::secret_is_set(ai::SECRET_NAME) {
            return Err(BridgeError::new(
                "AI_SECRET_MISSING",
                "请先在宿主秘密服务中配置兼容 API 密钥",
            ));
        }

        // 先持久化消耗续发凭据，再接触网络。即使之后连接/状态提交中断，旧通知也不能重放。
        let mut next = session.workspace.clone();
        let item = next
            .requests
            .iter_mut()
            .find(|item| item.id == id)
            .expect("known API request");
        item.api_authorization = None;
        item.error = None;
        self.commit(session, project, next, session.workspace.revision)?;
        let launched = ai::StreamJob::open(&session.root, &session.workspace.config.ai, &context)
            .map_err(BridgeError::from);
        let job = match launched {
            Ok(job) => job,
            Err(error) if error.code == "AI_NETWORK_PERMISSION" => {
                // 仅首跳前置权限拒绝能恢复等待；HTTP/异域重定向失败都不能重试同一次请求。
                return self.await_api_permission(
                    session,
                    project,
                    &request,
                    &error.message,
                    false,
                );
            }
            Err(error) => {
                self.fail_request(session, project, id, &error.message);
                return Err(error);
            }
        };
        if let Err(error) = self.streams.start(id, job).map_err(BridgeError::from) {
            self.fail_request(session, project, id, &error.message);
            return Err(error);
        }
        let mut next = session.workspace.clone();
        let item = next
            .requests
            .iter_mut()
            .find(|item| item.id == id)
            .expect("known API request");
        item.status = "streaming".into();
        item.api_authorization = None;
        item.error = None;
        let streaming = item.clone();
        if let Err(error) = self.commit(session, project, next, session.workspace.revision) {
            self.streams.cancel(id);
            self.fail_request(session, project, id, &error.message);
            return Err(BridgeError::new(
                "REQUEST_STATUS_UNSAVED",
                format!(
                    "API 请求已启动，但状态保存失败，Atlas 已停止接收：{}",
                    error.message
                ),
            ));
        }
        if let Err(error) =
            host::schedule(&ai::stream_timer(&session.workspace.config.project_id), 250)
        {
            self.streams.cancel(id);
            self.fail_request(session, project, id, &error.to_string());
            return Err(error.into());
        }
        self.post(None, "state", self.state(session))?;
        Ok(json!({
            "request":streaming,"projectId":session.workspace.config.project_id,
            "snapshotId":streaming.graph_snapshot_id,"delivery":"streaming","hostTaskId":null
        }))
    }
}
