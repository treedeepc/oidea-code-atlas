import { describe, test, expect } from "bun:test";
import { analysisScopeRoot, ancestors, indexGraph, layoutGraph, navigationSections, visibleGraph } from "../web/atlas-core.js";
import { makeHierarchyFixture } from "./ui-hierarchy-smoke.mjs";

const ids = result => result.nodes.map(node => node.id);
const render = (fixture, extra = {}, options = {}) => visibleGraph(fixture.graph,
  { ...fixture.workspace.view, ...extra }, { direction: "downstream", ...options });
const opened = (...ids) => ["h-agent", ...ids];

describe("目录与源码语义层级独立呈现", () => {
  test("真实清单父链用于目录视图，原始模块/target身份和图数据不被重写", () => {
    const fixture = makeHierarchyFixture(), before = JSON.stringify(fixture.graph);
    expect(indexGraph(fixture.graph).parents.get("h-crypto")).toBe("h-approval");
    expect(indexGraph(fixture.graph, { semantic: true }).parents.get("h-crypto")).toBe("h-target");
    expect(fixture.graph.nodes.find(node => node.id === "h-crypto").parentId).toBe("h-target");
    expect(JSON.stringify(fixture.graph)).toBe(before);
  });

  test("目录下游只显示直属层，240个先到达的源码文件不能挤掉中间目录", () => {
    const fixture = makeHierarchyFixture(), result = render(fixture);
    expect(new Set(ids(result))).toEqual(new Set(["h-agent", "h-agent-file", "h-approval", "h-attachments"]));
    expect(result.truncated).toBe(false);
    expect(result.hierarchy).toBe("catalog");
    expect(result.expandableChildren.get("h-approval")).toEqual(expect.arrayContaining(["h-crypto", "h-execution", "h-bulk"]));
    expect(result.edges.filter(edge => edge.kind === "contains").map(edge => [edge.from, edge.to]))
      .toEqual(expect.arrayContaining([["h-agent", "h-approval"], ["h-agent", "h-attachments"], ["h-agent", "h-agent-file"]]));
    const shuffled = { ...fixture, graph: { ...fixture.graph, nodes: fixture.graph.nodes.toReversed() } };
    expect(new Set(ids(render(shuffled)))).toEqual(new Set(ids(result)));
  });

  test("目录、子目录、文件和符号逐层展开，折叠祖先隐藏已经展开的后代", () => {
    const fixture = makeHierarchyFixture();
    const approval = render(fixture, { expanded: opened("h-approval") });
    expect(ids(approval)).toEqual(expect.arrayContaining(["h-approval", "h-execution", "h-bulk", "h-crypto"]));
    expect(ids(approval)).not.toContain("h-policy");
    expect(ids(approval).some(id => id.startsWith("h-bulk-file-"))).toBe(false);
    const execution = render(fixture, { expanded: opened("h-approval", "h-execution") });
    expect(ids(execution)).toContain("h-policy");
    expect(ids(execution)).not.toContain("h-allow");
    expect(ids(render(fixture, { expanded: opened("h-approval", "h-execution", "h-policy") }))).toContain("h-allow");
    const collapsed = render(fixture, { expanded: opened("h-execution", "h-policy") });
    expect(new Set(ids(collapsed))).toEqual(new Set(ids(render(fixture))));
  });

  test("折叠调用投影到最近可见容器，展开后回到真实端点，保留方向和来源", () => {
    const fixture = makeHierarchyFixture();
    fixture.graph.edges.push({ id: "h-call-attachment-2", from: "h-run", to: "h-attachment-file",
      kind: "calls", confidence: "confirmed", evidence: "第二条真实调用证据" });
    const folded = render(fixture);
    const aggregate = folded.edges.find(edge => edge.id === "h-call-attachment");
    expect(aggregate).toMatchObject({ from: "h-agent-file", to: "h-attachments", projected: true,
      originalFrom: "h-run", originalTo: "h-attach" });
    expect(aggregate.sourceEdges.map(edge => edge.id)).toEqual(["h-call-attachment", "h-call-attachment-2"]);
    const child = render(fixture, { expanded: opened("h-approval") });
    expect(child.edges.find(edge => edge.id === "h-call-policy")).toMatchObject({
      from: "h-crypto", to: "h-execution", projected: true, originalFrom: "h-encrypt", originalTo: "h-allow"
    });
    const expanded = render(fixture, { expanded: opened("h-agent-file", "h-attachments", "h-attachment-file") });
    expect(expanded.edges.find(edge => edge.id === "h-call-attachment")).toMatchObject({
      from: "h-run", to: "h-attach", projected: false
    });
  });

  test("画布截断保留当前端点和完整可见祖先链，不能跳过目录直接留下代码", () => {
    const fixture = makeHierarchyFixture();
    const view = { expanded: opened("h-approval", "h-execution", "h-policy", "h-bulk"), selectedNode: "h-allow" };
    const result = render(fixture, view, { limit: 12 }), displayed = new Set(ids(result)), index = indexGraph(fixture.graph);
    expect(result.nodes).toHaveLength(12);
    expect(result.truncated).toBe(true);
    expect(ids(result)).toEqual(expect.arrayContaining(["h-agent", "h-approval", "h-execution", "h-policy", "h-allow", "h-bulk"]));
    for (const node of result.nodes) {
      const chain = ancestors(node.id, index), boundary = chain.indexOf("h-agent");
      for (const parent of boundary < 0 ? [] : chain.slice(0, boundary + 1)) expect(displayed.has(parent)).toBe(true);
    }
    expect(result.allNodes.length).toBeGreaterThan(result.nodes.length);
  });

  test("保留节点和阅读路径带回其祖先，显式隐藏祖先仍隐藏全部后代", () => {
    const fixture = makeHierarchyFixture();
    for (const keep of [{ pinned: ["h-allow"] }, { path: ["h-allow"] }]) {
      const result = render(fixture, { expanded: opened(), ...keep });
      expect(ids(result)).toEqual(expect.arrayContaining(["h-agent", "h-approval", "h-execution", "h-policy", "h-allow"]));
      const hidden = render(fixture, { expanded: opened(), ...keep, hidden: ["h-execution"] });
      for (const id of ["h-execution", "h-policy", "h-allow"]) expect(ids(hidden)).not.toContain(id);
    }
  });

  test("目录查询与导航保留真实父层，布局的目录、子目录、文件依次向下", () => {
    const fixture = makeHierarchyFixture(), result = render(fixture, { query: "h-allow" });
    expect(ids(result)).toEqual(expect.arrayContaining(["h-agent", "h-approval", "h-execution", "h-policy", "h-allow"]));
    const rows = navigationSections(fixture.graph, result.nodes)[0].rows;
    expect(rows.map(row => [row.node.id, row.depth])).toEqual([
      ["h-agent", 0], ["h-approval", 1], ["h-execution", 2], ["h-policy", 3], ["h-allow", 4]
    ]);
    const layout = layoutGraph(result.nodes, fixture.graph, {}, { hierarchy: result.hierarchy });
    for (const [parent, child] of [["h-agent", "h-approval"], ["h-approval", "h-execution"], ["h-execution", "h-policy"]])
      expect(layout.positions.get(parent).y).toBeLessThan(layout.positions.get(child).y);
  });

  test("目录范围分析使用真实目录根，不再以每个已解析文件作为独立根", () => {
    const fixture = makeHierarchyFixture(), scope = { kind: "directory", path: "backend/src/modules/agent", label: "agent" };
    expect(analysisScopeRoot(fixture.graph, scope)?.id).toBe("h-agent");
    const result = render(fixture, { expanded: opened() }, { scopeMode: "path-relations", analysisScope: scope });
    expect(result.fileScope.centerId).toBe("h-agent");
    expect(result.fileScope.hierarchy).toBe("catalog");
    expect(new Set(result.fileScope.centerIds)).toEqual(new Set(["h-agent", "h-agent-file", "h-approval", "h-attachments"]));
    expect(result.fileScope.expandableChildren.get("h-approval")).toEqual(expect.arrayContaining(["h-crypto", "h-execution", "h-bulk"]));
    expect(ids(result)).not.toContain("h-policy");
    expect(ids(render(fixture, { expanded: [] }, { scopeMode: "path-relations", analysisScope: scope }))).toEqual(["h-agent"]);
    for (const path of ["../agent", "/other", "backend/src/modules/agent-extra"])
      expect(analysisScopeRoot(fixture.graph, { ...scope, path })).toBeNull();
  });

  test("真实包与target分组独立显示和展开，目录视图仍保留分组入口", () => {
    const fixture = makeHierarchyFixture(), scope = { kind: "package", path: "", label: "backend-package" };
    expect(analysisScopeRoot(fixture.graph, scope)?.id).toBe("pkg");
    const result = render(fixture, { focusedNode: "pkg", selectedNode: "pkg", expanded: ["pkg"] },
      { direction: null, scopeMode: "path-relations", analysisScope: scope });
    expect(result.hierarchy).toBe("semantic");
    expect(result.fileScope.centerIds).toEqual(["pkg", "h-target"]);
    expect(result.fileScope.expandableChildren.get("h-target")).toContain("h-policy");
    const global = render(fixture, { focusedNode: null, expanded: ["root", "pkg"] }, { direction: null });
    expect(global.hierarchy).toBe("catalog");
    expect(global.expandableChildren.get("h-target")).toContain("h-policy");
    const target = render(fixture, { focusedNode: "h-target", selectedNode: "h-target", expanded: ["h-target"] }, { direction: null, limit: 10 });
    expect(target.hierarchy).toBe("semantic");
    expect(target.nodes[0].id).toBe("h-target");
    expect(target.nodes.some(node => node.kind === "file")).toBe(true);
    expect(ids(target)).not.toContain("h-approval");
  });

  test("包范围按真实包身份区分嵌套工作区，目录范围仍按物理路径浏览", () => {
    const fixture = makeHierarchyFixture(), source = fixture.graph.nodes.find(node => node.id === "h-policy");
    const nested = { ...fixture.graph.packages[0], id: "nested-package", name: "nested", manifestPath: "backend/nested/Cargo.toml" };
    fixture.graph.packages.push(nested);
    fixture.graph.nodes.push(
      { id: "nested-pkg", kind: "package", name: "nested", parentId: "root", packageId: nested.id, external: false },
      { ...source, id: "nested-file", name: "lib.rs", parentId: "nested-pkg", packageId: nested.id,
        source: { ...source.source, path: "backend/nested/src/lib.rs", package: nested } });
    fixture.graph.edges.push({ id: "nested-contains", from: "nested-pkg", to: "nested-file", kind: "contains", confidence: "confirmed" });
    const options = { scopeMode: "path-relations", direction: null, analysisScope: { kind: "package", path: "" } };
    const result = render(fixture, { focusedNode: "pkg", expanded: ["pkg", "h-target", "nested-pkg"] }, options);
    expect(result.fileScope.scopeIds).not.toContain("nested-file");
    expect(result.fileScope.centerIds).not.toContain("nested-pkg");
    fixture.graph.edges.push({ id: "nested-uses-parent", from: "nested-file", to: "h-policy", kind: "references", confidence: "confirmed" });
    const related = render(fixture, { focusedNode: "pkg", expanded: ["pkg"] }, options);
    expect(related.fileScope.upstreamIds).toContain("nested-file");
    expect(related.fileScope.centerIds).not.toContain("nested-file");
    expect(related.edges.find(edge => edge.id === "nested-uses-parent")).toMatchObject({
      from: "nested-file", to: "h-target", projected: true, originalFrom: "nested-file", originalTo: "h-policy"
    });
  });


  test("单文件语义阅读保留module到跨文件实现的展开，物理目录父链不抢走模块子节点", () => {
    const fixture = makeHierarchyFixture(), file = fixture.graph.nodes.find(node => node.id === "h-agent-file");
    fixture.graph.nodes.push({ ...file, id: "h-module", name: "approval", kind: "module", parentId: file.id,
      source: { ...file.source, kind: "module", symbol: "approval" } });
    fixture.graph.nodes.find(node => node.id === "h-crypto").parentId = "h-module";
    fixture.graph.edges.find(edge => edge.id === "semantic-h-crypto").from = "h-module";
    fixture.graph.edges.push({ id: "semantic-h-module", from: file.id, to: "h-module", kind: "contains", confidence: "confirmed" });
    const options = { scopeMode: "file-relations", direction: null };
    const collapsed = render(fixture, { focusedNode: file.id, selectedNode: file.id, expanded: [file.id] }, options);
    expect(collapsed.hierarchy).toBe("semantic");
    expect(ids(collapsed)).toContain("h-module");
    expect(ids(collapsed)).not.toContain("h-crypto");
    expect(collapsed.fileScope.expandableChildren.get("h-module")).toEqual(["h-crypto"]);
    const expanded = render(fixture, { focusedNode: file.id, selectedNode: file.id, expanded: [file.id, "h-module"] }, options);
    expect(ids(expanded)).toContain("h-crypto");
    expect(ids(expanded)).not.toContain("h-encrypt");
    expect(indexGraph(fixture.graph).parents.get("h-crypto")).toBe("h-approval");
    const rows = navigationSections(fixture.graph, expanded.nodes, { semantic: true })[0].rows;
    expect(rows.find(row => row.node.id === "h-crypto").depth).toBe(2);
  });
});
