//! 笔记采用追加修订和显式版本关联，避免新源码覆盖学习者的历史理解。
use crate::model::*;
use serde::{Deserialize, Serialize};

const MAX_NOTE_BYTES: usize = 256 * 1024;
const MAX_HISTORY: usize = 2048;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NoteInput {
    pub note_id: Option<String>,
    pub title: String,
    pub body: String,
    pub status: String,
    pub tags: Vec<String>,
    pub scope: String,
    pub author: String,
    pub created_at: String,
}

fn normalized(path: &str) -> String {
    let path = path.replace('\\', "/");
    let absolute = path.starts_with('/');
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    format!("{}{}", if absolute { "/" } else { "" }, parts.join("/"))
}

fn local_path(anchor: &SourceAnchor) -> String {
    let path = normalized(&anchor.path);
    let manifest = normalized(&anchor.package.manifest_path);
    if let Some((parent, _)) = manifest.rsplit_once('/')
        && let Some(relative) = path.strip_prefix(&format!("{parent}/"))
    {
        return relative.to_string();
    }
    path
}

fn portable(package: &PackageIdentity) -> bool {
    !package.workspace
        && package.resolved
        && (package.source.starts_with("registry+") || package.source.starts_with("git+"))
}

fn source_family(source: &str) -> &str {
    if source.starts_with("git+") {
        source.split('#').next().unwrap_or(source)
    } else {
        source
    }
}

fn same_family(a: &SourceAnchor, b: &SourceAnchor) -> bool {
    let portable_pair = portable(&a.package) && portable(&b.package);
    a.package.name == b.package.name
        && source_family(&a.package.source) == source_family(&b.package.source)
        && (portable_pair
            || (a.project_id == b.project_id
                && (a.package.id == b.package.id
                    || (!a.package.manifest_path.is_empty()
                        && normalized(&a.package.manifest_path)
                            == normalized(&b.package.manifest_path)))))
        && local_path(a) == local_path(b)
        && a.symbol == b.symbol
        && a.kind == b.kind
}

/// 关联依据是源码指纹及来源，行号只用于导航。
/// 工作区保留提交身份；导入的第三方包笔记允许缓存目录变化，不能混淆包源。
pub fn same_source(a: &SourceAnchor, b: &SourceAnchor) -> bool {
    let mut af = a.package.features.clone();
    let mut bf = b.package.features.clone();
    af.sort();
    af.dedup();
    bf.sort();
    bf.dedup();
    same_family(a, b)
        && a.package.version == b.package.version
        && a.package.source == b.package.source
        && a.package.checksum == b.package.checksum
        && a.package.resolved == b.package.resolved
        && af == bf
        && !a.content_hash.is_empty()
        && a.content_hash == b.content_hash
        && a.analysis_config == b.analysis_config
        && ((!a.package.workspace && !b.package.workspace) || a.git_commit == b.git_commit)
}

fn binding_matches(scope: &str, a: &SourceAnchor, b: &SourceAnchor, history: bool) -> bool {
    (scope == "library-source" || a.project_id == b.project_id)
        && if history {
            same_family(a, b)
        } else {
            same_source(a, b)
        }
}

pub fn notes_for_anchor(
    data: &WorkspaceData,
    anchor: &SourceAnchor,
    include_history: bool,
) -> Vec<Note> {
    data.notes
        .iter()
        .filter(|note| {
            note.bindings.iter().any(|binding| {
                binding_matches(&note.scope, &binding.anchor, anchor, include_history)
            })
        })
        .cloned()
        .collect()
}

pub fn validate_anchor(anchor: &SourceAnchor) -> Result<(), String> {
    if anchor.project_id.is_empty()
        || anchor.package.id.is_empty()
        || anchor.package.name.is_empty()
        || anchor.package.source.is_empty()
        || anchor.analysis_config.is_empty()
        || anchor.path.is_empty()
        || anchor.symbol.is_empty()
        || anchor.kind.is_empty()
        || anchor.snapshot_id.is_empty()
        || anchor.content_hash.len() != 64
        || !anchor.content_hash.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(
            "源码锚点不完整：需要项目、包名与来源、分析配置、符号、快照和 SHA-256 源码指纹".into(),
        );
    }
    if anchor.path.len() > 4096 || anchor.excerpt.len() > MAX_NOTE_BYTES {
        return Err("源码路径或摘录超出保存上限".into());
    }
    if (anchor.range.end.line, anchor.range.end.character)
        < (anchor.range.start.line, anchor.range.start.character)
    {
        return Err("源码范围无效".into());
    }
    Ok(())
}

pub fn validate_note(note: &Note) -> Result<(), String> {
    if note.id.is_empty()
        || note.id.len() > 256
        || note.title.len() > 1024
        || note.author.len() > 1024
        || !matches!(note.scope.as_str(), "library-source" | "project-usage")
        || note.revisions.is_empty()
        || note.bindings.is_empty()
        || note.revisions.len() > MAX_HISTORY
        || note.bindings.len() > MAX_HISTORY
    {
        return Err("笔记结构、范围或历史数量无效".into());
    }
    let mut revisions = std::collections::HashSet::new();
    for revision in &note.revisions {
        if revision.id.is_empty()
            || revision.body.len() > MAX_NOTE_BYTES
            || !revisions.insert(&revision.id)
        {
            return Err("笔记修订包含重复标识或正文超出上限".into());
        }
    }
    let mut bindings = std::collections::HashSet::new();
    for binding in &note.bindings {
        validate_anchor(&binding.anchor)?;
        if !revisions.contains(&binding.revision_id)
            || !bindings.insert(&binding.id)
            || binding.id.is_empty()
        {
            return Err("笔记版本关联缺少正文修订或包含重复标识".into());
        }
    }
    for binding in &note.bindings {
        if binding
            .migrated_from
            .as_ref()
            .is_some_and(|id| !bindings.contains(id))
        {
            return Err("笔记迁移来源已丢失".into());
        }
    }
    Ok(())
}

pub fn save_note(
    data: &mut WorkspaceData,
    anchor: SourceAnchor,
    input: NoteInput,
) -> Result<Note, String> {
    validate_anchor(&anchor)?;
    if data.config.project_id != anchor.project_id {
        return Err("不能将笔记写入另一个项目".into());
    }
    if input.title.trim().is_empty()
        || input.title.len() > 1024
        || input.body.len() > MAX_NOTE_BYTES
        || input.author.len() > 1024
        || input.tags.len() > 32
        || input.tags.iter().any(|t| t.len() > 128)
    {
        return Err("笔记需要标题，且正文不能超过 256 KiB、标签不能超过 32 项".into());
    }
    let scope = if input.scope.is_empty() {
        "project-usage"
    } else {
        &input.scope
    };
    if !matches!(scope, "library-source" | "project-usage") {
        return Err("未知笔记作用范围".into());
    }
    let index = input
        .note_id
        .as_ref()
        .map(|id| {
            data.notes
                .iter()
                .position(|n| &n.id == id)
                .ok_or_else(|| "原笔记不存在，请刷新后重试".to_string())
        })
        .transpose()?;
    let mut note = if let Some(index) = index {
        let old = &data.notes[index];
        if old.scope != scope {
            return Err("已有笔记的作用范围不能直接改写，请另存笔记".into());
        }
        if !old
            .bindings
            .iter()
            .any(|binding| binding_matches(scope, &binding.anchor, &anchor, false))
        {
            return Err("源码版本已变化，请先显式确认迁移笔记，再编辑新版本".into());
        }
        old.clone()
    } else {
        let key = serde_json::to_string(&(
            &anchor,
            &input.created_at,
            &input.title,
            &input.body,
            &input.author,
            scope,
        ))
        .map_err(|e| e.to_string())?;
        let base = stable_id("note", &key);
        let mut id = base.clone();
        let mut attempt = 0;
        while data.notes.iter().any(|n| n.id == id) {
            attempt += 1;
            id = stable_id("note", &format!("{base}:{attempt}"));
        }
        Note {
            id,
            created_at: input.created_at.clone(),
            scope: scope.into(),
            ..Default::default()
        }
    };
    if note.revisions.len() >= MAX_HISTORY || note.bindings.len() >= MAX_HISTORY {
        return Err("该笔记的修订数量已达上限，请导出归档后创建新笔记".into());
    }
    note.title = input.title.trim().to_string();
    note.author = input.author;
    note.tags = input.tags;
    note.status = if input.status.is_empty() {
        "active".into()
    } else {
        input.status
    };
    note.updated_at = input.created_at.clone();
    let matching = note
        .bindings
        .iter()
        .rev()
        .find(|b| binding_matches(scope, &b.anchor, &anchor, false));
    let matching_body = matching
        .and_then(|b| note.revisions.iter().find(|r| r.id == b.revision_id))
        .map(|r| &r.body);
    if matching_body != Some(&input.body) {
        let revision_id = stable_id(
            "revision",
            &format!(
                "{}:{}:{}:{}",
                note.id,
                note.revisions.len(),
                input.created_at,
                input.body
            ),
        );
        let binding_id = stable_id(
            "binding",
            &format!(
                "{}:{}:{}",
                note.id,
                revision_id,
                serde_json::to_string(&anchor).map_err(|e| e.to_string())?
            ),
        );
        note.revisions.push(NoteRevision {
            id: revision_id.clone(),
            body: input.body,
            created_at: input.created_at.clone(),
            origin: "learner".into(),
        });
        note.bindings.push(NoteBinding {
            id: binding_id,
            anchor,
            revision_id,
            migrated_from: None,
            confirmed_at: input.created_at,
        });
    }
    validate_note(&note)?;
    match index {
        Some(i) => data.notes[i] = note.clone(),
        None => data.notes.push(note.clone()),
    }
    Ok(note)
}

pub fn migrate_note(
    data: &mut WorkspaceData,
    note_id: &str,
    anchor: SourceAnchor,
    now: &str,
) -> Result<Note, String> {
    validate_anchor(&anchor)?;
    if data.config.project_id != anchor.project_id {
        return Err("只能向当前项目中的源码迁移".into());
    }
    let note = data
        .notes
        .iter_mut()
        .find(|note| note.id == note_id)
        .ok_or("笔记不存在")?;
    if note
        .bindings
        .iter()
        .any(|b| binding_matches(&note.scope, &b.anchor, &anchor, false))
    {
        return Ok(note.clone());
    }
    if note.bindings.len() >= MAX_HISTORY {
        return Err("笔记版本关联数量已达上限".into());
    }
    // 只有用户明确迁移才增加新关联；旧版本对应的正文与源码摘录保持完整。
    let old = note.bindings.last().ok_or("笔记缺少旧版本关联")?;
    if note.scope == "project-usage" && old.anchor.project_id != anchor.project_id {
        return Err("跨项目的使用笔记需要另存，不能覆盖其原项目身份".into());
    }
    let id = stable_id(
        "binding",
        &format!(
            "{}:{}:{}",
            note.id,
            old.revision_id,
            serde_json::to_string(&anchor).map_err(|e| e.to_string())?
        ),
    );
    let binding = NoteBinding {
        id,
        anchor,
        revision_id: old.revision_id.clone(),
        migrated_from: Some(old.id.clone()),
        confirmed_at: now.into(),
    };
    note.bindings.push(binding);
    note.updated_at = now.into();
    Ok(note.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> WorkspaceData {
        WorkspaceData {
            schema_version: SCHEMA_VERSION,
            config: AtlasConfig {
                project_id: "project-a".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
    fn anchor() -> SourceAnchor {
        SourceAnchor {
            project_id: "project-a".into(),
            snapshot_id: "snapshot-a".into(),
            path: "src/lib.rs".into(),
            symbol: "library::parse".into(),
            kind: "function".into(),
            content_hash: content_hash("fn parse() {}"),
            package: PackageIdentity {
                id: "local:library".into(),
                name: "library".into(),
                version: "0.1.0".into(),
                source: "path+.".into(),
                manifest_path: "Cargo.toml".into(),
                workspace: true,
                resolved: true,
                ..Default::default()
            },
            excerpt: "fn parse() {}".into(),
            analysis_config: "default".into(),
            ..Default::default()
        }
    }
    fn input() -> NoteInput {
        NoteInput {
            title: "为什么这样设计".into(),
            body: "保留问题和证据".into(),
            created_at: "2026-12-11T01:00:00+08:00".into(),
            ..Default::default()
        }
    }
    #[test]
    fn edit_retains_original_revision_and_binding() {
        let mut d = data();
        let first = save_note(&mut d, anchor(), input()).unwrap();
        let mut edit = input();
        edit.note_id = Some(first.id.clone());
        edit.body = "更新理解".into();
        let next = save_note(&mut d, anchor(), edit).unwrap();
        assert_eq!(next.revisions.len(), 2);
        assert_eq!(next.bindings.len(), 2);
        assert_eq!(next.revisions[0].body, first.revisions[0].body);
        assert_eq!(next.bindings[0].anchor, first.bindings[0].anchor);
    }
    #[test]
    fn changed_source_requires_explicit_migration() {
        let mut d = data();
        let old = save_note(&mut d, anchor(), input()).unwrap();
        let mut new = anchor();
        new.content_hash = content_hash("fn parse() { changed() }");
        new.snapshot_id = "next".into();
        assert!(notes_for_anchor(&d, &new, false).is_empty());
        assert_eq!(notes_for_anchor(&d, &new, true).len(), 1);
        let edit = NoteInput {
            note_id: Some(old.id.clone()),
            ..input()
        };
        assert!(
            save_note(&mut d, new.clone(), edit.clone())
                .unwrap_err()
                .contains("迁移")
        );
        let migrated = migrate_note(&mut d, &old.id, new.clone(), "later").unwrap();
        assert_eq!(migrated.bindings.len(), 2);
        assert_eq!(
            migrated.bindings[1].migrated_from,
            Some(old.bindings[0].id.clone())
        );
        let saved = save_note(
            &mut d,
            new.clone(),
            NoteInput {
                body: "new".into(),
                ..edit
            },
        )
        .unwrap();
        assert_eq!(saved.revisions.len(), 2);
        assert_eq!(
            saved.bindings[0].anchor.content_hash,
            old.bindings[0].anchor.content_hash
        );
        assert_eq!(
            migrate_note(&mut d, &old.id, new, "again")
                .unwrap()
                .bindings
                .len(),
            3
        );
    }
    fn registry() -> SourceAnchor {
        let mut a = anchor();
        a.package = PackageIdentity {
            id: "registry+one#lib@1".into(),
            name: "lib".into(),
            version: "1".into(),
            source: "registry+https://example.test/index".into(),
            checksum: Some("checksum".into()),
            manifest_path: "/home/a/.cargo/registry/lib/Cargo.toml".into(),
            workspace: false,
            resolved: true,
            ..Default::default()
        };
        a.path = "/home/a/.cargo/registry/lib/src/lib.rs".into();
        a
    }
    #[test]
    fn same_version_other_registry_is_not_same_source() {
        let a = registry();
        let mut b = a.clone();
        b.package.source = "registry+https://other.test/index".into();
        assert!(!same_source(&a, &b));
        let mut b = a.clone();
        b.package.checksum = Some("different".into());
        assert!(!same_source(&a, &b));
    }
    #[test]
    fn library_notes_can_reuse_exact_source_after_explicit_import() {
        let mut d = data();
        let a = registry();
        let note = save_note(
            &mut d,
            a.clone(),
            NoteInput {
                scope: "library-source".into(),
                ..input()
            },
        )
        .unwrap();
        let mut b = a.clone();
        b.project_id = "project-b".into();
        b.package.manifest_path = "/other/cache/lib/Cargo.toml".into();
        b.path = "/other/cache/lib/src/lib.rs".into();
        assert!(same_source(&a, &b));
        assert_eq!(notes_for_anchor(&d, &b, false)[0].id, note.id);
        d.notes[0].scope = "project-usage".into();
        assert!(notes_for_anchor(&d, &b, false).is_empty());
    }
    #[test]
    fn lines_are_not_identity_but_config_and_commit_are() {
        let a = anchor();
        let mut b = a.clone();
        b.range.start.line = 20;
        b.range.end.line = 21;
        assert!(same_source(&a, &b));
        b.analysis_config = "feature-x".into();
        assert!(!same_source(&a, &b));
        b = a.clone();
        b.git_commit = Some("newcommit".into());
        assert!(!same_source(&a, &b));
    }
    #[test]
    fn malformed_input_does_not_mutate_saved_notes() {
        let mut d = data();
        save_note(&mut d, anchor(), input()).unwrap();
        let before = serde_json::to_string(&d).unwrap();
        let mut bad = anchor();
        bad.content_hash.clear();
        assert!(save_note(&mut d, bad, input()).is_err());
        assert_eq!(before, serde_json::to_string(&d).unwrap());
    }
    #[test]
    fn workspace_package_version_change_keeps_history_visible() {
        let mut d = data();
        let a = anchor();
        save_note(&mut d, a.clone(), input()).unwrap();
        let mut newer = a.clone();
        newer.package.id = "local:library@0.2.0".into();
        newer.package.version = "0.2.0".into();
        assert!(!same_source(&a, &newer));
        assert_eq!(notes_for_anchor(&d, &newer, true).len(), 1);
    }
}
