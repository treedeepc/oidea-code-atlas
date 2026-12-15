//! Explicit MCP surface for the live Atlas workspace. Private MCP snapshots never enter here.
use super::*;

pub(super) fn schema(tool: &str) -> Option<&'static str> {
    match tool {
        "atlas_workspace" => Some(include_str!("../mcp/schemas/workspace.schema.json")),
        "atlas_analysis" => Some(include_str!("../mcp/schemas/analysis.schema.json")),
        "atlas_graph" => Some(include_str!("../mcp/schemas/graph.schema.json")),
        "atlas_navigation" => Some(include_str!("../mcp/schemas/navigation.schema.json")),
        "atlas_records" => Some(include_str!("../mcp/schemas/records.schema.json")),
        "atlas_project" => Some(include_str!("../mcp/schemas/project.schema.json")),
        "atlas_assistant" => Some(include_str!("../mcp/schemas/assistant.schema.json")),
        _ => None,
    }
}
fn invalid(msg: &str) -> BridgeError {
    BridgeError::new("INVALID_REQUEST", msg)
}
fn encode(value: Value) -> Result<String> {
    let output = value.to_string();
    if output.len() > 3 * 1024 * 1024 {
        return Err(BridgeError::new(
            "RESULT_LIMIT",
            "响应超过 3 MiB，请缩小查询或减小 limit",
        ));
    }
    Ok(output)
}

fn page<T: Serialize>(items: impl Iterator<Item = T>, p: &Value) -> Result<Value> {
    let offset = p["offset"].as_u64().unwrap_or(0) as usize;
    let limit = p["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut next = None;
    for item in items.skip(offset) {
        if rows.len() == limit {
            next = Some(offset + rows.len());
            break;
        }
        let value = serde_json::to_value(item).map_err(|e| invalid(&e.to_string()))?;
        bytes += value.to_string().len();
        if bytes > 2 * 1024 * 1024 && !rows.is_empty() {
            next = Some(offset + rows.len());
            break;
        }
        rows.push(value);
    }
    Ok(json!({"items":rows,"nextOffset":next}))
}

fn summary(s: &Session) -> Value {
    json!({"projectId":s.workspace.config.project_id,"snapshotId":s.graph.as_ref().map(|g|&g.snapshot_id),
        "revision":s.workspace.revision,"stale":s.dirty||s.settings_refresh_pending,
        "analysisMode":s.analysis_mode,"status":s.status})
}

impl AtlasBridge {
    pub(super) fn workspace_tool(
        &mut self,
        tool: &str,
        schema: &str,
        mut p: Value,
        ctx: &Invocation,
    ) -> Result<String> {
        // Use the same closed operation list as the published schema, including for direct provider calls.
        let spec: Value = serde_json::from_str(schema).map_err(|_| invalid("无效工具定义"))?;
        let action = required(&p, "action")?.to_owned();
        if !spec["properties"]["action"]["enum"]
            .as_array()
            .is_some_and(|ops| ops.contains(&p["action"]))
            || p.as_object()
                .is_none_or(|o| o.keys().any(|k| spec["properties"].get(k).is_none()))
        {
            return Err(invalid("此工具不支持该操作或参数"));
        }
        let project = ctx.project().ok_or_else(|| invalid("请先打开项目"))?;
        let root = normalize_root(&project.root()?);
        let id = required(&p, "projectId")?;
        if let Some(session) = self.sessions.get(&root) {
            if id != session.workspace.config.project_id {
                return Err(BridgeError::new("PROJECT_MISMATCH", "项目标识不匹配"));
            }
            if let Some(expected) = p.get("expectedSnapshotId") {
                if session
                    .graph
                    .as_ref()
                    .is_none_or(|g| expected != &g.snapshot_id)
                {
                    return Err(BridgeError::new(
                        "STALE_SOURCE",
                        "画布快照已变化，请重新读取 status",
                    ));
                }
            }
            if p.get("expectedRevision").is_some() && revision(&p)? != session.workspace.revision {
                return Err(BridgeError::new(
                    "STALE_REVISION",
                    "成果修订已变化，请重新读取 status",
                ));
            }
            if tool == "atlas_graph" || tool == "atlas_workspace" {
                let mut response = summary(session);
                response["data"] = if tool == "atlas_graph" {
                    required(&p, "expectedSnapshotId")?;
                    traverse(self.current_graph(session)?, &action, &p)?
                } else {
                    self.read_workspace(session, &project, &action, &p)?
                };
                return encode(response);
            }
        } else if action != "initialize" {
            return Err(BridgeError::new(
                "NO_WORKSPACE",
                "请先调用 atlas_analysis 的 initialize",
            ));
        } else {
            self.mcp
                .call("atlas_status", &json!({"projectId":id}), &project, None)?;
        }
        if matches!(action.as_str(), "open" | "focus-current") {
            let message = self.command(&action, ctx)?;
            let mut response = summary(
                self.sessions
                    .get(&root)
                    .ok_or_else(|| invalid("工作区已关闭"))?,
            );
            response["data"] = json!({"requested":true,"message":message});
            return encode(response);
        }
        if matches!(
            action.as_str(),
            "analyze-current" | "save-analysis-note" | "focus-node"
        ) {
            required(&p, "expectedSnapshotId")?;
        }
        if tool == "atlas_records"
            || matches!(
                action.as_str(),
                "save-config" | "import" | "ai-import-result"
            )
        {
            revision(&p)?;
        }
        if action == "save-config" {
            if p["config"].get("ai").is_some() {
                return Err(invalid("请在 IDE 内管理模型连接及密钥"));
            }
            p["analysisOnly"] = json!(true);
        }
        let message = Message {
            kind: action.clone(),
            request_id: format!("mcp-{}", time_text(&Value::Null)),
            payload: p,
        };
        self.with_session(ctx, |this, s, project| {
            validate_ui_context(s, &message)?;
            if action == "initialize" {
                if s.progress.is_none() && (s.graph.is_none() || s.dirty) {
                    this.refresh_demand(s, project, false)?;
                }
                let mut result = summary(s);
                result["data"] = this.analysis_ack(s);
                return encode(result);
            }
            if action == "focus-node" {
                let id = required(&message.payload, "nodeId")?;
                let detail = this.select_node(s, project, id)?;
                host::reveal_view(VIEW_ID)?;
                this.post(None, "select-node", detail)?;
                s.workspace.view.selected_node = Some(id.into());
                this.post(None, "state", this.state(s))?;
                let mut response = summary(s);
                response["data"] = json!({"selectedNodeId":id});
                return encode(response);
            }
            let result =
                this.dispatch(s, project, &action, &message.payload, &message.request_id)?;
            if tool == "atlas_analysis" && result.get("graph").is_some() {
                let _ = this.post(None, "state", this.state(s));
            }
            let mut response = summary(s);
            // UI operations can return a full state containing a very large graph. Send a receipt instead.
            let mut data = json!({});
            for key in [
                "message",
                "importReport",
                "projectPath",
                "filename",
                "status",
                "delivery",
                "reused",
                "selectedNodeId",
                "opened",
                "locations",
                "kind",
                "accepted",
                "resultId",
                "command",
                "taskId",
                "path",
                "cursor",
                "nextCursor",
                "requestId",
                "authorizationCommand",
                "visibility",
                "mayToggle",
                "settingsUpdate",
                "analysisArchive",
            ] {
                if let Some(value) = result.get(key) {
                    data[key] = value.clone();
                }
            }
            if let Some(id) = result.pointer("/request/id") {
                data["requestId"] = id.clone()
            }
            if tool == "atlas_analysis" {
                data["task"] = this.analysis_ack(s);
            }
            if matches!(action.as_str(), "semantic" | "archive-file-page")
                && result.get("workspace").is_none()
            {
                data = result;
            }
            response["data"] = data;
            encode(response)
        })
    }

    fn read_workspace(
        &self,
        s: &Session,
        project: &Project,
        action: &str,
        p: &Value,
    ) -> Result<Value> {
        let w = &s.workspace;
        let q = p["query"].as_str().unwrap_or("").to_lowercase();
        let matches = |text: &str| q.is_empty() || text.to_lowercase().contains(&q);
        let id = p["nodeId"].as_str();
        match action{
            "status"=>Ok(self.analysis_ack(s)),
            "config"=>{let mut cfg=json!(w.config);cfg.as_object_mut().unwrap().remove("ai");Ok(cfg)}
            "view"=>Ok(json!(w.view)),
            "overview"=>Ok(self.overview_state(s)),
            "notes"=>page(w.notes.iter().filter(|n|matches(&n.title)||n.revisions.iter().any(|r|matches(&r.body))),p),
            "readings"=>page(w.readings.iter().filter(|r|matches(&r.title)||matches(&r.summary)),p),
            "analyses"=>page(w.analyses.iter().filter(|a|matches(&a.id)||matches(&a.kind)),p),
            "requests"=>page(w.requests.iter().filter(|r|matches(&r.id)||matches(&r.question)).map(|r|json!({"id":r.id,"kind":r.kind,"status":r.status,"question":r.question,"resultId":r.result_id,"createdAt":r.created_at})),p),
            "coverage"=>Ok(json!(self.current_graph(s)?.coverage)),
            "nodes"=>page(self.current_graph(s)?.nodes.iter().filter(|n|id.is_none_or(|i|i==n.id)&&(matches(&n.qualified_name)||matches(&n.name)||matches(&n.id))),p),
            "edges"=>page(self.current_graph(s)?.edges.iter().filter(|e|id.is_none_or(|i|i==e.from||i==e.to)&&(matches(&e.kind)||matches(&e.id))),p),
            "packages"=>page(self.current_graph(s)?.packages.iter().filter(|a|matches(&a.name)),p),
            "select-node"=>{required(p,"expectedSnapshotId")?; self.select_node(s,project,required(p,"nodeId")?)}
            _=>Err(invalid("未知工作区查询"))
        }
    }
}
fn traverse(graph: &Graph, action: &str, p: &Value) -> Result<Value> {
    use std::collections::VecDeque;
    let start = required(p, "nodeId")?;
    let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let target = match action {
        "path" => Some(required(p, "targetId")?),
        "cycle" => Some(start),
        _ => None,
    };
    if !nodes.contains_key(start) || target.is_some_and(|t| !nodes.contains_key(t)) {
        return Err(BridgeError::new(
            "NODE_NOT_FOUND",
            "起点或终点不在画布快照中",
        ));
    }
    let reverse = matches!(action, "impact" | "callers");
    let depth = p["depth"].as_u64().unwrap_or(4).clamp(1, 12) as usize;
    let limit = p["limit"].as_u64().unwrap_or(50).clamp(1, 100) as usize;
    let budget = p["budgetBytes"].as_u64().unwrap_or(32768).clamp(1, 131072) as usize;
    let filter = p["edgeKind"]
        .as_str()
        .unwrap_or(if action == "impact" { "*" } else { "calls" });
    let mut adjacent: BTreeMap<&str, Vec<(&str, &GraphEdge)>> = BTreeMap::new();
    for e in &graph.edges {
        if filter != "*" && filter != e.kind {
            continue;
        }
        let (a, b) = if reverse {
            (&e.to, &e.from)
        } else {
            (&e.from, &e.to)
        };
        adjacent.entry(a).or_default().push((b, e));
    }
    let mut queue = VecDeque::from([(start, 0usize)]);
    let mut seen = BTreeSet::from([start]);
    let mut parents = BTreeMap::new();
    let mut found = if action == "path" && target == Some(start) {
        Some(Vec::new())
    } else {
        None
    };
    let mut truncated = false;
    let mut output = Vec::new();
    let mut used = 2;
    while let Some((id, d)) = queue.pop_front() {
        if found.is_some() {
            break;
        }
        if target.is_none() && (d > 0 || action == "context") {
            let Some(node) = nodes.get(id) else {
                truncated = true;
                continue;
            };
            let mut row = json!({"id":id,"name":node.qualified_name,"kind":node.kind,"depth":d});
            if let Some((prev, edge)) = parents.get(id) {
                row["parentId"] = json!(prev);
                row["edge"] = json!(edge);
            }
            if action == "context" {
                row["source"] = json!(node.source)
            }
            let cost = row.to_string().len() + 1;
            if output.len() >= limit || used + cost > budget {
                truncated = true;
                break;
            }
            used += cost;
            output.push(row);
        }
        let Some(edges) = adjacent.get(id) else {
            continue;
        };
        if d >= depth {
            truncated = true;
            continue;
        }
        for &(next, edge) in edges {
            if target == Some(next) {
                let mut path = vec![edge];
                let mut current = id;
                while let Some(&(prev, link)) = parents.get(current) {
                    path.push(link);
                    current = prev;
                }
                path.reverse();
                found = Some(path);
                break;
            }
            if seen.len() >= 4096 {
                truncated = true;
                break;
            }
            if seen.insert(next) {
                parents.insert(next, (id, edge));
                queue.push_back((next, d + 1));
            }
        }
        if found.is_some() {
            break;
        }
    }
    Ok(
        json!({"items":output,"path":found,"truncated":truncated,"snapshotOnly":true,"edgeKind":filter,"maxDepth":depth,"contextBytes":used}),
    )
}
