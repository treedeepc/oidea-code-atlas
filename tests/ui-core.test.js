import { test, expect, describe } from "bun:test";
import {
  normalizeGraph, indexGraph, initialExpanded, visibleGraph, ancestors, descendants, relations,
  shortestPath, findNode, layoutGraph, graphNodeContext, sourceCommentPreview, sameAnchor, sameNoteSource, sameSourceFamily, matchingBinding,
  relatedNote, noteBody, sourceLines, restoreView, collectAnchors, validateBundle, validateAiResultText, RequestGate, label, canUpdateRequest,
  boundPayload, SOURCE_BOUND_REQUESTS, recordsForSource, analysisIsCurrent, wheelIntent, fullAnalysisCompletion, describeGraphRelation,
  sanitizeNodePositions, positionLayout, graphPoint, draggedNodePosition, canOpenSource, viewForSave, MAX_NODE_POSITIONS, edgeVisibleByDefault, navigationSections, sanitizePanelWidths, fittedPanelWidths
} from "../web/atlas-core.js";
import { ChunkAssembler, encodeTransport } from "../web/atlas-transport.js";
import { makeFixture } from "./ui-fixture.js";

const clone = value => structuredClone(value);
const baseView = graph => ({ expanded: initialExpanded(graph), hidden: [], pinned: [], path: [], query: "",
  selectedNode: null, focusedNode: null });
const ids = nodes => nodes.map(node => node.id);
const anchor = () => makeFixture().graph.nodes.find(n => n.id === "build").source;

describe("点击关系线的来源、方向与聚合证据", () => {
  const nodes = new Map([
    ["a", {id:"a",name:"issue",qualifiedName:"auth::issue",kind:"function",source:{path:"src/auth.rs"}}],
    ["b", {id:"b",name:"rotate",qualifiedName:"auth::rotate",kind:"method",source:{path:"src/token.rs"}}],
    ["root", {id:"root",name:"auth",qualifiedName:"auth",kind:"module"}]
  ]);
  test("明确展示调用起点、终点、方向、静态证据和源码位置", () => {
    const detail = describeGraphRelation({id:"e1",from:"a",to:"b",kind:"calls",confidence:"confirmed",
      evidence:"issue() calls rotate()",conditions:['cfg(feature="token")'],
      source:{path:"src/auth.rs",range:{start:{line:20}},contentHash:"abcdef"}},nodes);
    expect(detail).toMatchObject({kindLabel:"调用",direction:"调用方 → 被调用方",
      fromRole:"调用方",toRole:"被调用方",confidenceLabel:"已确认的静态关系",
      from:{qualifiedName:"auth::issue",path:"src/auth.rs"},to:{qualifiedName:"auth::rotate",path:"src/token.rs"},
      source:{path:"src/auth.rs"},sourceCount:1,projected:false});
    expect(detail.conditions).toEqual(['cfg(feature="token")']);
  });
  test("候选关系必须显示待核验，缺失的证据不被捏造", () => {
    const detail = describeGraphRelation({id:"c",from:"a",to:"b",kind:"references",confidence:"candidate"},nodes);
    expect(detail.confidenceLabel).toContain("候选");
    expect(detail.evidence).toContain("未附带");
    expect(detail.source).toBeNull();
  });
  test("折叠祖先投影必须展示原始端点，且大聚合列表最多渲染 60 条", () => {
    const sourceEdges = Array.from({length:80},(_,i)=>({id:"raw"+i,from:"a",to:"b",kind:"calls",
      evidence:"raw evidence " + i,confidence:"candidate"}));
    const detail = describeGraphRelation({id:"aggregate",from:"root",to:"b",kind:"calls",projected:true,
      sourceEdges,confidence:"candidate",evidence:"aggregated"},nodes);
    expect(detail.projected).toBe(true);
    expect(detail.from.qualifiedName).toBe("auth");
    expect(detail.originalRelations[0].from.qualifiedName).toBe("auth::issue");
    expect(detail.sourceCount).toBe(80);
    expect(detail.originalRelations).toHaveLength(60);
  });
  test("多语言关系保持专用方向、中文标签与候选状态", () => {
    const cases = [
      ["renders", "组件渲染", "渲染方", "被渲染方", "渲染方 → 组件"],
      ["imports", "导入", "导入方", "被导入模块 / 资源", "导入方 → 模块 / 资源"],
      ["exports", "导出", "导出方", "被导出符号 / 模块", "导出方 → 符号 / 模块"],
      ["extends", "继承", "派生类型", "基类型", "派生类型 → 基类型"]
    ];
    for (const [kind, kindLabel, fromRole, toRole, direction] of cases) {
      const detail = describeGraphRelation({id:kind,from:"b",to:"a",kind,confidence:"candidate"},nodes);
      expect(detail).toMatchObject({kindLabel,fromRole,toRole,direction,confidence:"candidate",
        from:{id:"b"},to:{id:"a"}});
      expect(detail.confidenceLabel).toContain("候选");
      expect(detail.source).toBeNull();
    }
  });
  test("未知关系类型也严格保持原始方向", () => {
    const detail = describeGraphRelation({id:"x",from:"b",to:"a",kind:"custom",confidence:"candidate"},nodes);
    expect(detail.direction).toBe("起点 → 终点");
    expect(detail.from.id).toBe("b");
    expect(detail.to.id).toBe("a");
  });
});

describe("全项目任务完成与静态覆盖状态区分", () => {
  const completed = (coverage, override = {}) => ({
    analysisMode: "full", analysisTask: {mode:"full",status:"completed",result:{completed:120,total:120}},
    graph: {coverage: {filesAnalyzed:120,filesDiscovered:120,truncated:false,limitations:[],errors:[],budgetExceeded:[], ...coverage}},
    ...override
  });
  test("全部目标完成时显示已完成，而非历史 partial", () => {
    const result = fullAnalysisCompletion(completed({}));
    expect(result).toMatchObject({status:"ready",label:"全项目分析完成"});
    expect(result.footer).toContain("120 / 120");
  });
  test("内存保护结构摘要明确说明细节按需解析", () => {
    const result = fullAnalysisCompletion(completed({limitations:["full-scan-memory-summary: large graph"]}));
    expect(result).toMatchObject({status:"ready",label:"结构分析完成"});
    expect(result.footer).toContain("按需解析");
  });
  test("按批处理的 truncated 标志与 Cargo 上下文数不应让已完成任务显示部分覆盖", () => {
    const done = fullAnalysisCompletion(completed({truncated:true, filesAnalyzed:120, filesDiscovered:124,
      limitations:["incremental-source-batches: analyzed 120/120 source files"]}));
    expect(done).toMatchObject({status:"ready",label:"全项目分析完成"});
  });
  test("源文件、预算或解析错误真正受限时，不能伪装成完整结果", () => {
    expect(fullAnalysisCompletion(completed({filesAnalyzed:100,filesDiscovered:120})))
      .toMatchObject({status:"limited",label:"分析完成·结果受限"});
    expect(fullAnalysisCompletion(completed({budgetExceeded:[{code:"maxNodes",limit:100,observed:150}]})).status)
      .toBe("limited");
    expect(fullAnalysisCompletion(completed({errors:["rust-parse: malformed input"]})).status)
      .toBe("limited");
  });
  test("宿主发现页或分支触限时，处理完已发现清单仍显示结果受限", () => {
    for (const reason of [
      "discovery-page-limit: **/*.rs 原始查询达到配置或宿主枚举上限；排除规则过滤后的文件总量未知",
      "discovery-branch-limit: 额外分支发现最多覆盖 256 个同层目录；其余入口仍保留"
    ]) {
      const result = fullAnalysisCompletion(completed({
        filesAnalyzed: 10000, filesDiscovered: 10000, truncated: true, limitations: [reason]
      }, { analysisTask: { mode: "full", status: "completed", result: { completed: 10000, total: 10000 } } }));
      expect(result).toMatchObject({status: "limited", label: "分析完成·结果受限"});
      expect(result.footer).toContain("10000 / 10000");
      expect(result.footer).toContain("项目总量未知");
      expect(result.tooltip).toContain("文件发现");
    }
  });
  test("发现触限优先于内存摘要，不能被结构分析完成提示覆盖", () => {
    for (const prefix of ["discovery-page-limit:", "discovery-branch-limit:"]) {
      const result = fullAnalysisCompletion(completed({
        limitations: ["full-scan-memory-summary: large graph", prefix + " discovery incomplete"]
      }));
      expect(result.status).toBe("limited");
      expect(result.label).not.toBe("结构分析完成");
    }
  });
  test("重载后只展示目录、普通按需读取和仍在运行的任务不冒充已完成", () => {
    expect(fullAnalysisCompletion(completed({}, {analysisMode:"on-demand"}))).toBeNull();
    expect(fullAnalysisCompletion(completed({}, {analysisTask:{mode:"full",status:"running"}}))).toBeNull();
  });
});

describe("节点卡片的真实包与目录上下文", () => {
  const graph = { project: { root: "/repo" }, packages: [
    { id: "alpha", name: "alpha_backend", version: "0.1.0", manifestPath: "crates/alpha/Cargo.toml" },
    { id: "beta", name: "beta_service", version: "2.0.0", manifestPath: "/repo/crates/beta/Cargo.toml" }
  ] };
  const file = (id, pkg, path) => ({ id, kind: "file", name: "mod.rs", qualifiedName: id, packageId: pkg,
    parentId: null, external: false, source: { path, package: { id: pkg } } });
  test("跨包同名文件显示各自包身份，同包同名文件保留不同包内目录", () => {
    expect(graphNodeContext(file("a", "alpha", "crates/alpha/src/auth/mod.rs"), graph)).toMatchObject({
      packageLabel: "alpha_backend@0.1.0", directory: "src/auth", directoryScope: "package"
    });
    expect(graphNodeContext(file("b", "beta", "crates/beta/src/auth/mod.rs"), graph)).toMatchObject({
      packageLabel: "beta_service@2.0.0", directory: "src/auth", directoryScope: "package"
    });
    expect(graphNodeContext(file("c", "alpha", "crates/alpha/src/orders/mod.rs"), graph)).toMatchObject({
      packageLabel: "alpha_backend@0.1.0", directory: "src/orders", directoryScope: "package"
    });
  });
  test("缺源码时按已有packageId回退，不从节点名字或qualifiedName猜包和目录", () => {
    expect(graphNodeContext({ packageId: "alpha", name: "mod.rs" }, graph)).toMatchObject({
      packageLabel: "alpha_backend@0.1.0", directory: "", directoryScope: ""
    });
    expect(graphNodeContext({ packageId: "missing", qualifiedName: "invented::mod.rs" }, graph)).toMatchObject({
      packageName: "", packageVersion: "", packageLabel: "", directory: ""
    });
    const source = file("a", "alpha", "crates/alpha/src/mod.rs");
    source.source.package = { id: "historical-alpha", name: "recorded_alpha", version: "0.9.0" };
    expect(graphNodeContext(source, graph).packageLabel).toBe("recorded_alpha@0.9.0");
  });
  test("绝对路径与Windows分隔符按已记录根目录转换，前缀相似目录不能被误裁剪", () => {
    expect(graphNodeContext(file("a", "alpha", "/repo/crates/alpha/src/auth/mod.rs"), graph).directory).toBe("src/auth");
    expect(graphNodeContext(file("a", "alpha", "crates/alphabet/src/mod.rs"), graph)).toMatchObject({
      directory: "crates/alphabet/src", directoryScope: "project"
    });
    const windows = { project: { root: "C:\\repo" }, packages: [
      { id: "alpha", name: "alpha", version: "1", manifestPath: "C:\\repo\\crates\\alpha\\Cargo.toml" }
    ] };
    expect(graphNodeContext(file("a", "alpha", "crates\\alpha\\src\\auth\\mod.rs"), windows)).toMatchObject({
      directory: "src/auth", directoryScope: "package"
    });
  });
  test("三行文件卡片高度进入总览与范围布局，普通节点高度保持且卡片不重叠", () => {
    const nodes = Array.from({ length: 12 }, (_, n) => file("f" + n, "alpha", "crates/alpha/src/n" + n + "/mod.rs"));
    nodes.push({ ...nodes[0], id: "symbol", kind: "function" });
    const input = { ...graph, nodes, edges: [] };
    const layouts = [layoutGraph(nodes, input), layoutGraph(nodes, input, {}, { fileScope: {
      kind: "directory", label: "src", centerIds: nodes.map(node => node.id), upstreamIds: [], downstreamIds: []
    } })];
    for (const layout of layouts) {
      expect(layout.positions.get("f0").height).toBe(84);
      expect(layout.positions.get("symbol").height).toBe(66);
      const boxes = [...layout.positions.values()];
      for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
        const a = boxes[i], b = boxes[j];
        expect(a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y).toBe(true);
      }
    }
  });
});

describe("源码注释预览与节点高度", () => {
  test("只读取documentation，不把阅读笔记、AI摘要或节点summary当作源码注释", () => {
    expect(sourceCommentPreview({ summary: "AI摘要", notes: [{ body: "阅读备注" }], documentation: " \r\n " }))
      .toEqual({ text: "", summary: "" });
    expect(sourceCommentPreview({ documentation: null, summary: "不能回退" })).toEqual({ text: "", summary: "" });
  });
  test("摘要取首个有意义文本行并去掉行级Markdown装饰，原注释文本保留", () => {
    const documentation = "\r\n////////////////\r\n---\r\n## [创建客户端](https://example.invalid)\r\n\r\n后续说明。\r\n<script>alert(1)</script>";
    expect(sourceCommentPreview({ documentation })).toEqual({
      summary: "创建客户端", text: "////////////////\n---\n## [创建客户端](https://example.invalid)\n\n后续说明。\n<script>alert(1)</script>"
    });
    expect(sourceCommentPreview({ documentation: "   \n~~~rust\n**保留证据**再执行。\n第二行" }).summary).toBe("保留证据再执行。");
  });
  test("有注释时才增加一行，文件/类型/方法真实高度进入普通与范围布局", () => {
    const nodes = [
      { id: "file-comment", kind: "file", documentation: "文件职责。" },
      { id: "file-plain", kind: "file", documentation: "" },
      { id: "struct-comment", kind: "struct", documentation: "类型职责。" },
      { id: "method-comment", kind: "method", documentation: "方法职责。" },
      { id: "method-plain", kind: "method", summary: "不属于源码注释" }
    ].map(node => ({ ...node, name: node.id, qualifiedName: node.id, parentId: null, external: false }));
    const graph = { nodes, edges: [], packages: [] };
    for (const layout of [layoutGraph(nodes, graph), layoutGraph(nodes, graph, {}, { fileScope: {
      kind: "directory", label: "src", centerIds: nodes.map(node => node.id), upstreamIds: [], downstreamIds: []
    } })]) {
      expect(layout.positions.get("file-comment").height).toBe(102);
      expect(layout.positions.get("file-plain").height).toBe(84);
      expect(layout.positions.get("struct-comment").height).toBe(84);
      expect(layout.positions.get("method-comment").height).toBe(84);
      expect(layout.positions.get("method-plain").height).toBe(66);
      const boxes = [...layout.positions.values()];
      for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
        const a = boxes[i], b = boxes[j];
        expect(a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y).toBe(true);
      }
    }
  });
});

describe("图可见性与有界证据", () => {
  test("24个外部依赖按多列分区布局，节点不重叠且范围紧凑", () => {
    const { graph } = makeFixture();
    for (let n = 0; n < 24; n++) graph.nodes.push({
      id: "dependency-" + n, name: "dependency_" + n, qualifiedName: "dependency_" + n,
      kind: "package", external: true, parentId: "root", packageId: "external-package-" + n
    });
    const visible = visibleGraph(graph, baseView(graph));
    const layout = layoutGraph(visible.nodes, graph);
    const dependencies = visible.nodes.filter(node => node.external).map(node => layout.positions.get(node.id));
    expect(new Set(dependencies.map(p => p.x)).size).toBeGreaterThanOrEqual(4);
    expect(layout.height).toBeLessThan(2000);
    expect(layout.groups.map(group => group.kind)).toEqual(["workspace", "external"]);
    const boxes = [...layout.positions.values()];
    for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
      const a = boxes[i], b = boxes[j];
      expect(a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y).toBe(true);
    }
    expect(layoutGraph(visible.nodes, graph).positions).toEqual(layout.positions);
  });
  test("触控板双向滚动保持缩放不变，ctrl/meta捏合才缩放", () => {
    expect(wheelIntent({ deltaX: 48, deltaY: 96, deltaMode: 0 })).toEqual({ kind: "pan", dx: -48, dy: -96 });
    expect(wheelIntent({ deltaX: 1, deltaY: 2, deltaMode: 1 })).toEqual({ kind: "pan", dx: -16, dy: -32 });
    expect(wheelIntent({ deltaY: -40, ctrlKey: true }).kind).toBe("zoom");
    expect(wheelIntent({ deltaY: -40, ctrlKey: true }).factor).toBeGreaterThan(1);
    expect(wheelIntent({ deltaY: 40, metaKey: true }).factor).toBeLessThan(1);
  });
  test("默认展示工作区包/目标/模块，外部符号与深层函数折叠", () => {
    const { graph } = makeFixture();
    const visible = visibleGraph(graph, baseView(graph));
    expect(ids(visible.nodes)).toContain("dep");
    expect(ids(visible.nodes)).toContain("index");
    expect(ids(visible.nodes)).not.toContain("build");
    expect(ids(visible.nodes)).not.toContain("dep-fn");
    expect(label("new-language-kind")).toBe("new-language-kind");
  });
  test("隐藏外部依赖连线在投影前生效，保留两侧内部结构和节点", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    graph.edges.push({ id: "external-call", from: "pkg", to: "dep-fn", kind: "calls", confidence: "confirmed" });
    const original = visibleGraph(graph, view);
    expect(original.edges.find(edge => edge.id === "external-call")?.to).toBe("dep");
    const filtered = visibleGraph(graph, view, { hideExternalEdges: true });
    expect(ids(filtered.nodes)).toEqual(ids(original.nodes));
    expect(ids(filtered.edges)).not.toContain("external-call");
    expect(ids(filtered.edges)).not.toContain("dependency");
    view.expanded.push("dep");
    const expanded = visibleGraph(graph, view, { hideExternalEdges: true });
    expect(ids(expanded.edges)).toContain("contains-dep-fn");
    expect(ids(expanded.edges)).toContain("contains-pkg");
  });
  test("显式展开模块才显示其函数；隐藏祖先也隐藏固定后代", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.expanded.push("index");
    expect(ids(visibleGraph(graph, view).nodes)).toContain("build");
    view.hidden = ["index"]; view.pinned = ["build"];
    expect(ids(visibleGraph(graph, view).nodes)).not.toContain("build");
  });
  test("查询跨折叠层级并保留祖先路径，不凭空加载外部源码", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.query = "build";
    expect(ids(visibleGraph(graph, view).nodes)).toEqual(["root", "pkg", "lib", "index", "build"]);
    expect(graph.nodes).toHaveLength(13);
  });
  test("类型过滤与入口过滤不丢上下文", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    const result = visibleGraph(graph, view, { kind: "type" });
    expect(ids(result.nodes)).toContain("model");
    expect(ids(result.nodes)).not.toContain("build");
    expect(ids(visibleGraph(graph, view, { kind: "entry" }).nodes)).toContain("build");
  });
  test("候选调用开关改变路径证据，不把它升级为确认边", () => {
    const { graph } = makeFixture();
    expect(shortestPath(graph, "build", "write")).toEqual(["build", "write"]);
    expect(shortestPath(graph, "build", "write", { candidates: false })).toEqual([]);
    expect(shortestPath(graph, "write", "build")).toEqual([]);
    expect(shortestPath(graph, "write", "build", { undirected: true })).toEqual(["write", "build"]);
    expect(graph.edges.find(e => e.id === "call").confidence).toBe("candidate");
  });
  test("上游和下游遵守边方向，并在循环中终止", () => {
    const { graph } = makeFixture();
    graph.edges.push({ id: "back", from: "write", to: "build", kind: "references", confidence: "confirmed" });
    expect([...relations(graph, "write", "upstream", { edgeKind: "calls" })]).toEqual(["write", "build"]);
    expect([...relations(graph, "build", "downstream", { edgeKind: "calls" })]).toEqual(["build", "write"]);
    expect(shortestPath(graph, "build", "missing")).toEqual([]);
  });
  test("损坏层级循环与悬空边不能产生无限遍历", () => {
    const { graph } = makeFixture();
    graph.nodes.find(n => n.id === "root").parentId = "lib";
    graph.edges.push({ id: "dangling", from: "missing", to: "build", kind: "calls" });
    const normalized = normalizeGraph(graph), index = indexGraph(normalized);
    expect(normalized.edges.find(e => e.id === "dangling")).toBeUndefined();
    expect(ancestors("lib", index).length).toBeLessThan(4);
    expect(descendants("root", index).size).toBeLessThanOrEqual(graph.nodes.length);
  });
  test("渲染上限优先保留选择及其祖先，路径连同完整层级在足够预算内保留", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.expanded.push("index", "store", "dep"); view.selectedNode = "dep-fn"; view.path = ["build"];
    const result = visibleGraph(graph, view, { limit: 3 });
    expect(result.nodes).toHaveLength(3);
    expect(result.truncated).toBe(true);
    expect(ids(result.nodes)).toContain("dep-fn");
    expect(ids(result.nodes)).toContain("dep");
    expect(ids(result.allNodes)).toContain("build");
    // 3 个位置不足以同时容纳两条完整父链，不再通过删除祖先把深层端点平铺。
    const expandedBudget = visibleGraph(graph, view, { limit: 7 });
    expect(ids(expandedBudget.nodes)).toEqual(expect.arrayContaining(["dep", "dep-fn", "root", "pkg", "lib", "index", "build"]));
    expect(expandedBudget.nodes).toHaveLength(7);
    expect(result.allNodes.length).toBeGreaterThan(3);
    const layout = layoutGraph(result.nodes, graph);
    expect([...layout.positions.values()].every(p => Number.isFinite(p.x + p.y))).toBe(true);
  });
  test("同名终点不能被随意挑选，保存视图保留暂缺的合法节点ID", () => {
    const { graph } = makeFixture();
    graph.nodes.push({ ...graph.nodes.find(n => n.id === "write"), id: "write2", qualifiedName: "other::write" });
    expect(findNode(graph, "write")).toBeNull();
    expect(findNode(graph, "other::write").id).toBe("write2");
    const view = restoreView({ selectedNode: "gone", expanded: ["index", "gone"], pinned: ["build"], zoom: Infinity }, graph);
    expect(view.selectedNode).toBe("gone");
    expect(view.expanded).toEqual(["index", "gone"]);
    expect(Number.isFinite(view.zoom)).toBe(true);
  });
});

describe("手工布局与明确激活", () => {
  test("旧视图默认空位置，保存恢复保留被筛选/折叠/隐藏节点的位置", () => {
    const { graph } = makeFixture();
    expect(restoreView({}, graph).nodePositions).toEqual({});
    const original = { ...baseView(graph), hidden: ["write"], query: "build", selectedNode: "build",
      nodePositions: { build: { x: -250, y: -100 }, write: { x: 800, y: 320 }, gone: { x: 20, y: 30 } } };
    const saved = viewForSave(original, "map"), restored = restoreView(saved, graph);
    expect(restored.nodePositions).toEqual(original.nodePositions);
    expect(ids(visibleGraph(graph, restored).nodes)).not.toContain("write");
    restored.query = ""; restored.hidden = []; restored.expanded.push("store");
    const layout = layoutGraph(visibleGraph(graph, restored).nodes, graph, restored.nodePositions);
    expect(layout.positions.get("write").x).toBe(800);
    expect(original.nodePositions.gone).toEqual({ x: 20, y: 30 });
  });
  test("位置限额与宿主一致，拒绝非数值、越界、空/过长ID且不污染原型", () => {
    const positions = JSON.parse('{"__proto__":{"x":1,"y":2}}');
    Object.assign(positions, { good: { x: -10000000, y: 10000000 },
      nan: { x: NaN, y: 1 }, infinite: { x: 0, y: Infinity },
      string: { x: "12", y: 2 }, large: { x: 10000001, y: 0 }, "": { x: 0, y: 0 },
      ["x".repeat(257)]: { x: 0, y: 0 }, ["中".repeat(86)]: { x: 0, y: 0 } });
    const clean = sanitizeNodePositions(positions);
    expect(Object.keys(clean).sort()).toEqual(["__proto__", "good"]);
    expect(Object.getPrototypeOf(clean)).toBe(Object.prototype);
    expect(clean.good).toEqual({ x: -10000000, y: 10000000 });
    expect(sanitizeNodePositions(null)).toEqual({});
    expect(sanitizeNodePositions([])).toEqual({});
    const many = Object.fromEntries(Array.from({ length: MAX_NODE_POSITIONS + 1 }, (_, n) => ["n" + n, { x: n, y: 0 }]));
    expect(Object.keys(sanitizeNodePositions(many))).toHaveLength(MAX_NODE_POSITIONS);
  });
  test("手工位置覆盖绝对图坐标，负坐标和分区完整进入fit边界，自动布局未被修改", () => {
    const { graph } = makeFixture(), nodes = visibleGraph(graph, baseView(graph)).nodes;
    const automatic = layoutGraph(nodes, graph);
    const custom = positionLayout(automatic, { lib: { x: -180, y: -95 }, dep: { x: 1500, y: 2000 } });
    expect(custom.positions.get("lib")).toMatchObject({ x: -180, y: -95, width: 220, height: 66 });
    expect(custom.positions.get("index")).toEqual(automatic.positions.get("index"));
    expect(automatic.positions.get("lib").x).not.toBe(-180);
    for (const box of custom.positions.values()) {
      expect(custom.bounds.x).toBeLessThanOrEqual(box.x);
      expect(custom.bounds.y).toBeLessThanOrEqual(box.y);
      expect(custom.bounds.x + custom.bounds.width).toBeGreaterThanOrEqual(box.x + box.width);
      expect(custom.bounds.y + custom.bounds.height).toBeGreaterThanOrEqual(box.y + box.height);
    }
    expect(custom.groups.find(group => group.kind === "workspace").x).toBeLessThan(-180);
    expect(layoutGraph(nodes, graph).positions).toEqual(automatic.positions);
  });
  test("拖动反算使用当前zoom和平移，抓取点偏移保持且坐标受限", () => {
    const half = { zoom: .5, panX: 70, panY: -25 };
    expect(graphPoint({ x: 120, y: 75 }, half)).toEqual({ x: 100, y: 200 });
    expect(draggedNodePosition({ x: 135, y: 85 }, { x: 10, y: 20 }, half)).toEqual({ x: 120, y: 200 });
    expect(draggedNodePosition({ x: 135, y: 85 }, { x: 10, y: 20 }, { zoom: 2, panX: 70, panY: -25 }))
      .toEqual({ x: 22.5, y: 35 });
    expect(draggedNodePosition({ x: -500000, y: 500000 }, { x: 0, y: 0 }, { zoom: .001 }))
      .toEqual({ x: -10000000, y: 10000000 });
    expect(viewForSave({ zoom: .00001 }, "map").zoom).toBe(.00001);
  });
  test("项目内独立crate源码也能定位，外部节点与空路径仍仅预览", () => {
    const { graph } = makeFixture();
    expect(canOpenSource(graph.nodes.find(node => node.id === "build"))).toBe(true);
    expect(canOpenSource(graph.nodes.find(node => node.id === "root"))).toBe(false);
    expect(canOpenSource(graph.nodes.find(node => node.id === "dep-fn"))).toBe(false);
    const node = clone(graph.nodes.find(node => node.id === "build"));
    node.source.path = " "; expect(canOpenSource(node)).toBe(false);
    node.source.path = "backend/src/lib.rs"; node.source.package.workspace = false;
    expect(canOpenSource(node)).toBe(true);
    node.external = true; expect(canOpenSource(node)).toBe(false);
  });
  test("窗口请求固定项目身份且无需源码快照", () => {
    const state = makeFixture();
    const payload = boundPayload("set-window-mode", state, { projectId: "other", mode: "window" });
    expect(payload).toEqual({ projectId: state.projectId, mode: "window" });
    expect(SOURCE_BOUND_REQUESTS.has("set-window-mode")).toBe(false);
  });
});

describe("过渡图恢复与真实关系呈现", () => {
  test("loading空图到部分主图再到惰性外库，保存位置与阅读状态都不丢", () => {
    const { graph } = makeFixture();
    const original = { ...baseView(graph), selectedNode: "dep-fn", focusedNode: "dep", path: ["build", "dep-fn", "build"],
      pinned: ["dep-fn"], hidden: ["write"], expanded: ["root", "pkg", "lib", "index", "dep"],
      filters: ["layout:compact-v2"], nodePositions: { build: { x: -250, y: -100 }, "dep-fn": { x: 800, y: 320 } } };
    const main = { ...graph, nodes: graph.nodes.filter(node => node.id !== "dep-fn") };
    let restored = original;
    for (const current of [null, main, graph]) {
      restored = restoreView(viewForSave(restored, "map"), current);
      for (const key of ["selectedNode", "focusedNode", "path", "pinned", "hidden", "expanded", "nodePositions"])
        expect(restored[key]).toEqual(original[key]);
    }
    expect(layoutGraph(visibleGraph(graph, restored).nodes, graph, restored.nodePositions).positions.get("dep-fn"))
      .toMatchObject({ x: 800, y: 320 });
    expect(restoreView({ expanded: [], filters: ["layout:compact-v2"] }, graph).expanded).toEqual([]);
  });
  test("旧缓存的根到外包contains不是来源边，外包自身结构仍保留", () => {
    const { graph } = makeFixture(), normalized = normalizeGraph(graph), index = indexGraph(graph);
    expect(normalized.edges.some(edge => edge.id === "contains-dep")).toBe(false);
    expect(normalized.edges.some(edge => edge.id === "contains-dep-fn")).toBe(true);
    expect(index.parents.has("dep")).toBe(false);
    expect(index.parents.get("dep-fn")).toBe("dep");
    expect(visibleGraph(graph, baseView(graph)).edges.some(edge => edge.from === "root" && edge.to === "dep")).toBe(false);
    expect(shortestPath(graph, "root", "dep")).toEqual(["root", "pkg", "dep"]);
  });
  test("折叠源码到外库关系投影到最近可见模块并保留每个真实来源，展开后回到函数", () => {
    const { graph } = makeFixture(), view = baseView(graph), build = graph.nodes.find(node => node.id === "build");
    graph.nodes.push({ ...build, id: "helper", name: "helper", qualifiedName: "atlas_ui_fixture::helper" });
    for (const from of ["build", "helper"]) graph.edges.push({ id: "external-" + from, from, to: "dep-fn",
      kind: "calls", confidence: "candidate", evidence: from + " 的真实调用证据", conditions: [] });
    let edges = visibleGraph(graph, view).edges.filter(edge => edge.id.startsWith("external-"));
    expect(edges).toHaveLength(1);
    expect(edges[0]).toMatchObject({ from: "index", to: "dep", projected: true, originalFrom: "build", originalTo: "dep-fn" });
    expect(edges[0].sourceEdges.map(edge => edge.from)).toEqual(["build", "helper"]);
    view.expanded.push("index", "dep");
    edges = visibleGraph(graph, view).edges.filter(edge => edge.id.startsWith("external-"));
    expect(edges.map(edge => edge.from)).toEqual(["build", "helper"]);
    expect(edges.every(edge => edge.to === "dep-fn" && !edge.projected)).toBe(true);
    view.hidden = ["index"];
    expect(visibleGraph(graph, view).edges.some(edge => edge.id.startsWith("external-"))).toBe(false);
    expect(visibleGraph(graph, { ...view, hidden: [] }, { candidates: false }).edges.some(edge => edge.id.startsWith("external-"))).toBe(false);
  });
  test("来源无可见真实祖先时不伪造项目根连线，锁文件依赖保留candidate分类", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    graph.nodes.find(node => node.id === "build").parentId = null;
    graph.edges = graph.edges.filter(edge => edge.id !== "contains-build");
    graph.edges.push({ id: "orphan-external", from: "build", to: "dep", kind: "calls", confidence: "candidate" },
      { id: "lock", from: "pkg", to: "dep", kind: "locks-dependency", confidence: "candidate", evidence: "Cargo.lock recorded dependency" });
    expect(visibleGraph(graph, view, { kind: "package" }).edges.some(edge => edge.id === "orphan-external")).toBe(false);
    const lock = visibleGraph(graph, view, { edgeKind: "locks-dependency" }).edges;
    expect(lock).toHaveLength(1);
    expect(lock[0]).toMatchObject({ from: "pkg", to: "dep", confidence: "candidate", kind: "locks-dependency" });
    expect(label("locks-dependency", { "locks-dependency": "锁文件依赖" })).toBe("锁文件依赖");
  });
  test("大图中两个跨文件函数均可见时，选中文件仍默认显示调用；选择函数突出跨模块关联", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.expanded.push("index", "store"); view.selectedNode = "index";
    graph.nodes.find(node => node.id === "write").source.path = "src/store.rs";
    const edge = visibleGraph(graph, view).edges.find(item => item.id === "call"), index = indexGraph(graph);
    expect(edgeVisibleByDefault(edge, index, { nodeCount: 100, selectedNode: "index" })).toBe(true);
    expect(edgeVisibleByDefault(edge, index, { nodeCount: 100, selectedNode: "build" })).toBe(true);
    expect(visibleGraph(graph, view, { candidates: false }).edges.some(item => item.id === "call")).toBe(false);
  });
});

describe("来源、版本与安全文本", () => {
  test("同路径同符号的其它项目或registry/fork解读不串读", () => {
    const current = anchor();
    const own = { id: "own", anchors: [current], status: "saved", graphSnapshotId: current.snapshotId };
    const variants = [
      source => { source.projectId = "other-project"; },
      source => { source.package.id = "other-fork"; },
      source => { source.package.source = "registry+https://other.invalid"; },
      source => { source.package.version = "9.9.9"; },
      source => { source.package.checksum = "different"; },
      source => { source.kind = "trait"; }
    ].map((change, n) => { const source = clone(current); change(source); return { ...own, id: "other-" + n, anchors: [source] }; });
    expect(recordsForSource([own, ...variants], current).map(record => record.id)).toEqual(["own"]);
    expect(analysisIsCurrent(own, current, current.snapshotId)).toBe(true);
    const changed = clone(own); changed.anchors[0].contentHash = "c".repeat(64);
    expect(analysisIsCurrent(changed, current, current.snapshotId)).toBe(false);
    expect(analysisIsCurrent({ ...own, status: "historical" }, current, current.snapshotId)).toBe(false);
    expect(analysisIsCurrent(own, current, current.snapshotId, true)).toBe(false);
  });
  test("全图快照和行号变化不会让同源笔记失配", () => {
    const a = anchor(), b = clone(a);
    b.snapshotId = "new-index"; b.range.start.line = 80;
    expect(sameAnchor(a, b)).toBe(false);
    expect(sameNoteSource(a, b, "project-usage")).toBe(true);
  });
  test("同版本不同来源、正文哈希、features、提交都不能误匹配", () => {
    const a = anchor();
    for (const change of [
      b => { b.package.source = "registry+https://another.invalid"; },
      b => { b.contentHash = "b".repeat(64); },
      b => { b.package.features = ["unstable"]; },
      b => { b.gitCommit = "new-commit"; },
      b => { b.analysisConfig = "different-target"; }
    ]) {
      const b = clone(a); change(b); expect(sameNoteSource(a, b)).toBe(false);
    }
  });
  test("已解析第三方源码可跨项目与缓存路径，项目用法不能", () => {
    const a = makeFixture().graph.nodes.find(n => n.id === "dep-fn").source;
    const b = clone(a); b.projectId = "other-project";
    b.path = "/different/cache/test_log/src/lib.rs"; b.package.manifestPath = "/different/cache/test_log/Cargo.toml";
    b.package.id = "cargo-id-at-another-cache"; b.snapshotId = "other-snapshot";
    expect(sameNoteSource(a, b, "library-source")).toBe(true);
    expect(sameNoteSource(a, b, "project-usage")).toBe(false);
    b.package.resolved = false;
    expect(sameNoteSource(a, b, "library-source")).toBe(false);
  });
  test("git包新提交是同一来源族，但必须显式迁移版本", () => {
    const a = makeFixture().graph.nodes.find(n => n.id === "dep-fn").source;
    a.package.source = "git+https://example.invalid/library#111";
    const b = clone(a); b.package.source = "git+https://example.invalid/library#222";
    expect(sameSourceFamily(a, b)).toBe(true);
    expect(sameNoteSource(a, b)).toBe(false);
  });
  test("相同features集合与包内路径归一化可正确关联", () => {
    const a = anchor(), b = clone(a);
    a.package.features = ["b", "a", "a"]; b.package.features = ["a", "b"];
    b.path = "./src/dir/../lib.rs";
    expect(sameNoteSource(a, b)).toBe(true);
  });
  test("绑定按对应修订读取，空正文不错误回退到另一版本", () => {
    const a = anchor();
    const note = { scope: "project-usage", revisions: [{ id: "v1", body: "" }, { id: "v2", body: "other source" }],
      bindings: [{ id: "b1", anchor: a, revisionId: "v1" }] };
    expect(noteBody(note, matchingBinding(note, a))).toBe("");
    expect(relatedNote(note, { source: a })).toBe(true);
    const other = clone(a); other.package.source = "unrelated";
    expect(relatedNote(note, { source: other })).toBe(false);
  });
  test("源码摘录保持Unicode与HTML为纯字符串；完整预览有界", () => {
    const a = anchor();
    const snippet = sourceLines(null, a);
    expect(snippet.rows.some(row => row.text.includes("<img src=x onerror=alert(1)>"))).toBe(true);
    expect(snippet.rows.some(row => row.text.includes("😀"))).toBe(true);
    const full = sourceLines({ available: true, text: Array.from({ length: 2000 }, (_, n) => "line " + n).join("\n"),
      range: { start: { line: 1000 }, end: { line: 1002 } } }, a);
    expect(full.rows.length).toBeLessThanOrEqual(600);
    expect(full.rows.find(row => row.number === 1001)?.active).toBe(true);
    expect(full.clipped).toBe(true);
  });
  test("采集引用保留完整锚点且去重，不以节点ID代替来源", () => {
    const { graph } = makeFixture();
    const anchors = collectAnchors(graph, ["build", "build", "missing"]);
    expect(anchors).toHaveLength(1);
    expect(anchors[0]).toEqual(graph.nodes.find(n => n.id === "build").source);
  });
  test("导入仅预检JSON结构与预算，合并仍交后端", () => {
    expect(() => validateBundle("not-json")).toThrow("有效的 JSON");
    expect(() => validateBundle("[]")).toThrow("导出对象");
    expect(validateBundle('{"schemaVersion":1,"notes":[]}').schemaVersion).toBe(1);
    expect(() => validateBundle(" ".repeat(8 * 1024 * 1024 + 1))).toThrow("8 MiB");
  });
  test("Agent结果原文保留，按UTF8限制1MiB并由后端验证JSON", () => {
    expect(() => validateAiResultText("   ")).toThrow("请粘贴");
    expect(() => validateAiResultText(null)).toThrow("请粘贴");
    expect(validateAiResultText("  {invalid-json}  ")).toBe("  {invalid-json}  ");
    expect(validateAiResultText("x".repeat(1024 * 1024)).length).toBe(1024 * 1024);
    expect(validateAiResultText("界".repeat(349525) + "a").length).toBe(349526);
    expect(() => validateAiResultText("界".repeat(349526))).toThrow("1 MiB");
    expect(() => validateAiResultText("x".repeat(1024 * 1024 + 1))).toThrow("1 MiB");
  });
  test("Agent结果操作绑定当前项目但保留原任务身份，不借当前节点重建快照", () => {
    const state = makeFixture();
    for (const type of ["ai-import-result", "ai-check-result"]) {
      const payload = boundPayload(type, state, { projectId: "spoof", requestId: "original-ai-request", resultText: "{}" });
      expect(SOURCE_BOUND_REQUESTS.has(type)).toBe(false);
      expect(payload.projectId).toBe(state.workspace.config.projectId);
      expect(payload.requestId).toBe("original-ai-request");
      expect(Object.hasOwn(payload, "expectedSnapshotId")).toBe(false);
    }
  });
  test("运行资源没有文本HTML注入入口、远程脚本或演示夹具", async () => {
    const script = await Bun.file(new URL("../web/atlas.js", import.meta.url)).text();
    const html = await Bun.file(new URL("../web/index.html", import.meta.url)).text();
    expect(script).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\s*\(/);
    expect(script).not.toMatch(/ui-fixture|makeFixture|localStorage|sessionStorage/);
    expect(html).not.toMatch(/<(script|link)[^>]+(?:src|href)=["']https?:/i);
    expect(script).toContain("textContent");
  });
});

describe("异步响应归属", () => {
  test("发送身份以捕获的工作区为准，调用方不能覆盖项目或快照", () => {
    const state = makeFixture();
    for (const type of SOURCE_BOUND_REQUESTS) {
      const payload = boundPayload(type, state, { nodeId: "build", projectId: "spoof", expectedSnapshotId: "spoof" });
      expect(payload.projectId).toBe(state.projectId);
      expect(payload.expectedSnapshotId).toBe(state.graph.snapshotId);
    }
    expect(boundPayload("set-secret", state, { value: "fixture-key", projectId: "spoof" }).projectId).toBe(state.projectId);
    expect(Object.hasOwn(boundPayload("ready", {}, { projectId: "spoof" }), "projectId")).toBe(false);
  });
  test("旧图确认后排队的笔记请求保留原快照，不迁移到处理时新图", () => {
    const state = makeFixture(), gate = new RequestGate();
    const payload = boundPayload("migrate-note", state, { noteId: "note-1", nodeId: "build", expectedRevision: 3 });
    const id = gate.begin("migrate-note", state, payload);
    const later = clone(state); later.graph.snapshotId = "new-source-snapshot";
    expect(payload.expectedSnapshotId).toBe("snapshot-test-1");
    expect(gate.get(id).payload.expectedSnapshotId).toBe("snapshot-test-1");
    expect(gate.accepts({ requestId: id, type: "state", data: state }, later, "build")).toBe(false);
    expect(gate.accepts({ requestId: id, type: "migrate-note", ok: false,
      error: { code: "STALE_SOURCE", message: "源码已变化" } }, later, "build")).toBe(true);
  });
  test("总览生成回执绑定发送时快照，换图后只保留明确错误反馈", () => {
    const state = makeFixture(), gate = new RequestGate();
    const payload = boundPayload("overview-request", state, { expectedSnapshotId: "spoof" });
    const id = gate.begin("overview-request", state, payload);
    const response = { requestId: id, type: "overview-request", ok: true, data: {
      projectId: state.projectId, snapshotId: state.graph.snapshotId,
      request: { id: "overview-old", projectId: state.projectId, graphSnapshotId: state.graph.snapshotId, status: "streaming" },
      overview: { requestId: "overview-old" }
    } };
    expect(payload.expectedSnapshotId).toBe(state.graph.snapshotId);
    expect(gate.accepts(response, state)).toBe(true);
    const later = clone(state); later.graph.snapshotId = "new-source-snapshot";
    expect(gate.accepts(response, later)).toBe(false);
    expect(gate.accepts({ requestId: id, type: "overview-request", ok: false,
      error: { code: "STALE_SOURCE", message: "源码已变化" } }, later)).toBe(true);
  });
  test("取消和完成之后的旧进度不能回退请求状态", () => {
    expect(canUpdateRequest({ status: "cancelled" }, { status: "completed" })).toBe(false);
    expect(canUpdateRequest({ status: "cancelled" }, { status: "streaming" })).toBe(false);
    expect(canUpdateRequest({ status: "completed" }, { status: "pending" })).toBe(false);
    expect(canUpdateRequest({ status: "streaming" }, { status: "completed" })).toBe(true);
  });
  test("重试刷新后丢弃先前超时但晚到的刷新结果", () => {
    const state = makeFixture(), gate = new RequestGate();
    const first = gate.begin("refresh", state);
    const second = gate.begin("refresh", state);
    expect(gate.accepts({ requestId: first, type: "state", data: state }, state)).toBe(false);
    expect(gate.accepts({ requestId: second, type: "state", data: state }, state)).toBe(true);
  });
  test("快速切换节点时丢弃晚到源码", () => {
    const state = makeFixture(), gate = new RequestGate();
    const id = gate.begin("select-node", state, { nodeId: "build" });
    expect(gate.accepts({ requestId: id, type: "select-node", ok: true, data: {} }, state, "write")).toBe(false);
    expect(gate.accepts({ requestId: id, type: "select-node", ok: true, data: {} }, state, "build")).toBe(true);
  });
  test("同快照重取源码只接受最新选择，晚到成功或错误不覆盖当前预览", () => {
    const state = makeFixture(), gate = new RequestGate();
    const old = gate.begin("select-node", state, { nodeId: "build" });
    const latest = gate.begin("select-node", state, { nodeId: "build" });
    expect(gate.accepts({ requestId: latest, type: "select-node", ok: true, data: {} }, state, "build")).toBe(true);
    expect(gate.accepts({ requestId: old, type: "select-node", ok: true, data: {} }, state, "build")).toBe(false);
    expect(gate.accepts({ requestId: old, type: "select-node", ok: false, error: { code: "STALE_SOURCE" } }, state, "build")).toBe(false);
    gate.finish(latest);
    expect(gate.accepts({ requestId: old, type: "select-node", ok: true, data: {} }, state, "build")).toBe(false);
    expect(gate.accepts({ requestId: latest, type: "select-node", ok: true, data: {} }, state, "build")).toBe(false);
    expect(gate.accepts({ type: "select-node", ok: true, data: { node: { id: "build" } } }, state, "build")).toBe(true);
  });
  test("跨项目和跨快照的旧AI、源码响应不可覆盖当前", () => {
    const state = makeFixture(), gate = new RequestGate();
    const id = gate.begin("ai-request", state);
    const later = clone(state); later.graph.snapshotId = "new";
    expect(gate.accepts({ requestId: id, type: "ai-request", data: {} }, later)).toBe(false);
    const other = clone(state); other.workspace.config.projectId = "another-project";
    expect(gate.accepts({ requestId: id, type: "ai-request", data: {} }, other)).toBe(false);
    expect(gate.accepts({ type: "progress", data: { projectId: currentId(state), snapshotId: "old" } }, state)).toBe(false);
  });
  test("旧修订state与归属不一致的graph/workspace被拒绝", () => {
    const state = makeFixture(), gate = new RequestGate(), incoming = clone(state);
    incoming.workspace.revision = 1;
    expect(gate.accepts({ type: "state", data: incoming }, state)).toBe(false);
    incoming.workspace.revision = 4; incoming.graph.project.id = "different";
    expect(gate.accepts({ type: "state", data: incoming }, state)).toBe(false);
  });
  test("ready可确认宿主的真实项目切换，旧项目已有请求仍拒绝", () => {
    const state = makeFixture(), gate = new RequestGate(), incoming = clone(state);
    const ready = gate.begin("ready", state), select = gate.begin("select-node", state, { nodeId: "build" });
    incoming.projectId = "project-b"; incoming.workspace.config.projectId = "project-b"; incoming.graph.project.id = "project-b"; incoming.projectRoot = "/test/b";
    expect(gate.accepts({ requestId: ready, type: "state", data: incoming }, state)).toBe(true);
    expect(gate.accepts({ requestId: select, type: "select-node", data: {} }, incoming, "build")).toBe(false);
  });
});
function currentId(state) { return state.workspace.config.projectId; }

describe("宿主大消息分片", () => {
  test("大导入出站按UTF8边界分片，完整重组保持每个字符和请求ID", () => {
    const original = { requestId: "large-import", type: "import", payload: {
      bundle: "中文😀\n" + "\\".repeat(600000), expectedRevision: 1 } };
    const messages = encodeTransport(original, "test-project", "upload-1").map(JSON.parse);
    expect(messages.length).toBeGreaterThan(1);
    expect(messages.every(message => new TextEncoder().encode(JSON.stringify(message)).byteLength <= 1024 * 1024)).toBe(true);
    expect(messages.every(message => new TextEncoder().encode(message.payload.chunk).byteLength <= 256 * 1024)).toBe(true);
    const assembler = new ChunkAssembler();
    let result;
    for (const message of messages) result = assembler.push({ ...message, data: message.payload });
    expect(result).toEqual(original);
    expect(encodeTransport({ requestId: "small", type: "ready", payload: {} }, "", "unused")).toHaveLength(1);
  });
  const envelope = { requestId: "ui-test", type: "state", ok: true, data: { greeting: "中文😀" } };
  function chunks(value = envelope, size = 11) {
    const raw = JSON.stringify(value), parts = [];
    // 测试以码点切片，真实宿主以UTF8边界切片。
    const chars = [...raw];
    for (let index = 0; index < chars.length; index += size) parts.push(chars.slice(index, index + size).join(""));
    return parts.map((chunk, index) => ({ requestId: value.requestId, type: "transport-chunk",
      data: { projectId: "test", transferId: "transfer-1", index, total: parts.length, chunk } }));
  }
  test("乱序与相同重复片可正确重组，完成后释放内存", () => {
    const assembler = new ChunkAssembler(), messages = chunks();
    expect(assembler.push(messages[1])).toBeNull();
    expect(assembler.push(messages[1])).toBeNull();
    let completed;
    for (const message of [messages[0], ...messages.slice(2)]) completed = assembler.push(message);
    expect(completed).toEqual(envelope);
    expect(assembler.bytes).toBe(0); expect(assembler.transfers.size).toBe(0);
  });
  test("重复冲突与项目/请求/总片数混合必须整条拒绝", () => {
    for (const change of [
      m => { m.data.chunk = "conflict"; }, m => { m.data.projectId = "other"; },
      m => { m.requestId = "other"; }, m => { m.data.total += 1; }
    ]) {
      const assembler = new ChunkAssembler(), original = chunks()[0], bad = clone(original);
      assembler.push(original); change(bad);
      expect(() => assembler.push(bad)).toThrow();
      expect(assembler.bytes).toBe(0);
    }
  });
  test("以UTF8字节计数，拒绝超过单片和总预算的消息", () => {
    const assembler = new ChunkAssembler(), message = chunks()[0];
    message.data.chunk = "中".repeat(90000);
    expect(() => assembler.push(message)).toThrow("256 KiB");
    const tiny = new ChunkAssembler({ maxBytes: 10 });
    expect(() => tiny.push(chunks()[0])).toThrow("96 MiB");
  });
  test("30秒超时和项目切换清空残片", () => {
    let now = 0; const assembler = new ChunkAssembler({ now: () => now });
    assembler.push(chunks()[0]); now = 30000;
    expect(assembler.expire()).toEqual(["transfer-1"]); expect(assembler.bytes).toBe(0);
    assembler.push(chunks()[0]); assembler.clear();
    expect(assembler.transfers.size).toBe(0);
  });
  test("拒绝超限总片、请求替换与嵌套传输", () => {
    const assembler = new ChunkAssembler(), bad = chunks()[0]; bad.data.total = 386;
    expect(() => assembler.push(bad)).toThrow("格式无效");
    const nested = chunks({ ...envelope, type: "transport-chunk" }, 1000)[0];
    expect(() => assembler.push(nested)).toThrow("请求归属无效");
  });
});

describe("清晰导航与可恢复的面板宽度", () => {
  test("导航独立分区并按真实父链排列，输入倒序也不会让函数脱离文件", () => {
    const { graph } = makeFixture();
    const all = graph.nodes.slice().reverse(), sections = navigationSections(graph, all);
    expect(sections.map(section => section.id)).toEqual(["workspace", "dependencies"]);
    expect(sections[0].rows.map(row => row.node.id)).not.toContain("dep");
    const rows = sections[0].rows, index = rows.findIndex(row => row.node.id === "index");
    expect(rows[index + 1].node.id).toBe("build");
    expect(rows[index + 1].depth).toBe(rows[index].depth + 1);
    expect(rows[index + 1].detail).toContain("src/lib.rs:1");
    const dependency = sections[1].rows.find(row => row.node.id === "dep");
    expect(dependency.typeLabel).toBe("外部包");
    expect(dependency.detail).toBe("0.4.0 · 包仓库");
    expect(dependency.depth).toBe(0);
    expect(sections[1].rows.find(row => row.node.id === "dep-fn").depth).toBe(1);
  });
  test("局部导航只对可见祖先缩进，循环父链每个节点仍只展示一次", () => {
    const { graph } = makeFixture();
    const selected = graph.nodes.filter(node => ["build", "dep"].includes(node.id));
    expect(navigationSections(graph, selected).flatMap(section => section.rows).every(row => row.depth === 0)).toBe(true);
    graph.nodes.find(node => node.id === "lib").parentId = "build";
    const rows = navigationSections(graph, graph.nodes).flatMap(section => section.rows);
    expect(new Set(rows.map(row => row.node.id)).size).toBe(graph.nodes.length);
    expect(rows).toHaveLength(graph.nodes.length);
    expect(navigationSections(null, []).every(section => section.rows.length === 0)).toBe(true);
  });
  test("面板宽度限制与宿主一致，旧数据与非数值默认值有效，保存可跨空图恢复", () => {
    expect(sanitizePanelWidths()).toEqual({ navigation: 260, inspector: 380 });
    expect(sanitizePanelWidths({ navigation: 9999, inspector: -1 })).toEqual({ navigation: 440, inspector: 300 });
    expect(sanitizePanelWidths({ navigation: NaN, inspector: "500" })).toEqual({ navigation: 260, inspector: 380 });
    expect(sanitizePanelWidths({ navigation: Infinity, inspector: 520 })).toEqual({ navigation: 260, inspector: 520 });
    const saved = viewForSave({ panelWidths: { navigation: 410, inspector: 1680 } }, "map");
    expect(restoreView(saved, null).panelWidths).toEqual({ navigation: 410, inspector: 1680 });
    expect(restoreView(saved, makeFixture().graph).panelWidths).toEqual(saved.panelWidths);
  });
  test("响应式收敛保留地图空间但不改用户偏好，扩宽后恢复原宽度", () => {
    const preferred = { navigation: 440, inspector: 720 };
    const reduced = fittedPanelWidths(preferred, 900);
    expect(reduced.navigation).toBeGreaterThanOrEqual(220);
    expect(reduced.inspector).toBeGreaterThanOrEqual(300);
    expect(900 - reduced.navigation - reduced.inspector - 12).toBeGreaterThanOrEqual(319.9);
    expect(preferred).toEqual({ navigation: 440, inspector: 720 });
    expect(fittedPanelWidths(preferred, 1800)).toEqual(preferred);
    expect(fittedPanelWidths(preferred, 900, false).inspector).toBe(574);
  });
});


describe("文件范围显式跨文件模块展开", () => {
  const fixture = () => {
    const pkg = { id: "pkg", name: "runlume", version: "0.1.0", source: "workspace" };
    const node = (id, kind, parentId, path) => ({ id, name: id, qualifiedName: id, kind, parentId,
      packageId: pkg.id, external: false, source: { projectId: "project", path, kind, symbol: id, package: pkg } });
    const modules = ["adapters", "bootstrap", "foundation", "modules", "workers"];
    const nodes = [
      node("lib.rs", "file", null, "src/lib.rs"), node("main.rs", "file", null, "src/main.rs"),
      node("main-use", "function", "main.rs", "src/main.rs"), node("main-unrelated", "function", "main.rs", "src/main.rs"),
      ...modules.map(id => node(id, "module", "lib.rs", "src/lib.rs")),
      ...modules.slice(0, 3).map(id => node(id + "-file", "file", id, "src/" + id + "/mod.rs")),
      node("adapter-work", "function", "adapters-file", "src/adapters/mod.rs"),
      node("adapter-impl", "impl", "adapters-file", "src/adapters/mod.rs"),
      node("adapter-method", "method", "adapter-impl", "src/adapters/mod.rs"),
      node("codec", "module", "adapters-file", "src/adapters/mod.rs"),
      node("codec-file", "file", "codec", "src/adapters/codec.rs"),
      node("codec-work", "function", "codec-file", "src/adapters/codec.rs"),
      node("unrelated-file", "file", null, "src/unrelated.rs"),
      node("unrelated-work", "function", "unrelated-file", "src/unrelated.rs")
    ];
    const edges = nodes.filter(n => n.parentId).map(n => ({ id: "contains-" + n.id, from: n.parentId,
      to: n.id, kind: "contains", confidence: "confirmed" }));
    edges.push({ id: "main-uses-lib", from: "main-use", to: "lib.rs", kind: "references", confidence: "confirmed" },
      { id: "nested-call", from: "codec-work", to: "unrelated-work", kind: "calls", confidence: "confirmed" });
    const graph = { project: { id: "project", root: "/repo" }, nodes, edges, packages: [pkg] };
    const view = { ...baseView(graph), focusedNode: "lib.rs", selectedNode: "lib.rs", expanded: ["lib.rs"] };
    const render = (expanded = [], options = {}, extra = {}) => visibleGraph(graph,
      { ...view, ...extra, expanded: ["lib.rs", ...expanded] }, { scopeMode: "file-relations", ...options });
    return { graph, view, render };
  };
  test("中心模块可跨文件逐层展开，折叠后恢复7节点6边而不扩散整个项目", () => {
    const { graph, render } = fixture(), before = JSON.stringify(graph);
    const initial = render();
    expect(initial.nodes).toHaveLength(7); expect(initial.edges).toHaveLength(6);
    const moduleOpen = render(["adapters"]);
    expect(ids(moduleOpen.nodes)).toContain("adapters-file");
    expect(ids(moduleOpen.nodes)).not.toContain("adapter-work");
    expect(moduleOpen.fileScope.centerIds).toContain("adapters-file");
    const fileOpen = render(["adapters", "adapters-file"]);
    expect(ids(fileOpen.nodes)).toEqual(expect.arrayContaining(["adapter-work", "adapter-impl", "codec"]));
    expect(ids(fileOpen.nodes)).not.toContain("adapter-method");
    expect(ids(fileOpen.nodes)).not.toContain("codec-file");
    const deeper = render(["adapters", "adapters-file", "adapter-impl", "codec", "codec-file"]);
    expect(ids(deeper.nodes)).toEqual(expect.arrayContaining(["adapter-method", "codec-file", "codec-work"]));
    expect(ids(deeper.nodes)).not.toContain("unrelated-file");
    expect(ids(deeper.nodes)).not.toContain("unrelated-work");
    const collapsed = render(["adapters-file", "adapter-impl", "codec", "codec-file"], {},
      { pinned: ["codec-file"], path: ["codec-work"] });
    expect(ids(collapsed.nodes)).toEqual(ids(initial.nodes)); expect(collapsed.edges).toHaveLength(6);
    expect(JSON.stringify(graph)).toBe(before);
  });
  test("展开候选只含实际可纳入的子项，一跳邻居的无关内容仍排除", () => {
    const { render } = fixture(), initial = render();
    expect(initial.fileScope.expandableChildren.get("adapters")).toEqual(["adapters-file"]);
    expect(initial.fileScope.expandableChildren.get("main.rs")).toEqual(["main-use"]);
    expect(initial.fileScope.expandableChildren.has("modules")).toBe(false);
    expect(initial.fileScope.expandableChildren.has("workers")).toBe(false);
    const opened = render(["adapters", "adapters-file", "main.rs"]);
    expect(ids(opened.nodes)).toContain("main-use");
    expect(ids(opened.nodes)).not.toContain("main-unrelated");
    expect(opened.fileScope.expandableChildren.get("adapters-file"))
      .toEqual(["adapter-work", "adapter-impl", "codec"]);
    const hidden = render(["adapters"], {}, { hidden: ["adapters-file"] });
    expect(hidden.fileScope.expandableChildren.has("adapters")).toBe(false);
    expect(ids(hidden.nodes)).not.toContain("adapters-file");
  });
  test("目录与包范围不经显式结构越过路径边界，实际一跳邻居与文件展开仍保留", () => {
    const { graph, view } = fixture();
    for (const node of graph.nodes) if (node.source?.path === "src/lib.rs") node.source.path = "src/feature/mod.rs";
    const expanded = ["lib.rs", "adapters", "adapters-file"];
    for (const kind of ["directory", "package"]) {
      const result = visibleGraph(graph, { ...view, expanded }, { scopeMode: "path-relations",
        analysisScope: { kind, path: "src/feature" } });
      expect(ids(result.nodes)).toEqual(expect.arrayContaining(["lib.rs", "adapters", "main.rs"]));
      expect(result.fileScope.upstreamIds).toContain("main.rs");
      expect(result.fileScope.scopeIds).not.toContain("adapters-file");
      expect(result.fileScope.scopeIds).not.toContain("adapter-work");
      expect(result.fileScope.expandableChildren.has("adapters")).toBe(false);
    }
    const file = visibleGraph(graph, { ...view, expanded }, { scopeMode: "file-relations" });
    expect(ids(file.nodes)).toEqual(expect.arrayContaining(["adapters-file", "adapter-work"]));
  });
  test("结构展开保留原一跳方向与范围外使用者语义，目录范围仍受真实contains约束", () => {
    const { graph, view, render } = fixture();
    const opened = ["adapters", "adapters-file", "codec", "codec-file"];
    const noUsers = render(opened, { showExternalUsers: false });
    expect(ids(noUsers.nodes)).toContain("codec-work");
    expect(ids(noUsers.nodes)).not.toContain("main.rs");
    expect(noUsers.fileScope.externalUserCount).toBe(1);
    expect(noUsers.fileScope.relationCount).toBe(0);
    expect(ids(render(opened, { direction: "upstream" }).nodes)).toContain("main.rs");
    expect(ids(render(opened, { direction: "downstream" }).nodes)).not.toContain("main.rs");
    for (const result of [noUsers, render(opened)]) {
      expect(ids(result.nodes)).not.toContain("unrelated-file");
      expect(result.edges.some(edge => edge.id === "nested-call")).toBe(false);
    }
    const directory = visibleGraph(graph, { ...view, expanded: ["adapters-file", "codec", "codec-file"] },
      { scopeMode: "path-relations", analysisScope: { kind: "directory", path: "src/adapters" } });
    expect(ids(directory.nodes)).toContain("codec-work");
    expect(ids(directory.nodes)).not.toContain("bootstrap-file");
    expect(ids(directory.nodes)).not.toContain("foundation-file");
  });
});

describe("文件中心直接关系", () => {
  const fixture = () => {
    const { graph } = makeFixture(), original = indexGraph(graph), local = clone(original.nodes.get("build").source);
    const external = clone(original.nodes.get("dep-fn").source);
    const source = (path, symbol, kind, extra = {}) => ({ ...clone(local), path, symbol, kind, ...extra });
    const node = (id, kind, parentId, path, extra = {}) => ({
      id, name: id, qualifiedName: "fixture::" + id, kind, parentId, packageId: local.package.id,
      external: false, source: path ? source(path, kind === "file" ? path : id, kind) : null, ...extra
    });
    graph.nodes = [
      clone(original.nodes.get("root")), clone(original.nodes.get("pkg")), clone(original.nodes.get("lib")),
      node("a", "file", "lib", "src/a.rs"),
      node("a-fn", "function", "a", "src/a.rs"),
      node("a-impl", "impl", "a", "src/a.rs"),
      node("a-method", "method", "a-impl", "src/a.rs"),
      node("a-local", "function", "a", "src/a.rs"),
      node("a-module", "module", "a", "src/a.rs"),
      node("nested-file", "file", "a-module", "src/a/nested.rs"),
      node("nested-fn", "function", "nested-file", "src/a/nested.rs"),
      node("b", "file", "lib", "src/b.rs"),
      node("b-fn", "function", "b", "src/b.rs"),
      node("b-extra", "function", "b", "src/b.rs"),
      node("c", "file", "lib", "src/c.rs"),
      node("c-fn", "function", "c", "src/c.rs"),
      node("d", "file", "lib", "src/d.rs"),
      node("d-fn", "function", "d", "src/d.rs"),
      clone(original.nodes.get("dep")),
      node("dep-file", "file", "dep", "/test/cache/test_log/src/lib.rs", { packageId: external.package.id,
        external: true, source: { ...clone(external), path: "/test/cache/test_log/src/lib.rs", symbol: "lib.rs", kind: "file" } }),
      { ...clone(original.nodes.get("dep-fn")), parentId: "dep-file" }
    ];
    graph.edges = graph.nodes.filter(value => value.parentId).map(value => ({
      id: "structure-" + value.id, from: value.parentId, to: value.id, kind: "contains", confidence: "confirmed", evidence: "真实包含"
    }));
    graph.edges.push(
      { id: "upstream-call", from: "c-fn", to: "a-fn", kind: "calls", confidence: "confirmed", evidence: "C调用A" },
      { id: "downstream-call", from: "a-fn", to: "b-fn", kind: "calls", confidence: "confirmed", evidence: "A调用B" },
      { id: "dependency-use", from: "a-fn", to: "dep-fn", kind: "references", confidence: "candidate", evidence: "A引用外库候选" },
      { id: "internal-call", from: "a-fn", to: "a-method", kind: "calls", confidence: "confirmed", evidence: "同文件调用" },
      { id: "nested-unrelated", from: "nested-fn", to: "d-fn", kind: "calls", confidence: "confirmed", evidence: "其它文件调用D" }
    );
    const view = { ...baseView(graph), focusedNode: "a", selectedNode: "a", expanded: [...initialExpanded(graph), "a"] };
    return { graph, view, node, source };
  };
  const render = (graph, view, options = {}) => visibleGraph(graph, view, { scopeMode: "file-relations", ...options });


  test("目录范围涵盖多个文件及一跳调用，不混入同名前缀或无关目录", () => {
    const { graph, view } = fixture();
    for (const node of graph.nodes) {
      if (node.source?.path === "src/a.rs") node.source.path = "src/feature/a.rs";
      if (node.source?.path === "src/b.rs") node.source.path = "src/feature/sub/b.rs";
      if (node.source?.path === "src/d.rs") node.source.path = "src/feature-extra/d.rs";
    }
    view.expanded = []; view.pinned = ["d"]; view.path = ["d-fn"];
    const before = JSON.stringify(graph);
    const options = { scopeMode: "path-relations", analysisScope: { kind: "directory", path: "src/feature", label: "feature" } };
    const result = visibleGraph(graph, view, options);
    expect(result.fileScope.centerIds).toEqual(["a", "b"]);
    expect(result.fileScope.upstreamIds).toEqual(["c"]);
    expect(result.fileScope.downstreamIds).toEqual(["dep"]);
    expect(result.fileScope.scopeIds).toContain("a-method");
    expect(result.fileScope.scopeIds).toContain("b-extra");
    expect(result.fileScope.scopeIds).not.toContain("d");
    expect(ids(result.nodes)).not.toContain("root");
    expect(result.edges.find(edge => edge.id === "downstream-call")).toMatchObject({ from: "a", to: "b", projected: true });
    const upstream = visibleGraph(graph, view, { ...options, direction: "upstream" });
    expect(upstream.fileScope.centerIds).toEqual(["a", "b"]);
    expect(upstream.fileScope.downstreamIds).toEqual([]);
    const layout = layoutGraph(result.nodes, graph, {}, { fileScope: result.fileScope });
    expect(layout.groups.find(group => group.kind === "file-center").label).toContain("当前目录 · feature");
    expect(layout.positions.get("a").y).toBe(layout.positions.get("b").y);
    expect(layout.positions.get("a").x).not.toBe(layout.positions.get("b").x);
    expect(JSON.stringify(graph)).toBe(before);
  });

  test("包根范围显示独立包和target层，代表节点缺席仍可逐层恢复源码与实际外部引用", () => {
    const { graph, view } = fixture();
    view.expanded = []; view.focusedNode = "removed-representative";
    const result = visibleGraph(graph, view, { scopeMode: "path-relations",
      analysisScope: { kind: "package", path: "", label: "fixture" } });
    expect(result.fileScope.centerIds).toEqual(["pkg"]);
    expect(result.fileScope.scopeIds).toEqual(expect.arrayContaining(["pkg", "lib", "a", "b", "c", "d", "nested-file"]));
    const grouped = visibleGraph(graph, { ...view, expanded: ["pkg"] }, { scopeMode: "path-relations",
      analysisScope: { kind: "package", path: "", label: "fixture" } });
    expect(grouped.fileScope.centerIds).toEqual(["pkg", "lib"]);
    const opened = visibleGraph(graph, { ...view, expanded: ["pkg", "lib"] }, { scopeMode: "path-relations",
      analysisScope: { kind: "package", path: "", label: "fixture" } });
    expect(opened.fileScope.centerIds).toEqual(expect.arrayContaining(["pkg", "lib", "a", "b", "c", "d"]));
    expect(opened.fileScope.centerIds).not.toContain("nested-file");
    expect(opened.edges.some(edge => edge.kind === "contains" && edge.from === "lib" && edge.to === "a")).toBe(true);
    expect(result.fileScope.centerIds).not.toContain("dep");
    expect(result.fileScope.downstreamIds).toEqual(["dep"]);
    expect(result.nodes.filter(node => node.external).map(node => node.id)).toEqual(["dep"]);
    const layout = layoutGraph(result.nodes, graph, {}, { fileScope: result.fileScope });
    expect(layout.groups.find(group => group.kind === "file-center").label).toContain("当前包 · fixture");
  });

  test("缺失或非法目录范围保持空图，不静默退回全项目", () => {
    const { graph, view } = fixture();
    for (const path of ["src/missing", "../", "/another-project", "src/../"]) {
      const result = visibleGraph(graph, view, { scopeMode: "path-relations",
        analysisScope: { kind: "directory", path, label: "missing" } });
      expect(result.nodes).toEqual([]);
      expect(result.edges).toEqual([]);
      expect(result.fileScope.scopeIds).toEqual([]);
    }
  });

  test("文件内符号的一跳上下游可见，不沿contains扩散项目或其它文件子树", () => {
    const { graph, view } = fixture(), result = render(graph, view);
    expect(ids(result.nodes)).toEqual(expect.arrayContaining(["a", "a-fn", "a-impl", "a-local", "a-module", "b", "c", "dep"]));
    for (const id of ["root", "pkg", "lib", "d", "d-fn", "nested-file", "nested-fn", "b-extra", "dep-file", "dep-fn"])
      expect(ids(result.nodes)).not.toContain(id);
    expect(result.fileScope.scopeIds).toEqual(expect.arrayContaining(["a-method", "c-fn", "b-fn", "dep-file", "dep-fn"]));
    expect(result.fileScope.scopeIds).not.toContain("b-extra");
    expect(result.fileScope.scopeIds).not.toContain("nested-file");
    expect(result.fileScope).toMatchObject({ centerId: "a", upstreamIds: ["c"], downstreamIds: ["b", "dep"], relationCount: 4 });
    expect(result.edges.find(edge => edge.sourceEdges?.some(source => source.id === "upstream-call"))).toMatchObject({
      from: "c", to: "a-fn", projected: true, originalFrom: "c-fn", originalTo: "a-fn"
    });
  });

  test("范围外使用者默认显示，关闭只移除入边来源并保留内部及下游", () => {
    const { graph, view } = fixture(), before = JSON.stringify({ graph, view });
    const shown = render(graph, view);
    expect(shown.fileScope).toMatchObject({ externalUsersEnabled: true, externalUserCount: 1 });
    const hidden = render(graph, { ...view, pinned: ["c-fn"], path: ["c"] }, { showExternalUsers: false });
    expect(hidden.fileScope).toMatchObject({ externalUsersEnabled: false, externalUserCount: 1, upstreamIds: [] });
    for (const id of ["c", "c-fn"]) expect(hidden.fileScope.scopeIds).not.toContain(id);
    expect(hidden.fileScope.scopeIds).toEqual(expect.arrayContaining(["a", "a-fn", "a-method", "b", "b-fn", "dep", "dep-fn"]));
    expect(hidden.edges.some(edge => edge.sourceEdges?.some(source => source.id === "upstream-call"))).toBe(false);
    for (const id of ["internal-call", "downstream-call", "dependency-use"])
      expect(hidden.edges.some(edge => edge.id === id || edge.sourceEdges?.some(source => source.id === id))).toBe(true);
    // 全图没有“当前文件/目录之外”的边界；此选项只能影响已有的范围阅读模式。
    expect(visibleGraph(graph, { ...view, focusedNode: null }, { showExternalUsers: false }))
      .toEqual(visibleGraph(graph, { ...view, focusedNode: null }));
    expect(JSON.stringify({ graph, view })).toBe(before);
  });

  test("范围外使用者按来源文件计数，遵守候选类型隐藏过滤而不受折叠和预算影响", () => {
    const { graph, view, node } = fixture();
    graph.nodes.push(node("c-other", "function", "c", "src/c.rs"));
    graph.edges.push(
      { id: "second-caller", from: "c-other", to: "a-method", kind: "references", confidence: "confirmed" },
      { id: "candidate-caller", from: "d-fn", to: "a-fn", kind: "calls", confidence: "candidate" }
    );
    expect(render(graph, view).fileScope.externalUserCount).toBe(2);
    expect(render(graph, { ...view, expanded: [], selectedNode: "a" },
      { showExternalUsers: false, limit: 1 }).fileScope.externalUserCount).toBe(2);
    expect(render(graph, view, { candidates: false }).fileScope.externalUserCount).toBe(1);
    expect(render(graph, view, { edgeKind: "references" }).fileScope.externalUserCount).toBe(1);
    expect(render(graph, { ...view, hidden: ["c"] }).fileScope.externalUserCount).toBe(1);
    expect(render(graph, { ...view, hidden: ["a"] }).fileScope.externalUserCount).toBe(0);
    expect(render(graph, view, { direction: "downstream" }).fileScope.externalUserCount).toBe(2);
    // 同包同物理文件的另一个 target 仍保留独立图身份，但不重复增加来源文件计数。
    graph.nodes.push(node("c-context", "file", "lib", graph.project.root + "/src/c.rs"),
      node("c-context-fn", "function", "c-context", graph.project.root + "/src/c.rs"));
    graph.edges.push({ id: "context-caller", from: "c-context-fn", to: "a-fn", kind: "calls", confidence: "confirmed" });
    expect(render(graph, view).fileScope.externalUserCount).toBe(2);
  });

  test("范围外使用者同时是下游时保留下游身份与证据，不重复或误删节点", () => {
    const { graph, view } = fixture();
    graph.edges.push({ id: "reverse-usage", from: "b-fn", to: "a-method", kind: "uses-type", confidence: "confirmed" });
    view.expanded.push("b");
    const result = render(graph, view, { showExternalUsers: false });
    expect(result.fileScope).toMatchObject({ externalUserCount: 2, upstreamIds: [], sharedIds: [] });
    expect(result.fileScope.downstreamIds).toEqual(expect.arrayContaining(["b", "b-fn"]));
    expect(result.edges.some(edge => edge.sourceEdges?.some(source => source.id === "reverse-usage"))).toBe(false);
    expect(result.edges.find(edge => edge.id === "downstream-call")).toMatchObject({
      from: "a-fn", to: "b-fn", projected: false
    });
    expect(new Set(ids(result.nodes)).size).toBe(result.nodes.length);
  });

  test("范围外使用者以当前目录或包为边界，同范围跨文件调用仍保留", () => {
    const { graph, view } = fixture();
    for (const node of graph.nodes) {
      if (node.source?.path === "src/a.rs") node.source.path = "src/feature/a.rs";
      if (node.source?.path === "src/b.rs") node.source.path = "src/feature/sub/b.rs";
    }
    for (const kind of ["directory", "package"]) {
      const result = visibleGraph(graph, { ...view, expanded: [] }, {
        scopeMode: "path-relations", analysisScope: { kind, path: "src/feature", label: "feature" },
        showExternalUsers: false
      });
      expect(result.fileScope).toMatchObject({ externalUsersEnabled: false, externalUserCount: 1, upstreamIds: [] });
      expect(result.fileScope.centerIds).toEqual(["a", "b"]);
      expect(result.fileScope.downstreamIds).toEqual(["dep"]);
      expect(result.edges.find(edge => edge.id === "downstream-call")).toMatchObject({ from: "a", to: "b" });
      expect(result.fileScope.scopeIds).not.toContain("c");
    }
    const root = visibleGraph(graph, view, { scopeMode: "path-relations",
      analysisScope: { kind: "directory", path: "" }, showExternalUsers: false });
    expect(root.fileScope.externalUserCount).toBe(0);
    expect(root.fileScope.scopeIds).toContain("c-fn");
    const empty = visibleGraph(graph, view, { scopeMode: "path-relations",
      analysisScope: { kind: "directory", path: "missing" }, showExternalUsers: false });
    expect(empty.fileScope).toMatchObject({ externalUsersEnabled: false, externalUserCount: 0 });
  });

  test("折叠工作区文件仍投影函数关系，展开仅显示本次真实端点和所需容器", () => {
    const { graph, view } = fixture();
    view.expanded = initialExpanded(graph);
    let result = render(graph, view);
    expect(new Set(ids(result.nodes))).toEqual(new Set(["a", "b", "c", "dep"]));
    expect(result.edges.find(edge => edge.sourceEdges?.some(source => source.id === "upstream-call"))).toMatchObject({
      from: "c", to: "a", projected: true
    });
    expect(result.edges.find(edge => edge.sourceEdges?.some(source => source.id === "downstream-call"))).toMatchObject({
      from: "a", to: "b", projected: true
    });
    expect(result.edges.find(edge => edge.sourceEdges?.some(source => source.id === "dependency-use"))).toMatchObject({
      from: "a", to: "dep", projected: true, originalTo: "dep-fn"
    });
    expect(result.edges.every(edge => edge.from !== "root" && edge.to !== "root")).toBe(true);
    view.expanded.push("a", "a-impl", "b", "c", "dep", "dep-file");
    result = render(graph, view);
    expect(ids(result.nodes)).toEqual(expect.arrayContaining(["a-method", "b-fn", "c-fn", "dep-file", "dep-fn"]));
    expect(ids(result.nodes)).not.toContain("b-extra");
    expect(result.edges.find(edge => edge.sourceEdges?.some(source => source.id === "downstream-call"))).toMatchObject({
      from: "a-fn", to: "b-fn", projected: false
    });
  });

  test("同包同物理路径的编译上下文都作种子，不混入同名不同路径、包或项目", () => {
    const { graph, view, node, source } = fixture();
    graph.nodes.push(node("second-target", "target", "pkg", "src/a.rs"),
      node("a-bin", "file", "second-target", graph.project.root + "/src/a.rs"),
      node("a-bin-fn", "function", "a-bin", graph.project.root + "/src/a.rs"),
      node("other-path", "file", "lib", "src/other/a.rs"),
      node("other-path-fn", "function", "other-path", "src/other/a.rs"));
    const foreign = clone(source("src/a.rs", "foreign", "function"));
    foreign.package.id = "different-package";
    graph.nodes.push(node("foreign-package", "function", "lib", "src/a.rs", {
      packageId: foreign.package.id, source: foreign
    }), node("foreign-project", "function", "lib", "src/a.rs", {
      source: source("src/a.rs", "foreign-project", "function", { projectId: "another-project" })
    }));
    for (const value of graph.nodes.filter(value => ["second-target", "a-bin", "a-bin-fn", "other-path", "other-path-fn"].includes(value.id)))
      graph.edges.push({ id: "structure-" + value.id, from: value.parentId, to: value.id, kind: "contains", confidence: "confirmed" });
    graph.edges.push({ id: "bin-call", from: "a-bin-fn", to: "b-fn", kind: "calls", confidence: "confirmed" });
    for (const from of ["second-target", "other-path-fn", "foreign-package", "foreign-project"])
      graph.edges.push({ id: "unrelated-" + from, from, to: "d-fn", kind: "calls", confidence: "confirmed" });
    const result = render(graph, view);
    expect(result.fileScope.scopeIds).toEqual(expect.arrayContaining(["a-bin", "a-bin-fn"]));
    expect(result.fileScope.centerIds).toContain("a-bin");
    for (const id of ["second-target", "other-path", "other-path-fn", "foreign-package", "foreign-project", "d", "d-fn"])
      expect(result.fileScope.scopeIds).not.toContain(id);
    expect(result.edges.find(edge => edge.sourceEdges?.some(source => source.id === "bin-call"))).toMatchObject({
      from: "a-bin", to: "b", originalFrom: "a-bin-fn"
    });
  });

  test("上游下游都以整个中心文件为种子，循环双向邻居只显示一次", () => {
    const { graph, view } = fixture();
    expect(render(graph, view, { direction: "upstream" }).fileScope.upstreamIds).toEqual(["c"]);
    expect(render(graph, view, { direction: "upstream" }).fileScope.downstreamIds).toEqual([]);
    expect(render(graph, view, { direction: "downstream" }).fileScope.upstreamIds).toEqual([]);
    expect(render(graph, view, { direction: "downstream" }).fileScope.downstreamIds).toEqual(["b", "dep"]);
    graph.edges.push({ id: "back-reference", from: "b-fn", to: "a-method", kind: "references", confidence: "confirmed" });
    view.expanded.push("b");
    const result = render(graph, view);
    expect(result.fileScope.sharedIds).toEqual(expect.arrayContaining(["b", "b-fn"]));
    expect(result.fileScope.upstreamIds).toEqual(expect.arrayContaining(["b", "b-fn", "c"]));
    expect(result.fileScope.downstreamIds).not.toContain("b");
    expect(new Set(ids(result.nodes)).size).toBe(result.nodes.length);
    expect(result.fileScope.scopeIds).not.toContain("d");
  });

  test("候选、关系类型与隐藏过滤生效，contains过滤仍保留中心文件结构", () => {
    const { graph, view } = fixture();
    expect(render(graph, view, { candidates: false }).fileScope.scopeIds).not.toContain("dep");
    const calls = render(graph, view, { edgeKind: "calls" });
    expect(calls.fileScope.scopeIds).not.toContain("dep");
    expect(calls.edges.every(edge => edge.kind === "calls")).toBe(true);
    const structure = render(graph, view, { edgeKind: "contains" });
    expect(structure.fileScope.upstreamIds).toEqual([]);
    expect(structure.fileScope.downstreamIds).toEqual([]);
    expect(structure.edges.length).toBeGreaterThan(0);
    expect(structure.edges.every(edge => edge.kind === "contains")).toBe(true);
    expect(structure.fileScope.centerIds).toContain("a-fn");
    view.hidden = ["c", "dep", "a-fn"];
    const hidden = render(graph, view);
    for (const id of ["c", "c-fn", "dep", "dep-fn", "a-fn"]) expect(ids(hidden.nodes)).not.toContain(id);
    expect(hidden.edges.some(edge => edge.sourceEdges?.some(source =>
      ["upstream-call", "downstream-call", "dependency-use", "internal-call"].includes(source.id)))).toBe(false);
    const functions = render(graph, { ...view, hidden: [] }, { kind: "function" });
    expect(ids(functions.nodes)).toContain("a");
    expect(ids(functions.nodes)).toEqual(expect.arrayContaining(["b-fn", "c-fn"]));
  });

  test("旧固定与阅读路径不能拉入无关文件，预算保留中心和当前重要端点", () => {
    const { graph, view } = fixture();
    view.pinned = ["d-fn", "c-fn"];
    view.path = ["d", "a-method"];
    view.selectedNode = "b-fn";
    view.expanded.push("b");
    const result = render(graph, view, { limit: 3 });
    expect(ids(result.nodes)).toEqual(["a", "b", "b-fn"]);
    // 当前端点必须带所属文件；阅读路径必须带 impl，不再省略容器以塞进 3 个位置。
    const expandedBudget = render(graph, view, { limit: 5 });
    expect(ids(expandedBudget.nodes)).toEqual(["a", "b", "b-fn", "a-impl", "a-method"]);
    expect(ids(result.allNodes)).toEqual(expect.arrayContaining(["a-impl", "a-method"]));
    expect(result.truncated).toBe(true);
    expect(result.fileScope.scopeIds).not.toContain("d");
    expect(result.fileScope.scopeIds).not.toContain("d-fn");
    expect(result.fileScope.scopeIds).toContain("c-fn");
    const groups = [...result.fileScope.centerIds, ...result.fileScope.upstreamIds, ...result.fileScope.downstreamIds];
    expect(new Set(groups)).toEqual(new Set(ids(result.nodes)));
    expect(groups.length).toBe(result.nodes.length);
    expect(result.edges.every(edge => groups.includes(edge.from) && groups.includes(edge.to))).toBe(true);
  });

  test("上游、中心、下游多列分区顺序正确，节点不重叠且仍可手工拖动", () => {
    const { graph, view, node } = fixture();
    for (let n = 0; n < 12; n++) {
      const value = node("local-" + n, "function", "a", "src/a.rs");
      graph.nodes.push(value);
      graph.edges.push({ id: "structure-" + value.id, from: "a", to: value.id, kind: "contains", confidence: "confirmed" });
    }
    const result = render(graph, view), layout = layoutGraph(result.nodes, graph, {}, { fileScope: result.fileScope });
    expect(layout.groups.map(group => group.kind)).toEqual(["file-upstream", "file-center", "file-downstream"]);
    const boxes = ids => ids.map(id => layout.positions.get(id));
    const up = boxes(result.fileScope.upstreamIds), center = boxes(result.fileScope.centerIds), down = boxes(result.fileScope.downstreamIds);
    expect(Math.max(...up.map(box => box.y + box.height))).toBeLessThan(Math.min(...center.map(box => box.y)));
    expect(Math.max(...center.map(box => box.y + box.height))).toBeLessThan(Math.min(...down.map(box => box.y)));
    expect(new Set(center.map(box => box.x)).size).toBeGreaterThan(2);
    const all = [...layout.positions.values()];
    for (let a = 0; a < all.length; a++) for (let b = a + 1; b < all.length; b++) {
      const x = all[a], y = all[b];
      expect(x.x + x.width <= y.x || y.x + y.width <= x.x || x.y + x.height <= y.y || y.y + y.height <= x.y).toBe(true);
    }
    const moved = layoutGraph(result.nodes, graph, { a: { x: -140, y: 20 } }, { fileScope: result.fileScope });
    expect(moved.positions.get("a")).toMatchObject({ x: -140, y: 20 });
    expect(moved.bounds.x).toBeLessThanOrEqual(-140);
    expect(layoutGraph(result.nodes, graph, {}, { fileScope: result.fileScope }).positions).toEqual(layout.positions);
  });

  test("文件关联模式不改变原项目地图与普通后代聚焦", () => {
    const { graph, view } = fixture();
    const normal = visibleGraph(graph, view);
    expect(normal.fileScope).toBeUndefined();
    expect(ids(normal.nodes)).not.toContain("b");
    expect(ids(normal.nodes)).not.toContain("c");
    const project = visibleGraph(graph, { ...view, focusedNode: null });
    expect(ids(project.nodes)).toEqual(expect.arrayContaining(["root", "pkg", "lib", "b", "c", "d"]));
    expect(layoutGraph(project.nodes, graph).groups.map(group => group.kind)).toEqual(["workspace", "external"]);
    expect(render(graph, { ...view, focusedNode: "a-fn" }).fileScope).toBeUndefined();
  });
});
