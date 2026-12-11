import { describe, expect, test } from "bun:test";
import { applyGraphDelta, normalizeGraph } from "../web/atlas-core.js";
import { makeFixture } from "./ui-fixture.js";

function fixture() {
  const state = makeFixture(), graph = normalizeGraph(state.graph);
  const added = { ...structuredClone(graph.nodes.find(node => node.id === "build")),
    id: "new-file", kind: "file", parentId: "lib" };
  added.source.path = "src/new.rs";
  const edge = { id: "new-edge", from: "build", to: "new-file", kind: "calls", confidence: "candidate",
    source: structuredClone(added.source) };
  const delta = { baseSnapshotId: graph.snapshotId, snapshotId: "aggregate-next", schemaVersion: 1,
    project: graph.project, config: graph.config, packages: graph.packages,
    coverage: { ...graph.coverage, filesAnalyzed: 8, truncated: true },
    upsertNodes: [added], upsertEdges: [edge], removeNodeIds: [], removeEdgeIds: [] };
  return { graph, delta, context: { projectId: state.projectId, projectRoot: state.projectRoot } };
}
describe("任务绑定后的累计图增量", () => {
  test("保留前缀并添加新节点/关系，所有源码锚点重绑但哈希、原图与草稿引用不变", () => {
    const { graph, delta, context } = fixture(), before = JSON.stringify(graph);
    const oldAnchor = graph.nodes.find(node => node.id === "build").source;
    const result = applyGraphDelta(graph, delta, context);
    expect(result.error).toBeUndefined();
    expect(result.graph.nodes.length).toBe(graph.nodes.length + 1);
    expect(result.graph.edges.length).toBe(graph.edges.length + 1);
    expect(result.graph.nodes.every(node => !node.source || node.source.snapshotId === delta.snapshotId)).toBe(true);
    expect(result.graph.edges.every(edge => !edge.source || edge.source.snapshotId === delta.snapshotId)).toBe(true);
    expect(result.graph.nodes.find(node => node.id === "build").source.contentHash).toBe(oldAnchor.contentHash);
    expect(result.graph.nodes.find(node => node.id === "build").source).not.toBe(oldAnchor);
    expect(JSON.stringify(graph)).toBe(before);
    expect(oldAnchor.snapshotId).toBe(graph.snapshotId);
  });
  test("基线不匹配时拒绝整个增量，不能拼接两个不同快照", () => {
    const { graph, delta, context } = fixture(); delta.baseSnapshotId = "missing-batch";
    expect(applyGraphDelta(graph, delta, context)).toEqual({ error: "base-snapshot" });
    expect(graph.nodes.some(node => node.id === "new-file")).toBe(false);
  });
  test("不同项目/root或冒充项目来源的节点不能进入累计图", () => {
    for (const mutate of [
      data => { data.project = { ...data.project, id: "foreign" }; },
      data => { data.project = { ...data.project, root: "/other/root" }; },
      data => { data.upsertNodes[0].source.projectId = "foreign"; }
    ]) {
      const { graph, delta, context } = fixture(); mutate(delta);
      expect(applyGraphDelta(graph, delta, context).graph).toBeUndefined();
    }
  });
  test("明确删增替换目录映射；遗漏关系删除则拒绝悬空图", () => {
    const { graph, delta, context } = fixture();
    const removed = graph.nodes.find(node => node.id === "write");
    delta.removeNodeIds = [removed.id];
    const dangling = graph.edges.filter(edge => edge.from === removed.id || edge.to === removed.id).map(edge => edge.id);
    expect(applyGraphDelta(graph, delta, context).error).toBe("invalid");
    delta.removeEdgeIds = dangling;
    const result = applyGraphDelta(graph, delta, context);
    expect(result.graph.nodes.some(node => node.id === removed.id)).toBe(false);
    expect(result.graph.nodes.some(node => node.id === "new-file")).toBe(true);
  });
});
