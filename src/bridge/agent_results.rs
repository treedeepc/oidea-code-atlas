//! IDE Agent 回传通道：只读取当前项目的固定派生文件，所有结果复用统一身份与源码校验。
use super::*;
use sha2::{Digest, Sha256};

const MAX_CHECKS: usize = 300;
const CHECKS_PER_TICK: usize = 4;
const RECEIVE_WINDOW: Duration = Duration::from_secs(10 * 60);

pub(super) struct HostReceiver {
    started: Instant,
    checked: Instant,
    remaining: usize,
    digest: Option<String>,
    rejected_digest: Option<String>,
    pub(super) paused: bool,
    pub(super) context_received: bool,
    pub(super) message: Option<String>,
}
impl Default for HostReceiver {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            checked: Instant::now(),
            remaining: MAX_CHECKS,
            digest: None,
            rejected_digest: None,
            paused: false,
            context_received: false,
            message: None,
        }
    }
}

impl AtlasBridge {
    pub(super) fn host_result_state(&self, session: &Session) -> Value {
        let values: BTreeMap<_, _> = self
            .host_receivers
            .iter()
            .filter(|((root, _), _)| root == &session.root)
            .map(|((_, id), receiver)| {
                (
                    id,
                    json!({
                        "status":if receiver.paused { "paused" } else { "polling" },
                        "message":receiver.message
                    }),
                )
            })
            .collect();
        json!(values)
    }

    fn register_host_receivers(&mut self, session: &Session) {
        let pending: BTreeSet<_> = session
            .workspace
            .requests
            .iter()
            .filter(|request| {
                request.status == "handed-off"
                    && request.project_id == session.workspace.config.project_id
                    && !self
                        .cancelled_requests
                        .contains(&(session.root.clone(), request.id.clone()))
            })
            .map(|request| request.id.clone())
            .collect();
        self.host_receivers
            .retain(|(root, id), _| root != &session.root || pending.contains(id));
        for id in pending {
            self.host_receivers
                .entry((session.root.clone(), id))
                .or_default();
        }
    }

    pub(super) fn ensure_host_receivers(&mut self, session: &Session) -> Result<()> {
        self.register_host_receivers(session);
        self.schedule_host_results(session)
    }

    pub(super) fn schedule_host_results(&mut self, session: &Session) -> Result<()> {
        let timer = ai::host_result_timer(&session.workspace.config.project_id);
        if self
            .host_receivers
            .iter()
            .any(|((root, _), r)| root == &session.root && !r.paused)
        {
            if let Err(error) = host::schedule(&timer, 2000) {
                // 初次启动、恢复与定时续约使用同一失败路径，不能显示实际未运行的轮询。
                for ((root, _), receiver) in &mut self.host_receivers {
                    if root == &session.root && !receiver.paused {
                        receiver.paused = true;
                        receiver.message =
                            Some("自动接收暂不可用，可手动检查结果或粘贴回复。".into());
                    }
                }
                return Err(error.into());
            }
        } else {
            host::cancel_schedule(&timer);
        }
        Ok(())
    }

    fn refresh_for_host_result(&mut self, session: &mut Session, project: &Project) -> Result<()> {
        if !session.dirty && session.graph.is_some() && session.status != "catalog" {
            return Ok(());
        }
        // 只有之前已经由用户发起且仍等待 IDE Agent 回执的请求，
        // 才允许在重载后恢复“那一份源码”的验证图；ready 本身仍只列目录。
        // 多文件/多范围来源不能偷偷变成全项目扫描，保持待接收并提示用户核对。
        if (session.dirty || session.graph.is_none())
            && let Err(error) = self.refresh(session, project)
        {
            for ((root, _), receiver) in &mut self.host_receivers {
                if root == &session.root && !receiver.paused {
                    receiver.paused = true;
                    receiver.message =
                        Some("源码同步失败；请重新分析后检查结果，或保留回复稍后接收。".into());
                }
            }
            host::cancel_schedule(&ai::host_result_timer(&session.workspace.config.project_id));
            let _ = self.post(None, "state", self.state(session));
            return Err(error);
        }
        let pending: Vec<_> = session
            .workspace
            .requests
            .iter()
            .filter(|r| {
                r.status == "handed-off" && r.project_id == session.workspace.config.project_id
            })
            .collect();
        let paths: BTreeSet<_> = pending
            .iter()
            .flat_map(|r| r.anchors.iter().map(|anchor| anchor.path.clone()))
            .collect();
        if paths.len() == 1 && !pending.is_empty() {
            let path = paths.iter().next().expect("one path");
            let selection = AnalysisSelection {
                kind: "file".into(),
                path: path.clone(),
                label: path.clone(),
            };
            // 复用与“分析此文件”一致的有界源码读取、排除项和缓存校验。
            // 即使成功，accept_result 仍逐项验证原 graphSnapshotId 和锚点哈希。
            self.analyze_demand_selection(session, project, &selection)?;
        }
        Ok(())
    }

    fn host_request(&self, session: &Session, id: &str) -> Result<AiRequest> {
        let request = session
            .workspace
            .requests
            .iter()
            .find(|request| request.id == id)
            .cloned()
            .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "没有匹配的 Atlas 请求"))?;
        if request.project_id != session.workspace.config.project_id {
            return Err(BridgeError::new("PROJECT_MISMATCH", "请求不属于当前项目"));
        }
        if request.status == "cancelled"
            || self
                .cancelled_requests
                .contains(&(session.root.clone(), request.id.clone()))
        {
            return Err(BridgeError::new(
                "REQUEST_CANCELLED",
                "Atlas 已停止接收此请求",
            ));
        }
        if !matches!(request.status.as_str(), "handed-off" | "completed") {
            return Err(BridgeError::new(
                "REQUEST_NOT_ACTIVE",
                "此请求不接收 IDE Agent 结果",
            ));
        }
        Ok(request)
    }

    pub(super) fn ai_import_result(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        if revision(payload)? != session.workspace.revision {
            return Err(BridgeError::new(
                "STALE_REVISION",
                "阅读记录已更新，请刷新后接收；粘贴内容会保留",
            ));
        }
        let id = required(payload, "requestId")?;
        let request = self.host_request(session, id)?;
        let submission = ai::parse_submission(required(payload, "resultText")?, &request, true)?;
        if submission.request_id != request.id {
            return Err(BridgeError::new(
                "REQUEST_MISMATCH",
                "回复属于另一条请求，请在对应卡片接收",
            ));
        }
        // 只刷新源码事实，不重新运行 Agent；结果仍必须匹配原请求的快照和全部锚点。
        self.refresh_for_host_result(session, project)?;
        let record = self.accept_result(session, project, &submission, "host-agent")?;
        let mut state = self.state(session);
        state["analysis"] = json!(record);
        state["request"] = json!(session.workspace.requests.iter().find(|r| r.id == id));
        Ok(state)
    }

    pub(super) fn ai_check_result(
        &mut self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        let id = required(payload, "requestId")?;
        let request = self.host_request(session, id)?;
        if request.status == "handed-off" {
            let key = (session.root.clone(), id.to_string());
            let context_received = self
                .host_receivers
                .get(&key)
                .is_some_and(|r| r.context_received);
            self.host_receivers.insert(
                key,
                HostReceiver {
                    context_received,
                    ..Default::default()
                },
            );
        }
        self.refresh_for_host_result(session, project)?;
        // 用户明确检查时允许立即解析完整 JSON；后台轮询则等待连续两次相同字节。
        let result = self.read_host_result(session, project, id, false);
        if let Err(error) = self.schedule_host_results(session) {
            session.warnings.push(format!(
                "自动接收暂不可用，可继续手动检查：{}",
                error.message
            ));
        }
        let check = result?;
        let mut state = self.state(session);
        state["resultCheck"] = check;
        Ok(state)
    }

    fn read_host_result(
        &mut self,
        session: &mut Session,
        project: &Project,
        id: &str,
        wait_stable: bool,
    ) -> Result<Value> {
        let request = self.host_request(session, id)?;
        if request.status == "completed" {
            return Ok(json!({"status":"accepted","message":"此请求的结果已保存"}));
        }
        let key = (session.root.clone(), request.id.clone());
        // 必须使用主项目绝对路径，避免宿主相对路径解析回退到其它工作区成员。
        let path = format!(
            "{}/{}",
            session.root.trim_end_matches('/'),
            ai::host_result_path(&request.id)
        );
        let stat = match project.stat(&path) {
            Ok(stat) => stat,
            Err(Error::NotFound(_)) => {
                if let Some(receiver) = self.host_receivers.get_mut(&key) {
                    receiver.digest = None;
                    receiver.rejected_digest = None;
                    receiver.message = None;
                }
                return Ok(
                    json!({"status":"missing","message":"尚未收到结果文件；若 IDE 对话已结束，可粘贴回复接收"}),
                );
            }
            Err(error) => return Err(error.into()),
        };
        if stat.kind != FileKind::File {
            return Err(BridgeError::new(
                "INVALID_AI_RESULT_FILE",
                "结果路径必须是普通文件",
            ));
        }
        if stat.size == 0 {
            if let Some(receiver) = self.host_receivers.get_mut(&key) {
                receiver.digest = None;
                receiver.rejected_digest = None;
                receiver.message = None;
            }
            return Ok(
                json!({"status":"missing","message":"尚未收到结果；若 IDE 对话已结束，可粘贴回复接收"}),
            );
        }
        if stat.size > MAX_INPUT_BYTES as u64 {
            return Err(BridgeError::new(
                "AI_RESULT_LIMIT",
                "结果文件超过 1 MiB，请缩小分析结果",
            ));
        }
        // read_file 会优先返回未保存编辑器缓冲区；此处只接收实际落盘的文件。
        let bytes = project.read_bytes(&path)?;
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(BridgeError::new("AI_RESULT_LIMIT", "结果文件超过 1 MiB"));
        }
        let after = project.stat(&path)?;
        if bytes.len() as u64 != stat.size
            || after.size != stat.size
            || after.modified != stat.modified
            || after.kind != FileKind::File
        {
            return Ok(json!({"status":"pending","message":"结果文件仍在写入，请稍后检查"}));
        }
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let receiver = self.host_receivers.entry(key.clone()).or_default();
        if wait_stable && receiver.digest.as_ref() != Some(&digest) {
            receiver.digest = Some(digest);
            receiver.rejected_digest = None;
            receiver.message = None;
            return Ok(json!({"status":"pending","message":"已发现结果文件，正在等待写入稳定"}));
        }
        if wait_stable && receiver.rejected_digest.as_ref() == Some(&digest) {
            return Ok(json!({"status":"pending","message":receiver.message}));
        }
        let decoded = String::from_utf8(bytes)
            .map_err(|_| BridgeError::new("INVALID_AI_RESULT", "结果文件不是有效 UTF-8"))
            .and_then(|text| {
                ai::parse_submission(&text, &request, false).map_err(BridgeError::from)
            });
        let submission = match decoded {
            Ok(submission) => submission,
            Err(error) if wait_stable => {
                // 半写入或暂时错误不改变请求状态；相同坏内容不在每个 tick 重复解析。
                let receiver = self.host_receivers.get_mut(&key).expect("receiver exists");
                receiver.rejected_digest = Some(digest);
                receiver.message = Some(format!(
                    "结果文件尚不能接收：{}；可等待写入完成或粘贴回复",
                    error.message
                ));
                return Ok(json!({"status":"pending","message":receiver.message}));
            }
            Err(error) => return Err(error),
        };
        if submission.request_id != request.id {
            return Err(BridgeError::new(
                "REQUEST_MISMATCH",
                "结果文件中的请求与固定接收路径不匹配",
            ));
        }
        if session.dirty {
            return Ok(json!({"status":"pending","message":"正在等待源码地图同步，结果暂未保存"}));
        }
        self.accept_result(session, project, &submission, "host-agent")?;
        // 文件保留为原始回执；只有统一提交成功才停止扫描，失败时仍可重试。
        Ok(json!({"status":"accepted","message":"IDE Agent 的解读结果已保存"}))
    }

    pub(super) fn tick_host_results(
        &mut self,
        session: &mut Session,
        project: &Project,
    ) -> Result<()> {
        let before = self.host_result_state(session);
        // 宿主可回收空闲 Wasm；保留的 timer 唤醒时必须从持久请求重建接收器。
        self.register_host_receivers(session);
        for ((root, _), receiver) in &mut self.host_receivers {
            if root == &session.root
                && !receiver.paused
                && (receiver.remaining == 0 || receiver.started.elapsed() >= RECEIVE_WINDOW)
            {
                receiver.paused = true;
                receiver.message = Some(
                    "自动接收已暂停；可检查结果或粘贴回复。此状态不代表 IDE Agent 已停止。".into(),
                );
            }
        }
        if !self
            .host_receivers
            .iter()
            .any(|((root, _), r)| root == &session.root && !r.paused)
        {
            self.schedule_host_results(session)?;
            if before != self.host_result_state(session) {
                self.post(None, "state", self.state(session))?;
            }
            return Ok(());
        }
        self.refresh_for_host_result(session, project)?;
        // 每轮最多读四个 1 MiB 文件，按上次检查时间轮转，缺文件不会饿死后面的请求。
        let mut pending: Vec<_> = self
            .host_receivers
            .iter()
            .filter(|((root, _), receiver)| root == &session.root && !receiver.paused)
            .map(|((_, id), receiver)| (id.clone(), receiver.checked))
            .collect();
        pending.sort_by_key(|(_, checked)| *checked);
        for (id, _) in pending.into_iter().take(CHECKS_PER_TICK) {
            let key = (session.root.clone(), id.clone());
            if let Some(receiver) = self.host_receivers.get_mut(&key) {
                receiver.checked = Instant::now();
                receiver.remaining = receiver.remaining.saturating_sub(1);
            }
            if let Err(error) = self.read_host_result(session, project, &id, true)
                && let Some(receiver) = self.host_receivers.get_mut(&key)
            {
                receiver.message = Some(format!("结果尚未接收：{}", error.message));
                // 来源、取消或版本不匹配只能由用户处理；不能反复尝试把旧结果写入新版本。
                receiver.paused = matches!(
                    error.code.as_str(),
                    "STALE_SOURCE"
                        | "PROJECT_MISMATCH"
                        | "REQUEST_MISMATCH"
                        | "REQUEST_CANCELLED"
                        | "INVALID_CITATION"
                        | "AI_RESULT_LIMIT"
                        | "INVALID_AI_RESULT_FILE"
                );
            }
        }
        let scheduled = self.schedule_host_results(session);
        if before != self.host_result_state(session) {
            self.post(None, "state", self.state(session))?;
        }
        scheduled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn session(root: &str, id: &str) -> Session {
        Session {
            root: root.into(),
            workspace: WorkspaceData {
                schema_version: SCHEMA_VERSION,
                config: AtlasConfig {
                    project_id: id.into(),
                    ..Default::default()
                },
                requests: vec![AiRequest {
                    id: format!("request-{id}"),
                    project_id: id.into(),
                    status: "handed-off".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            graph: Some(Graph::default()),
            warnings: vec![],
            status: "ready".into(),
            dirty: false,
            settings_refresh_pending: false,
            runtime_view: crate::bridge::runtime_view::Cache::default(),
            progress: None,
            staging_graph: None,
            analysis_task: None,
            analysis_mode: "on-demand".into(),
            demand: demand::DemandState::default(),
            scope_analysis: None,
            archive: None,
        }
    }

    #[test]
    fn receiver_timeout_is_not_agent_failure_and_other_project_continues() {
        let host = MockHost::install().with_capabilities(&["project.read", "events"]);
        host.set_project_root(Some("/window-a"));
        let mut bridge = AtlasBridge::default();
        let mut a = session("/window-a", "a");
        let b = session("/window-b", "b");
        bridge.ensure_host_receivers(&a).unwrap();
        bridge.ensure_host_receivers(&b).unwrap();
        bridge
            .host_receivers
            .get_mut(&(a.root.clone(), "request-a".into()))
            .unwrap()
            .remaining = 0;
        let invocation = host.invocation();
        let project = invocation.project().unwrap();
        bridge.tick_host_results(&mut a, &project).unwrap();
        assert_eq!(
            bridge.host_result_state(&a)["request-a"]["status"],
            "paused"
        );
        assert_eq!(a.workspace.requests[0].status, "handed-off");
        assert!(!host.timers().contains_key(&ai::host_result_timer("a")));
        assert!(host.timers().contains_key(&ai::host_result_timer("b")));
        assert_eq!(
            bridge.host_result_state(&b)["request-b"]["status"],
            "polling"
        );
    }

    #[test]
    fn receiver_schedule_failure_does_not_pretend_to_be_polling() {
        let _host = MockHost::install().with_capabilities(&["project.read"]);
        for index in 0..16 {
            host::schedule(&format!("occupied-{index}"), 2000).unwrap();
        }
        let mut bridge = AtlasBridge::default();
        let a = session("/project", "a");
        assert!(bridge.ensure_host_receivers(&a).is_err());
        assert_eq!(
            bridge.host_result_state(&a)["request-a"]["status"],
            "paused"
        );
        assert!(
            bridge.host_result_state(&a)["request-a"]["message"]
                .as_str()
                .unwrap()
                .contains("手动")
        );
    }
    #[test]
    fn receiver_refresh_failure_pauses_timer_and_explicit_retry() {
        let host = MockHost::install().with_capabilities(&["events"]);
        let mut bridge = AtlasBridge::default();
        let mut a = session("/project", "a");
        a.dirty = true;
        bridge.ensure_host_receivers(&a).unwrap();
        let invocation = host.invocation();
        let project = invocation.project().unwrap();
        assert!(bridge.tick_host_results(&mut a, &project).is_err());
        assert_eq!(
            bridge.host_result_state(&a)["request-a"]["status"],
            "paused"
        );
        assert!(!host.timers().contains_key(&ai::host_result_timer("a")));
        assert!(
            bridge
                .ai_check_result(&mut a, &project, &json!({"requestId":"request-a"}))
                .is_err()
        );
        assert_eq!(
            bridge.host_result_state(&a)["request-a"]["status"],
            "paused"
        );
        assert!(!host.timers().contains_key(&ai::host_result_timer("a")));
        assert_eq!(a.workspace.requests[0].status, "handed-off");
    }
}
