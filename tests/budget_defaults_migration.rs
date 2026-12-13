//! 旧默认预算升级只作用当前配置，不能更改历史图、用户自定义预算或原子保存保护。
use openidea_plugin_treedeep_atlas::{
    model::{
        AnalysisConfig, AtlasConfig, Coverage, Graph, ProjectInfo, SCHEMA_VERSION, WorkspaceData,
        content_hash,
    },
    store::{AtlasStore, Files},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap};

const MIB: usize = 1024 * 1024;

#[derive(Default)]
struct MemoryFiles(RefCell<BTreeMap<String, String>>);
impl Files for MemoryFiles {
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.0.borrow().get(path).cloned())
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        self.0.borrow_mut().insert(path.into(), text.into());
        Ok(())
    }
}
fn budget_values(config: &AnalysisConfig) -> [usize; 8] {
    [
        config.max_files,
        config.max_file_bytes,
        config.max_total_bytes,
        config.max_nodes,
        config.max_edges,
        config.max_node_bytes,
        config.max_edge_bytes,
        config.max_graph_bytes,
    ]
}
fn profile(values: [usize; 8]) -> AnalysisConfig {
    AnalysisConfig {
        max_files: values[0],
        max_file_bytes: values[1],
        max_total_bytes: values[2],
        max_nodes: values[3],
        max_edges: values[4],
        max_node_bytes: values[5],
        max_edge_bytes: values[6],
        max_graph_bytes: values[7],
        features: vec!["keep-feature".into()],
        target: "keep-target".into(),
        exclude: vec!["generated".into(), ".atlas".into()],
        use_cargo_metadata: true,
    }
}
fn hybrid() -> AnalysisConfig {
    profile([
        800,
        512 * 1024,
        64 * MIB,
        6000,
        100_000,
        12 * MIB,
        6 * MIB,
        24 * MIB,
    ])
}
fn save_config(store: &AtlasStore<'_>, config: AnalysisConfig) -> WorkspaceData {
    let mut data = store.load().unwrap();
    data.config.analysis = config;
    data.config.ai.model = "keep-model".into();
    store.save(&mut data, 0).unwrap();
    data
}
fn assert_non_budgets_preserved(before: &AtlasConfig, after: &AtlasConfig) {
    assert_eq!(before.analysis.features, after.analysis.features);
    assert_eq!(before.analysis.target, after.analysis.target);
    assert_eq!(before.analysis.exclude, after.analysis.exclude);
    assert_eq!(
        before.analysis.use_cargo_metadata,
        after.analysis.use_cargo_metadata
    );
    assert_eq!(
        serde_json::to_value(&before.ai).unwrap(),
        serde_json::to_value(&after.ai).unwrap()
    );
    assert_eq!(before.project_id, after.project_id);
}

/// 真实模拟旧格式：不可变配置记录和 TOML 都只包含旧字段，重新计算记录内容哈希。
fn replace_stored_analysis(files: &MemoryFiles, analysis: Value) {
    let mut entries = files.0.borrow_mut();
    let mut manifest: Value = serde_json::from_str(&entries[".atlas/manifest.json"]).unwrap();
    let old_path = manifest["config"]["path"].as_str().unwrap().to_string();
    let mut config: Value = serde_json::from_str(&entries[&old_path]).unwrap();
    config["analysis"] = analysis;
    let raw = serde_json::to_string_pretty(&config).unwrap();
    let hash = content_hash(&raw);
    let path = format!(".atlas/local/{hash}.json");
    entries.insert(path.clone(), raw);
    manifest["config"] = json!({"path":path,"sha256":hash});
    entries.insert(
        ".atlas/manifest.json".into(),
        serde_json::to_string_pretty(&manifest).unwrap(),
    );
    entries.insert(
        ".atlas/config.toml".into(),
        toml::to_string_pretty(&config).unwrap(),
    );
}

#[test]
fn known_complete_defaults_upgrade_as_groups_without_writing_during_load() {
    let known = [
        [
            800,
            512 * 1024,
            32 * MIB,
            6000,
            60_000,
            5 * MIB,
            2 * MIB,
            8 * MIB,
        ],
        [
            800,
            512 * 1024,
            64 * MIB,
            6000,
            100_000,
            12 * MIB,
            6 * MIB,
            24 * MIB,
        ],
        [
            2000,
            MIB,
            32 * MIB,
            12_000,
            60_000,
            5 * MIB,
            2 * MIB,
            8 * MIB,
        ],
        [
            5000,
            2 * MIB,
            64 * MIB,
            25_000,
            100_000,
            12 * MIB,
            6 * MIB,
            24 * MIB,
        ],
        [
            10_000,
            2 * MIB,
            128 * MIB,
            50_000,
            250_000,
            44 * MIB,
            16 * MIB,
            64 * MIB,
        ],
    ];
    for values in known {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/budget-project");
        let old = save_config(&store, profile(values));
        let before = files.0.borrow().clone();
        let (mut loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
        assert!(upgraded);
        assert_eq!(
            budget_values(&loaded.config.analysis),
            budget_values(&AnalysisConfig::default())
        );
        assert_non_budgets_preserved(&old.config, &loaded.config);
        assert_eq!(loaded.revision, old.revision);
        assert_eq!(*files.0.borrow(), before, "load must not mutate disk");
        store.save(&mut loaded, 1).unwrap();
        let (again, upgraded_again) = store.load_with_budget_upgrade().unwrap();
        assert!(!upgraded_again);
        assert_eq!(again.revision, 2);
        assert_eq!(
            budget_values(&again.config.analysis),
            budget_values(&AnalysisConfig::default())
        );
        for (path, raw) in before
            .iter()
            .filter(|(path, _)| path.starts_with(".atlas/local/"))
        {
            assert_eq!(&files.0.borrow()[path], raw, "immutable history changed");
        }
    }
}

#[test]
fn original_three_field_defaults_upgrade_but_custom_three_field_settings_do_not() {
    for (files_limit, file_limit, nodes_limit, should_upgrade) in [
        (800, 512 * 1024, 6000, true),
        (317, 65_536, 4321, false),
        (800, 512 * 1024, 6001, false),
    ] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/legacy-project");
        save_config(&store, hybrid());
        replace_stored_analysis(
            &files,
            json!({
                "maxFiles":files_limit, "maxFileBytes":file_limit, "maxNodes":nodes_limit,
                "features":["legacy-feature"], "exclude":["generated"], "target":"legacy-target"
            }),
        );
        let before = files.0.borrow().clone();
        let (loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
        assert_eq!(upgraded, should_upgrade);
        if should_upgrade {
            assert_eq!(
                budget_values(&loaded.config.analysis),
                budget_values(&AnalysisConfig::default())
            );
        } else {
            assert_eq!(loaded.config.analysis.max_files, files_limit);
            assert_eq!(loaded.config.analysis.max_file_bytes, file_limit);
            assert_eq!(loaded.config.analysis.max_nodes, nodes_limit);
        }
        assert_eq!(loaded.config.analysis.features, ["legacy-feature"]);
        assert_eq!(loaded.config.analysis.exclude, ["generated"]);
        assert_eq!(*files.0.borrow(), before);
    }
}

#[test]
fn explicitly_saved_new_budget_fields_are_not_mistaken_for_legacy_missing_fields() {
    for partial in [false, true] {
        let files = MemoryFiles::default();
        let store = AtlasStore::new(&files, "/explicit-mixed-project");
        let explicit = AnalysisConfig {
            max_files: 800,
            max_file_bytes: 512 * 1024,
            max_nodes: 6000,
            ..Default::default()
        };
        let saved = save_config(&store, explicit.clone());
        if partial {
            replace_stored_analysis(
                &files,
                json!({
                    "maxFiles":800, "maxFileBytes":512 * 1024, "maxNodes":6000,
                    "maxTotalBytes":AnalysisConfig::default().max_total_bytes
                }),
            );
        }
        let before = files.0.borrow().clone();
        let (loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
        assert!(
            !upgraded,
            "explicit new budget fields were treated as missing"
        );
        assert_eq!(
            budget_values(&loaded.config.analysis),
            budget_values(&saved.config.analysis)
        );
        assert_eq!(*files.0.borrow(), before);
    }
}

#[test]
fn missing_toml_uses_original_field_presence_from_the_checked_manifest_record() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/manifest-only-project");
    save_config(&store, hybrid());
    replace_stored_analysis(
        &files,
        json!({
            "maxFiles":800, "maxFileBytes":512 * 1024, "maxNodes":6000,
            "features":["keep-from-record"], "exclude":["generated"]
        }),
    );
    files.0.borrow_mut().remove(".atlas/config.toml");
    let before = files.0.borrow().clone();
    let (loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
    assert!(upgraded);
    assert_eq!(
        budget_values(&loaded.config.analysis),
        budget_values(&AnalysisConfig::default())
    );
    assert_eq!(loaded.config.analysis.features, ["keep-from-record"]);
    assert_eq!(*files.0.borrow(), before);
}

#[test]
fn any_custom_budget_preserves_the_entire_saved_group() {
    let previous = profile([
        10_000,
        2 * MIB,
        128 * MIB,
        50_000,
        250_000,
        44 * MIB,
        16 * MIB,
        64 * MIB,
    ]);
    for original in [hybrid(), previous] {
        for field in 0..8 {
            let mut values = budget_values(&original);
            values[field] += 1;
            let files = MemoryFiles::default();
            let store = AtlasStore::new(&files, "/custom-project");
            save_config(&store, profile(values));
            let (loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
            assert!(!upgraded, "custom field {field} was treated as default");
            assert_eq!(budget_values(&loaded.config.analysis), values);
        }
    }
}

#[test]
fn explicitly_saved_32_mib_node_budget_remains_custom() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/explicit-node-budget-project");
    let custom = AnalysisConfig {
        max_node_bytes: 32 * MIB,
        ..Default::default()
    };
    let saved = save_config(&store, custom);
    let before = files.0.borrow().clone();
    let (loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
    assert!(!upgraded);
    assert_eq!(loaded.config.analysis.max_node_bytes, 32 * MIB);
    assert_eq!(
        budget_values(&loaded.config.analysis),
        budget_values(&saved.config.analysis)
    );
    assert_eq!(*files.0.borrow(), before);
}

#[test]
fn current_defaults_and_unsaved_new_projects_do_not_report_an_upgrade() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/new-project");
    let (mut data, upgraded) = store.load_with_budget_upgrade().unwrap();
    assert!(!upgraded);
    assert!(files.0.borrow().is_empty());
    store.save(&mut data, 0).unwrap();
    assert!(!store.load_with_budget_upgrade().unwrap().1);
}

#[test]
fn cached_and_staging_graphs_keep_their_original_budget_evidence() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/cached-project");
    let old = save_config(&store, hybrid());
    let mut coverage = Coverage::default();
    coverage.record_budget("maxFiles", 800, 1437, "files");
    let graph = Graph {
        schema_version: SCHEMA_VERSION,
        snapshot_id: "old-budget-snapshot".into(),
        project: ProjectInfo {
            id: old.config.project_id,
            root: "/cached-project".into(),
            ..Default::default()
        },
        config: hybrid(),
        coverage,
        ..Default::default()
    };
    store.cache_graph(&graph).unwrap();
    store.cache_staging_graph(&graph).unwrap();
    let before = files.0.borrow().clone();
    assert!(store.load_with_budget_upgrade().unwrap().1);
    for loaded in [
        store.load_cached_graph().unwrap().unwrap(),
        store.load_staging_graph().unwrap().unwrap(),
    ] {
        assert_eq!(budget_values(&loaded.config), budget_values(&graph.config));
        assert_eq!(loaded.snapshot_id, "old-budget-snapshot");
        assert_eq!(loaded.coverage.budget_exceeded[0].limit, 800);
    }
    assert_eq!(*files.0.borrow(), before);
}

#[test]
fn external_manual_changes_remain_authoritative_and_stale_save_is_blocked() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/manual-project");
    let old = save_config(&store, hybrid());
    let (mut stale, upgraded) = store.load_with_budget_upgrade().unwrap();
    assert!(upgraded);
    let mut manual = old.config.clone();
    manual.analysis.max_files = 320;
    files.0.borrow_mut().insert(
        ".atlas/config.toml".into(),
        toml::to_string_pretty(&manual).unwrap(),
    );
    assert!(store.save(&mut stale, 1).unwrap_err().contains("外部修改"));
    let (mut loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
    assert!(!upgraded);
    assert_eq!(
        budget_values(&loaded.config.analysis),
        budget_values(&manual.analysis)
    );
    store.save(&mut loaded, 1).unwrap();
    assert_eq!(loaded.revision, 2);
}

#[test]
fn a_known_profile_edited_outside_the_manifest_is_not_silently_upgraded_on_load() {
    let files = MemoryFiles::default();
    let store = AtlasStore::new(&files, "/manual-default-project");
    let mut custom = hybrid();
    custom.max_files = 321;
    let mut saved = save_config(&store, custom);
    saved.config.analysis = hybrid();
    files.0.borrow_mut().insert(
        ".atlas/config.toml".into(),
        toml::to_string_pretty(&saved.config).unwrap(),
    );
    let (loaded, upgraded) = store.load_with_budget_upgrade().unwrap();
    assert!(!upgraded);
    assert_eq!(
        budget_values(&loaded.config.analysis),
        budget_values(&hybrid())
    );
}
