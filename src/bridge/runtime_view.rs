//! Transient UI state for iframe reloads. Never writes WorkspaceData or project files.
use super::*;

pub(super) const MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct UiState {
    pub selected_edge_id: Option<String>,
    pub highlight_edge_kind: Option<String>,
    pub inspector: String,
    pub inspector_open: bool,
    pub canvas_maximized: bool,
    pub graph_selection: Vec<String>,
    pub list_override: Option<bool>,
    pub navigation_collapsed: Vec<String>,
    pub reading_id: Option<String>,
    pub active_note_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Captured {
    pub project_id: String,
    pub project_root: String,
    pub expected_snapshot_id: String,
    pub view: ViewState,
    pub view_dirty: bool,
    pub ui: UiState,
}

#[derive(Clone, Default)]
pub(super) struct Cache {
    client: Option<String>,
    sequence: u64,
    retired: Vec<String>,
    captured: Option<Captured>,
}

impl Cache {
    pub(super) fn activate(&mut self, payload: &Value) -> Result<()> {
        let Some(raw) = payload.get("runtimeClientId") else {
            return Ok(());
        };
        let client = client_id(raw)?;
        if self.client.as_deref() == Some(client) {
            return Ok(());
        }
        if self.retired.iter().any(|old| old == client) {
            return Err(invalid("RUNTIME_VIEW_STALE", "旧页面不能恢复当前视图会话"));
        }
        if let Some(old) = self.client.replace(client.into()) {
            self.retired.push(old);
            // Only the active iframe can reach this channel: the host also
            // checks e.source against its current frame before dispatch.
            if self.retired.len() > 16 {
                self.retired.remove(0);
            }
        }
        self.sequence = 0;
        Ok(())
    }

    pub(super) fn payload(&self, session: &Session) -> Option<&Captured> {
        self.captured.as_ref().filter(|value| {
            value.project_id == session.workspace.config.project_id
                && value.project_root == session.root
                && value.expected_snapshot_id == snapshot(session)
        })
    }

    pub(super) fn stage(&self, session: &Session, payload: &Value) -> Result<Self> {
        let object = payload
            .as_object()
            .ok_or_else(|| invalid("INVALID_VIEW", "视图状态必须是对象"))?;
        if object.keys().any(|key| {
            !matches!(
                key.as_str(),
                "projectId"
                    | "projectRoot"
                    | "expectedSnapshotId"
                    | "runtimeClientId"
                    | "viewSequence"
                    | "view"
                    | "viewDirty"
                    | "ui"
                    | "mode"
            )
        }) {
            return Err(invalid(
                "INVALID_REQUEST",
                "临时视图不接受命令、窗口目标或未知字段",
            ));
        }
        if serde_json::to_vec(payload)
            .map_err(|_| invalid("INVALID_VIEW", "视图状态无法编码"))?
            .len()
            > MAX_BYTES
        {
            return Err(invalid(
                "RUNTIME_VIEW_LIMIT",
                "临时视图超过 512 KiB，未切换窗口",
            ));
        }
        let project_id = text(payload, "projectId");
        let root = payload
            .get("projectRoot")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("PROJECT_CONTEXT_REQUIRED", "临时视图缺少项目根目录"))?;
        if project_id != session.workspace.config.project_id || normalize_root(root) != session.root
        {
            return Err(invalid("PROJECT_MISMATCH", "临时视图属于另一个项目"));
        }
        let expected = payload
            .get("expectedSnapshotId")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("SNAPSHOT_REQUIRED", "临时视图缺少源码快照"))?;
        if expected != snapshot(session) {
            return Err(invalid(
                "STALE_SOURCE",
                "临时视图的源码快照已过期，未切换窗口",
            ));
        }
        let client = client_id(payload.get("runtimeClientId").unwrap_or(&Value::Null))?;
        if self
            .client
            .as_deref()
            .is_some_and(|active| active != client)
            || self.retired.iter().any(|old| old == client)
        {
            return Err(invalid("RUNTIME_VIEW_STALE", "临时视图来自已经离开的页面"));
        }
        let sequence = payload
            .get("viewSequence")
            .and_then(Value::as_u64)
            .filter(|sequence| *sequence > 0 && *sequence <= 9_007_199_254_740_991)
            .ok_or_else(|| invalid("INVALID_VIEW", "临时视图序号无效"))?;
        if self.client.as_deref() == Some(client) && sequence <= self.sequence {
            return Err(invalid(
                "RUNTIME_VIEW_STALE",
                "较早的临时视图不能覆盖新状态",
            ));
        }
        let raw_view = payload
            .get("view")
            .ok_or_else(|| invalid("INVALID_VIEW", "缺少阅读视图"))?;
        let view: ViewState = decode(raw_view.clone())?;
        validate_view(&view)?;
        let ui: UiState = decode(payload.get("ui").cloned().unwrap_or_else(|| json!({})))?;
        if !["", "source", "analysis", "notes"].contains(&ui.inspector.as_str())
            || ui.navigation_collapsed.len() > 32
            || !ui.navigation_collapsed.iter().all(|id| valid_id(id))
            || ui.reading_id.as_ref().is_some_and(|id| !valid_id(id))
            || ui.active_note_id.as_ref().is_some_and(|id| !valid_id(id))
            || ui.graph_selection.len() > 6000
            || !ui.graph_selection.iter().all(|id| valid_id(id))
            || ui.selected_edge_id.as_ref().is_some_and(|id| !valid_id(id))
            || ui
                .highlight_edge_kind
                .as_ref()
                .is_some_and(|id| !valid_id(id))
        {
            return Err(invalid("INVALID_VIEW", "临时选择或阅读面板状态无效"));
        }
        let view_dirty = payload
            .get("viewDirty")
            .and_then(Value::as_bool)
            .ok_or_else(|| invalid("INVALID_VIEW", "临时视图缺少保存状态"))?;
        let mut next = self.clone();
        next.client = Some(client.into());
        next.sequence = sequence;
        next.captured = Some(Captured {
            project_id,
            project_root: session.root.clone(),
            expected_snapshot_id: expected.into(),
            view,
            view_dirty,
            ui,
        });
        Ok(next)
    }
}

fn invalid(code: &str, message: &str) -> BridgeError {
    BridgeError::new(code, message)
}
fn client_id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 96
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .ok_or_else(|| invalid("INVALID_VIEW", "临时视图页面身份无效"))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256
}
fn snapshot(session: &Session) -> &str {
    session
        .graph
        .as_ref()
        .map_or("", |graph| graph.snapshot_id.as_str())
}
fn validate_view(view: &ViewState) -> Result<()> {
    if !view.zoom.is_finite()
        || !(0.000001..=3.0).contains(&view.zoom)
        || !view.pan_x.is_finite()
        || !view.pan_y.is_finite()
        || view.pan_x.abs() > 100_000_000.0
        || view.pan_y.abs() > 100_000_000.0
        || view.path.len() > 1000
        || view.expanded.len() > 6000
        || view.pinned.len() > 6000
        || view.hidden.len() > 6000
        || view.node_positions.len() > 6000
        || view.query.len() > 4096
        || view.filters.len() > 64
        || view.filters.iter().any(|filter| filter.len() > 4096)
        || !["overview", "map", "records"].contains(&view.tab.as_str())
        || view.selected_node.as_ref().is_some_and(|id| !valid_id(id))
        || view.focused_node.as_ref().is_some_and(|id| !valid_id(id))
        || view
            .expanded
            .iter()
            .chain(&view.path)
            .chain(&view.pinned)
            .chain(&view.hidden)
            .any(|id| !valid_id(id))
    {
        return Err(invalid("INVALID_VIEW", "临时视图数值或大小超出范围"));
    }
    // Coordinates and widths are decoded as numbers; reject oversized or
    // non-finite values before returning the checkpoint to another document.
    let numbers = serde_json::to_value((&view.node_positions, &view.panel_widths))
        .map_err(|_| invalid("INVALID_VIEW", "临时布局无法编码"))?;
    fn finite(value: &Value) -> bool {
        match value {
            Value::Number(value) => value
                .as_f64()
                .is_some_and(|value| value.is_finite() && value.abs() <= 100_000_000.0),
            Value::Array(values) => values.iter().all(finite),
            Value::Object(values) => values.values().all(finite),
            _ => false,
        }
    }
    if !finite(&numbers) || view.node_positions.keys().any(|id| !valid_id(id)) {
        return Err(invalid("INVALID_VIEW", "临时布局坐标无效"));
    }
    Ok(())
}
