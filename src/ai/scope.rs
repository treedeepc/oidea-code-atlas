//! 目录、模块的有限聚合解读。范围身份不是源码锚点，所有引用仍来自真实文件。
use super::*;
use std::collections::VecDeque;

const MAX_MEMBERS: usize = 4096;
const MAX_STRUCTURE: usize = 64;
pub const MAX_EVIDENCE: usize = 16;

pub fn descriptor(node: &GraphNode) -> Option<AiScope> {
    if node.external
        || !matches!(
            node.kind.as_str(),
            "directory" | "module" | "package" | "target"
        )
    {
        return None;
    }
    let path = if node.kind == "directory" {
        node.pending_source
            .as_ref()
            .map(|pending| pending.path.clone())
            .unwrap_or_else(|| node.qualified_name.clone())
    } else {
        node.source
            .as_ref()
            .map(|source| source.path.clone())
            .unwrap_or_default()
    };
    Some(AiScope {
        node_id: node.id.clone(),
        kind: node.kind.clone(),
        name: truncate_utf8(&node.name, 512),
        path,
        package_id: node.package_id.clone(),
    })
}

pub fn contains_path(directory: &str, path: &str) -> bool {
    directory.is_empty()
        || path == directory
        || path
            .strip_prefix(directory)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn member_ids(graph: &Graph, scopes: &[AiScope]) -> (BTreeSet<String>, bool) {
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in &graph.nodes {
        if let Some(parent) = &node.parent_id {
            children.entry(parent).or_default().push(&node.id);
        }
    }
    let mut queue: VecDeque<_> = scopes.iter().map(|scope| scope.node_id.as_str()).collect();
    let mut visited = BTreeSet::new();
    while let Some(id) = queue.pop_front() {
        if visited.contains(id) {
            continue;
        }
        if visited.len() >= MAX_MEMBERS {
            return (visited, true);
        }
        visited.insert(id.to_string());
        if let Some(next) = children.get(id) {
            queue.extend(next.iter().copied());
        }
    }
    // 目录骨架和语言模块树可并存，真实文件路径补足跨树成员关系。
    for node in &graph.nodes {
        let path = node
            .source
            .as_ref()
            .map(|a| a.path.as_str())
            .or_else(|| node.pending_source.as_ref().map(|p| p.path.as_str()));
        if !node.external
            && path.is_some_and(|path| {
                scopes
                    .iter()
                    .any(|scope| scope.kind == "directory" && contains_path(&scope.path, path))
            })
        {
            if visited.len() >= MAX_MEMBERS && !visited.contains(&node.id) {
                return (visited, true);
            }
            visited.insert(node.id.clone());
        }
    }
    (visited, false)
}

fn file_count<'a>(anchors: impl Iterator<Item = &'a SourceAnchor>) -> usize {
    anchors
        .map(|anchor| (&anchor.package.id, &anchor.path))
        .collect::<BTreeSet<_>>()
        .len()
}

pub fn make_request(
    graph: &Graph,
    node_ids: &[String],
    kind: &str,
    question: &str,
    created_at: &str,
    ordinal: usize,
    preparation: (Option<usize>, &[String]),
) -> Result<AiRequest, String> {
    let (discovered, extra_limitations) = preparation;
    let by_id: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let mut scopes = Vec::new();
    let mut explicit = Vec::new();
    for id in node_ids {
        let node = by_id
            .get(id.as_str())
            .ok_or("NODE_NOT_FOUND: 所选范围已更新")?;
        if let Some(scope) = descriptor(node) {
            if !scopes
                .iter()
                .any(|old: &AiScope| old.node_id == scope.node_id)
            {
                scopes.push(scope);
            }
        } else if node.source.is_some() {
            explicit.push(*node);
        }
    }
    if scopes.is_empty() {
        return super::make_request(graph, node_ids, kind, question, created_at, ordinal);
    }
    if node_ids.is_empty() || node_ids.len() > 32 {
        return Err("INVALID_REQUEST: 一次最多选择 32 个节点".into());
    }
    let (members, clipped) = member_ids(graph, &scopes);
    let mut candidates: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| members.contains(&node.id) && !node.external && node.source.is_some())
        .collect();
    candidates.sort_by_key(|node| {
        (
            !node.entry_point,
            node.kind != "file",
            node.source.as_ref().map(|a| a.path.as_str()).unwrap_or(""),
            node.id.as_str(),
        )
    });
    let source_paths: BTreeSet<_> = candidates
        .iter()
        .filter_map(|node| node.source.as_ref())
        .map(|anchor| (&anchor.package.id, &anchor.path))
        .collect();
    let source_files = source_paths.len();
    // inline module 的文件节点可能在祖先层；完成状态按同一实际包/路径核对，不能把邻居上下文当成完成文件。
    let analyzed_files = file_count(
        graph
            .nodes
            .iter()
            .filter(|node| {
                node.kind == "file" && !node.source_evidence_only && !node.analysis_context_only
            })
            .filter_map(|node| node.source.as_ref())
            .filter(|anchor| source_paths.contains(&(&anchor.package.id, &anchor.path))),
    );
    let known_files = graph
        .nodes
        .iter()
        .filter(|node| members.contains(&node.id) && node.kind == "file")
        .filter_map(|node| {
            node.source
                .as_ref()
                .map(|a| a.path.as_str())
                .or_else(|| node.pending_source.as_ref().map(|p| p.path.as_str()))
        })
        .collect::<BTreeSet<_>>()
        .len();
    // 先保留显式源码节点，再为每个实际文件选一个锚点；不会伪造目录 SourceAnchor。
    let mut evidence = Vec::new();
    let mut files = BTreeSet::new();
    for node in explicit.into_iter().chain(candidates) {
        let anchor = node.source.as_ref().unwrap();
        if anchor.project_id != graph.project.id || anchor.snapshot_id != graph.snapshot_id {
            continue;
        }
        if files.insert((anchor.package.id.clone(), anchor.path.clone())) {
            evidence.push(node.id.clone());
            if evidence.len() == MAX_EVIDENCE {
                break;
            }
        }
    }
    if evidence.is_empty() {
        return Err(
            "SOURCE_UNAVAILABLE: 所选目录或模块没有可读源码；空目录和仅有未支持文件的目录无法解读"
                .into(),
        );
    }
    let mut request = super::make_request(graph, &evidence, kind, question, created_at, ordinal)?;
    let files_discovered = discovered
        .unwrap_or(known_files)
        .max(source_files)
        .max(files.len());
    let mut limitations: Vec<_> = extra_limitations
        .iter()
        .take(6)
        .map(|text| truncate_utf8(text, 512))
        .collect();
    limitations.extend(
        graph
            .coverage
            .limitations
            .iter()
            .take(4)
            .map(|text| truncate_utf8(text, 256)),
    );
    if clipped {
        limitations.push("范围结构超过 4096 个节点，仅保留有界成员；其余成员未知。".into());
    }
    let sampled = files.len() < files_discovered
        || analyzed_files < source_files
        || clipped
        || graph.coverage.truncated;
    if sampled {
        limitations.push(format!("仅依据 {} 份文件证据解释所选范围；已发现至少 {} 个文件，未提供的实现、动态调用和运行时行为未知。", files.len(), files_discovered));
    }
    request.scope_binding = Some(AiScopeBinding {
        scopes,
        selected_node_ids: node_ids
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        files_discovered,
        source_files,
        analyzed_files,
        evidence_files: files.len(),
        sampled,
        limitations,
    });
    validate_request(&request)?;
    Ok(request)
}

pub fn validate_binding(binding: &AiScopeBinding) -> Result<(), String> {
    let valid_text =
        |text: &str, limit: usize| text.len() <= limit && !text.chars().any(char::is_control);
    if binding.scopes.is_empty()
        || binding.scopes.len() > 32
        || binding.selected_node_ids.is_empty()
        || binding.selected_node_ids.len() > 32
        || binding
            .selected_node_ids
            .iter()
            .any(|id| id.is_empty() || !valid_text(id, 512))
        || binding
            .scopes
            .iter()
            .any(|scope| !binding.selected_node_ids.contains(&scope.node_id))
        || binding
            .scopes
            .iter()
            .map(|scope| &scope.node_id)
            .collect::<BTreeSet<_>>()
            .len()
            != binding.scopes.len()
        || binding.scopes.iter().any(|scope| {
            scope.node_id.is_empty()
                || !valid_text(&scope.node_id, 512)
                || !valid_text(&scope.name, 512)
                || !valid_text(&scope.package_id, 4096)
                || !valid_text(&scope.path, 4096)
                || !matches!(
                    scope.kind.as_str(),
                    "directory" | "module" | "package" | "target"
                )
                || scope.path.starts_with('/')
                || scope.path.contains('\\')
                || scope.path.contains(':')
                || scope.path.split('/').any(|part| matches!(part, "." | ".."))
        })
        || binding.evidence_files == 0
        || binding.evidence_files > MAX_EVIDENCE
        || binding.files_discovered < binding.source_files
        || binding.source_files < binding.analyzed_files
        || binding.files_discovered < binding.evidence_files
        || !binding.sampled
            && (binding.evidence_files < binding.files_discovered
                || binding.analyzed_files < binding.source_files)
        || binding.limitations.len() > 12
        || binding.limitations.iter().any(|line| line.len() > 1024)
    {
        return Err("INVALID_AI_SCOPE: 范围身份或证据覆盖无效".into());
    }
    Ok(())
}

pub fn validate_request(request: &AiRequest) -> Result<(), String> {
    let Some(binding) = &request.scope_binding else {
        return Ok(());
    };
    validate_binding(binding)?;
    if request.kind == overview::KIND
        || request.anchors.is_empty()
        || request.anchors.len() > MAX_EVIDENCE
        || file_count(request.anchors.iter()) != binding.evidence_files
        || request.anchors.iter().any(|anchor| {
            anchor.project_id != request.project_id
                || anchor.snapshot_id != request.graph_snapshot_id
        })
    {
        return Err("INVALID_AI_SCOPE: 范围请求与源码证据不一致".into());
    }
    Ok(())
}

pub fn validate_record(record: &AnalysisRecord) -> Result<(), String> {
    let Some(binding) = &record.scope_binding else {
        return Ok(());
    };
    validate_binding(binding)?;
    if record.kind == overview::KIND
        || record.anchors.is_empty()
        || record.anchors.len() > MAX_EVIDENCE
        || record
            .anchors
            .iter()
            .any(|anchor| anchor.snapshot_id != record.graph_snapshot_id)
        || file_count(record.anchors.iter()) > binding.evidence_files
    {
        return Err("INVALID_AI_SCOPE: 范围解读与源码证据不一致".into());
    }
    Ok(())
}

pub fn validate_graph(graph: &Graph, request: &AiRequest) -> Result<(), String> {
    validate_request(request)?;
    let Some(binding) = &request.scope_binding else {
        return Ok(());
    };
    if request.project_id != graph.project.id || request.graph_snapshot_id != graph.snapshot_id {
        return Err("STALE_SOURCE: 范围解读的图快照已更新".into());
    }
    for scope in &binding.scopes {
        if !graph
            .nodes
            .iter()
            .any(|node| descriptor(node).as_ref() == Some(scope))
        {
            return Err("STALE_SOURCE: 所选目录或模块身份已更新，请重新发起解读".into());
        }
    }
    if binding
        .selected_node_ids
        .iter()
        .any(|id| !graph.nodes.iter().any(|node| &node.id == id))
    {
        return Err("STALE_SOURCE: 所选范围的附加源码节点已更新".into());
    }
    let (members, _) = member_ids(graph, &binding.scopes);
    if request.anchors.iter().any(|anchor| {
        !graph.nodes.iter().any(|node| {
            node.source.as_ref() == Some(anchor)
                && (members.contains(&node.id) || binding.selected_node_ids.contains(&node.id))
        })
    }) {
        return Err("INVALID_AI_SCOPE: 源码证据不属于原先选择的范围或显式源码节点".into());
    }
    overview::evidence_nodes(graph, &request.anchors)?;
    Ok(())
}

pub fn add_context(graph: &Graph, request: &AiRequest, context: &mut Value) -> Result<(), String> {
    validate_graph(graph, request)?;
    let Some(binding) = &request.scope_binding else {
        return Ok(());
    };
    let (members, clipped) = member_ids(graph, &binding.scopes);
    let structure: Vec<_> = graph.nodes.iter().filter(|node| members.contains(&node.id))
        .filter(|node| matches!(node.kind.as_str(), "directory" | "module" | "package" | "target" | "file") || node.entry_point)
        .take(MAX_STRUCTURE).map(|node| json!({
            "id":node.id,"name":truncate_utf8(&node.name,256),"kind":node.kind,
            "parentId":node.parent_id,"entryPoint":node.entry_point,
            "path":node.source.as_ref().map(|a| &a.path).or_else(|| node.pending_source.as_ref().map(|p| &p.path)),
            "sourceAvailable":node.source.is_some(),
        })).collect();
    let relations: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| {
            edge.kind != "contains" && (members.contains(&edge.from) || members.contains(&edge.to))
        })
        .take(40)
        .map(|edge| {
            json!({
                "from":edge.from,"to":edge.to,"kind":edge.kind,"confidence":edge.confidence,
                "evidence":truncate_utf8(&edge.evidence,256),
            })
        })
        .collect();
    context["scope"] = json!(binding);
    context["scopeStructure"] = json!(structure);
    context["scopeRelations"] = json!(relations);
    context["scopeStructureLimited"] = json!(clipped || members.len() > MAX_STRUCTURE);
    context["constraints"].as_array_mut().unwrap().push(json!(
        "Explain the selected directory/module scopes, their visible hierarchy, entry points and sampled evidence. Scope descriptors are not source citations. Clearly disclose sampling and unknown members; never claim all files or runtime behavior were analyzed."
    ));
    Ok(())
}
