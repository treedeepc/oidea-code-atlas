// 仅用于测试的合成夹具，不随插件 web 目录打包，不作为实际项目结果。
export function makeFixture() {
  const projectId = "ui-test-project", snapshotId = "snapshot-test-1";
  const pkg = { id: "workspace-ui-test", name: "atlas_ui_fixture", version: "0.1.0", source: "workspace",
    checksum: null, manifestPath: "Cargo.toml", workspace: true, resolved: true, features: [] };
  const dep = { id: "registry-log", name: "test_log", version: "0.4.0", source: "registry+https://example.invalid/index",
    checksum: "c".repeat(64), manifestPath: "/test/cache/test_log/Cargo.toml", workspace: false, resolved: true, features: [] };
  const source = (symbol, path = "src/lib.rs", packageIdentity = pkg, index = 0) => ({
    projectId, package: { ...packageIdentity }, snapshotId, path, symbol,
    kind: symbol.endsWith("build") || symbol.endsWith("write") || symbol.endsWith("run") ? "function" : "module",
    range: { start: { line: index, character: 0 }, end: { line: index + 3, character: 1 } },
    contentHash: "a".repeat(64), excerpt: "/// 合成测试源码，不是真实分析\npub fn build() {\n    // <img src=x onerror=alert(1)> 与中文 😀\n}\n",
    gitCommit: null, unsaved: false, analysisConfig: "test-default"
  });
  const n = (id, name, kind, parentId, extra = {}) => ({
    id, name, qualifiedName: "atlas_ui_fixture::" + name, kind, parentId, packageId: pkg.id,
    source: ["project", "package"].includes(kind) ? null : source("atlas_ui_fixture::" + name),
    visibility: "pub", signature: kind === "function" ? "pub fn " + name + "() -> Result<(), Error>" : "",
    documentation: "", external: false, entryPoint: false, conditions: [], summary: "", ...extra
  });
  const nodes = [
    n("root", "atlas-ui-fixture", "project", null),
    n("pkg", "atlas_ui_fixture", "package", "root"),
    n("lib", "lib", "target", "pkg", { entryPoint: true }),
    n("index", "index", "module", "lib", { documentation: "测试用索引模块。" }),
    n("store", "store", "module", "lib"),
    n("build", "build", "function", "index", { entryPoint: true, source: source("atlas_ui_fixture::build") }),
    n("write", "write", "function", "store", { source: source("atlas_ui_fixture::write") }),
    n("model", "ReadingRecord", "struct", "store"),
    n("trait", "Readable", "trait", "lib"),
    n("macro", "trace!", "macro", "lib"),
    n("unknown", "future-node", "new-language-kind", "lib"),
    n("dep", "test_log", "package", "root", { external: true, packageId: dep.id }),
    n("dep-fn", "emit", "function", "dep", { external: true, packageId: dep.id,
      qualifiedName: "test_log::emit", source: source("test_log::emit", "/test/cache/test_log/src/lib.rs", dep) })
  ];
  const edges = nodes.filter(node => node.parentId).map(node => ({
    id: "contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "语法结构包含", conditions: []
  }));
  edges.push({ id: "call", from: "build", to: "write", kind: "calls", confidence: "candidate",
    evidence: "静态调用候选，尚未进行方法分派验证", conditions: [] });
  edges.push({ id: "dependency", from: "pkg", to: "dep", kind: "resolves-dependency", confidence: "confirmed",
    evidence: "测试夹具的确定依赖", conditions: [] });
  const graph = { schemaVersion: 1, snapshotId, project: { id: projectId, root: "/test/atlas-ui-fixture",
    name: "atlas-ui-fixture", language: "rust" },
    config: { maxFiles: 800, maxFileBytes: 524288, maxNodes: 6000, features: [], target: "", exclude: [".atlas", "target"], useCargoMetadata: false },
    packages: [pkg, dep], nodes, edges,
    coverage: { filesDiscovered: 5, filesAnalyzed: 4, truncated: false,
      limitations: ["合成 UI 测试夹具；动态派发未验证。"], errors: [] } };
  const workspace = { schemaVersion: 1, revision: 3,
    config: { schemaVersion: 1, projectId, analysis: { ...graph.config },
      ai: { mode: "host-agent", providerId: "", endpoint: "", model: "", secretName: "atlas-model-key" } },
    notes: [], readings: [], analyses: [], requests: [],
    view: { selectedNode: null, focusedNode: null, expanded: [], pinned: [], hidden: [], path: [], filters: [],
      query: "", zoom: 0, panX: 0, panY: 0, tab: "overview", nodePositions: {} } };
  return { projectId, graph, workspace, projectRoot: graph.project.root, capabilities: { hostAgentPrefill: true, compatibleApi: true,
    semantic: true, externalSources: true, cargoMetadata: true, streaming: true, cancel: true,
    backend: "host-agent", hostAgentExecution: false, windowModeRequests: true, windowModes: ["window", "dockPinned"], windowModeStatus: "host-command-required" }, status: "partial", warnings: [] };
}
