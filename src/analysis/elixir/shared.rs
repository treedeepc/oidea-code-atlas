//! Shared graph bookkeeping; each language has its own CST extractor and binding rules.
use crate::analysis::{
    Engine, Focus, clip_text, package_node_id,
    polyglot::{Catalog, add_relation, parse_tree},
    script::ScriptAnalysis,
    source::SourceFile,
};
use crate::model::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use tree_sitter::{Language, Node};

pub(in crate::analysis) fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}
pub(in crate::analysis) fn text<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    file.text.get(node.byte_range()).unwrap_or("")
}
pub(in crate::analysis) struct Declaration {
    pub id: String,
    pub name: String,
    pub qualified: String,
    pub kind: &'static str,
    pub parent: Option<usize>,
    pub range: Range<usize>,
    pub signature: String,
    pub documentation: String,
    pub private: bool,
    pub aliases: Vec<String>,
}
pub(in crate::analysis) struct Relation {
    pub from: Option<usize>,
    pub groups: Vec<Vec<String>>,
    pub kind: &'static str,
    pub range: Range<usize>,
}
pub(in crate::analysis) struct Draft {
    pub path: String,
    pub file_id: String,
    pub package: PackageIdentity,
    pub language: &'static str,
    pub declarations: Vec<Declaration>,
    pub relations: Vec<Relation>,
    pub limited: bool,
    pub visible_files: Option<BTreeSet<String>>,
    pub emit: bool,
    max_nodes: usize,
    max_node_bytes: usize,
    max_relations: usize,
    max_relation_bytes: usize,
    node_bytes: usize,
    relation_bytes: usize,
    occurrences: BTreeMap<(&'static str, String), usize>,
    grouped: BTreeMap<(&'static str, String), usize>,
}
impl Draft {
    #[allow(clippy::too_many_arguments)]
    pub fn declare(
        &mut self,
        file: &SourceFile,
        parent: Option<usize>,
        node: Node<'_>,
        name: &str,
        qualified: String,
        kind: &'static str,
        private: bool,
        group: bool,
    ) -> Option<usize> {
        let key = (kind, qualified.clone());
        if group && let Some(index) = self.grouped.get(&key).copied() {
            let declaration = &mut self.declarations[index];
            declaration.range.start = declaration.range.start.min(node.start_byte());
            declaration.range.end = declaration.range.end.max(node.end_byte());
            return Some(index);
        }
        let bytes = name.len() + qualified.len() + 2048 + 256;
        if self.declarations.len() >= self.max_nodes
            || self.node_bytes.saturating_add(bytes) > self.max_node_bytes
        {
            self.limited = true;
            return None;
        }
        self.node_bytes += bytes;
        let occurrence = self.occurrences.entry(key.clone()).or_default();
        let ordinal = *occurrence;
        *occurrence += 1;
        let id = stable_id(
            &format!("{}-symbol", self.language),
            &format!(
                "{}\0{}\0{qualified}\0{kind}\0{ordinal}",
                self.package.id, self.path
            ),
        );
        let body = node.child_by_field_name("body").or_else(|| {
            children(node)
                .into_iter()
                .find(|n| matches!(n.kind(), "do_block" | "match"))
        });
        let end = body
            .map_or(node.end_byte(), |body| body.start_byte())
            .max(node.start_byte());
        let signature = clip_text(
            file.text.get(node.start_byte()..end).unwrap_or("").trim(),
            2048,
        );
        let index = self.declarations.len();
        self.declarations.push(Declaration {
            id,
            name: name.into(),
            qualified,
            kind,
            parent,
            range: node.byte_range(),
            signature,
            documentation: String::new(),
            private,
            aliases: vec![],
        });
        if group {
            self.grouped.insert(key, index);
        }
        Some(index)
    }
    pub fn relation(
        &mut self,
        from: Option<usize>,
        groups: Vec<Vec<String>>,
        kind: &'static str,
        range: Range<usize>,
    ) {
        if !self.emit || groups.iter().all(Vec::is_empty) {
            return;
        }
        let bytes = groups.iter().flatten().map(String::len).sum::<usize>() + 160;
        if self.relations.len() >= self.max_relations
            || self.relation_bytes.saturating_add(bytes) > self.max_relation_bytes
        {
            self.limited = true;
            return;
        }
        self.relation_bytes += bytes;
        self.relations.push(Relation {
            from,
            groups,
            kind,
            range,
        });
    }
    pub fn file_import(&mut self, path: String, range: Range<usize>) {
        self.relation(None, vec![vec![format!("@file:{path}")]], "imports", range);
    }
}
type Extractor = fn(&SourceFile, Node<'_>, &mut Draft);
pub(in crate::analysis) fn run(
    engine: &mut Engine<'_>,
    focus: Option<Focus<'_>>,
    language: &'static str,
    label: &str,
    grammar: Language,
    extract: Extractor,
    limitation: &str,
) -> Result<ScriptAnalysis, String> {
    let mut result = ScriptAnalysis::default();
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|p| crate::language::language_id(p) == Some(language))
        .cloned()
        .collect();
    if paths.is_empty() {
        return Ok(result);
    }
    paths.sort_by_key(|path| {
        (
            usize::from(!focus.is_some_and(|f| f.contains(path))),
            path.clone(),
        )
    });
    let catalog = Catalog::build(engine, language);
    let mut drafts = Vec::new();
    let mut pending = 0usize;
    let mut pending_bytes = 0usize;
    for path in paths {
        let file = engine.files[&path].clone();
        let package = catalog.owner(&path).clone();
        catalog.add_package(engine, &package);
        let file_id = stable_id(
            &format!("{language}-file"),
            &format!("{}\0{path}", package.id),
        );
        if engine
            .add_node(GraphNode {
                id: file_id.clone(),
                name: path.rsplit('/').next().unwrap_or(&path).into(),
                qualified_name: path.clone(),
                kind: "file".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, &package, &path, "file", 0..file.text.len())),
                summary: format!("{label} CST declarations; conservative syntax relationships"),
                ..Default::default()
            })
            .is_none()
        {
            continue;
        }
        let parsed = if language == "haskell" {
            crate::analysis::haskell::normalize(&file.path, &file.text)
        } else {
            file.text.clone()
        };
        let tree = match parse_tree(&parsed, grammar.clone(), label) {
            Ok(tree) => tree,
            Err(error) => {
                engine
                    .graph
                    .coverage
                    .errors
                    .push(format!("{language}-parse: {path}: {error}"));
                engine.graph.coverage.truncated = true;
                continue;
            }
        };
        let mut draft = Draft {
            path: path.clone(),
            file_id: file_id.clone(),
            package,
            language,
            declarations: vec![],
            relations: vec![],
            limited: false,
            visible_files: None,
            emit: !engine.is_batch_context(&path),
            max_nodes: engine
                .input
                .config
                .max_nodes
                .saturating_sub(engine.graph.nodes.len()),
            max_node_bytes: engine
                .input
                .config
                .max_node_bytes
                .saturating_sub(engine.node_bytes),
            max_relations: engine.input.config.max_edges.saturating_sub(pending),
            max_relation_bytes: engine
                .input
                .config
                .max_edge_bytes
                .saturating_sub(pending_bytes),
            node_bytes: 0,
            relation_bytes: 0,
            occurrences: BTreeMap::new(),
            grouped: BTreeMap::new(),
        };
        extract(&file, tree.root_node(), &mut draft);
        for declaration in &draft.declarations {
            let parent_id = declaration
                .parent
                .and_then(|i| draft.declarations.get(i))
                .map(|d| d.id.clone())
                .unwrap_or_else(|| file_id.clone());
            if engine
                .add_node(GraphNode {
                    id: declaration.id.clone(),
                    name: declaration.name.clone(),
                    qualified_name: declaration.qualified.clone(),
                    kind: declaration.kind.into(),
                    parent_id: Some(parent_id),
                    package_id: draft.package.id.clone(),
                    source: Some(engine.anchor(
                        &file,
                        &draft.package,
                        &declaration.qualified,
                        declaration.kind,
                        declaration.range.clone(),
                    )),
                    signature: declaration.signature.clone(),
                    documentation: declaration.documentation.clone(),
                    visibility: if declaration.private {
                        "private"
                    } else {
                        "public"
                    }
                    .into(),
                    entry_point: declaration.name == "main" && declaration.kind == "function",
                    ..Default::default()
                })
                .is_none()
            {
                draft.limited = true;
            }
        }
        pending += draft.relations.len();
        pending_bytes += draft.relation_bytes;
        if draft.limited {
            engine.graph.coverage.truncated = true;
            engine.limitation(format!("{language}-work-limit: declaration or pending relationship window exceeded; source is not marked analyzed"));
        } else {
            engine.analyzed.insert(path);
        }
        drafts.push(draft);
    }
    let mut names: BTreeMap<(String, String), Vec<(usize, usize)>> = BTreeMap::new();
    let files: BTreeMap<_, _> = drafts
        .iter()
        .enumerate()
        .map(|(i, d)| (d.path.clone(), i))
        .collect();
    for (i, draft) in drafts.iter().enumerate() {
        for (j, declaration) in draft.declarations.iter().enumerate() {
            for name in std::iter::once(&declaration.qualified).chain(declaration.aliases.iter()) {
                names
                    .entry((draft.package.id.clone(), name.clone()))
                    .or_default()
                    .push((i, j));
            }
        }
    }
    for draft in &drafts {
        if !draft.emit {
            continue;
        }
        let file = engine.files[&draft.path].clone();
        for relation in &draft.relations {
            let from = relation
                .from
                .and_then(|i| draft.declarations.get(i))
                .map(|d| d.id.as_str())
                .unwrap_or(&draft.file_id);
            for group in &relation.groups {
                let mut targets = BTreeSet::new();
                for name in group {
                    let (name, public_only) = name
                        .strip_prefix("@public:")
                        .map_or((name.as_str(), false), |name| (name, true));
                    if let Some(path) = name.strip_prefix("@file:") {
                        if let Some(index) = files.get(path) {
                            targets.insert(drafts[*index].file_id.clone());
                        }
                        continue;
                    }
                    for (i, j) in names
                        .get(&(draft.package.id.clone(), name.to_owned()))
                        .into_iter()
                        .flatten()
                    {
                        let target = &drafts[*i];
                        let symbol = &target.declarations[*j];
                        if public_only && symbol.private {
                            continue;
                        }
                        if target.path != draft.path
                            && (symbol.private
                                || draft
                                    .visible_files
                                    .as_ref()
                                    .is_some_and(|paths| !paths.contains(&target.path)))
                        {
                            continue;
                        }
                        if relation.kind == "calls"
                            && !matches!(
                                symbol.kind,
                                "function" | "method" | "constructor" | "class"
                            )
                        {
                            continue;
                        }
                        if matches!(relation.kind, "uses-type" | "extends" | "implements")
                            && !matches!(
                                symbol.kind,
                                "class"
                                    | "module"
                                    | "type"
                                    | "struct"
                                    | "enum"
                                    | "trait"
                                    | "interface"
                            )
                        {
                            continue;
                        }
                        if engine.node_ids.contains(&symbol.id) {
                            targets.insert(symbol.id.clone());
                        }
                    }
                }
                if targets.len() == 1 {
                    add_relation(
                        engine,
                        &file,
                        &draft.package,
                        from,
                        targets.iter().next().unwrap(),
                        relation.kind,
                        relation.range.clone(),
                        &format!(
                            "{label} CST syntax candidate; runtime dispatch, macro execution and compiler inference are not performed"
                        ),
                    );
                    break;
                } else if targets.len() > 1 {
                    break;
                }
            }
        }
    }
    catalog.add_dependencies(engine);
    engine.limitation(limitation);
    if let Some(focus) = focus {
        result.protected_nodes.extend(
            engine
                .graph
                .nodes
                .iter()
                .filter(|n| n.source.as_ref().is_some_and(|s| focus.contains(&s.path)))
                .map(|n| n.id.clone()),
        );
        result.protected_edges.extend(
            engine
                .graph
                .edges
                .iter()
                .filter(|e| e.source.as_ref().is_some_and(|s| focus.contains(&s.path)))
                .map(|e| e.id.clone()),
        );
    }
    Ok(result)
}
pub(in crate::analysis) fn join(base: &str, relative: &str) -> Option<String> {
    if relative.starts_with('/') || relative.contains('\\') || relative.contains(':') {
        return None;
    }
    let mut pieces: Vec<_> = base.split('/').filter(|s| !s.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                pieces.pop()?;
            }
            _ => pieces.push(part),
        }
    }
    Some(pieces.join("/"))
}
pub(in crate::analysis) fn comment(file: &SourceFile, node: Node<'_>) -> String {
    let mut comments = Vec::new();
    let mut prior = node.prev_named_sibling();
    let mut row = node.start_position().row;
    while let Some(item) = prior {
        if !matches!(item.kind(), "comment" | "haddock") || item.end_position().row + 1 < row {
            break;
        }
        comments.push(
            text(file, item)
                .trim_start_matches('#')
                .trim_start_matches("--")
                .trim()
                .to_owned(),
        );
        row = item.start_position().row;
        prior = item.prev_named_sibling();
        if comments.len() >= 32 {
            break;
        }
    }
    comments.reverse();
    clip_text(&comments.join("\n"), 4096)
}
