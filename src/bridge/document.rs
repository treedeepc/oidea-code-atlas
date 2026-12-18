//! Project tree reading is bound to the user's selection. Web messages never supply file paths.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const LIMIT: u64 = 8 * 1024 * 1024;
const TEXT: &str = "txt text log md mdx markdown mdown mkd mkdn mdt rmd qmd rst org adoc asciidoc asc tex latex bib typ nfo json jsonl ndjson yaml yml toml xml html htm xhtml csv tsv srt vtt lrc ipynb opml fountain fb2";
const EXTERNAL: &str = "docx docm dotx dotm odt ott ods odp pptx pptm ppsx xlsx xlsm epub pdf ofd xps oxps djvu djv doc dot rtf wps wpt ppt pps pot dps xls xlsb xlt et pages numbers key mobi azw azw3 kfx chm cbz cbr lit pdb lrf";
const NAMES: &str = "README LICENSE LICENCE CHANGELOG AUTHORS CONTRIBUTING NOTICE COPYING INSTALL NEWS TODO HISTORY";

pub(super) struct Pending {
    token: String,
    path: String,
    created: Instant,
}

fn contains(list: &str, value: &str) -> bool {
    list.split_ascii_whitespace()
        .any(|s| value.eq_ignore_ascii_case(s))
}

fn selection_error() -> BridgeError {
    BridgeError::new("DOCUMENT_SELECTION", "请在当前项目中选择一个文档文件。")
}

fn check_file(project: &Project, path: &str) -> Result<u64> {
    let stat = project.stat(path)?;
    if stat.kind != FileKind::File {
        return Err(selection_error());
    }
    Ok(stat.size)
}

fn extension(path: &str) -> String {
    path.rsplit('/')
        .next()
        .unwrap_or("")
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

impl AtlasBridge {
    pub(super) fn open_document(&mut self, ctx: &Invocation) -> Result<Option<String>> {
        let project = ctx.project().ok_or_else(selection_error)?;
        let root = normalize_root(&project.root()?);
        let selected = ctx.selected_paths();
        let [path] = selected.as_slice() else {
            return Err(selection_error());
        };
        if !path.starts_with('/') && path.as_bytes().get(1) != Some(&b':') {
            return Err(selection_error());
        }
        let relative = relative_path(&root, path).ok_or_else(selection_error)?;
        let path = absolute_path(&root, &relative)?;
        let name = relative.rsplit('/').next().unwrap_or("");
        let ext = extension(name);
        let size = check_file(&project, &path)?;
        self.reading_documents.remove(&root);
        if contains(EXTERNAL, &ext) {
            host::open_editor(&path, None)?;
            return Ok(Some(
                "已交给 OpenIDEA 打开此格式。可将正文导出为 TXT 后在 Atlas 分析。".into(),
            ));
        }
        if !(contains(TEXT, &ext) || contains(NAMES, name)) {
            return Err(selection_error());
        }
        if size > LIMIT {
            return Err(BridgeError::new(
                "DOCUMENT_SIZE",
                "超过 8 MiB，请分卷打开。",
            ));
        }
        host::reveal_view(VIEW_ID)?;
        self.file_focus_sequence = self.file_focus_sequence.wrapping_add(1);
        let token = stable_id(
            "document",
            &format!(
                "{path}:{}:{:?}",
                self.file_focus_sequence,
                SystemTime::now()
            ),
        );
        self.reading_documents.insert(
            root,
            Pending {
                token,
                path,
                created: Instant::now(),
            },
        );
        self.notify_document(ctx)?;
        Ok(None)
    }

    // Replay after a cold web view's ready event. Only the selected document is redeemable.
    pub(super) fn notify_document(&mut self, ctx: &Invocation) -> std::result::Result<(), Error> {
        if self.reading_documents.is_empty() {
            return Ok(());
        }
        self.reading_documents
            .retain(|_, d| d.created.elapsed() < Duration::from_secs(300));
        if let Some(project) = ctx.project()
            && let Some(doc) = self
                .reading_documents
                .get(&normalize_root(&project.root()?))
        {
            self.post(None, "reading-document", json!({"token":doc.token}))?;
        }
        Ok(())
    }

    pub(super) fn read_document(&mut self, ctx: &Invocation, payload: &Value) -> Result<Value> {
        let project = ctx.project().ok_or_else(selection_error)?;
        let root = normalize_root(&project.root()?);
        let token = payload["token"].as_str().ok_or_else(selection_error)?;
        if !self
            .reading_documents
            .get(&root)
            .is_some_and(|d| d.token == token && d.created.elapsed() < Duration::from_secs(300))
        {
            return Err(BridgeError::new(
                "DOCUMENT_EXPIRED",
                "阅读请求已失效，请重新右键选择文档。",
            ));
        }
        let doc = self
            .reading_documents
            .remove(&root)
            .ok_or_else(selection_error)?;
        if check_file(&project, &doc.path)? > LIMIT {
            return Err(BridgeError::new(
                "DOCUMENT_SIZE",
                "文件超过 8 MiB，请分卷打开。",
            ));
        }
        let raw = project.read_bytes(&doc.path)?;
        if raw.len() as u64 > LIMIT {
            return Err(BridgeError::new(
                "DOCUMENT_SIZE",
                "文件超过 8 MiB，请分卷打开。",
            ));
        }
        let name = doc.path.rsplit('/').next().unwrap_or("");
        Ok(json!({"projectId":stable_id("reading",&root),"name":name,"bytes":STANDARD.encode(raw)}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_read_menus_cover_known_documents_once() {
        let manifest: toml::Value = toml::from_str(include_str!("../../plugin.toml")).unwrap();
        let menus = manifest["contributes"]["menus"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["command"].as_str().unwrap().starts_with("read-document"))
            .map(|m| {
                assert_eq!(m["menu"].as_str(), Some("projectView.context"));
                m["when"].as_str().unwrap()
            })
            .collect::<Vec<_>>();
        for ext in [TEXT, EXTERNAL]
            .iter()
            .flat_map(|s| s.split_ascii_whitespace())
        {
            for key in [ext.to_string(), ext.to_uppercase()] {
                let term = format!("resourceExtname==.{key}");
                assert_eq!(
                    menus
                        .iter()
                        .filter(|s| s.split(['|', '(', ')']).any(|item| item == term))
                        .count(),
                    1,
                    "{key}"
                );
            }
        }
        assert!(menus.iter().all(
            |s| s.len() <= 512 && s.starts_with("resourceSelectionCount==1&&!resourceIsDir&&")
        ));
    }
}
