use openidea_plugin_treedeep_atlas::{
    analysis::{analyze, analyze_demand_file, source_evidence},
    model::{Graph, InputFile, PackageIdentity, ProjectInput},
};

fn file(path: &str, text: &str) -> InputFile {
    InputFile {
        path: path.into(),
        text: text.into(),
        unsaved: false,
    }
}
fn input(files: Vec<InputFile>) -> ProjectInput {
    ProjectInput {
        root: "/work/jvm".into(),
        project_id: "jvm-catalog".into(),
        files,
        ..Default::default()
    }
}
fn owner(graph: &Graph, path: &str) -> PackageIdentity {
    graph
        .nodes
        .iter()
        .find(|node| {
            node.kind == "file"
                && node
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == path)
        })
        .unwrap_or_else(|| panic!("missing {path}: {:?}", graph.coverage.errors))
        .source
        .as_ref()
        .unwrap()
        .package
        .clone()
}
fn pom(artifact: &str) -> String {
    format!(
        "<project><groupId>demo</groupId><artifactId>{artifact}</artifactId><version>1</version></project>"
    )
}

#[test]
fn nearest_maven_modules_keep_distinct_identity_and_ignore_npm() {
    let graph = analyze(&input(vec![
        file("pom.xml", &pom("root")),
        file("a/pom.xml", &pom("module-a")),
        file("b/pom.xml", &pom("module-b")),
        file(
            "a/package.json",
            r#"{"name":"unrelated-npm","version":"9"}"#,
        ),
        file("a/src/main/java/demo/A.java", "package demo; class A {}"),
        file("b/src/main/java/demo/B.java", "package demo; class B {}"),
    ]))
    .unwrap();
    let a = owner(&graph, "a/src/main/java/demo/A.java");
    let b = owner(&graph, "b/src/main/java/demo/B.java");
    assert_eq!(a.name, "demo:module-a");
    assert_eq!(a.manifest_path, "a/pom.xml");
    assert_eq!(b.manifest_path, "b/pom.xml");
    assert_ne!(a.id, b.id);
    assert!(!a.resolved && !b.resolved);
}

#[test]
fn maven_direct_dependencies_preserve_declared_versions_without_management_resolution() {
    let manifest = r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
      <groupId>demo</groupId><artifactId>app</artifactId><version>${revision}</version>
      <dependencyManagement><dependencies><dependency><groupId>ignored</groupId><artifactId>managed</artifactId><version>9</version></dependency></dependencies></dependencyManagement>
      <dependencies>
        <dependency><groupId>org.example</groupId><artifactId>dep</artifactId><version>${dep.version}</version><scope>test</scope></dependency>
        <dependency><groupId>org.example</groupId><artifactId>unversioned</artifactId></dependency>
      </dependencies>
    </project>"#;
    let graph = analyze(&input(vec![
        file("pom.xml", manifest),
        file("App.java", "class App {}"),
    ]))
    .unwrap();
    let package = owner(&graph, "App.java");
    assert_eq!(package.version, "${revision}");
    assert!(
        graph
            .packages
            .iter()
            .any(|package| package.name == "org.example:dep"
                && package.version == "${dep.version}"
                && !package.resolved)
    );
    assert!(graph.packages.iter().any(
        |package| package.name == "org.example:unversioned" && package.version == "unspecified"
    ));
    assert!(
        !graph
            .packages
            .iter()
            .any(|package| package.name == "ignored:managed")
    );
    let dependencies: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == "declares-dependency")
        .collect();
    assert_eq!(dependencies.len(), 2);
    assert!(
        dependencies
            .iter()
            .all(|edge| edge.confidence == "candidate"
                && edge
                    .source
                    .as_ref()
                    .is_some_and(|source| source.path == "pom.xml"
                        && source.excerpt.contains("<dependency>")))
    );
}

#[test]
fn gradle_module_and_settings_are_static_and_versioned_evidence() {
    let graph = analyze(&input(vec![
        file("settings.gradle.kts", "rootProject.name = \"example\"\n"),
        file(
            "build.gradle.kts",
            r#"
group = "demo"
version = "2"
val version = "local"
dependencies {
    implementation("org.example:api:3")
    implementation(libs.dynamic)
}
"#,
        ),
        file("src/main/java/App.java", "class App {}"),
    ]))
    .unwrap();
    let package = owner(&graph, "src/main/java/App.java");
    assert_eq!(package.name, "demo:example");
    assert_eq!(package.version, "2");
    assert_eq!(package.manifest_path, "build.gradle.kts");
    assert!(graph.nodes.iter().any(|node| {
        node.kind == "configuration"
            && node
                .source
                .as_ref()
                .is_some_and(|source| source.path == "settings.gradle.kts")
    }));
    assert_eq!(
        graph
            .packages
            .iter()
            .filter(|package| !package.workspace)
            .count(),
        1
    );
    assert!(
        graph
            .coverage
            .limitations
            .iter()
            .any(|line| line.starts_with("java-build-static:"))
    );
}

#[test]
fn manifest_identity_is_equal_for_full_demand_and_source_evidence() {
    let input = input(vec![
        file("pom.xml", &pom("app")),
        file("src/main/java/App.java", "class App { void run() {} }"),
    ]);
    let full = analyze(&input).unwrap();
    let demand = analyze_demand_file(&input, "src/main/java/App.java").unwrap();
    let evidence = source_evidence(&input).unwrap();
    assert_eq!(
        owner(&full, "src/main/java/App.java").id,
        owner(&demand, "src/main/java/App.java").id
    );
    assert_eq!(
        owner(&full, "src/main/java/App.java").id,
        owner(&evidence, "src/main/java/App.java").id
    );
    assert_eq!(evidence.coverage.files_analyzed, 0);
    assert!(
        !evidence
            .edges
            .iter()
            .any(|edge| edge.kind == "declares-dependency")
    );
    assert!(!evidence.nodes.iter().any(|node| node.kind == "method"));
}

#[test]
fn malformed_nearest_manifest_never_borrows_ancestor_name() {
    let graph = analyze(&input(vec![
        file("pom.xml", &pom("ancestor")),
        file("child/pom.xml", "<project><artifactId>broken"),
        file("child/src/App.java", "class App {}"),
    ]))
    .unwrap();
    let package = owner(&graph, "child/src/App.java");
    assert_eq!(package.manifest_path, "child/pom.xml");
    assert_ne!(package.name, "demo:ancestor");
    assert!(
        graph
            .coverage
            .errors
            .iter()
            .any(|line| line.starts_with("java-config-parse: child/pom.xml:"))
    );
    assert!(graph.coverage.truncated);
}

#[test]
fn plain_java_kotlin_groovy_sources_share_the_same_jvm_identity() {
    let graph = analyze(&input(vec![
        file("src/A.java", "class A {}"),
        file("src/B.kt", "class B"),
        file("src/C.groovy", "class C {}"),
    ]))
    .unwrap();
    let package = owner(&graph, "src/A.java");
    assert_eq!(package.id, owner(&graph, "src/B.kt").id);
    assert_eq!(package.id, owner(&graph, "src/C.groovy").id);
    assert_eq!(graph.project.language, "mixed");
}

#[test]
fn mixed_maven_languages_share_the_nearest_module() {
    let graph = analyze(&input(vec![
        file("pom.xml", &pom("mixed")),
        file("src/main/java/A.java", "class A {}"),
        file("src/main/kotlin/B.kt", "class B"),
        file("src/main/groovy/C.groovy", "class C {}"),
    ]))
    .unwrap();
    for path in [
        "src/main/java/A.java",
        "src/main/kotlin/B.kt",
        "src/main/groovy/C.groovy",
    ] {
        let package = owner(&graph, path);
        assert_eq!(package.manifest_path, "pom.xml");
        assert_eq!(package.name, "demo:mixed");
    }
    let ids: std::collections::BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == "file")
        .map(|node| node.package_id.clone())
        .collect();
    assert_eq!(ids.len(), 1);
}

#[test]
fn manifest_budget_does_not_create_dangling_dependencies() {
    let mut input = input(vec![
        file(
            "pom.xml",
            "<project><artifactId>app</artifactId><dependencies><dependency><groupId>x</groupId><artifactId>y</artifactId><version>1</version></dependency></dependencies></project>",
        ),
        file("App.java", "class App {}"),
    ]);
    input.config.max_nodes = 3;
    let graph = analyze(&input).unwrap();
    assert!(graph.nodes.len() <= 3);
    let ids: std::collections::BTreeSet<_> =
        graph.nodes.iter().map(|node| node.id.as_str()).collect();
    assert!(
        graph
            .edges
            .iter()
            .all(|edge| ids.contains(edge.from.as_str()) && ids.contains(edge.to.as_str()))
    );
}
