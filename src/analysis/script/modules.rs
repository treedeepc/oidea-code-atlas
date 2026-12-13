//! JavaScript / TypeScript module paths are resolved from supplied inputs only.
//! No filesystem access, package installation, build execution or global name guessing.
use super::super::source::{directory, join_relative};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const EXTENSIONS: &[&str] = &[
    "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "vue", "html", "htm", "css", "scss",
    "sass", "less", "styl", "stylus",
];

#[derive(Clone, Default)]
pub(super) struct Config {
    pub directory: String,
    pub typescript: bool,
    pub base_url: Option<String>,
    pub paths: BTreeMap<String, Vec<String>>,
    pub extends: bool,
}

/// Strip JSONC comments and trailing commas while retaining all string contents and offsets.
/// A slash in "https://..." and an escaped quote must never become a comment delimiter.
pub(super) fn jsonc(text: &str) -> Result<Value, serde_json::Error> {
    let mut bytes = text.as_bytes().to_vec();
    let mut i = usize::from(bytes.starts_with(&[0xef, 0xbb, 0xbf])) * 3;
    if i == 3 {
        bytes[..3].fill(b' ');
    }
    let mut string = false;
    while i < bytes.len() {
        if string {
            if bytes[i] == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if bytes[i] == b'"' {
                string = false;
            }
            i += 1;
        } else if bytes[i] == b'"' {
            string = true;
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                bytes[i] = b' ';
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            bytes[i] = b' ';
            bytes[i + 1] = b' ';
            i += 2;
            while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                if !matches!(bytes[i], b'\r' | b'\n') {
                    bytes[i] = b' ';
                }
                i += 1;
            }
            if i + 1 >= bytes.len() {
                return Err(<serde_json::Error as serde::de::Error>::custom(
                    "unterminated JSONC block comment",
                ));
            }
            if i + 1 < bytes.len() {
                bytes[i] = b' ';
                bytes[i + 1] = b' ';
                i += 2;
            }
        } else {
            i += 1;
        }
    }
    string = false;
    i = 0;
    while i < bytes.len() {
        if string {
            if bytes[i] == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if bytes[i] == b'"' {
                string = false;
            }
        } else if bytes[i] == b'"' {
            string = true;
        } else if bytes[i] == b',' {
            let mut next = i + 1;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if next < bytes.len() && matches!(bytes[next], b'}' | b']') {
                bytes[i] = b' ';
            }
        }
        i += 1;
    }
    serde_json::from_slice(&bytes)
}

pub(super) fn configs(inputs: &[(String, String)]) -> Vec<Config> {
    let mut result = Vec::new();
    for (path, text) in inputs {
        if !matches!(
            path.rsplit('/').next(),
            Some("tsconfig.json" | "jsconfig.json")
        ) {
            continue;
        }
        let Ok(value) = jsonc(text) else {
            continue;
        };
        let base = directory(path).to_string();
        let options = &value["compilerOptions"];
        let base_url = options["baseUrl"]
            .as_str()
            .and_then(|p| join_relative(&base, p));
        let paths = options["paths"]
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .map(|(alias, values)| {
                        (
                            alias.clone(),
                            values
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .take(32)
                                .map(str::to_owned)
                                .collect(),
                        )
                    })
                    .take(256)
                    .collect()
            })
            .unwrap_or_default();
        result.push(Config {
            directory: base,
            typescript: path.ends_with("tsconfig.json"),
            base_url,
            paths,
            extends: value.get("extends").is_some(),
        });
    }
    result.sort_by(|a, b| {
        b.directory
            .len()
            .cmp(&a.directory.len())
            .then(b.typescript.cmp(&a.typescript))
            .then(a.directory.cmp(&b.directory))
    });
    result
}

const STYLE_EXTENSIONS: &[&str] = &["css", "scss", "sass", "less", "styl", "stylus"];

pub(in crate::analysis) fn style_path_candidates(base: &str, importer: &str) -> Vec<String> {
    fn add_variants(out: &mut Vec<String>, path: String) {
        let leaf = path.rsplit('/').next().unwrap_or(&path);
        if !leaf.starts_with('_') {
            let dir = directory(&path);
            let partial = if dir.is_empty() {
                format!("_{leaf}")
            } else {
                format!("{dir}/_{leaf}")
            };
            out.push(path);
            out.push(partial);
        } else {
            out.push(path);
        }
    }

    let leaf = base.rsplit('/').next().unwrap_or(base);
    let extension = leaf.rsplit_once('.').map(|(_, extension)| extension);
    let mut out = Vec::new();
    if extension.is_some_and(|extension| STYLE_EXTENSIONS.contains(&extension)) {
        add_variants(&mut out, base.to_owned());
        return out;
    }
    if extension.is_some_and(|extension| EXTENSIONS.contains(&extension)) {
        return out;
    }
    let preferred = importer.rsplit_once('.').map(|(_, extension)| extension);
    let mut extensions = STYLE_EXTENSIONS.to_vec();
    extensions.sort_by_key(|extension| Some(*extension) != preferred);
    for extension in &extensions {
        add_variants(&mut out, format!("{base}.{extension}"));
    }
    for extension in &extensions {
        add_variants(&mut out, format!("{base}/index.{extension}"));
    }
    out
}

fn path_candidates(base: &str, prefer_typescript: bool) -> Vec<String> {
    let mut out = Vec::new();
    if !prefer_typescript {
        out.push(base.to_owned());
    }
    let ext = base.rsplit_once('.').map(|(_, ext)| ext);
    // TypeScript source may explicitly import the emitted .js/.mjs/.cjs name.
    match ext {
        Some("js") => {
            let stem = &base[..base.len() - 3];
            out.push(format!("{stem}.ts"));
            out.push(format!("{stem}.tsx"));
        }
        Some("jsx") => out.push(format!("{}.tsx", &base[..base.len() - 4])),
        Some("mjs") => out.push(format!("{}.mts", &base[..base.len() - 4])),
        Some("cjs") => out.push(format!("{}.cts", &base[..base.len() - 4])),
        _ => {}
    }
    if prefer_typescript {
        out.push(base.to_owned());
    }
    if !ext.is_some_and(|ext| EXTENSIONS.contains(&ext)) {
        let extensions: Vec<_> = if prefer_typescript {
            EXTENSIONS.to_vec()
        } else {
            ["js", "jsx", "mjs", "cjs"]
                .into_iter()
                .chain(
                    EXTENSIONS
                        .iter()
                        .copied()
                        .filter(|ext| !matches!(*ext, "js" | "jsx" | "mjs" | "cjs")),
                )
                .collect()
        };
        for ext in &extensions {
            out.push(format!("{base}.{ext}"));
        }
        for ext in &extensions {
            out.push(format!("{base}/index.{ext}"));
        }
    }
    out
}

pub(super) fn resolve(
    importer: &str,
    specifier: &str,
    known: &BTreeSet<String>,
    configs: &[Config],
) -> Option<String> {
    if specifier.contains('\0') || specifier.contains('\\') || specifier.starts_with('/') {
        return None;
    }
    let mut bases = Vec::new();
    if specifier.starts_with("./") || specifier.starts_with("../") {
        bases.push(join_relative(directory(importer), specifier)?);
    } else if let Some(config) = configs.iter().find(|config| {
        config.directory.is_empty() || importer.starts_with(&format!("{}/", config.directory))
    }) {
        let mut matching = Vec::new();
        for (pattern, targets) in &config.paths {
            let matched = if let Some((prefix, suffix)) = pattern.split_once('*') {
                if suffix.contains('*') {
                    None
                } else {
                    specifier
                        .strip_prefix(prefix)
                        .and_then(|middle| middle.strip_suffix(suffix))
                        .map(str::to_owned)
                }
            } else {
                (specifier == pattern).then(String::new)
            };
            if let Some(middle) = matched {
                matching.push((
                    !pattern.contains('*'),
                    pattern.split('*').next().unwrap_or("").len(),
                    pattern,
                    targets,
                    middle,
                ));
            }
        }
        matching.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
        if let Some((_, _, _, targets, middle)) = matching.first() {
            for target in targets.iter() {
                if let Some(base) = join_relative(
                    config.base_url.as_deref().unwrap_or(&config.directory),
                    &target.replace('*', middle),
                ) {
                    bases.push(base);
                }
            }
        }
        if let Some(base_url) = &config.base_url
            && let Some(base) = join_relative(base_url, specifier)
        {
            bases.push(base);
        }
    }
    bases
        .into_iter()
        .flat_map(|p| {
            if crate::language::is_style_path(importer) {
                style_path_candidates(&p, importer)
            } else {
                path_candidates(
                    &p,
                    importer.ends_with(".vue")
                        || matches!(crate::language::language_id(importer), Some("typescript")),
                )
            }
        })
        .find(|path| known.contains(path))
}

/// Same resolver used by the host's bounded dependency discovery and the pure graph engine.
pub(crate) fn resolve_module_path(
    importer: &str,
    specifier: &str,
    known: &BTreeSet<String>,
    config_files: &[(String, String)],
) -> Option<String> {
    resolve(importer, specifier, known, &configs(config_files))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jsonc_preserves_strings_and_accepts_comments_and_trailing_commas() {
        let value = jsonc(
            r#"{"url":"https://x.test/a//b","escaped":"quote\"//ok",/* x */"values":[1,2,],}"#,
        )
        .unwrap();
        assert_eq!(value["url"], "https://x.test/a//b");
        assert_eq!(value["escaped"], "quote\"//ok");
        assert_eq!(value["values"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn paths_are_scoped_and_cannot_escape_root() {
        let known = BTreeSet::from([
            "src/a.ts".into(),
            "src/index.tsx".into(),
            "other/a.ts".into(),
        ]);
        let config = vec![(
            "tsconfig.json".into(),
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#.into(),
        )];
        assert_eq!(
            resolve_module_path("src/main.ts", "@/a", &known, &config),
            Some("src/a.ts".into())
        );
        assert_eq!(
            resolve_module_path("src/main.ts", "./a.js", &known, &config),
            Some("src/a.ts".into())
        );
        assert_eq!(
            resolve_module_path("src/main.ts", "../src", &known, &config),
            Some("src/index.tsx".into())
        );
        assert_eq!(
            resolve_module_path("src/main.ts", "../../other/a", &known, &config),
            None
        );
        assert_eq!(resolve_module_path("src/main.ts", "a", &known, &[]), None);
    }
    #[test]
    fn style_aliases_use_stylesheet_candidates_and_partial_indexes() {
        let known = BTreeSet::from([
            "src/theme.ts".into(),
            "src/theme.css".into(),
            "src/_theme.scss".into(),
            "src/_tokens.less".into(),
            "src/palette/_index.scss".into(),
            "src/stylus/index.stylus".into(),
        ]);
        let config = vec![(
            "tsconfig.json".into(),
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#.into(),
        )];
        for (importer, specifier, expected) in [
            ("src/App.vue.scss", "@/theme", "src/_theme.scss"),
            ("src/main.css", "@/theme", "src/theme.css"),
            ("src/main.less", "@/tokens", "src/_tokens.less"),
            ("src/main.scss", "@/palette", "src/palette/_index.scss"),
            ("src/main.stylus", "@/stylus", "src/stylus/index.stylus"),
            ("src/main.scss", "src/theme", "src/_theme.scss"),
            ("src/main.js", "./_theme.scss", "src/_theme.scss"),
        ] {
            assert_eq!(
                resolve_module_path(importer, specifier, &known, &config),
                Some(expected.into()),
                "{importer}: {specifier}"
            );
        }
        assert_eq!(
            resolve_module_path("src/main.scss", "@/theme.ts", &known, &config),
            None
        );
    }
}
