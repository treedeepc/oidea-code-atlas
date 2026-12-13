//! Shared source admission for discovery, analysis, and incremental cache invalidation.
//! React is expressed by JSX/TSX syntax; it is not a separate source language.
pub const SOURCE_GLOBS: &[&str] = &[
    "**/*.rs",
    "**/*.ts",
    "**/*.tsx",
    "**/*.js",
    "**/*.jsx",
    "**/*.mts",
    "**/*.cts",
    "**/*.mjs",
    "**/*.cjs",
    "**/*.vue",
    "**/*.html",
    "**/*.htm",
    "**/*.css",
    "**/*.scss",
    "**/*.sass",
    "**/*.less",
    "**/*.styl",
    "**/*.stylus",
];

pub const MANIFEST_NAMES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "tsconfig.json",
    "jsconfig.json",
];

pub const ANALYSIS_GLOBS: &[&str] = &[
    "**/*.rs",
    "**/*.ts",
    "**/*.tsx",
    "**/*.js",
    "**/*.jsx",
    "**/*.mts",
    "**/*.cts",
    "**/*.mjs",
    "**/*.cjs",
    "**/*.vue",
    "**/*.html",
    "**/*.htm",
    "**/*.css",
    "**/*.scss",
    "**/*.sass",
    "**/*.less",
    "**/*.styl",
    "**/*.stylus",
    "**/Cargo.toml",
    "**/Cargo.lock",
    "**/package.json",
    "**/tsconfig.json",
    "**/jsconfig.json",
];

pub const CONTEXT_NAMES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "tsconfig.json",
    "jsconfig.json",
    "mod.rs",
    "lib.rs",
    "main.rs",
    "index.ts",
    "index.tsx",
    "index.js",
    "index.jsx",
    "main.ts",
    "main.tsx",
    "main.js",
    "main.jsx",
    "App.tsx",
    "App.jsx",
    "index.mts",
    "index.mjs",
    "index.cts",
    "index.cjs",
    "App.vue",
    "index.vue",
    "index.html",
    "index.htm",
];

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn language_id(path: &str) -> Option<&'static str> {
    match file_name(path).rsplit_once('.')?.1 {
        "rs" => Some("rust"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "vue" => Some("vue"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "scss" | "sass" => Some("sass"),
        "less" => Some("less"),
        "styl" | "stylus" => Some("stylus"),
        _ => None,
    }
}

pub fn is_source_path(path: &str) -> bool {
    language_id(path).is_some()
}

pub fn is_script_path(path: &str) -> bool {
    matches!(language_id(path), Some("typescript" | "javascript"))
}

pub fn is_script_container_path(path: &str) -> bool {
    language_id(path) == Some("vue")
}

pub fn is_markup_path(path: &str) -> bool {
    matches!(language_id(path), Some("vue" | "html"))
}

pub fn is_style_path(path: &str) -> bool {
    matches!(language_id(path), Some("css" | "sass" | "less" | "stylus"))
}

pub fn is_manifest_path(path: &str) -> bool {
    MANIFEST_NAMES.contains(&file_name(path))
}

pub fn is_analysis_input(path: &str) -> bool {
    is_source_path(path) || is_manifest_path(path)
}

pub fn is_entry_path(path: &str) -> bool {
    let name = file_name(path);
    if matches!(name, "mod.rs" | "lib.rs" | "main.rs") {
        return true;
    }
    (is_script_path(path) || is_markup_path(path))
        && name.rsplit_once('.').is_some_and(|(stem, _)| {
            matches!(
                stem,
                "index" | "main" | "App" | "app" | "page" | "layout" | "route"
            )
        })
}

pub fn project_language<'a>(paths: impl IntoIterator<Item = &'a str>) -> &'static str {
    let mut language = None;
    for path in paths {
        if let Some(next) = language_id(path) {
            if language.is_some_and(|current| current != next) {
                return "mixed";
            }
            language = Some(next);
        }
    }
    language.unwrap_or("unknown")
}
