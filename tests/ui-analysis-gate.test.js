import { describe, expect, test } from "bun:test";
import { RequestGate, boundPayload } from "../web/atlas-core.js";
import { makeFixture } from "./ui-fixture.js";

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
