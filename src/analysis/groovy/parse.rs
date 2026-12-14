use std::{collections::BTreeSet, ops::ControlFlow};
use tree_sitter::{ParseOptions, ParseState, Parser, Tree};

const MAX_PARSE_POLLS: usize = 16_000;
const MAX_CST_NODES: usize = 200_000;
const MAX_CST_DEPTH: usize = 160;

pub(super) fn tree(text: &str) -> Result<Tree, String> {
    let mut parser = Parser::new();
    parser
        .set_language(&dekobon_tree_sitter_groovy::LANGUAGE.into())
        .map_err(|error| format!("Groovy grammar unavailable: {error}"))?;
    let mut polls = 0usize;
    let mut progress = |_state: &ParseState| {
        polls += 1;
        if polls > MAX_PARSE_POLLS {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let bytes = text.as_bytes();
    let tree = parser.parse_with_options(
        &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
        None, Some(ParseOptions::new().progress_callback(&mut progress)),
    ).ok_or_else(|| "parse-progress-limit: bounded Groovy parser work exceeded; source was not marked analyzed".to_owned())?;
    let mut cursor = tree.walk();
    let mut count = 0usize;
    let mut depth = 0usize;
    loop {
        count += 1;
        if count > MAX_CST_NODES {
            return Err(format!(
                "syntax-node-limit: Groovy CST exceeds {MAX_CST_NODES} nodes"
            ));
        }
        if depth > MAX_CST_DEPTH {
            return Err(format!(
                "syntax-depth-limit: Groovy CST nesting exceeds {MAX_CST_DEPTH}"
            ));
        }
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            let point = node.start_position();
            return Err(format!(
                "invalid Groovy syntax at line {} column {} ({})",
                point.row + 1,
                point.column + 1,
                node.kind()
            ));
        }
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                drop(cursor);
                return Ok(tree);
            }
            depth = depth.saturating_sub(1);
        }
    }
}

/// Read known neighboring paths without executing a build or resolving the whole dependency closure.
pub(crate) fn dependency_paths(path: &str, text: &str, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(tree) = tree(text) else {
        return Vec::new();
    };
    let mut package = String::new();
    let mut imports = Vec::new();
    let mut identifiers = BTreeSet::new();
    let mut cursor = tree.walk();
    for node in tree.root_node().named_children(&mut cursor) {
        if node.kind() == "package_declaration" {
            if let Some(name) = node.child_by_field_name("name") {
                package = compact(name.utf8_text(text.as_bytes()).unwrap_or(""));
            }
        } else if node.kind() == "import_declaration"
            && let Some(name) = node.child_by_field_name("name")
        {
            let mut import = compact(name.utf8_text(text.as_bytes()).unwrap_or(""));
            let raw = node.utf8_text(text.as_bytes()).unwrap_or("");
            let wildcard = raw
                .split_whitespace()
                .any(|part| part.trim_end_matches(';').ends_with(".*"))
                || import.ends_with(".*");
            import = import.trim_end_matches(".*").into();
            let is_static = raw.split_whitespace().nth(1) == Some("static");
            if is_static && !wildcard {
                import = import
                    .rsplit_once('.')
                    .map_or(import.clone(), |(owner, _)| owner.into());
            }
            if imports.len() < 128 {
                imports.push((import, wildcard && !is_static));
            }
        }
    }
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if matches!(node.kind(), "identifier" | "type_identifier") && identifiers.len() < 4096 {
            identifiers.insert(node.utf8_text(text.as_bytes()).unwrap_or("").to_string());
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return neighbors(path, &package, &imports, &identifiers, known);
            }
        }
    }
}
fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}
fn neighbors(
    path: &str,
    package: &str,
    imports: &[(String, bool)],
    identifiers: &BTreeSet<String>,
    known: &BTreeSet<String>,
) -> Vec<String> {
    let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
    let module_root = path.split_once("/src/").map(|(root, _)| root);
    let exact: BTreeSet<_> = imports
        .iter()
        .filter(|(_, wildcard)| !wildcard)
        .map(|(name, _)| name.as_str())
        .collect();
    let wildcard_packages: BTreeSet<_> = imports
        .iter()
        .filter(|(_, wildcard)| *wildcard)
        .map(|(name, _)| name.as_str())
        .collect();
    let import_names: BTreeSet<_> = exact
        .iter()
        .filter_map(|name| name.rsplit('.').next())
        .collect();
    let mut candidates = Vec::new();
    let mut work = 0usize;
    for candidate in known {
        work += 1;
        if work > 32_768 {
            break;
        }
        if candidate == path
            || !matches!(
                crate::language::language_id(candidate),
                Some("groovy" | "java" | "kotlin")
            )
        {
            continue;
        }
        let Some((stem, _)) = candidate.rsplit_once('.') else {
            continue;
        };
        let simple = stem.rsplit('/').next().unwrap_or(stem);
        if !identifiers.contains(simple) && !import_names.contains(simple) {
            continue;
        }
        let dotted = stem.replace('/', ".");
        let mut suffix = dotted.as_str();
        let mut exact_import = false;
        let mut same_package = package.is_empty()
            && candidate
                .rsplit_once('/')
                .map_or("", |(directory, _)| directory)
                == directory;
        let mut wildcard_import = false;
        loop {
            work += 1;
            if work > 32_768 {
                break;
            }
            exact_import |= exact.contains(suffix);
            if let Some((parent, _)) = suffix.rsplit_once('.') {
                same_package |= !package.is_empty() && parent == package;
                wildcard_import |= wildcard_packages.contains(parent);
            }
            let Some((_, rest)) = suffix.split_once('.') else {
                break;
            };
            suffix = rest;
        }
        if exact_import || (same_package || wildcard_import) && identifiers.contains(simple) {
            candidates.push((
                usize::from(
                    !module_root.is_some_and(|root| candidate.starts_with(&format!("{root}/"))),
                ),
                usize::from(!exact_import),
                candidate.clone(),
            ));
            if candidates.len() >= 128 {
                break;
            }
        }
    }
    candidates.sort();
    candidates.into_iter().map(|(_, _, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grammar_accepts_groovy_specific_syntax() {
        let source = r#"package demo
import java.time.Instant as Clock
trait Named { String name() { 'ok' } }
class Worker implements Named {
  String value
  Worker(String value) { this.value = value }
  def run(int count = 1) { helper(count); return "${value}" }
  private int helper(int count) { count + 1 }
}
def scriptFn(x) { x }
scriptFn 2
"#;
        let parsed = tree(source).expect("valid Groovy");
        assert!(!parsed.root_node().has_error());
    }
    #[test]
    fn malformed_source_is_not_accepted_as_complete() {
        assert!(tree("class Broken { def run( {").is_err());
    }
    #[test]
    fn depth_is_bounded_without_recursive_tree_walk() {
        let source = format!(
            "def run() {{ return {}1{} }}",
            "(".repeat(200),
            ")".repeat(200)
        );
        assert!(tree(&source).is_err());
    }
}
