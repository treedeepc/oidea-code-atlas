//! Read admission for MCP. Only the invocation-bound Project is used.
//! Requires the host's MCP single-root resolver; see docs/mcp-phase1.md.
use super::errors::{McpError, Result};
use crate::{analysis, language, model::*};
use openidea_plugin::{Error, FileKind, Project};
use serde::Deserialize;
use std::collections::BTreeSet;

pub(super) const MAX_TARGETS: usize = 8;
pub(super) const MAX_INPUTS: usize = 32;
pub(super) const MAX_FILE_BYTES: usize = 512 * 1024;
pub(super) const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;
const METADATA_BYTES: usize = 256 * 1024;
const CATALOG_LIMIT: u32 = 10_000;

#[derive(Clone)]
pub(super) struct Settings {
    pub root: String,
    pub project_id: String,
    pub analysis: AnalysisConfig,
    pub fingerprint: String,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub sources: BTreeSet<String>,
    pub inputs: BTreeSet<String>,
    pub saturated: bool,
}

pub(super) fn path(raw: &str) -> Result<String> {
    let normalized = raw.replace('\\', "/");
    if normalized.is_empty()
        || normalized.len() > 4096
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.chars().any(char::is_control)
        || normalized.split('/').count() > 32
        || normalized.split('/').any(|part| {
            let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            part.is_empty()
                || matches!(part, "." | "..")
                || part.ends_with(['.', ' '])
                || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || (stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
    {
        return Err(McpError::new(
            "INVALID_PATH",
            "Expected a normalized project-relative file path.",
        ));
    }
    Ok(normalized)
}

fn sensitive(path: &str) -> bool {
    path.split('/').any(|part| {
        let lower = part.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            ".ssh"
                | ".aws"
                | ".azure"
                | ".gnupg"
                | ".env"
                | "id_rsa"
                | "id_ed25519"
                | "credentials"
                | "secrets"
        ) || lower.starts_with(".env.")
            || lower.starts_with("credentials.")
            || lower.starts_with("secrets.")
            || lower.ends_with(".pem")
            || lower.ends_with(".p12")
            || lower.ends_with(".pfx")
            || lower.ends_with(".key")
    })
}

pub(super) fn admitted(raw: &str, config: &AnalysisConfig, source_only: bool) -> Result<String> {
    let relative = path(raw)?;
    if sensitive(&relative) {
        return Err(McpError::new(
            "SENSITIVE_PATH",
            "Credential and secret files are not exposed by Atlas MCP.",
        ));
    }
    if analysis::source_excluded(&relative, &config.exclude)
        || analysis::source_excluded(
            &relative.to_lowercase(),
            &config
                .exclude
                .iter()
                .map(|p| p.to_lowercase())
                .collect::<Vec<_>>(),
        )
    {
        return Err(McpError::new(
            "FILE_EXCLUDED",
            format!("Excluded by project analysis rules: {relative}"),
        ));
    }
    if if source_only {
        !language::is_source_path(&relative)
    } else {
        !language::is_analysis_input(&relative)
    } {
        return Err(McpError::new(
            "UNSUPPORTED_SOURCE",
            "Only supported source files and bounded build context are admitted.",
        ));
    }
    Ok(relative)
}

/// stat is only a size/type preflight. The host must validate the real path again
/// on read_bytes; plugin-side lexical checks cannot replace host canonical checks.
fn read_optional(project: &Project, relative: &str, limit: usize) -> Result<Option<String>> {
    let stat = match project.stat(relative) {
        Ok(stat) => stat,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if stat.kind != FileKind::File {
        return Err(McpError::new(
            "INVALID_PATH",
            format!("Not a regular file: {relative}"),
        ));
    }
    if stat.size > limit as u64 {
        return Err(McpError::new(
            "SOURCE_LIMIT",
            format!("{relative} exceeds the {limit}-byte request limit."),
        ));
    }
    let bytes = project.read_bytes(relative)?;
    if bytes.len() > limit {
        return Err(McpError::new(
            "SOURCE_LIMIT",
            format!("{relative} exceeds the {limit}-byte request limit."),
        ));
    }
    String::from_utf8(bytes).map(Some).map_err(|_| {
        McpError::new(
            "INVALID_ENCODING",
            format!("Source is not UTF-8: {relative}"),
        )
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    project_id: String,
    config: Record,
}
#[derive(Deserialize)]
struct Record {
    path: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AnalysisSettings {
    schema_version: u32,
    config_version: u32,
    project_id: String,
    analysis: AnalysisConfig,
}
impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            config_version: 0,
            project_id: String::new(),
            analysis: AnalysisConfig::default(),
        }
    }
}

/// Deliberately does not load AI settings, notes, requests, view state, archives,
/// or migration code. An absent store remains absent after MCP calls.
pub(super) fn settings(project: &Project) -> Result<Settings> {
    let root = project
        .root()?
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    let manifest = read_optional(project, ".atlas/manifest.json", METADATA_BYTES)?
        .map(|text| {
            serde_json::from_str::<Manifest>(&text)
                .map_err(|_| McpError::new("INVALID_CONFIG", "Invalid Atlas manifest."))
        })
        .transpose()?;
    if manifest
        .as_ref()
        .is_some_and(|m| m.schema_version != SCHEMA_VERSION)
    {
        return Err(McpError::new(
            "INVALID_CONFIG",
            "Unsupported Atlas manifest schema.",
        ));
    }
    let editable = read_optional(project, ".atlas/config.toml", METADATA_BYTES)?;
    let config = if let Some(text) = editable {
        toml::from_str::<AnalysisSettings>(&text)
            .map_err(|_| McpError::new("INVALID_CONFIG", "Invalid Atlas analysis configuration."))?
    } else if let Some(m) = &manifest {
        if m.config.sha256.len() != 64
            || !m.config.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || m.config.path != format!(".atlas/local/{}.json", m.config.sha256)
        {
            return Err(McpError::new(
                "INVALID_CONFIG",
                "Invalid Atlas configuration record path.",
            ));
        }
        let text = read_optional(project, &m.config.path, METADATA_BYTES)?.ok_or_else(|| {
            McpError::new("INVALID_CONFIG", "Atlas configuration record is missing.")
        })?;
        if content_hash(&text) != m.config.sha256 {
            return Err(McpError::new(
                "INVALID_CONFIG",
                "Atlas configuration checksum mismatch.",
            ));
        }
        serde_json::from_str::<AnalysisSettings>(&text)
            .map_err(|_| McpError::new("INVALID_CONFIG", "Invalid Atlas configuration record."))?
    } else {
        AnalysisSettings {
            project_id: stable_id("project", &root),
            ..Default::default()
        }
    };
    if config.schema_version != SCHEMA_VERSION
        || config.config_version > CONFIG_VERSION
        || config.project_id.is_empty()
        || config.project_id.len() > 100
        || manifest
            .as_ref()
            .is_some_and(|m| m.project_id != config.project_id)
    {
        return Err(McpError::new(
            "INVALID_CONFIG",
            "Atlas project identity or configuration schema is invalid.",
        ));
    }
    config
        .analysis
        .validate_budgets()
        .map_err(|message| McpError::new("INVALID_CONFIG", message))?;
    if config.analysis.exclude.len() > 256
        || config
            .analysis
            .exclude
            .iter()
            .any(|value| value.len() > 4096)
    {
        return Err(McpError::new(
            "INVALID_CONFIG",
            "Analysis exclusion rules exceed the MCP metadata budget.",
        ));
    }
    let fingerprint = analysis::config_fingerprint(&config.analysis);
    Ok(Settings {
        root,
        project_id: config.project_id,
        analysis: config.analysis,
        fingerprint,
    })
}

pub(super) fn catalog(project: &Project, settings: &Settings) -> Result<Catalog> {
    let found = project.find_files("**/*", CATALOG_LIMIT)?;
    let mut catalog = Catalog {
        saturated: found.len() >= CATALOG_LIMIT as usize,
        ..Default::default()
    };
    let prefix = format!("{}/", settings.root);
    for raw in found {
        let normalized = raw.replace('\\', "/");
        let relative = if normalized.starts_with('/') || normalized.as_bytes().get(1) == Some(&b':')
        {
            // An invocation's file search may use a multi-project host index.
            // Never accept an absolute result from another root.
            let same_prefix = normalized.get(..prefix.len()).is_some_and(|head| {
                if cfg!(target_os = "windows") || settings.root.as_bytes().get(1) == Some(&b':') {
                    head.eq_ignore_ascii_case(&prefix)
                } else {
                    head == prefix
                }
            });
            if !same_prefix {
                continue;
            }
            &normalized[prefix.len()..]
        } else {
            &normalized
        };
        if let Ok(path) = admitted(relative, &settings.analysis, false) {
            if language::is_source_path(&path) {
                catalog.sources.insert(path.clone());
            }
            catalog.inputs.insert(path);
        }
    }
    Ok(catalog)
}

fn context_names(source: &str) -> &'static [&'static str] {
    match language::language_id(source).unwrap_or("") {
        "rust" => &["Cargo.toml", "Cargo.lock"],
        "java" | "kotlin" | "groovy" => &[
            "pom.xml",
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
        "python" => &["pyproject.toml", "setup.cfg"],
        "go" => &["go.mod", "go.work"],
        "php" => &["composer.json"],
        "csharp" => &[
            "Directory.Build.props",
            "Directory.Packages.props",
            "global.json",
        ],
        "c" | "cpp" | "objc" | "objcpp" => &["CMakeLists.txt", "meson.build"],
        "dart" => &["pubspec.yaml"],
        "swift" => &["Package.swift", "Package.resolved"],
        "elixir" => &["mix.exs"],
        "haskell" => &["cabal.project", "stack.yaml"],
        "scala" => &["build.sbt", "pom.xml"],
        "ruby" => &["Gemfile"],
        "odin" => &["ols.json"],
        "zig" => &["build.zig", "build.zig.zon"],
        _ => &["package.json", "tsconfig.json", "jsconfig.json"],
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    }
}

pub(super) struct Prepared {
    pub input: ProjectInput,
    pub fingerprint: String,
    pub source_paths: Vec<String>,
}

pub(super) fn prepare(
    project: &Project,
    settings: &Settings,
    catalog: &Catalog,
    targets: &[String],
) -> Result<Prepared> {
    if targets.is_empty() || targets.len() > MAX_TARGETS {
        return Err(McpError::new(
            "SOURCE_LIMIT",
            "An MCP snapshot holds 1–8 explicitly selected files; use resetScope:true to start a new scope.",
        ));
    }
    let mut candidates = BTreeSet::new();
    for target in targets {
        admitted(target, &settings.analysis, true)?;
        candidates.insert(target.clone());
        let mut directory = target.rsplit_once('/').map_or("", |(parent, _)| parent);
        loop {
            for name in context_names(target) {
                candidates.insert(join(directory, name));
            }
            // Real Rust ancestor declarations establish module identity. These are
            // actual files, never synthesized modules based on directory names.
            if target.ends_with(".rs") {
                for name in ["lib.rs", "main.rs", "mod.rs", "src/lib.rs", "src/main.rs"] {
                    candidates.insert(join(directory, name));
                }
                if !directory.is_empty() {
                    candidates.insert(format!("{directory}.rs"));
                }
            }
            for candidate in &catalog.inputs {
                if candidate.rsplit_once('/').map_or("", |(parent, _)| parent) == directory
                    && (candidate.ends_with(".csproj") || candidate.ends_with(".cabal"))
                {
                    candidates.insert(candidate.clone());
                }
            }
            if directory.is_empty() {
                break;
            }
            directory = directory.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }
    let mut config = settings.analysis.clone();
    config.max_files = config.max_files.min(MAX_INPUTS);
    config.max_file_bytes = config.max_file_bytes.min(MAX_FILE_BYTES);
    config.max_total_bytes = config.max_total_bytes.min(MAX_INPUT_BYTES);
    config.max_nodes = config.max_nodes.min(2000);
    config.max_edges = config.max_edges.min(8000);
    config.max_node_bytes = config.max_node_bytes.min(2 * 1024 * 1024);
    config.max_edge_bytes = config.max_edge_bytes.min(1024 * 1024);
    config.max_graph_bytes = config.max_graph_bytes.min(4 * 1024 * 1024);
    config.use_cargo_metadata = false;
    let mut files = Vec::new();
    let mut bytes = 0usize;
    let mut omissions = Vec::new();
    for candidate in candidates {
        if let Err(error) = admitted(&candidate, &settings.analysis, false) {
            if targets.contains(&candidate) {
                return Err(error);
            }
            continue;
        }
        let optional_lock = candidate.ends_with("/Cargo.lock")
            || candidate == "Cargo.lock"
            || candidate.ends_with("/Package.resolved")
            || candidate == "Package.resolved";
        let text = match read_optional(project, &candidate, config.max_file_bytes) {
            Err(error)
                if optional_lock
                    && error.code == "SOURCE_LIMIT"
                    && !targets.contains(&candidate) =>
            {
                omissions.push(format!("lock-context-omitted: {candidate} exceeds this request's byte budget; exact dependency versions may be unresolved."));
                continue;
            }
            result => result?,
        };
        let Some(text) = text else {
            if targets.contains(&candidate) {
                return Err(McpError::new(
                    "NOT_FOUND",
                    format!("Source file is missing: {candidate}"),
                ));
            }
            continue;
        };
        bytes = bytes.saturating_add(text.len());
        if files.len() >= config.max_files || bytes > config.max_total_bytes {
            return Err(McpError::new(
                "SOURCE_LIMIT",
                "Selected files and required context exceed this MCP request's input budget; analyze a smaller scope.",
            ));
        }
        files.push(InputFile {
            path: candidate,
            text,
            unsaved: false,
        });
    }
    let source_paths: Vec<_> = files
        .iter()
        .filter(|file| language::is_source_path(&file.path))
        .map(|file| file.path.clone())
        .collect();
    let identities: Vec<_> = files
        .iter()
        .map(|file| (&file.path, content_hash(&file.text)))
        .collect();
    let fingerprint = stable_id(
        "mcp-input",
        &serde_json::to_string(&(
            &settings.root,
            &settings.project_id,
            &settings.fingerprint,
            targets,
            identities,
            &omissions,
        ))
        .expect("serializable fingerprints"),
    );
    let mut limitations = vec![
        "on-demand-mcp: Only selected disk sources and bounded build/module context were analyzed; missing relationships do not prove absence.".into(),
        "syntax-relations: Calls may remain candidates; reflection, dynamic dispatch and unselected sources are not exhaustively resolved.".into(),
        "context-incomplete: Build context discovery is bounded and may omit indexed project manifests; this is not an atomic project-wide snapshot.".into(),
    ];
    limitations.extend(omissions);
    Ok(Prepared {
        input: ProjectInput {
            root: settings.root.clone(),
            project_id: settings.project_id.clone(),
            files,
            config,
            initial_coverage: Coverage {
                truncated: true,
                limitations,
                ..Default::default()
            },
            ..Default::default()
        },
        fingerprint,
        source_paths,
    })
}
