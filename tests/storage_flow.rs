//! 真实临时目录验证：保存、重启恢复、缓存更新和跨项目导入不能损坏版本笔记。
use openidea_plugin_treedeep_atlas::{model::*, notes::*, store::*};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct Disk(PathBuf);
impl Files for Disk {
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        if !path.starts_with(".atlas/") || path.split('/').any(|part| part == "..") {
            return Err("测试存储路径越界".into());
        }
        match fs::read_to_string(self.0.join(path)) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        if !path.starts_with(".atlas/") || path.split('/').any(|part| part == "..") {
            return Err("测试存储路径越界".into());
        }
        let target = self.0.join(path);
        fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        let temporary = target.with_extension("pending");
        fs::write(&temporary, text).map_err(|e| e.to_string())?;
        fs::rename(&temporary, &target).map_err(|e| e.to_string())?;
        Ok(())
    }
}
impl Drop for Disk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn disk_round_trip_retains_original_binding_and_portable_library_notes() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let disk =
        Disk(std::env::temp_dir().join(format!("atlas-test-{}-{unique}", std::process::id())));
    let store = AtlasStore::new(&disk, "/project/a");
    let mut data = store.load().unwrap();
    let source = SourceAnchor {
        project_id: data.config.project_id.clone(),
        snapshot_id: "v1".into(),
        path: "/cache/a/library/src/lib.rs".into(),
        symbol: "library::parse".into(),
        kind: "function".into(),
        content_hash: content_hash("fn parse() {}"),
        excerpt: "fn parse() {}".into(),
        analysis_config: "rust-default".into(),
        package: PackageIdentity {
            id: "registry+demo#library@1".into(),
            name: "library".into(),
            version: "1".into(),
            source: "registry+https://example.test/index".into(),
            manifest_path: "/cache/a/library/Cargo.toml".into(),
            checksum: Some("original-package".into()),
            resolved: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let first = save_note(
        &mut data,
        source.clone(),
        NoteInput {
            title: "解析器设计".into(),
            body: "先保留源码证据".into(),
            scope: "library-source".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store.save(&mut data, 0).unwrap();
    let mut restored = AtlasStore::new(&disk, "/project/a").load().unwrap();
    let mut next = source.clone();
    next.content_hash = content_hash("fn parse() { changed() }");
    next.snapshot_id = "v2".into();
    migrate_note(&mut restored, &first.id, next.clone(), "2026-12-11").unwrap();
    save_note(
        &mut restored,
        next.clone(),
        NoteInput {
            note_id: Some(first.id.clone()),
            title: "解析器设计".into(),
            body: "明确迁移后的新理解".into(),
            scope: "library-source".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store.save(&mut restored, 1).unwrap();
    let bundle = AtlasStore::export(&restored).unwrap();
    let mut another = WorkspaceData {
        schema_version: SCHEMA_VERSION,
        config: AtlasConfig {
            project_id: "another-project".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    AtlasStore::import(&mut another, &bundle).unwrap();
    let mut other_source = next;
    other_source.project_id = "another-project".into();
    other_source.path = "/different/cache/library/src/lib.rs".into();
    other_source.package.manifest_path = "/different/cache/library/Cargo.toml".into();
    assert_eq!(notes_for_anchor(&another, &other_source, false).len(), 1);
    assert_eq!(another.notes[0].bindings[0].anchor, source);
    assert_eq!(another.notes[0].revisions[0].body, "先保留源码证据");
    assert_eq!(another.notes[0].revisions.len(), 2);
    assert!(disk.0.join(".atlas/config.toml").exists());
    assert!(disk.0.join(".atlas/manifest.json").exists());
}
