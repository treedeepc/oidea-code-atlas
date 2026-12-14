//! Static JVM build identities. Maven/Gradle files are read as data; no build is executed.
use crate::analysis::{Engine, clip_text, package_node_id, source::directory};
use crate::model::*;
use std::{collections::BTreeMap, ops::Range};

const MAX_XML_NODES: u32 = 20_000;
const MAX_BUILD_TOKENS: usize = 50_000;
const MAX_DEPENDENCIES: usize = 2_048;

#[derive(Default)]
struct Manifest {
    group: String,
    name: String,
    version: String,
    dependencies: Vec<Dependency>,
    dynamic: bool,
}
struct Dependency {
    name: String,
    version: String,
    scope: String,
    range: Range<usize>,
}
struct DeclaredDependency {
    owner: String,
    package: PackageIdentity,
    path: String,
    range: Range<usize>,
    scope: String,
}

/// Keep package ownership independent of the source files admitted in a particular batch.
pub(in crate::analysis) struct Catalog {
    packages: Vec<PackageIdentity>,
    dependencies: Vec<DeclaredDependency>,
}
impl Catalog {
    pub(in crate::analysis) fn build(engine: &mut Engine<'_>) -> Self {
        let manifests: Vec<_> = engine
            .files
            .values()
            .filter(|file| {
                crate::language::JAVA_MANIFEST_NAMES
                    .contains(&file.path.rsplit('/').next().unwrap_or(""))
            })
            .cloned()
            .collect();
        let mut parsed = BTreeMap::new();
        for file in &manifests {
            let result = if file.path.ends_with("pom.xml") {
                parse_maven(&file.text)
            } else {
                parse_gradle(&file.text)
            };
            match result {
                Ok(value) => {
                    if value.dynamic {
                        engine.limitation("java-build-static: Maven profiles, inherited properties, Gradle expressions/plugins/version catalogs and generated source configuration are not evaluated; only supplied declarations are shown");
                    }
                    engine.analyzed.insert(file.path.clone());
                    parsed.insert(file.path.clone(), value);
                }
                Err(error) => {
                    engine
                        .graph
                        .coverage
                        .errors
                        .push(format!("java-config-parse: {}: {error}", file.path));
                    engine.graph.coverage.truncated = true;
                    // An invalid nearest manifest still owns its directory; never borrow another module's identity.
                    parsed.insert(file.path.clone(), Manifest::default());
                }
            }
        }
        let mut roots: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for file in &manifests {
            roots
                .entry(directory(&file.path).into())
                .or_default()
                .push(file.path.clone());
        }
        let mut packages = Vec::new();
        let mut dependencies = Vec::new();
        for (root, mut paths) in roots {
            paths.sort_by_key(|path| (manifest_priority(path), path.clone()));
            let selected = &paths[0];
            let value = &parsed[selected];
            let settings_name = paths
                .iter()
                .filter(|path| {
                    path.rsplit('/')
                        .next()
                        .unwrap_or("")
                        .starts_with("settings.gradle")
                })
                .filter_map(|path| parsed.get(path))
                .find(|item| !item.name.is_empty())
                .map(|item| item.name.as_str());
            let fallback = if root.is_empty() {
                engine.workspace_name.as_str()
            } else {
                root.rsplit('/').next().unwrap_or(&root)
            };
            let name = if !value.name.is_empty() {
                value.name.as_str()
            } else {
                settings_name.unwrap_or(fallback)
            };
            let name = if value.group.is_empty() {
                name.to_string()
            } else {
                format!("{}:{name}", value.group)
            };
            let identity = PackageIdentity {
                id: stable_id(
                    "java-package",
                    &format!("{}\0{selected}", engine.graph.project.id),
                ),
                name: clip_text(&name, 512),
                version: if value.version.is_empty() {
                    "unversioned".into()
                } else {
                    clip_text(&value.version, 512)
                },
                source: format!(
                    "{}-workspace:{root}",
                    if selected.ends_with("pom.xml") {
                        "maven"
                    } else {
                        "gradle"
                    }
                ),
                manifest_path: selected.clone(),
                workspace: true,
                resolved: false,
                ..Default::default()
            };
            let build_count = paths
                .iter()
                .filter(|path| {
                    !path
                        .rsplit('/')
                        .next()
                        .unwrap_or("")
                        .starts_with("settings.gradle")
                })
                .count();
            if build_count > 1 {
                engine.limitation(format!("java-build-selection: {root:?} has multiple build manifests; {selected} supplies module identity, other manifests remain configuration evidence"));
            }
            for dependency in &value.dependencies {
                let package = PackageIdentity {
                    id: stable_id(
                        "java-declared",
                        &format!(
                            "{}\0{}\0{}\0{}",
                            identity.id, dependency.name, dependency.version, dependency.scope
                        ),
                    ),
                    name: clip_text(&dependency.name, 512),
                    version: if dependency.version.is_empty() {
                        "unspecified".into()
                    } else {
                        clip_text(&dependency.version, 512)
                    },
                    source: format!("java-declared:{}", dependency.name),
                    resolved: false,
                    ..Default::default()
                };
                dependencies.push(DeclaredDependency {
                    owner: identity.id.clone(),
                    package,
                    path: selected.clone(),
                    range: dependency.range.clone(),
                    scope: dependency.scope.clone(),
                });
            }
            packages.push(identity);
        }
        if packages
            .iter()
            .all(|package| !directory(&package.manifest_path).is_empty())
        {
            packages.push(PackageIdentity {
                id: stable_id("java-workspace", &engine.graph.project.id),
                name: engine.workspace_name.clone(),
                version: "unversioned".into(),
                source: "java-workspace:.".into(),
                workspace: true,
                ..Default::default()
            });
        }
        packages.sort_by(|a, b| {
            directory(&b.manifest_path)
                .len()
                .cmp(&directory(&a.manifest_path).len())
                .then(a.id.cmp(&b.id))
        });
        let catalog = Self {
            packages,
            dependencies,
        };
        // Save all supplied build/configuration hashes, including settings and ancestor POMs.
        for file in manifests {
            let package = catalog.owner(&file.path);
            catalog.add_package(engine, package);
            if file.path == package.manifest_path {
                continue;
            }
            if engine.add_node(GraphNode {
                id: stable_id("java-config", &format!("{}\0{}", engine.graph.project.id, file.path)),
                name: file.path.rsplit('/').next().unwrap_or(&file.path).into(),
                qualified_name: file.path.clone(),
                kind: "configuration".into(),
                parent_id: Some(package_node_id(&package.id)),
                package_id: package.id.clone(),
                source: Some(engine.anchor(&file, package, &file.path, "configuration", 0..file.text.len())),
                summary: "Supplied JVM build configuration; expressions and build tasks are not executed".into(),
                ..Default::default()
            }).is_none() {
                engine.limitation(format!("configuration-anchor-limit: {}; Java build configuration hash could not be retained", file.path));
            }
        }
        catalog
    }

    pub(in crate::analysis) fn owner(&self, path: &str) -> &PackageIdentity {
        self.packages
            .iter()
            .find(|package| {
                let dir = directory(&package.manifest_path);
                dir.is_empty() || path.starts_with(&format!("{dir}/"))
            })
            .expect("Java root owner")
    }

    pub(in crate::analysis) fn add_package(
        &self,
        engine: &mut Engine<'_>,
        package: &PackageIdentity,
    ) {
        let external = !package.workspace;
        let source = engine
            .files
            .get(&package.manifest_path)
            .map(|file| engine.anchor(file, package, &package.name, "package", 0..file.text.len()));
        if engine.add_node(GraphNode {
            id: package_node_id(&package.id),
            name: package.name.clone(),
            qualified_name: format!("{}@{}", package.name, package.version),
            kind: "package".into(),
            parent_id: (!external).then(|| stable_id("project-node", &engine.graph.project.id)),
            package_id: package.id.clone(),
            source,
            external,
            summary: if external { "Declared JVM dependency; classpath and installed artifact version are unresolved" } else { "JVM source module; static Maven/Gradle declarations, no build execution" }.into(),
            ..Default::default()
        }).is_some() && !engine.graph.packages.iter().any(|existing| existing.id == package.id) {
            engine.graph.packages.push(package.clone());
        }
    }

    pub(in crate::analysis) fn add_dependencies(&self, engine: &mut Engine<'_>) {
        for dependency in &self.dependencies {
            if !engine
                .node_ids
                .contains(&package_node_id(&dependency.owner))
            {
                continue;
            }
            self.add_package(engine, &dependency.package);
            let owner = self
                .packages
                .iter()
                .find(|package| package.id == dependency.owner)
                .expect("dependency owner");
            let source = engine.files.get(&dependency.path).map(|file| {
                engine.relation_anchor(
                    file,
                    owner,
                    &dependency.package.name,
                    "declares-dependency",
                    dependency.range.clone(),
                )
            });
            engine.add_edge(GraphEdge {
                from: package_node_id(&dependency.owner),
                to: package_node_id(&dependency.package.id),
                kind: "declares-dependency".into(),
                confidence: "candidate".into(),
                evidence: "Static build dependency declaration; artifact resolution, inherited versions and runtime classpath are unknown".into(),
                source,
                conditions: if dependency.scope.is_empty() { vec![] } else { vec![format!("scope: {}", dependency.scope)] },
                ..Default::default()
            });
        }
    }
}

fn manifest_priority(path: &str) -> u8 {
    match path.rsplit('/').next().unwrap_or(path) {
        "pom.xml" => 0,
        "build.gradle.kts" => 1,
        "build.gradle" => 2,
        "settings.gradle.kts" => 3,
        _ => 4,
    }
}
fn child_text(node: roxmltree::Node<'_, '_>, name: &str) -> String {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
        .and_then(|child| child.text())
        .unwrap_or("")
        .trim()
        .to_string()
}
fn parse_maven(text: &str) -> Result<Manifest, String> {
    let document = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
            entity_resolver: None,
        },
    )
    .map_err(|error| error.to_string())?;
    let project = document.root_element();
    if project.tag_name().name() != "project" {
        return Err("expected a Maven project root element".into());
    }
    let mut value = Manifest {
        group: child_text(project, "groupId"),
        name: child_text(project, "artifactId"),
        version: child_text(project, "version"),
        ..Default::default()
    };
    if let Some(parent) = project
        .children()
        .find(|node| node.is_element() && node.tag_name().name() == "parent")
    {
        if value.group.is_empty() {
            value.group = child_text(parent, "groupId");
        }
        if value.version.is_empty() {
            value.version = child_text(parent, "version");
        }
        value.dynamic = true;
    }
    if value.name.is_empty() {
        return Err("Maven project has no direct artifactId".into());
    }
    for list in project
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "dependencies")
    {
        for dependency in list
            .children()
            .filter(|node| node.is_element() && node.tag_name().name() == "dependency")
        {
            if value.dependencies.len() >= MAX_DEPENDENCIES {
                return Err(format!(
                    "manifest-dependency-limit: more than {MAX_DEPENDENCIES} direct dependencies"
                ));
            }
            let group = child_text(dependency, "groupId");
            let artifact = child_text(dependency, "artifactId");
            if artifact.is_empty() || group.is_empty() {
                value.dynamic = true;
                continue;
            }
            let version = child_text(dependency, "version");
            value.dynamic |= version.contains("${")
                || group.contains("${")
                || artifact.contains("${")
                || version.is_empty();
            value.dependencies.push(Dependency {
                name: format!("{group}:{artifact}"),
                version,
                scope: child_text(dependency, "scope"),
                range: dependency.range(),
            });
        }
    }
    value.dynamic |= text.contains("${")
        || project.children().any(|node| {
            node.is_element()
                && matches!(
                    node.tag_name().name(),
                    "profiles" | "dependencyManagement" | "properties" | "build"
                )
        });
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Word,
    String,
    Punct(char),
    Newline,
}
#[derive(Clone, Debug)]
struct Token {
    kind: Kind,
    value: String,
    range: Range<usize>,
}
fn build_tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0usize;
    let mut delimiters = Vec::new();
    while at < bytes.len() {
        if tokens.len() >= MAX_BUILD_TOKENS {
            return Err(
                "manifest-token-limit: Gradle configuration exceeds 50000 lexical tokens".into(),
            );
        }
        let start = at;
        match bytes[at] {
            b'\r' | b'\n' => {
                at += 1;
                if tokens
                    .last()
                    .is_none_or(|token: &Token| token.kind != Kind::Newline)
                {
                    tokens.push(Token {
                        kind: Kind::Newline,
                        value: String::new(),
                        range: start..at,
                    });
                }
            }
            byte if byte.is_ascii_whitespace() => at += 1,
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at += 2;
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at += 2;
                let mut comments = 1usize;
                while at < bytes.len() && comments != 0 {
                    if bytes.get(at..at + 2) == Some(b"/*") {
                        comments += 1;
                        at += 2;
                    } else if bytes.get(at..at + 2) == Some(b"*/") {
                        comments -= 1;
                        at += 2;
                    } else {
                        at += 1;
                    }
                    if comments > 64 {
                        return Err("manifest-depth-limit: nested Gradle comments exceed 64".into());
                    }
                }
                if comments != 0 {
                    return Err("unterminated Gradle block comment".into());
                }
            }
            quote @ (b'\'' | b'"') => {
                let triple = bytes
                    .get(at..at + 3)
                    .is_some_and(|slice| slice == [quote, quote, quote]);
                let width = if triple { 3 } else { 1 };
                at += width;
                let begin = at;
                let mut escaped = false;
                let mut closed = false;
                while at < bytes.len() {
                    if !triple && bytes[at] == b'\\' {
                        escaped = true;
                        at = (at + 2).min(bytes.len());
                        continue;
                    }
                    if bytes
                        .get(at..at + width)
                        .is_some_and(|slice| slice.iter().all(|byte| *byte == quote))
                    {
                        let raw = &text[begin..at];
                        at += width;
                        tokens.push(Token {
                            kind: Kind::String,
                            value: if escaped || raw.contains('$') {
                                String::new()
                            } else {
                                raw.into()
                            },
                            range: start..at,
                        });
                        closed = true;
                        break;
                    }
                    at += 1;
                }
                if !closed {
                    return Err("unterminated Gradle string".into());
                }
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                at += 1;
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                tokens.push(Token {
                    kind: Kind::Word,
                    value: text[start..at].into(),
                    range: start..at,
                });
            }
            byte => {
                // Non-ASCII text cannot be a recognized build keyword. Advance one UTF-8 character.
                let character = text[at..].chars().next().expect("character boundary");
                at += character.len_utf8();
                if matches!(byte, b'{' | b'(' | b'[') {
                    delimiters.push(byte);
                }
                if matches!(byte, b'}' | b')' | b']') {
                    let expected = match byte {
                        b'}' => b'{',
                        b')' => b'(',
                        _ => b'[',
                    };
                    if delimiters.pop() != Some(expected) {
                        return Err("mismatched Gradle delimiter".into());
                    }
                }
                if delimiters.len() > 64 {
                    return Err("manifest-depth-limit: Gradle delimiter nesting exceeds 64".into());
                }
                tokens.push(Token {
                    kind: Kind::Punct(character),
                    value: String::new(),
                    range: start..at,
                });
            }
        }
    }
    if !delimiters.is_empty() {
        return Err("unclosed Gradle delimiter".into());
    }
    Ok(tokens)
}
fn parse_gradle(text: &str) -> Result<Manifest, String> {
    let tokens = build_tokens(text)?;
    let mut value = Manifest::default();
    let mut braces = Vec::<String>::new();
    let mut parentheses = 0usize;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        let statement_start = index == 0
            || matches!(
                tokens[index - 1].kind,
                Kind::Newline | Kind::Punct(';') | Kind::Punct('{') | Kind::Punct('}')
            );
        if matches!(token.kind, Kind::Punct('(') | Kind::Punct('[')) {
            parentheses += 1;
        } else if matches!(token.kind, Kind::Punct(')') | Kind::Punct(']')) {
            parentheses = parentheses.saturating_sub(1);
        }
        if token.kind == Kind::Punct('{') {
            let name = index
                .checked_sub(1)
                .and_then(|i| tokens.get(i))
                .filter(|previous| previous.kind == Kind::Word)
                .map(|previous| previous.value.clone())
                .unwrap_or_default();
            braces.push(name);
        } else if token.kind == Kind::Punct('}') {
            braces.pop();
        } else if braces.is_empty()
            && parentheses == 0
            && statement_start
            && token.kind == Kind::Word
        {
            let (field, after) = if token.value == "rootProject"
                && tokens
                    .get(index + 1)
                    .is_some_and(|t| t.kind == Kind::Punct('.'))
                && tokens
                    .get(index + 2)
                    .is_some_and(|t| t.kind == Kind::Word && t.value == "name")
            {
                ("name", index + 3)
            } else if token.value == "project"
                && tokens
                    .get(index + 1)
                    .is_some_and(|t| t.kind == Kind::Punct('.'))
                && tokens.get(index + 2).is_some_and(|t| {
                    t.kind == Kind::Word && matches!(t.value.as_str(), "group" | "version")
                })
            {
                (tokens[index + 2].value.as_str(), index + 3)
            } else {
                (token.value.as_str(), index + 1)
            };
            if matches!(field, "group" | "version")
                || field == "name" && token.value == "rootProject"
            {
                let after = if tokens
                    .get(after)
                    .is_some_and(|t| t.kind == Kind::Punct('='))
                {
                    after + 1
                } else {
                    after
                };
                if let Some(literal) = tokens
                    .get(after)
                    .filter(|t| t.kind == Kind::String && !t.value.is_empty())
                    && tokens
                        .get(after + 1)
                        .is_none_or(|t| matches!(t.kind, Kind::Newline | Kind::Punct(';')))
                {
                    match field {
                        "group" => value.group = literal.value.clone(),
                        "version" => value.version = literal.value.clone(),
                        "name" => value.name = literal.value.clone(),
                        _ => {}
                    }
                } else {
                    value.dynamic = true;
                }
            }
        } else if braces.len() == 1
            && braces[0] == "dependencies"
            && parentheses == 0
            && statement_start
            && token.kind == Kind::Word
        {
            let scope = token.value.as_str();
            if matches!(
                scope,
                "implementation"
                    | "api"
                    | "compileOnly"
                    | "runtimeOnly"
                    | "testImplementation"
                    | "testRuntimeOnly"
                    | "testCompileOnly"
                    | "annotationProcessor"
                    | "compile"
                    | "runtime"
                    | "testCompile"
                    | "testRuntime"
            ) {
                let mut argument = index + 1;
                let parenthesized = tokens
                    .get(argument)
                    .is_some_and(|t| t.kind == Kind::Punct('('));
                if parenthesized {
                    argument += 1;
                }
                let literal = tokens
                    .get(argument)
                    .filter(|t| t.kind == Kind::String && !t.value.is_empty());
                let closed = tokens.get(argument + 1).is_none_or(|t| {
                    if parenthesized {
                        t.kind == Kind::Punct(')')
                    } else {
                        matches!(t.kind, Kind::Newline | Kind::Punct(';') | Kind::Punct('}'))
                    }
                });
                if let Some(literal) = literal.filter(|_| closed) {
                    let parts: Vec<_> = literal.value.split(':').collect();
                    if (3..=4).contains(&parts.len())
                        && parts.iter().all(|part| !part.trim().is_empty())
                    {
                        if value.dependencies.len() >= MAX_DEPENDENCIES {
                            return Err(format!(
                                "manifest-dependency-limit: more than {MAX_DEPENDENCIES} dependencies"
                            ));
                        }
                        value.dependencies.push(Dependency {
                            name: format!("{}:{}", parts[0], parts[1]),
                            version: parts[2].into(),
                            scope: scope.into(),
                            range: token.range.start..literal.range.end,
                        });
                    } else {
                        value.dynamic = true;
                    }
                } else {
                    value.dynamic = true;
                }
            }
        }
        index += 1;
    }
    // Gradle is an executable DSL. Even recognized literals are declarations, never resolved artifacts.
    value.dynamic = true;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradle_local_variables_and_other_receivers_do_not_replace_identity() {
        let value = parse_gradle(
            r#"
group = "real.group"
version = "1"
val version = "local"
other.group = "other"
project.version = "2"
println(
version = "nested"
)
"#,
        )
        .unwrap();
        assert_eq!(value.group, "real.group");
        assert_eq!(value.version, "2");
        assert!(parse_gradle("dependencies { implementation(\"a:b:1\")").is_err());
        assert!(parse_gradle("dependencies { implementation(\"a:b:1\"] }").is_err());
    }
    #[test]
    fn maven_reads_direct_namespace_aware_declarations() {
        let value = parse_maven(r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
          <parent><groupId>org.demo</groupId><artifactId>parent</artifactId><version>2</version></parent>
          <artifactId>app</artifactId><version>${revision}</version>
          <dependencyManagement><dependencies><dependency><groupId>x</groupId><artifactId>managed</artifactId></dependency></dependencies></dependencyManagement>
          <dependencies><dependency><groupId>g</groupId><artifactId>a</artifactId><version>1</version><scope>test</scope></dependency></dependencies>
        </project>"#).unwrap();
        assert_eq!(value.name, "app");
        assert_eq!(value.group, "org.demo");
        assert_eq!(value.version, "${revision}");
        assert_eq!(value.dependencies.len(), 1);
        assert_eq!(value.dependencies[0].name, "g:a");
        assert_eq!(value.dependencies[0].scope, "test");
    }
    #[test]
    fn maven_rejects_invalid_or_dtd_configuration() {
        assert!(parse_maven("<project><artifactId>x").is_err());
        assert!(
            parse_maven("<!DOCTYPE project><project><artifactId>x</artifactId></project>").is_err()
        );
    }
    #[test]
    fn gradle_literals_ignore_comments_and_expressions() {
        let value = parse_gradle(
            r#"
// version = "wrong"
/* dependencies { implementation("fake:dep:9") } */
group = "org.demo"
version = "1.2"
dependencies {
    implementation("g:a:2")
    testImplementation 'g:test:3'
    runtimeOnly("g:" + calculated)
    api(libs.other)
}
"#,
        )
        .unwrap();
        assert_eq!(value.group, "org.demo");
        assert_eq!(value.version, "1.2");
        assert_eq!(value.dependencies.len(), 2);
        assert_eq!(value.dependencies[1].name, "g:test");
    }
    #[test]
    fn gradle_settings_name_and_interpolation_remain_static() {
        assert_eq!(
            parse_gradle("rootProject.name = \"demo\"\n").unwrap().name,
            "demo"
        );
        assert_eq!(
            parse_gradle("version = \"$version\"\n").unwrap().version,
            ""
        );
        assert!(parse_gradle("/* unfinished").is_err());
    }
}
