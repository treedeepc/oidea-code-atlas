//! A user-initiated search page only accepts node IDs from the bound project snapshot.
use super::*;
use regex::RegexBuilder;

pub(super) fn source_page(session: &Session, project: &Project, payload: &Value) -> Result<Value> {
    let invalid = || BridgeError::new("SEARCH_INPUT", "请检查搜索词、匹配方式与文件范围");
    let query = required(payload, "query")?.trim();
    let ids = payload["ids"].as_array().ok_or_else(invalid)?;
    if ids.is_empty() || ids.len() > 24 || query.is_empty() || query.len() > 512 {
        return Err(invalid());
    }
    let graph = session.graph.as_ref().ok_or_else(invalid)?;
    let nodes: std::collections::HashMap<_, _> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let patterns = match required(payload, "mode")? {
        "regex" => vec![query.to_owned()],
        "exact" => vec![format!(r"^\s*{}\s*$", regex::escape(query))],
        "contains" => query.split_whitespace().map(regex::escape).collect(),
        _ => return Err(invalid()),
    };
    if patterns.len() > 16 {
        return Err(invalid());
    }
    let expressions = patterns
        .iter()
        .map(|pattern| {
            RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(512 * 1024)
                .build()
                .map_err(|_| BridgeError::new("SEARCH_PATTERN", "源码搜索正则无效或过于复杂"))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut hits = vec![];
    let mut skipped = 0;
    let mut read = 0;
    let mut bytes = 0;
    for id in ids {
        let node = nodes
            .get(id.as_str().ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        let anchor = node
            .source
            .as_ref()
            .filter(|a| {
                node.kind == "file"
                    && !node.external
                    && a.project_id == session.workspace.config.project_id
            })
            .ok_or_else(invalid)?;
        read += 1;
        let Ok(text) = read_source(
            project,
            &session.root,
            anchor,
            &session.workspace.config.analysis,
        ) else {
            skipped += 1;
            continue;
        };
        bytes += text.len();
        if content_hash(&text) != anchor.content_hash {
            skipped += 1;
        } else {
            for (i, line) in text.lines().enumerate() {
                let Some(found) = expressions[0].find(line) else {
                    continue;
                };
                if !expressions[1..]
                    .iter()
                    .all(|pattern| pattern.is_match(line))
                {
                    continue;
                }
                let start = line.ceil_char_boundary(found.start().saturating_sub(48));
                let snippet: String = line[start..].chars().take(180).collect();
                hits.push(json!({"id":id,"line":i+1,"snippet":snippet}));
                break;
            }
        }
        if bytes >= 2 * 1024 * 1024 {
            break;
        }
    }
    Ok(json!({"hits":hits,"read":read,"skipped":skipped}))
}
