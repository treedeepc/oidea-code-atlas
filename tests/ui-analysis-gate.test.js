import { describe, expect, test } from "bun:test";
import { RequestGate, boundPayload } from "../web/atlas-core.js";
import { archivedDirectory } from "../web/atlas-analysis-state.js";
import { analysisBudgetNotice } from "../web/atlas-budgets.js";
import { makeFixture } from "./ui-fixture.js";

test("目录递归归档在单批关系受限时仍显示覆盖，拒绝未完成、同名前缀及旧任务", () => {
  const state = makeFixture();
  const task = state.analysisTask = { id: "dir", status: "completed", mode: "scope",
    scope: { kind: "directory", path: "backend/src" }, result: { completed: 4, retainedFiles: 4, total: 4, unread: 0 } };
  const archive = state.analysisArchive = { taskId: "dir", projectId: state.projectId, projectRoot: state.projectRoot,
    workingSnapshotId: state.graph.snapshotId, snapshotId: "stored", runId: "run", generation: 1,
    completed: 4, total: 4, retainedFiles: 4, limits: { maxEdgeBytes: 100000000 }, errorCount: 1 };
  state.analysisMode = "scope";
  state.graph.coverage.limitations = ["graph-byte-limit: maxEdgeBytes=4194304; observed>=5349271; budget exceeded (bytes)"];
  expect(analysisBudgetNotice(state).workingWindow).toBe(true);
  const match = archivedDirectory(task, archive);
  for (const path of ["backend/src", "backend/src/tests", "backend/src/modules/mod.rs"])
    expect(match({ pendingSource: { path } })).toBe(true);
  expect(match({ pendingSource: { path: "backend/src2" } })).toBe(false);
  expect(archivedDirectory(task, { ...archive, taskId: "other" })).toBeNull();
  expect(archivedDirectory(task, { ...archive, discoveryLimited: true })).toBeNull();
  expect(archivedDirectory({ ...task, status: "cancelled" }, archive)).toBeNull();
  task.scope.kind = "layer";
  expect(archivedDirectory(task, archive)).toBeNull();
});

describe("按需与全量请求门禁", () => {
  test("手动全量和按需范围参与同一快照请求顺序", () => {
    const state = makeFixture(), gate = new RequestGate();
    const old = gate.begin("analyze-project", state);
    const scope = gate.begin("analyze-scope", state, { nodeId: "build" });
    expect(gate.accepts({ requestId: old, type: "state", responseType: "analyze-project", data: state }, state)).toBe(false);
    expect(gate.accepts({ requestId: scope, type: "state", responseType: "analyze-scope", data: state }, state)).toBe(true);
    const next = gate.begin("refresh", state);
    expect(gate.accepts({ requestId: scope, type: "state", responseType: "analyze-scope", data: state }, state)).toBe(false);
    expect(gate.accepts({ requestId: next, type: "state", data: state }, state)).toBe(true);
  });
  test("解析当前与断点续扫都参与快照门禁，旧项目回执不能覆盖新结果", () => {
    const state = makeFixture(), gate = new RequestGate();
    const catalog = gate.begin("ready", state);
    const layer = gate.begin("analyze-current", state, { nodeId: "lib" });
    expect(gate.latestSnapshotRequest).toBe(layer);
    expect(gate.accepts({requestId:catalog,type:"state",responseType:"ready",data:state},state)).toBe(false);
    expect(gate.accepts({requestId:layer,type:"state",responseType:"analyze-current",data:state},state)).toBe(true);
    const resume = gate.begin("analysis-resume", state);
    expect(gate.latestSnapshotRequest).toBe(resume);
    expect(gate.accepts({requestId:layer,type:"state",responseType:"analyze-current",data:state},state)).toBe(false);
    const wrong = {...state,projectRoot:"/foreign"};
    expect(gate.accepts({requestId:resume,type:"state",responseType:"analysis-resume",data:wrong},state)).toBe(false);
    expect(gate.accepts({requestId:resume,type:"state",responseType:"analysis-resume",data:state},state)).toBe(true);
  });
  test("按需请求携带原快照，已发布的新图回执仍能完成关联", () => {
    const state = makeFixture(), gate = new RequestGate();
    const payload = boundPayload("analyze-scope", state, { nodeId: "build", expectedSnapshotId: "forged" });
    expect(payload.expectedSnapshotId).toBe(state.graph.snapshotId);
    const id = gate.begin("analyze-scope", state, payload);
    const newer = structuredClone(state); newer.graph.snapshotId = "prepared-scope";
    const data = { ...newer, selectedNodeId: "build" };
    expect(gate.accepts({ requestId: id, type: "state", responseType: "analyze-scope", data }, newer)).toBe(true);
    expect(gate.accepts({ requestId: id, type: "state", responseType: "analyze-scope", data: state }, newer)).toBe(false);
    gate.finish(id);
    expect(gate.accepts({ requestId: id, type: "state", responseType: "analyze-scope", data }, newer)).toBe(false);
  });
  test("总览仅允许当前请求绑定已接纳的入口证据快照", () => {
    const state = makeFixture(), gate = new RequestGate(), id = gate.begin("overview-request", state);
    const newer = structuredClone(state); newer.graph.snapshotId = "prepared-overview";
    const response = { requestId: id, type: "overview-request", ok: true, data: {
      projectId: newer.projectId, snapshotId: newer.graph.snapshotId,
      request: { id: "architecture-task", kind: "project-architecture", projectId: newer.projectId,
        graphSnapshotId: newer.graph.snapshotId, status: "streaming" }
    } };
    expect(gate.accepts(response, newer)).toBe(true);
    const old = structuredClone(response); old.data.request.graphSnapshotId = state.graph.snapshotId;
    expect(gate.accepts(old, newer)).toBe(false);
    const differentRoot = { ...newer, projectRoot: "/another/root" };
    expect(gate.accepts(response, differentRoot)).toBe(false);
    gate.begin("overview-request", newer);
    expect(gate.accepts(response, newer)).toBe(false);
    gate.finish(id);
    expect(gate.accepts(response, newer)).toBe(false);
  });
});
