import { describe, expect, test } from "bun:test";
import { createRuntimeView, matchingRuntimeView, RUNTIME_VIEW_LIMIT } from "../web/atlas-runtime-view.js";
import { restoreView, viewForSave } from "../web/atlas-core.js";

function harness() {
  let state = { projectId: "p", projectRoot: "/project", expectedSnapshotId: "s",
    view: viewForSave(restoreView(null, null), "map"), viewDirty: true,
    ui: { selectedEdgeId: null, inspector: "source", graphSelection: [] } };
  const requests = [], timers = new Map();
  let nextTimer = 0;
  const runtime = createRuntimeView({ clientId: "view-test",
    read: () => structuredClone(state),
    send: payload => { requests.push(payload); return "request-" + requests.length; },
    setTimer: callback => { timers.set(++nextTimer, callback); return nextTimer; },
    clearTimer: id => timers.delete(id) });
  runtime.enable(true);
  return { runtime, requests, timers,
    edit: patch => { state = { ...state, ...patch }; },
    tick: () => { const callbacks = [...timers.values()]; timers.clear(); callbacks.forEach(fn => fn()); },
    ack: (request = requests.at(-1), error) => runtime.settle(request, error) };
}
const microtasks = async () => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve(); };

describe("session-only runtime view handoff", () => {
  test("coalesces render changes and emits no checkpoint/ack feedback loop", async () => {
    const h = harness();
    for (let i = 0; i < 50; i++) { h.edit({ viewDirty: i % 2 === 0 }); h.runtime.schedule(); }
    expect(h.timers.size).toBe(1);
    h.tick();
    expect(h.requests).toHaveLength(1);
    h.ack(); await microtasks();
    expect(h.timers.size).toBe(0);
    h.runtime.schedule(); h.tick(); await microtasks();
    expect(h.requests).toHaveLength(1);
  });
  test("pre-move hook waits for the actual backend acknowledgement", async () => {
    const h = harness(); let completed = false;
    const move = h.runtime.prepareMove().then(() => { completed = true; });
    expect(h.requests).toHaveLength(1);
    await microtasks(); expect(completed).toBe(false);
    h.ack(); await move; expect(completed).toBe(true);
  });
  test("last edit during acknowledgement is checkpointed before moving", async () => {
    const h = harness(); let completed = false;
    const move = h.runtime.prepareMove().then(() => { completed = true; });
    h.edit({ view: { ...h.requests[0].view, selectedNode: "late-selection", panX: 128 } });
    h.ack(); await microtasks();
    expect(h.requests).toHaveLength(2);
    expect(h.requests[1].view.selectedNode).toBe("late-selection");
    expect(completed).toBe(false);
    h.ack(); await move;
    expect(completed).toBe(true);
  });
  test("waiting on a background checkpoint captures the latest view afterward", async () => {
    const h = harness();
    h.runtime.schedule(); h.tick();
    h.edit({ viewDirty: false });
    const move = h.runtime.prepareMove();
    expect(h.requests).toHaveLength(1);
    h.ack(); await microtasks();
    expect(h.requests).toHaveLength(2);
    expect(h.requests[1].viewDirty).toBe(false);
    h.ack(); await move;
  });
  test("failed acknowledgement rejects movement and permits a later retry", async () => {
    const h = harness(), move = h.runtime.prepareMove();
    h.ack(undefined, { message: "stale snapshot" });
    await expect(move).rejects.toThrow("stale snapshot");
    const retry = h.runtime.prepareMove();
    expect(h.requests).toHaveLength(2);
    h.ack(); await retry;
  });
  test("set-window-mode carries the newest state synchronously without saving", () => {
    const h = harness();
    h.edit({ viewDirty: true, ui: { selectedEdgeId: "relation-2", graphSelection: ["node-2"] } });
    const value = h.runtime.modePayload("window");
    expect(value).toMatchObject({ mode: "window", runtimeClientId: "view-test", viewSequence: 1,
      projectId: "p", projectRoot: "/project", expectedSnapshotId: "s", viewDirty: true,
      ui: { selectedEdgeId: "relation-2", graphSelection: ["node-2"] } });
    expect(h.requests).toHaveLength(0);
    expect(value).not.toHaveProperty("expectedRevision");
  });
  test("unchanged pre-move still confirms live backend after a mode request", async () => {
    const h = harness();
    const first = h.runtime.flush(); h.ack(); await first;
    const command = h.runtime.modePayload("window");
    const move = h.runtime.prepareMove();
    expect(h.requests.at(-1).viewSequence).toBeGreaterThan(command.viewSequence);
    h.ack(); await move;
  });
  test("a foreign client cannot settle a pending checkpoint", async () => {
    const h = harness(); let done = false;
    const waiting = h.runtime.flush().then(() => { done = true; });
    h.runtime.settle({ ...h.requests[0], runtimeClientId: "old-page" });
    await microtasks(); expect(done).toBe(false);
    h.ack(); await waiting; expect(done).toBe(true);
  });
  test("project reset rejects pending work and removes scheduled stale captures", async () => {
    const h = harness(), waiting = h.runtime.flush();
    h.runtime.schedule(); h.runtime.reset();
    await expect(waiting).rejects.toThrow("项目上下文");
    expect(h.timers.size).toBe(0);
    h.edit({ projectId: "new", projectRoot: "/new" });
    const next = h.runtime.flush(); expect(h.requests.at(-1).projectId).toBe("new");
    h.ack(); await next;
  });
  test("payload size is bounded before transport and failure preserves UI", async () => {
    const h = harness();
    h.edit({ view: { query: "x".repeat(RUNTIME_VIEW_LIMIT) } });
    expect(() => h.runtime.modePayload("window")).toThrow("512 KiB");
    await expect(h.runtime.prepareMove()).rejects.toThrow("512 KiB");
    expect(h.requests).toHaveLength(0);
  });
  test("old hosts leave mode requests compatible and do not send checkpoints", async () => {
    const h = harness(); h.runtime.enable(false);
    h.runtime.schedule(); await h.runtime.prepareMove();
    expect(h.requests).toHaveLength(0);
    expect(h.runtime.modePayload("float")).toEqual({ mode: "float" });
  });
  test("restore requires exact project, root and snapshot", () => {
    const runtimeView = { projectId: "p", projectRoot: "/p", expectedSnapshotId: "s",
      view: { selectedNode: "b", zoom: 0.75 }, viewDirty: true };
    const state = { projectId: "p", projectRoot: "/p", graph: { snapshotId: "s" }, runtimeView };
    expect(matchingRuntimeView(state)).toBe(runtimeView);
    for (const changed of [
      { projectId: "other" }, { projectRoot: "/other" }, { graph: { snapshotId: "new" } },
      { runtimeView: { ...runtimeView, viewDirty: undefined } }
    ]) expect(matchingRuntimeView({ ...state, ...changed })).toBeNull();
  });
});
