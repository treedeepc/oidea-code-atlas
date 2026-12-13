import { test } from "node:test";
import assert from "node:assert/strict";
import { RequestGate } from "../web/atlas-core.js";
import { canExplainNode, recordsForAiNode, aiRecordIsCurrent, scopeCoverageText } from "../web/atlas-ai-scope.js";

const directory = { id: "dir", name: "converter", kind: "directory", qualifiedName: "src/converter",
  packageId: "", pendingSource: { path: "src/converter", kind: "directory" } };
const source = { projectId: "project", snapshotId: "new", path: "src/converter/mod.rs", kind: "file",
  symbol: "src/converter/mod.rs", package: { id: "pkg", name: "sample", version: "1", source: "path", workspace: true },
  contentHash: "abc", range: { start: { line: 0, character: 0 }, end: { line: 2, character: 0 } } };
const file = { id: "file", kind: "file", source };
const binding = { scopes: [{ nodeId: "dir", name: "converter", kind: "directory", path: "src/converter", packageId: "" }],
  selectedNodeIds: ["dir"], filesDiscovered: 30, sourceFiles: 16, analyzedFiles: 0, evidenceFiles: 16, sampled: true };
const record = { id: "record", graphSnapshotId: "new", anchors: [source], scopeBinding: binding, status: "saved" };
const state = snapshotId => ({ projectRoot: "/project", projectId: "project",
  graph: { snapshotId, project: { id: "project" }, nodes: [directory, file] },
  workspace: { config: { projectId: "project" }, revision: 1 } });

test("unread directory and source module can explain while non-source external groups cannot", () => {
  assert.equal(canExplainNode(directory), true);
  assert.equal(canExplainNode({ id: "m", kind: "module" }), true);
  assert.equal(canExplainNode(file), true);
  assert.equal(canExplainNode({ id: "external", kind: "package", external: true }), false);
  assert.equal(canExplainNode({ id: "unread", kind: "file", pendingSource: { path: "x.rs" } }), false);
});

test("scope requests and results remain on exact directory identity and existing source records stay visible", () => {
  assert.deepEqual(recordsForAiNode([record], directory), [record]);
  assert.deepEqual(recordsForAiNode([record], { ...directory, qualifiedName: "src/other", pendingSource: { path: "src/other" } }), []);
  assert.deepEqual(recordsForAiNode([record], { ...directory, packageId: "another-package" }), []);
  const legacy = { id: "legacy", anchors: [source] };
  assert.deepEqual(recordsForAiNode([legacy], file), [legacy]);
});

test("current range requires current graph and exact source fingerprints", () => {
  assert.equal(aiRecordIsCurrent(record, directory, "new", false, [file]), true);
  assert.equal(aiRecordIsCurrent(record, directory, "old", false, [file]), false);
  assert.equal(aiRecordIsCurrent(record, directory, "new", true, [file]), false);
  assert.equal(aiRecordIsCurrent(record, directory, "new", false, [{ ...file, source: { ...source, contentHash: "changed" } }]), false);
  assert.match(scopeCoverageText(record), /已解析 0/);
  assert.match(scopeCoverageText(record), /部分取样/);
});

function prepared(gate) {
  const id = gate.begin("ai-request", state("old"), { nodeIds: ["dir"], kind: "explain" });
  const message = { requestId: id, type: "ai-request", ok: true, data: {
    projectId: "project", snapshotId: "new", request: {
      projectId: "project", graphSnapshotId: "new", kind: "explain", anchors: [source], scopeBinding: binding
    }
  } };
  return message;
}

test("prepared directory request can acknowledge its own newly published evidence snapshot", () => {
  const gate = new RequestGate(), message = prepared(gate);
  assert.equal(gate.accepts(message, state("new"), "dir"), true);
});

test("prepared directory exception rejects another scope, project, snapshot or missing citation", () => {
  const gate = new RequestGate(), message = prepared(gate);
  for (const mutate of [
    m => { m.data.request.scopeBinding.scopes[0].nodeId = "other"; },
    m => { m.data.request.projectId = "other-project"; },
    m => { m.data.request.graphSnapshotId = "another"; },
    m => { m.data.request.anchors = []; },
    m => { m.data.request.anchors[0].snapshotId = "old"; },
    m => { m.data.request.kind = "architecture"; },
  ]) {
    const wrong = structuredClone(message); mutate(wrong);
    assert.equal(gate.accepts(wrong, state("new"), "dir"), false);
  }
});

test("stale ordinary AI replies and consumed directory replies remain rejected", () => {
  const gate = new RequestGate(), message = prepared(gate);
  const ordinary = structuredClone(message); delete ordinary.data.request.scopeBinding;
  assert.equal(gate.accepts(ordinary, state("new"), "dir"), false);
  gate.finish(message.requestId);
  assert.equal(gate.accepts(message, state("new"), "dir"), false);
});
