import { describe, test, expect } from "bun:test";
import {
  createReadingIndex, searchReadingNodes, recommendReadingRoutes, findReadingRoute, describeReadingStep
} from "../web/atlas-reading.js";

const node = (id, extra = {}) => ({
  id, name: id, qualifiedName: "fixture::" + id, kind: "function", packageId: "local",
  parentId: null, external: false, entryPoint: false, conditions: [],
  signature: "fn " + id + "()", documentation: "",
  source: { path: "src/lib.rs", range: { start: { line: 2 } }, package: { id: "local" } },
  ...extra
});
const edge = (from, to, extra = {}) => ({
  id: from + "-" + to, from, to, kind: "calls", confidence: "confirmed",
  evidence: "合成调用证据", conditions: [], ...extra
});
function fixture() {
  return {
    nodes: [
      node("entry", { entryPoint: true }), node("handler"), node("service"),
      node("save", { qualifiedName: "fixture::repository::save", source: { path: "src/repository.rs", range: { start: { line: 5 } } } }),
      node("external", { name: "remote_lib", kind: "package", external: true, packageId: "remote", source: null })
    ],
    edges: [edge("entry", "handler"), edge("handler", "service"), edge("service", "save"),
      edge("service", "external", { confidence: "candidate", conditions: ["target-scope=external-package", "symbol-resolution=unverified"] })],
    coverage: { truncated: false }
  };
}
const ids = nodes => nodes.map(value => value.id);

describe("代码阅读向导：显式图索引", () => {
  test("四种查询复用索引与独立计算结果相同，候选切换不需要重建", () => {
    const graph = fixture(), index = createReadingIndex(graph), options = { index };
    expect(searchReadingNodes(graph, "service", options)).toEqual(searchReadingNodes(graph, "service"));
    expect(recommendReadingRoutes(graph, "handler", options)).toEqual(recommendReadingRoutes(graph, "handler"));
    const route = findReadingRoute(graph, "handler", "save", options);
    expect(route).toEqual(findReadingRoute(graph, "handler", "save"));
    expect(describeReadingStep(graph, route, 1, options)).toEqual(describeReadingStep(graph, route, 1));
    expect(findReadingRoute(graph, "handler", "external", { index, candidates: false })).toBeNull();
    expect(recommendReadingRoutes(graph, "handler", { index, candidates: false }))
      .toEqual(recommendReadingRoutes(graph, "handler", { candidates: false }));
  });
  test("默认查询及时反映图原地变化，替换图不误用上一份索引", () => {
    const graph = fixture(), index = createReadingIndex(graph);
    const next = { ...graph, edges: [] };
    expect(findReadingRoute(next, "handler", "save", { index })).toBeNull();
    graph.edges = [];
    expect(findReadingRoute(graph, "handler", "save")).toBeNull();
    expect(findReadingRoute(graph, "handler", "save", { index: createReadingIndex(graph) })).toBeNull();
  });
  test("单步说明无需排序全图仍优先确认边，明确隐藏候选时不能用旧路线绕过", () => {
    const graph = fixture();
    graph.edges.unshift(edge("handler", "service", { id: "aaa-candidate", confidence: "candidate" }));
    expect(describeReadingStep(graph, ["handler", "service"], 0).outgoingEdge.id).toBe("handler-service");
    const route = findReadingRoute(graph, "handler", "external");
    const step = describeReadingStep(graph, route, 2, { index: createReadingIndex(graph), candidates: false });
    expect(step.incomingEdge).toBeNull();
    expect(step.warnings.some(value => value.includes("没有可核对"))).toBe(true);
  });
});

describe("代码阅读向导：符号搜索和文件入口", () => {
  test("Java 构造器可作为搜索及阅读起点，保留真实调用方向", () => {
    const graph = { nodes: [
      node("ctor", { name: "Service", kind: "constructor", qualifiedName: "demo.Service::<init>()",
        source: { path: "src/main/java/demo/Service.java" } }),
      node("init", { kind: "method", source: { path: "src/main/java/demo/Service.java" } }),
      node("unusedCtor", { name: "Helper", kind: "constructor", source: { path: "src/main/java/demo/Helper.java" } })
    ], edges: [edge("ctor", "init", { confidence: "candidate" })] };
    expect(ids(searchReadingNodes(graph, "Service"))).toContain("ctor");
    expect(ids(searchReadingNodes(graph, "Helper"))).toEqual(["unusedCtor"]);
    expect(findReadingRoute(graph, "ctor", "init").nodeIds).toEqual(["ctor", "init"]);
    expect(findReadingRoute(graph, "init", "ctor")).toBeNull();
    expect(findReadingRoute(graph, "ctor", "init", { candidates: false })).toBeNull();
  });
  test("短名、完整符号和路径搜索保留同名符号的身份，并稳定排序", () => {
    const graph = { nodes: [node("b", { name: "save", qualifiedName: "p::second::save",
      source: { path: "src/orders/repository.rs" } }), node("a", { name: "save", qualifiedName: "p::first::save",
      source: { path: "src/users/repository.rs" } }), node("prefix", { name: "save_all" })], edges: [] };
    expect(ids(searchReadingNodes(graph, "save"))).toEqual(["a", "b", "prefix"]);
    expect(ids(searchReadingNodes(graph, "p::second::save"))).toEqual(["b"]);
    expect(ids(searchReadingNodes(graph, "users/repository"))).toEqual(["a"]);
    expect(ids(searchReadingNodes(graph, "save orders"))).toEqual(["b"]);
    graph.nodes.reverse();
    expect(ids(searchReadingNodes(graph, "save"))).toEqual(["a", "b", "prefix"]);
    expect(searchReadingNodes(graph, "不存在")).toEqual([]);
  });
  test("搜索支持路径分隔符、数量限制、外部过滤，不改变原始节点", () => {
    const graph = fixture(), before = structuredClone(graph);
    expect(searchReadingNodes(graph, "", { limit: 2 }).length).toBe(2);
    expect(searchReadingNodes(graph, "", { limit: 0 })).toEqual([]);
    expect(ids(searchReadingNodes(graph, "src\\repository"))).toEqual(["save"]);
    expect(searchReadingNodes(graph, "remote_lib", { external: false })).toEqual([]);
    expect(searchReadingNodes(graph, "remote_lib")[0]).toBe(graph.nodes[4]);
    expect(graph).toEqual(before);
  });
  test("文件入口包含同包同文件的函数，不混入同名外部文件或其它目录", () => {
    const graph = fixture();
    graph.nodes.push(node("file", { kind: "file", name: "lib.rs" }));
    graph.nodes.push(node("alien", { packageId: "other" }));
    graph.nodes.push(node("another", { source: { path: "src/other.rs" } }));
    expect(ids(searchReadingNodes(graph, "", { scopeId: "file" }))).toEqual(["entry", "handler", "service"]);
    const routes = recommendReadingRoutes(graph, "file");
    expect(routes.length).toBeGreaterThan(0);
    expect(routes.every(route => route.scopeId === "file" && !route.nodeIds.includes("file"))).toBe(true);
  });
  test("模块入口仅通过真实父子层级选种子，层级循环不会卡住", () => {
    const graph = { nodes: [node("module", { kind: "module", parentId: "nested" }),
      node("nested", { kind: "module", parentId: "module" }), node("inside", { parentId: "nested" }), node("outside")],
      edges: [edge("inside", "outside"), edge("module", "nested", { kind: "contains" })] };
    expect(ids(searchReadingNodes(graph, "", { scopeId: "module" }))).toEqual(["inside"]);
    const routes = recommendReadingRoutes(graph, "module");
    expect(routes[0].nodeIds).toEqual(["inside", "outside"]);
    expect(routes[0].seedId).toBe("inside");
    expect(searchReadingNodes(graph, "", { scopeId: "missing" })).toEqual([]);
  });
  test("大文件的真实调用种子不因搜索前100项限制而被漏掉", () => {
    const graph = { nodes: [node("file", { kind: "file" }),
      ...Array.from({ length: 110 }, (_, i) => node("a" + i)), node("z_caller"), node("z_target")],
      edges: [edge("z_caller", "z_target")] };
    const routes = recommendReadingRoutes(graph, "file");
    expect(routes.some(route => route.nodeIds.includes("z_caller") && route.nodeIds.includes("z_target"))).toBe(true);
  });
  test("真正作为 calls 端点的结构体构造和外部包可被找到，普通类型不混入候选", () => {
    const graph = { nodes: [node("make"), node("ctor", { kind: "struct" }), node("type", { kind: "struct" })],
      edges: [edge("make", "ctor")] };
    expect(ids(searchReadingNodes(graph, ""))).toEqual(["ctor", "make"]);
  });
});

describe("代码阅读向导：路线方向、证据与搜索边界", () => {
  test("自定义路线只按调用方向，包含、引用和依赖不能拼成调用链", () => {
    const graph = fixture();
    expect(findReadingRoute(graph, "entry", "save")?.nodeIds).toEqual(["entry", "handler", "service", "save"]);
    expect(findReadingRoute(graph, "save", "entry")).toBeNull();
    graph.edges = [edge("entry", "handler", { kind: "contains" }), edge("handler", "service", { kind: "references" }),
      edge("service", "save", { kind: "resolves-dependency" })];
    expect(findReadingRoute(graph, "entry", "save")).toBeNull();
  });
  test("选择相同起终点可单点阅读；不存在的节点不可恢复为假路线", () => {
    const graph = fixture();
    expect(findReadingRoute(graph, "handler", "handler")).toMatchObject({ nodeIds: ["handler"], edgeIds: [], title: "单点阅读" });
    expect(findReadingRoute(graph, "missing", "missing")).toBeNull();
    graph.edges.push(edge("entry", "missing"), edge("missing", "save"));
    graph.edges = graph.edges.filter(value => value.from !== "handler");
    expect(findReadingRoute(graph, "entry", "save")).toBeNull();
  });
  test("候选边默认保留且明确警示，关闭候选后不能穿越未知关系", () => {
    const graph = fixture();
    const route = findReadingRoute(graph, "service", "external");
    expect(route.confidence).toBe("candidate");
    expect(route.warnings.some(value => value.includes("静态调用候选"))).toBe(true);
    expect(route.warnings.some(value => value.includes("包边界"))).toBe(true);
    expect(findReadingRoute(graph, "service", "external", { candidates: false })).toBeNull();
    graph.edges.at(-1).confidence = "future-confidence";
    expect(findReadingRoute(graph, "service", "external", { candidates: false })).toBeNull();
  });
  test("同一对端点优先保留可确认关系，边顺序变化不改变路径", () => {
    const graph = fixture();
    graph.edges.unshift(edge("entry", "handler", { id: "candidate", confidence: "candidate" }));
    expect(findReadingRoute(graph, "entry", "save").edgeIds[0]).toBe("entry-handler");
    const first = findReadingRoute(graph, "entry", "save");
    graph.edges.reverse(); graph.nodes.reverse();
    expect(findReadingRoute(graph, "entry", "save")).toEqual(first);
  });
  test("递归与回环有界，交付路径不重复经过同一节点", () => {
    const graph = fixture();
    graph.edges.push(edge("service", "service"), edge("service", "entry"));
    const route = findReadingRoute(graph, "entry", "save");
    expect(route.nodeIds).toEqual(["entry", "handler", "service", "save"]);
    expect(new Set(route.nodeIds).size).toBe(route.nodeIds.length);
    expect(recommendReadingRoutes(graph, "handler").length).toBeGreaterThan(0);
  });
  test("深度按边数限制，16个源码锚点可用maxDepth15控制", () => {
    const graph = { nodes: Array.from({ length: 80 }, (_, i) => node("n" + i)),
      edges: Array.from({ length: 79 }, (_, i) => edge("n" + i, "n" + (i + 1))) };
    expect(findReadingRoute(graph, "n0", "n15", { maxDepth: 15 }).nodeIds.length).toBe(16);
    expect(findReadingRoute(graph, "n0", "n16", { maxDepth: 15 })).toBeNull();
    const routes = recommendReadingRoutes(graph, "n0", { maxDepth: 15 });
    expect(routes.every(route => route.nodeIds.length <= 16)).toBe(true);
    expect(routes[0].truncated).toBe(true);
  });
  test("节点访问预算生效，截断图不会暗示路径已完整穷举", () => {
    const graph = fixture();
    expect(findReadingRoute(graph, "entry", "save", { maxVisits: 2 })).toBeNull();
    graph.coverage.truncated = true;
    expect(findReadingRoute(graph, "entry", "save").warnings.some(value => value.includes("未完整覆盖"))).toBe(true);
    expect(findReadingRoute(graph, "entry", "save").truncated).toBe(true);
    graph.coverage = { filesDiscovered: 8, filesAnalyzed: 2, truncated: false };
    expect(findReadingRoute(graph, "entry", "save").truncated).toBe(true);
    const limited = recommendReadingRoutes(graph, "handler", { maxDepth: 0 });
    expect(limited[0].nodeIds).toEqual(["handler"]);
    expect(limited[0].description).toContain("搜索范围");
    expect(limited[0].truncated).toBe(true);
  });
});

describe("代码阅读向导：推荐与步骤说明", () => {
  test("四类目标来自真实calls路线，入口依据已标记符号，数据线索明确为启发式", () => {
    const graph = fixture();
    const routes = recommendReadingRoutes(graph, "handler");
    expect(new Set(routes.map(route => route.kind))).toEqual(new Set(["upstream", "downstream", "data", "external"]));
    expect(routes.find(route => route.kind === "upstream").nodeIds).toEqual(["entry", "handler"]);
    expect(routes.find(route => route.kind === "data")).toMatchObject({ heuristic: true, nodeIds: ["handler", "service", "save"] });
    expect(routes.find(route => route.kind === "external").title).toBe("读到外部包边界");
    for (const route of routes) {
      expect(route.edgeIds.length).toBe(route.nodeIds.length - 1);
      for (let i = 0; i < route.edgeIds.length; i++) expect(graph.edges.find(value => value.id === route.edgeIds[i]))
        .toMatchObject({ from: route.nodeIds[i], to: route.nodeIds[i + 1], kind: "calls" });
    }
  });
  test("未标记入口时不冒称运行入口，普通save函数不自动等同数据访问", () => {
    const graph = fixture();
    graph.nodes[0].entryPoint = false;
    graph.nodes[3].qualifiedName = "fixture::save";
    graph.nodes[3].source.path = "src/lib.rs";
    const routes = recommendReadingRoutes(graph, "handler");
    expect(routes.find(route => route.kind === "upstream").title).toBe("追溯上游调用");
    expect(routes.some(route => route.kind === "data")).toBe(false);
  });
  test("没有call证据的孤立符号仍能先读源码，单纯依赖关系不产生外部路线", () => {
    const graph = fixture();
    graph.edges = [edge("handler", "external", { kind: "resolves-dependency" })];
    expect(recommendReadingRoutes(graph, "handler")).toHaveLength(1);
    expect(recommendReadingRoutes(graph, "handler")[0].nodeIds).toEqual(["handler"]);
    expect(recommendReadingRoutes(graph, "handler")[0].title).toBe("先读当前符号");
    expect(recommendReadingRoutes(graph, "missing")).toEqual([]);
    expect(recommendReadingRoutes(null, "missing")).toEqual([]);
  });
  test("推荐稳定且遵守数量上限，不修改分析图", () => {
    const graph = fixture(), before = structuredClone(graph);
    const first = recommendReadingRoutes(graph, "handler", { limit: 3 });
    expect(first).toHaveLength(3);
    expect(graph).toEqual(before);
    graph.nodes.reverse(); graph.edges.reverse();
    expect(recommendReadingRoutes(graph, "handler", { limit: 3 })).toEqual(first);
  });
  test("步骤返回真实源码签名、注释与邻边，不把AI摘要填成源码解释", () => {
    const graph = fixture();
    graph.nodes[2].documentation = "保存前的业务校验。";
    graph.nodes[2].summary = "不能冒充源码注释的AI结论";
    const route = findReadingRoute(graph, "handler", "save");
    const step = describeReadingStep(graph, route, 1);
    expect(step).toMatchObject({ index: 1, total: 3, title: "fixture::service",
      documentation: "保存前的业务校验。", signature: "fn service()", location: "src/lib.rs:3",
      previousNode: { id: "handler" }, nextNode: { id: "save" },
      incomingEdge: { from: "handler", to: "service" }, outgoingEdge: { from: "service", to: "save" } });
    expect(step.questions.length).toBe(3);
    expect(step.warnings).toEqual([]);
  });
  test("历史断链和外部包边界都提示，非法步骤不会自动跳到其它节点", () => {
    const graph = fixture(), route = findReadingRoute(graph, "handler", "external");
    graph.edges = graph.edges.filter(value => value.from !== "handler");
    const first = describeReadingStep(graph, route, 0);
    expect(first.outgoingEdge).toBeNull();
    expect(first.warnings.some(value => value.includes("当前快照"))).toBe(true);
    const last = describeReadingStep(graph, route, 2);
    expect(last.warnings.some(value => value.includes("外部包边界"))).toBe(true);
    expect(describeReadingStep(graph, route, -1)).toBeNull();
    expect(describeReadingStep(graph, route, 3)).toBeNull();
    expect(describeReadingStep(graph, ["missing"], 0)).toBeNull();
  });
});
