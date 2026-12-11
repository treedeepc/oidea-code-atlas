//! 恢复已保存视图的分析范围，使实例重载后的刷新仍为用户正在阅读的源码保留预算。
use super::{AnalysisSelection, Graph, WorkspaceData};

/// 只恢复用户明确保存的范围，不把普通选中节点误当成新的分析入口。
pub(super) fn saved_analysis_selection(
    workspace: &WorkspaceData,
    graph: Option<&Graph>,
) -> Option<AnalysisSelection> {
    let view = &workspace.view;
    if view
        .filters
        .iter()
        .any(|filter| filter == "scope:path-relations")
    {
        let kind = one_filter(&view.filters, "scope-kind:")?;
        if !matches!(kind, "directory" | "package") {
            return None;
        }
        let path = decode_path(one_filter(&view.filters, "scope-path:")?)?;
        let label = path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("项目")
            .to_string();
        return Some(AnalysisSelection {
            kind: kind.into(),
            path,
            label,
        });
    }
    if !view
        .filters
        .iter()
        .any(|filter| filter == "scope:file-relations")
    {
        return None;
    }
    let graph = graph.filter(|graph| graph.project.id == workspace.config.project_id)?;
    let node = graph
        .nodes
        .iter()
        .find(|node| Some(&node.id) == view.focused_node.as_ref())?;
    if node.external || node.kind != "file" {
        return None;
    }
    let path = &node.source.as_ref()?.path;
    if !valid_relative_path(path) || !path.ends_with(".rs") {
        return None;
    }
    Some(AnalysisSelection::file(path.clone()))
}

fn one_filter<'a>(filters: &'a [String], prefix: &str) -> Option<&'a str> {
    let mut matching = filters
        .iter()
        .filter_map(|filter| filter.strip_prefix(prefix));
    let value = matching.next()?;
    matching.next().is_none().then_some(value)
}

/// 与前端 encodeURIComponent 对应，保持加号原样；非法编码或越界路径不能扩大扫描范围。
fn decode_path(encoded: &str) -> Option<String> {
    if encoded.len() > 12_288 {
        return None;
    }
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let a = (*bytes.get(index + 1)? as char).to_digit(16)?;
            let b = (*bytes.get(index + 2)? as char).to_digit(16)?;
            decoded.push((a * 16 + b) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let path = String::from_utf8(decoded).ok()?;
    if path.starts_with('/') || path.len() > 4096 {
        return None;
    }
    let path = path.trim_end_matches('/').to_string();
    valid_relative_path(&path).then_some(path)
}

fn valid_relative_path(path: &str) -> bool {
    path.len() <= 4096
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && !path.chars().any(char::is_control)
        && (path.is_empty() || path.split('/').all(|part| !matches!(part, "" | "." | "..")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_scope_path_decoding_preserves_unicode_and_rejects_escape() {
        assert_eq!(
            decode_path("src%2F%E5%AD%A6%E4%B9%A0%2Fa+b"),
            Some("src/学习/a+b".into())
        );
        assert_eq!(decode_path(""), Some(String::new()));
        for path in [
            "%2F",
            "%2F%2F",
            "%2Fprivate",
            "%2e%2e%2Foutside",
            "src%2F..%2Foutside",
            "src%00",
            "src%FF",
            "src%2",
            "C%3A%2Fsource",
            "src%5Coutside",
            "src%2F%2Foutside",
        ] {
            assert!(decode_path(path).is_none(), "{path}");
        }
    }
}
