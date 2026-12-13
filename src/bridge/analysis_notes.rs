//! 从已保存的 AI 解读另建学习笔记；引用始终保留解读当时的源码版本。
use super::*;

impl AtlasBridge {
    pub(super) fn save_analysis_note(
        &self,
        session: &mut Session,
        project: &Project,
        payload: &Value,
    ) -> Result<Value> {
        let expected = revision(payload)?;
        // 此入口只创建笔记，网页不能替换可信来源，也不能借此覆盖已有笔记。
        if ["noteId", "nodeId", "anchor", "anchors"]
            .iter()
            .any(|key| payload.get(*key).is_some())
        {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "添加解读笔记只接受原解读及来源序号，不能指定笔记标识或替换源码锚点",
            ));
        }
        if payload
            .get("status")
            .is_some_and(|status| status.as_str() != Some("draft"))
        {
            return Err(BridgeError::new(
                "INVALID_REQUEST",
                "AI 解读添加到笔记时必须保留为待核对草稿",
            ));
        }
        let analysis_id = required(payload, "analysisId")?;
        let analysis = session
            .workspace
            .analyses
            .iter()
            .find(|analysis| analysis.id == analysis_id)
            .ok_or_else(|| BridgeError::new("ANALYSIS_NOT_FOUND", "原解读尚未保存或已不存在"))?;
        if !matches!(analysis.status.as_str(), "saved" | "historical") {
            return Err(BridgeError::new(
                "ANALYSIS_NOT_SAVED",
                "请先保存完整解读，再添加到笔记",
            ));
        }
        let request = session
            .workspace
            .requests
            .iter()
            .find(|request| request.id == analysis.request_id)
            .ok_or_else(|| BridgeError::new("REQUEST_NOT_FOUND", "原解读缺少匹配的请求记录"))?;
        if request.status != "completed" {
            return Err(BridgeError::new(
                "REQUEST_NOT_COMPLETED",
                "原解读请求尚未完成，不能添加到笔记",
            ));
        }
        let project_id = &session.workspace.config.project_id;
        if request.project_id != *project_id
            || analysis
                .anchors
                .iter()
                .any(|anchor| anchor.project_id != *project_id)
        {
            return Err(BridgeError::new(
                "PROJECT_MISMATCH",
                "原解读及其源码引用必须属于当前项目",
            ));
        }
        if request.result_id.as_deref() != Some(analysis.id.as_str())
            || request.kind != analysis.kind
            || request.graph_snapshot_id != analysis.graph_snapshot_id
            || request.scope_binding != analysis.scope_binding
            || analysis.anchors.is_empty()
            || analysis
                .anchors
                .iter()
                .any(|anchor| !request.anchors.contains(anchor))
        {
            return Err(BridgeError::new(
                "ANALYSIS_SOURCE_MISMATCH",
                "原解读与完成请求的来源不一致，未保存笔记",
            ));
        }
        let source_index = payload
            .get("sourceIndex")
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| BridgeError::new("INVALID_REQUEST", "来源序号必须是非负整数"))?;
        let anchor = analysis
            .anchors
            .get(source_index)
            .cloned()
            .ok_or_else(|| BridgeError::new("SOURCE_NOT_FOUND", "所选来源不属于原解读"))?;
        let origin = format!("ai-analysis:{}", analysis.id);
        let mut next = session.workspace.clone();
        // 历史解读和第三方库可保留旧锚点；这里不校验或改绑当前文件，
        // 普通 save-note 的当前源码校验及显式迁移规则仍然独立生效。
        let note = notes::save_note(
            &mut next,
            anchor,
            notes::NoteInput {
                note_id: None,
                title: text(payload, "title"),
                body: text(payload, "body"),
                status: "draft".into(),
                tags: strings(payload, "tags")?,
                scope: text_or(payload, "scope", "project-usage"),
                author: text_or(payload, "author", "user"),
                created_at: time_text(payload),
            },
        )?;
        // 新建笔记必有首修订；追溯原解读可读取它保留的全部引用，而非只看当前绑定。
        let revision = next
            .notes
            .iter_mut()
            .find(|saved| saved.id == note.id)
            .and_then(|saved| saved.revisions.first_mut())
            .ok_or_else(|| BridgeError::new("INVALID_NOTE", "新笔记缺少正文修订"))?;
        revision.origin = origin;
        self.commit(session, project, next, expected)?;
        let mut state = self.state(session);
        state["createdNoteId"] = json!(note.id);
        self.post(None, "state", state.clone())?;
        Ok(state)
    }
}
