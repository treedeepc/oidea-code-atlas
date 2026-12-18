//! API 授权由宿主原生命令承接。通知只是可选入口，网页只能打开宿主 UI，不能代替用户授权。
use super::*;
use openidea_plugin::{NotificationAction, NotificationLevel, PickItem};

const CONTINUE_COMMAND: &str = "continue-api-request";
const AUTHORIZE_COMMAND: &str = "authorize-api-request";
const AUTHORIZE_TITLE: &str = "Atlas：授权并继续 AI 解读";
const MAX_PICK_REQUESTS: usize = 5000;
const PERMISSIONS_COMMAND: &str = "open-plugin-permissions";

impl AtlasBridge {
    pub(super) fn sync_api_status(workspace: &WorkspaceData) {
        const ID: &str = "atlas-network-authorization";
        // Only a native click may resume a request. The command rechecks project,
        // source and configuration and asks the user to choose if several are pending.
        if workspace
            .requests
            .iter()
            .any(|r| r.status == "pending" && r.api_authorization.is_some())
        {
            let _ = host::set_window_status_item(
                ID,
                &openidea_plugin::StatusItem {
                    text: "Atlas：授权并继续".into(),
                    tooltip: Some("AI 解读尚未发送。点击后由 IDE 确认模型域名的网络权限。".into()),
                    command: Some(AUTHORIZE_COMMAND.into()),
                },
            );
        } else {
            let _ = host::remove_window_status_item(ID);
        }
    }

    /// 原生通知仅携带请求 ID；动作搜索入口不接受参数，在本项目内选择待授权请求。
    pub fn command_with_argument(
        &mut self,
        id: &str,
        ctx: &Invocation,
        argument: Option<&str>,
    ) -> std::result::Result<Option<String>, Error> {
        if id == CONTINUE_COMMAND
            && let Some(token) = argument.and_then(|s| s.strip_prefix("novel-"))
        {
            return self.continue_novel(token);
        }
        if id == PERMISSIONS_COMMAND {
            host::open_permissions()?;
            return Ok(None);
        }
        if !matches!(id, CONTINUE_COMMAND | AUTHORIZE_COMMAND) {
            return self.command(id, ctx);
        }
        let request_id = if id == CONTINUE_COMMAND {
            Some(
                argument
                    .filter(|value| {
                        value.strip_prefix("request-").is_some_and(|suffix| {
                            suffix.len() == 64
                                && suffix.bytes().all(|byte| {
                                    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
                                })
                        })
                    })
                    .ok_or_else(|| {
                        Error::Invalid("INVALID_REQUEST: 授权入口只接受 Atlas 请求标识".into())
                    })?,
            )
        } else {
            if argument.is_some() {
                return Err(Error::Invalid(
                    "INVALID_REQUEST: 请从 IDE 动作搜索选择当前项目待授权的解读".into(),
                ));
            }
            None
        };
        host::reveal_view(VIEW_ID)?;
        let result = self.with_session(ctx, |this, session, project| {
            let selected = match request_id {
                Some(id) => Some(id.to_string()),
                None => this.choose_api_request(session, project)?,
            };
            let Some(selected) = selected else {
                return Ok(None);
            };
            this.continue_api_request(session, project, &selected)
                .map(Some)
        });
        match result {
            Ok(Some(value)) => Ok(Some(if value["delivery"] == "permission-required" {
                "本次解读仍在等待网络授权。请在 Atlas 的“插件权限”中检查 net:ask，再点击 IDE 底部状态栏的“Atlas：授权并继续”。".into()
            } else {
                "AI 解读已开始。".into()
            })),
            Ok(None) => Ok(None),
            Err(error) => {
                let _ = self.post_error(None, id, &error);
                Err(error.into())
            }
        }
    }

    fn choose_api_request(
        &mut self,
        session: &mut Session,
        project: &Project,
    ) -> Result<Option<String>> {
        let ids: Vec<_> = session
            .workspace
            .requests
            .iter()
            .filter(|request| request.status == "pending" && request.api_authorization.is_some())
            .map(|request| request.id.clone())
            .collect();
        if ids.is_empty() {
            return Err(BridgeError::new(
                "NO_API_AUTHORIZATION",
                "当前项目没有等待网络授权的 API 解读。请先在 Atlas 中发起解读；已完成或取消的请求不会重发。",
            ));
        }
        if session.dirty {
            self.refresh(session, project)?;
        }
        let graph = self.current_graph(session)?;
        let mut candidates = Vec::new();
        let mut rejected = None;
        for id in ids {
            let request = match self.pending_api_request(session, &id) {
                Ok(request) if request.graph_snapshot_id == graph.snapshot_id => request,
                Ok(_) => {
                    rejected.get_or_insert_with(|| {
                        BridgeError::new("STALE_SOURCE", "待授权请求的源码图已更新，请重新发起解读")
                    });
                    continue;
                }
                Err(error) => {
                    rejected.get_or_insert(error);
                    continue;
                }
            };
            candidates.push(request);
        }
        if candidates.is_empty() {
            return Err(rejected.unwrap_or_else(|| BridgeError::new(
                "NO_API_AUTHORIZATION", "当前项目没有等待网络授权的 API 解读。请先在 Atlas 中发起解读；已完成或取消的请求不会重发。"
            )));
        }
        if candidates.len() == 1 {
            return Ok(Some(candidates.remove(0).id));
        }
        if candidates.len() > MAX_PICK_REQUESTS {
            return Err(BridgeError::new(
                "REQUEST_LIMIT",
                "待授权请求超过原生选择器上限，请先在 Atlas 中取消不再需要的请求",
            ));
        }
        // 只列元数据，不把源码摘录或完整问题塞入宿主选择器。选择后仍会复验实时源码与配置。
        let items: Vec<_> = candidates
            .iter()
            .map(|request| {
                let kind = match request.kind.as_str() {
                    "architecture" => "架构梳理",
                    "pattern" => "模式分析",
                    "learn" => "随读学习",
                    "summary" => "阅读摘要",
                    "flow" => "静态流程讲解",
                    "project-architecture" => "项目架构",
                    _ => "源码解读",
                };
                let source = request
                    .anchors
                    .first()
                    .map(|anchor| anchor.path.as_str())
                    .unwrap_or("所选源码");
                // Unicode 码点最多占 4 个 UTF-8 字节；路径最多 192 字节，
                // 连同最长中文标题和分隔符，仍严格小于宿主标签的 256 字节上限。
                let label = format!("{kind} · {}", source.chars().take(48).collect::<String>());
                let suffix = request.id.strip_prefix("request-").unwrap_or(&request.id);
                let description = format!(
                    "{} · 请求 {}",
                    request.created_at,
                    suffix.chars().take(10).collect::<String>()
                );
                PickItem::new(&request.id, &label).description(&description)
            })
            .collect();
        let selected = host::pick("选择当前项目要授权的 AI 解读", &items)?;
        if selected
            .as_ref()
            .is_some_and(|id| !candidates.iter().any(|request| &request.id == id))
        {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "选择结果不属于本次待授权请求",
            ));
        }
        Ok(selected)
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
        let saved = &session.workspace.config.ai;
        let config = if request.kind == ai::overview::KIND {
            ai::overview::api_config(saved).map_err(|_| {
                BridgeError::new(
                    "AI_CONFIG_CHANGED",
                    "Atlas API 配置已变化，请重新生成项目架构。",
                )
            })?
        } else {
            saved.clone()
        };
        if config.mode != "compatible-api"
            || authorization.config_fingerprint != ai::config_fingerprint(&config)
            || request.overview_binding.as_ref().is_some_and(|binding| {
                binding.config_fingerprint != ai::config_fingerprint(&config)
            })
        {
            return Err(BridgeError::new(
                "AI_CONFIG_CHANGED",
                "AI 配置已变化，请重新发起解读",
            ));
        }
        ai::validate_config(&config)?;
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

    fn notify_api_authorization(&self, session: &Session, request: &AiRequest) -> Result<()> {
        let endpoint = ai::normalize_endpoint(&session.workspace.config.ai.endpoint)?;
        let host_name = ai::endpoint_host(&endpoint)?;
        // 绑定本次 Invocation 的窗口；Project::notify 可能投到同项目的另一个窗口。
        // API 成功只表示提交，宿主通知设置仍可能隐藏或丢弃它，不能据此宣称已展示。
        host::notify_with_actions(
            NotificationLevel::Info,
            "Atlas：允许连接模型服务",
            &format!(
                "本次解读尚未发送，将连接 {host_name}。选择“授权并继续”后，由 IDE 按域名确认网络访问，再发送所选源码。\n也可在 IDE 动作搜索执行“{AUTHORIZE_TITLE}”。若未启用按域名询问网络访问（net:ask），请先打开“插件权限”。"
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
        self.notify_api_authorization(session, &request)?;
        Ok(
            json!({"status":"submitted","visibility":"unknown","requestId":id,
            "projectId":session.workspace.config.project_id,"authorizationCommand":AUTHORIZE_TITLE}),
        )
    }

    /// 只打开动作搜索，不传未被宿主支持的预填参数，也不代用户执行授权命令。
    pub(super) fn open_authorization_actions(
        &self,
        session: &Session,
        project: &Project,
        id: &str,
    ) -> Result<Value> {
        let request = self.pending_api_request(session, id)?;
        self.api_authorization_context(session, project, &request)?;
        host::execute_command("navigate.findAction", None).map_err(|error| BridgeError::new(
            "AUTHORIZATION_ACTIONS_UNAVAILABLE",
            format!("无法打开 IDE 动作搜索：{error}。本次请求仍在等待授权；请手动打开 IDE 动作搜索并执行“{AUTHORIZE_TITLE}”。")
        ))?;
        Ok(
            json!({"status":"requested","authorizationCommand":AUTHORIZE_TITLE,
            "requestId":id,"projectId":session.workspace.config.project_id}),
        )
    }

    /// 这是用户显式请求的切换动作，宿主可能打开、聚焦或隐藏已有通知中心。
    pub(super) fn open_notification_center(&self, session: &Session) -> Result<Value> {
        host::execute_command("view.notifications", None).map_err(|error| BridgeError::new(
            "NOTIFICATION_CENTER_UNAVAILABLE",
            format!("无法切换通知中心：{error}。本次请求仍在等待授权；也可在 IDE 动作搜索执行“{AUTHORIZE_TITLE}”。")
        ))?;
        Ok(
            json!({"status":"requested","mayToggle":true,"projectId":session.workspace.config.project_id}),
        )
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
            config_fingerprint: ai::config_fingerprint(&ai::request_config(
                &session.workspace.config.ai,
                &request.kind,
            )?),
        });
        item.error = Some(message.into());
        let waiting = item.clone();
        self.commit(session, project, next, session.workspace.revision)?;
        if show_notice && let Err(error) = self.notify_api_authorization(session, &waiting) {
            session.warnings.push(format!(
                "授权通知暂不可用；可在 IDE 动作搜索执行“{AUTHORIZE_TITLE}”：{}",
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
        let request_task = host::begin_task(
            if request.kind == ai::overview::KIND {
                "Atlas：继续生成项目架构图"
            } else {
                "Atlas：继续 AI 解读"
            },
            true,
        );
        if session.dirty {
            self.refresh(session, project)?;
        }
        let context = self.api_authorization_context(session, project, &request)?;
        if request_task.is_cancelled() {
            self.ai_cancel(session, project, id)?;
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "AI 解读已取消，尚未发送模型请求",
            ));
        }
        let config = ai::request_config(&session.workspace.config.ai, &request.kind)?;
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
        if request_task.is_cancelled() {
            self.ai_cancel(session, project, id)?;
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "AI 解读已取消，尚未发送模型请求",
            ));
        }
        request_task.report(0, Some(1), Some("正在连接模型服务"));
        let launched =
            ai::StreamJob::open(&session.root, &config, &context).map_err(BridgeError::from);
        if request_task.is_cancelled() {
            drop(launched);
            self.ai_cancel(session, project, id)?;
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "AI 解读已取消，已停止接收模型响应",
            ));
        }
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
