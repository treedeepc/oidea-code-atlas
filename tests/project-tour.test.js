import { expect, test } from "bun:test";
import { indexGraph } from "../web/atlas-core.js";
import { projectTour, responsibility } from "../web/atlas-tour.js";
import { businessRoutes } from "../web/atlas-reading.js";
import { makeReadingGuideFixture } from "./ui-reading-guide-smoke.mjs";

test("导读区分目录推测、真实入口和外部依赖", () => {
  const { graph } = makeReadingGuideFixture();
  const tour = projectTour(graph, indexGraph(graph));
  expect(tour.entries[0].node.name).toBe("handle_order");
  expect(tour.topics).toContain("订单");
  expect(tour.modules.every(item => !item.node.external)).toBe(true);
  const catalog = { nodes: [{ id: "file", name: "main.rs", kind: "file", pendingSource: { path: "main.rs" } }], edges: [] };
  expect(projectTour(catalog, indexGraph(catalog)).entries[0].reason).toContain("推测");
  expect(businessRoutes(catalog, "file")).toEqual([]);
});

test("职责优先使用注释，名称提示和签名标明来源", () => {
  expect(responsibility({ name: "saveUser", documentation: "检查权限" })).toBe("注释 · 检查权限");
  expect(responsibility({ name: "userRepository" })).toBe("推测 · 数据访问");
  expect(responsibility({ name: "abc", signature: "fn abc()" })).toBe("签名 · fn abc()");
  expect(responsibility({ name: "catalog" })).toBe("暂无职责说明");
});

test("从服务回溯到入口，兄弟分支不拼接，不走包含关系", () => {
  const { graph } = makeReadingGuideFixture();
  const routes = businessRoutes(graph, "guide-service");
  expect(routes[0].nodeIds).toEqual(["guide-entry", "guide-service", "guide-store", "guide-db"]);
  expect(routes.some(route => route.nodeIds.at(-1) === "guide-audit")).toBe(true);
  for (const route of routes) {
    expect(route.nodeIds.includes("guide-audit") && route.nodeIds.includes("guide-store")).toBe(false);
    expect(route.edgeIds.every(id => id.startsWith("guide-call-"))).toBe(true);
  }
});

test("候选过滤与循环保护适用于业务路线", () => {
  const { graph } = makeReadingGuideFixture();
  graph.edges.find(edge => edge.id === "guide-call-db").confidence = "candidate";
  graph.edges.push({ id: "cycle", kind: "calls", from: "guide-audit", to: "guide-entry", confidence: "confirmed" });
  const routes = businessRoutes(graph, "guide-entry");
  expect(routes.find(route => route.nodeIds.includes("guide-db")).confidence).toBe("candidate");
  expect(routes.every(route => new Set(route.nodeIds).size === route.nodeIds.length)).toBe(true);
  expect(businessRoutes(graph, "guide-file", { candidates: false }).every(route => !route.nodeIds.includes("guide-db"))).toBe(true);
});
