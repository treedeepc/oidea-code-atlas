//! 开发期只读验收入口：用真实 Rust 项目验证分析器，不连接宿主或调用模型。
use openidea_plugin_treedeep_atlas::{analysis, model::*};
use std::{env, fs, path::Path};

fn collect(
    root: &Path,
    dir: &Path,
    files: &mut Vec<InputFile>,
    config: &AnalysisConfig,
) -> Result<(), String> {
    let mut entries = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        // 不跟随符号链接，避免验证时意外扫描授权目录以外的源码。
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if !config.exclude.iter().any(|exclude| exclude == &name) {
                collect(root, &path, files, config)?;
            }
        } else if kind.is_file()
            && (name == "Cargo.toml"
                || name == "Cargo.lock"
                || path.extension().is_some_and(|x| x == "rs"))
        {
            if files.len() >= config.max_files {
                return Err("只读验收入口达到文件上限，请缩小项目范围".into());
            }
            if entry.metadata().map_err(|e| e.to_string())?.len() > config.max_file_bytes as u64 {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            files.push(InputFile {
                path: path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/"),
                text,
                unsaved: false,
            });
        }
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let root = env::args().nth(1).unwrap_or_else(|| ".".into());
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let config = AnalysisConfig::default();
    let mut files = Vec::new();
    collect(&root, &root, &mut files, &config)?;
    let root_text = root.to_string_lossy().to_string();
    let graph = analysis::analyze(&ProjectInput {
        project_id: stable_id("project", &root_text),
        root: root_text,
        files,
        config,
        ..Default::default()
    })?;
    if env::args().any(|a| a == "--graph") {
        println!(
            "{}",
            serde_json::to_string(&graph).map_err(|e| e.to_string())?
        );
    } else {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({
            "project": graph.project, "snapshot": graph.snapshot_id,
            "packages": graph.packages.len(), "nodes": graph.nodes.len(), "edges": graph.edges.len(),
            "entryPoints": graph.nodes.iter().filter(|n| n.entry_point).count(),
            "coverage": graph.coverage,
        })).map_err(|e| e.to_string())?);
    }
    Ok(())
}
