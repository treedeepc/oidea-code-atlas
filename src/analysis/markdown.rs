//! Local Markdown documents. Destinations are matched against admitted paths only.
use super::{
    source::{directory, join_relative},
    *,
};
use crate::language::is_markdown;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::ops::Range;

pub(crate) struct Index<'a> {
    files: BTreeSet<&'a str>,
    aliases: BTreeMap<String, Option<&'a str>>,
}

impl<'a> Index<'a> {
    pub(crate) fn new(paths: impl Iterator<Item = &'a String>) -> Self {
        let mut files = BTreeSet::new();
        let mut aliases = BTreeMap::new();
        for path in paths.filter(|p| is_markdown(p)) {
            files.insert(path.as_str());
            let name = path.rsplit('/').next().unwrap();
            for key in [name, name.rsplit_once('.').unwrap().0] {
                aliases
                    .entry(key.to_owned())
                    .and_modify(|v| *v = None)
                    .or_insert(Some(path.as_str()));
            }
        }
        Self { files, aliases }
    }

    fn alias(&mut self, name: &str, path: &'a str) {
        self.aliases
            .entry(name.to_owned())
            .and_modify(|known| {
                if *known != Some(path) {
                    *known = None;
                }
            })
            .or_insert(Some(path));
    }

    fn resolve(&self, from: &str, raw: &str, wiki: bool) -> Option<&'a str> {
        let url = raw.split(['#', '?']).next()?.trim();
        if url.is_empty() || url.len() > 2048 {
            return None;
        }
        let path = percent_encoding::percent_decode_str(url)
            .decode_utf8()
            .ok()?;
        if path.contains([':', '\\', '\0']) || path.starts_with("//") || path.ends_with('/') {
            return None;
        }
        let lookup = |key: &str| {
            if let Some(found) = self.files.get(key) {
                return Some(*found);
            }
            if !wiki || is_markdown(key) {
                return None;
            }
            let mut hits = ["md", "MD", "markdown", "MARKDOWN"]
                .into_iter()
                .filter_map(|ext| self.files.get(format!("{key}.{ext}").as_str()).copied());
            let hit = hits.next()?;
            hits.next().is_none().then_some(hit)
        };
        if let Some(root) = path.strip_prefix('/') {
            return lookup(&join_relative("", root)?);
        }
        let key = join_relative(directory(from), &path)?;
        if let Some(found) = lookup(&key) {
            return Some(found);
        }
        if !wiki {
            return None;
        }
        if path.contains('/') {
            return lookup(&join_relative("", &path)?);
        }
        self.aliases.get(path.as_ref()).copied().flatten()
    }

    fn links<'b>(
        &'b self,
        from: &'b str,
        text: &'b str,
    ) -> impl Iterator<Item = (Option<&'a str>, Range<usize>, bool)> + 'b {
        let options = Options::ENABLE_WIKILINKS
            | Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
        Parser::new_ext(text, options)
            .into_offset_iter()
            .filter_map(move |(event, range)| {
                let (dest_url, link_type) = match event {
                    Event::Start(Tag::Link {
                        dest_url,
                        link_type,
                        ..
                    }) => (dest_url, link_type),
                    Event::Start(Tag::Image {
                        dest_url,
                        link_type: link_type @ LinkType::WikiLink { .. },
                        ..
                    }) => (dest_url, link_type),
                    _ => return None,
                };
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                let raw = dest_url.split(['#', '?']).next()?.trim();
                if raw.is_empty() || raw.contains(':') || raw.starts_with("//") {
                    return None;
                }
                let target = self.resolve(from, &dest_url, wiki);
                if target == Some(from) || (!wiki && target.is_none() && !is_markdown(raw)) {
                    return None;
                }
                Some((target, range, wiki))
            })
    }

    pub(crate) fn dependencies(&self, path: &str, text: &str) -> Vec<String> {
        let mut found = BTreeSet::new();
        for (target, _, _) in self.links(path, text) {
            if let Some(target) = target {
                found.insert(target.to_owned());
            }
            if found.len() >= 128 {
                break;
            }
        }
        found.into_iter().collect()
    }
}

pub(super) fn package(engine: &mut Engine<'_>) -> PackageIdentity {
    let package = PackageIdentity {
        id: stable_id("markdown-workspace", &engine.graph.project.id),
        name: "Markdown 文档".into(),
        version: "unversioned".into(),
        source: "markdown-workspace:.".into(),
        workspace: true,
        ..Default::default()
    };
    let id = package_node_id(&package.id);
    if !engine.node_ids.contains(&id)
        && engine
            .add_node(GraphNode {
                id,
                name: package.name.clone(),
                qualified_name: package.name.clone(),
                kind: "package".into(),
                parent_id: Some(stable_id("project-node", &engine.graph.project.id)),
                package_id: package.id.clone(),
                summary: "项目内 Markdown 文档与双向引用".into(),
                ..Default::default()
            })
            .is_some()
    {
        engine.graph.packages.push(package.clone());
    }
    package
}

pub(super) fn analyze(engine: &mut Engine<'_>, focus: Option<Focus<'_>>) -> script::ScriptAnalysis {
    let mut keep = script::ScriptAnalysis::default();
    let mut paths: Vec<_> = engine
        .files
        .keys()
        .filter(|p| is_markdown(p))
        .cloned()
        .collect();
    if paths.is_empty() {
        return keep;
    }
    let package = package(engine);
    let selected = |path: &str| focus.is_some_and(|f| f.contains(path));
    paths.sort_by_key(|p| (!selected(p), !crate::language::is_entry_path(p)));
    let mut ids = BTreeMap::new();
    let mut index = Index::new(paths.iter());
    let mut tag_fields = BTreeMap::new();
    for path in &paths {
        let file = &engine.files[path];
        let id = stable_id("markdown-file", &format!("{}\0{path}", package.id));
        let mut info = Vec::new();
        if let Ok(Some(header)) = frontmatter::header(&file.text) {
            for (key, label) in [
                ("title", "标题"),
                ("date", "日期"),
                ("aliases", "别名"),
                ("tags", "标签"),
            ] {
                let Ok(Some((range, values))) = header.field(key) else {
                    continue;
                };
                if values.is_empty() {
                    continue;
                }
                info.push(format!("{label} · {}", values.join("、")));
                if matches!(key, "aliases" | "title") {
                    for name in &values {
                        index.alias(name, path);
                    }
                }
                if key == "tags" {
                    tag_fields.insert(path, (range, values));
                }
            }
        }
        let node = GraphNode {
            id: id.clone(),
            name: path.rsplit('/').next().unwrap().into(),
            qualified_name: path.clone(),
            kind: "file".into(),
            parent_id: Some(package_node_id(&package.id)),
            package_id: package.id.clone(),
            source: Some(engine.anchor(file, &package, path, "file", 0..file.text.len())),
            entry_point: crate::language::is_entry_path(path),
            summary: if info.is_empty() {
                "Markdown 文档 · 出链与反向引用".into()
            } else {
                info.join("　")
            },
            ..Default::default()
        };
        if engine.add_node(node).is_none() {
            break;
        }
        if selected(path) {
            keep.protected_nodes.insert(id.clone());
            keep.protected_nodes.insert(package_node_id(&package.id));
        }
        ids.insert(path.as_str(), id);
    }
    for path in &paths {
        if engine.is_batch_context(path) {
            continue;
        }
        let Some(owner) = ids.get(path.as_str()) else {
            continue;
        };
        let file = engine.files[path].clone();
        if let Some((range, tags)) = tag_fields.get(path) {
            for name in tags {
                let name = name.trim().trim_start_matches('#').trim();
                if name.is_empty() {
                    continue;
                }
                let tag = stable_id("markdown-tag", &format!("{}\0{name}", package.id));
                if engine
                    .add_node(GraphNode {
                        id: tag.clone(),
                        name: format!("#{name}"),
                        kind: "tag".into(),
                        qualified_name: format!("Markdown · #{name}"),
                        parent_id: Some(package_node_id(&package.id)),
                        package_id: package.id.clone(),
                        summary: "查看引用此标签的 Markdown 文档".into(),
                        ..Default::default()
                    })
                    .is_none()
                {
                    break;
                }
                let source =
                    engine.relation_anchor(&file, &package, name, "references", range.clone());
                if !engine.add_edge(GraphEdge {
                    from: owner.clone(),
                    to: tag,
                    kind: "references".into(),
                    confidence: "confirmed".into(),
                    evidence: format!("文档标签 · {path} → #{name}"),
                    source: Some(source),
                    ..Default::default()
                }) {
                    break;
                }
            }
        }
        for (target, range, wiki) in index.links(path, &file.text) {
            let Some(target) = target else {
                engine.limitation("markdown-link-unresolved: 链接目标未载入、不存在或同名笔记不唯一，未建立引用关系");
                continue;
            };
            let Some(to) = ids.get(target) else { continue };
            let source = engine.relation_anchor(&file, &package, path, "references", range);
            if !engine.add_edge(GraphEdge {
                from: owner.clone(),
                to: to.clone(),
                kind: "references".into(),
                confidence: "confirmed".into(),
                evidence: format!(
                    "{} · {path} → {target}",
                    if wiki {
                        "Wiki 双链"
                    } else {
                        "Markdown 链接"
                    }
                ),
                source: Some(source),
                ..Default::default()
            }) {
                break;
            }
        }
        engine.analyzed.insert(path.clone());
    }
    keep
}
