import { describe, expect, test } from "bun:test";
import {
  NODE_LABELS, EDGE_LABELS, indexGraph, kindMatches, edgeVisibleByDefault, visibleGraph
} from "../web/atlas-core.js";
import {
  createReadingIndex, searchReadingNodes, findReadingRoute, recommendReadingRoutes,
  describeReadingStep, readingEdgeLabel
} from "../web/atlas-reading.js";

const identity = { id: "web", name: "web", version: "1.0.0", manifestPath: "package.json", workspace: true };
const node = (id, kind, parentId, path) => ({
  id, kind, name: id, qualifiedName: "web::" + id, parentId, packageId: identity.id,
  external: false, entryPoint: id === "App", conditions: [],
  source: path ? { projectId: "react-project", snapshotId: "current", path, symbol: id, kind,
    package: identity, range: { start: { line: 0, column: 0 }, end: { line: 3, column: 0 } } } : null
});
const edge = (id, from, to, kind, confidence = "confirmed") => ({
  id, from, to, kind, confidence, evidence: kind === "renders" ? "JSX component usage: <Button />" : kind + " syntax",
  conditions: []
});
function fixture() {
  const nodes = [
    node("root", "project"), node("pkg", "package", "root"),
    node("app-file", "file", "pkg", "src/App.tsx"), node("App", "component", "app-file", "src/App.tsx"),
    node("button-file", "file", "pkg", "src/Button.tsx"), node("Button", "component", "button-file", "src/Button.tsx"),
    node("useButton", "function", "button-file", "src/Button.tsx"),
    node("Props", "interface", "button-file", "src/Button.tsx"), node("Controller", "class", "button-file", "src/Button.tsx")
  ];
  return {
    project: { id: "react-project", root: "/fixture", name: "web", language: "typescript" },
    snapshot: { id: "current" }, packages: [identity], nodes,
    edges: [
      ...nodes.filter(value => value.parentId).map(value => edge("contains-" + value.id, value.parentId, value.id, "contains")),
      edge("render", "App", "Button", "renders", "candidate"),
      edge("hook", "Button", "useButton", "calls")
    ], coverage: { truncated: false, filesDiscovered: 2, filesAnalyzed: 2 }
  };
}

describe("JavaScript / TypeScript 节点与 React 关系显示", () => {
  test("组件、类和接口能进入对应筛选，继承和模块关系有明确标签", () => {
    expect(kindMatches({ kind: "component" }, "function")).toBe(true);
    expect(kindMatches({ kind: "component" }, "component")).toBe(true);
    expect(kindMatches({ kind: "class" }, "type")).toBe(true);
    expect(kindMatches({ kind: "interface" }, "type")).toBe(true);
    expect(kindMatches({ kind: "interface" }, "function")).toBe(false);
    expect(NODE_LABELS.component).toBe("组件");
    expect(NODE_LABELS.class).toBe("类");
    expect(NODE_LABELS.interface).toBe("接口");
    expect(EDGE_LABELS).toMatchObject({ imports: "导入", exports: "导出", extends: "继承", renders: "组件渲染" });
  });

  test("跨文件组件渲染连线在大图中默认保留", () => {
    const graph = fixture(), index = indexGraph(graph);
    expect(edgeVisibleByDefault(graph.edges.find(value => value.id === "render"), index, { nodeCount: 50 })).toBe(true);
  });

  test("范围外渲染使用者遵守开关、方向和候选关系过滤", () => {
    const graph = fixture();
    const view = { expanded: ["button-file"], hidden: [], pinned: [], path: [], query: "",
      selectedNode: "button-file", focusedNode: "button-file" };
    const shown = visibleGraph(graph, view, { scopeMode: "file-relations" });
    expect(shown.fileScope).toMatchObject({ externalUserCount: 1, upstreamIds: ["app-file"] });
    expect(shown.edges.some(value => value.kind === "renders")).toBe(true);
    const hidden = visibleGraph(graph, view, { scopeMode: "file-relations", showExternalUsers: false });
    expect(hidden.fileScope).toMatchObject({ externalUserCount: 1, upstreamIds: [] });
    expect(hidden.edges.some(value => value.kind === "renders")).toBe(false);
    const confirmed = visibleGraph(graph, view, { scopeMode: "file-relations", candidates: false });
    expect(confirmed.fileScope.externalUserCount).toBe(0);
    const downstream = visibleGraph(graph, view, { scopeMode: "file-relations", direction: "downstream" });
    expect(downstream.fileScope.upstreamIds).toEqual([]);
  });
});

describe("React 静态阅读路线", () => {
  test("JSX 使用与 Hook 调用可连续阅读，保留各自关系身份", () => {
    const graph = fixture(), index = createReadingIndex(graph);
    const route = findReadingRoute(graph, "App", "useButton", { index });
    expect(route.nodeIds).toEqual(["App", "Button", "useButton"]);
    expect(route.edgeIds).toEqual(["render", "hook"]);
    expect(route.confidence).toBe("candidate");
    expect(route.warnings.some(value => value.includes("运行时的渲染顺序"))).toBe(true);
    expect(readingEdgeLabel(graph.edges.find(value => value.id === "render"))).toBe("组件渲染");
    const step = describeReadingStep(graph, route, 1, { index });
    expect(step.incomingEdge.kind).toBe("renders");
    expect(step.outgoingEdge.kind).toBe("calls");
    expect(step.questions.some(value => value.includes("props"))).toBe(true);
    expect(findReadingRoute(graph, "useButton", "App")).toBeNull();
    expect(findReadingRoute(graph, "App", "useButton", { candidates: false })).toBeNull();
  });

  test("文件入口与搜索可以找到组件，未连接的接口和普通类不会冒充调用主体", () => {
    const graph = fixture();
    expect(searchReadingNodes(graph, "Button").map(value => value.id)).toContain("Button");
    expect(searchReadingNodes(graph, "Props")).toEqual([]);
    expect(searchReadingNodes(graph, "Controller")).toEqual([]);
    const routes = recommendReadingRoutes(graph, "app-file");
    expect(routes.some(value => value.nodeIds.join(",") === "App,Button,useButton")).toBe(true);
    graph.edges = graph.edges.filter(value => value.kind === "contains");
    expect(searchReadingNodes(graph, "Button").map(value => value.id)).toContain("Button");
    expect(recommendReadingRoutes(graph, "Button")[0].nodeIds).toEqual(["Button"]);
  });

  test("模块导入、导出、继承和包含不能拼成执行或渲染路线", () => {
    const graph = fixture();
    for (const kind of ["imports", "exports", "extends", "contains", "references", "implements"]) {
      graph.edges = [edge("structure", "App", "Button", kind)];
      expect(findReadingRoute(graph, "App", "Button")).toBeNull();
    }
  });

  test("同一对节点兼有调用和渲染时，步骤遵守已选关系证据", () => {
    const graph = fixture();
    graph.edges.push(edge("direct-call", "App", "Button", "calls"));
    const route = { nodeIds: ["App", "Button"], edgeIds: ["render"] };
    expect(describeReadingStep(graph, route, 1).incomingEdge.kind).toBe("renders");
    expect(describeReadingStep(graph, route, 1, { candidates: false }).incomingEdge.kind).toBe("calls");
  });
});

describe("Vue 模板与样式节点", () => {
  test("元素、选择器与样式变量有独立标签和筛选，不冒充函数类型", () => {
    expect(NODE_LABELS.element).toBe("元素");
    expect(NODE_LABELS.selector).toBe("选择器");
    expect(NODE_LABELS["style-variable"]).toBe("样式变量");
    expect(kindMatches({ kind: "element" }, "element")).toBe(true);
    expect(kindMatches({ kind: "selector" }, "style")).toBe(true);
    expect(kindMatches({ kind: "style-variable" }, "style")).toBe(true);
    expect(kindMatches({ kind: "selector" }, "function")).toBe(false);
    expect(kindMatches({ kind: "style-variable" }, "type")).toBe(false);
  });

  test("Vue 模板组件路线可读，样式依赖不会接入调用路线", () => {
    const graph = fixture();
    for (const value of graph.nodes) if (value.source) value.source.path = value.source.path.replace(".tsx", ".vue");
    graph.edges.find(value => value.id === "render").evidence = "Vue template component usage: <Button />";
    graph.nodes.push(node("style-file", "file", "pkg", "src/style.scss"),
      node("selector", "selector", "style-file", "src/style.scss"));
    graph.edges.push(edge("style-import", "App", "style-file", "imports"),
      edge("style-selector", "style-file", "selector", "contains"));
    const route = findReadingRoute(graph, "App", "Button");
    expect(route.nodeIds).toEqual(["App", "Button"]);
    expect(describeReadingStep(graph, route, 1).incomingEdge.evidence).toContain("Vue template");
    expect(findReadingRoute(graph, "App", "selector")).toBeNull();
    expect(searchReadingNodes(graph, "selector")).toEqual([]);
  });
});
