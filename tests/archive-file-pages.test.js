import { test, expect } from "bun:test";
import { archiveFilePage, installArchiveFilePager, relationPageProgressText } from "../web/atlas-archive-pages.js";
import { boundPayload, RequestGate } from "../web/atlas-core.js";

function state(page = 1, nextCursor = "opaque:下一片/+==") {
  return { projectRoot: "C:/work/atlas", status: "ready", analysisMode: "on-demand",
    workspace: { revision: 1, config: { projectId: "project-a" } },
    graph: { project: { id: "project-a" }, snapshotId: "page-" + page },
    analysisArchive: { projectId: "project-a", projectRoot: "C:/work/atlas",
      runId: "run-a", taskId: "task-a", generation: 3, snapshotId: "archive-a",
      workingSnapshotId: "page-" + page, completed: 1, total: 1, loadedForReading: true,
      filePage: { path: "src/dense.rs", page, totalPages: 2, nextCursor } } };
}

test("关系分片暂存进度独立于完成文件计数，提交或无效数据不留下旧片数", () => {
  const progress = { completed: 16, total: 130, relationPages: { saved: 0, pending: 2 } };
  expect(relationPageProgressText(progress)).toBe("关系分片：已暂存 0 片，待处理 2 片");
  progress.relationPages = { saved: 2, pending: 3 };
  expect(relationPageProgressText(progress)).toBe("关系分片：已暂存 2 片，待处理 3 片");
  expect(progress.completed).toBe(16);
  for (const relationPages of [null, undefined, {}, { saved: 2, pending: 0 },
    { saved: -1, pending: 1 }, { saved: 1, pending: 1.5 }, { saved: "2", pending: 1 }]) {
    expect(relationPageProgressText({ ...progress, relationPages })).toBe("");
  }
  expect(relationPageProgressText(null)).toBe("");
});

function document() {
  class Element extends EventTarget {
    constructor() { super(); this.hidden = false; this.disabled = false; this.attrs = {}; }
    setAttribute(key, value) { this.attrs[key] = value; }
    click() { this.dispatchEvent(new Event("click")); }
  }
  const elements = new Map(["archive-file-pages", "archive-file-page-label", "archive-file-first", "archive-file-next"]
    .map(id => [id, new Element()]));
  return { getElementById: id => elements.get(id) };
}

test("关系分页透传宿主游标、防重复请求、末页和返回首片，并在换范围后清除", () => {
  const root = document(), sent = [];
  const pager = installArchiveFilePager({ root, onRequest: payload => { sent.push(payload); return "request-" + sent.length; } });
  const bar = root.getElementById("archive-file-pages"), label = root.getElementById("archive-file-page-label");
  const first = root.getElementById("archive-file-first"), next = root.getElementById("archive-file-next");
  expect(bar.hidden).toBe(true);
  pager.update(state());
  expect(bar.hidden).toBe(false); expect(first.hidden).toBe(true);
  expect(label.textContent).toBe("关系分片 1 / 2");
  next.click(); next.click();
  expect(sent).toEqual([{ path: "src/dense.rs", cursor: "opaque:下一片/+==" }]);
  expect(next.disabled).toBe(true); expect(bar.attrs["aria-busy"]).toBe("true");
  pager.update(state(), { loading: true }); next.click();
  expect(sent).toHaveLength(1);
  // send() 超时或失败会从 pending 移除请求并重新 renderStatus，同页需恢复可点击。
  pager.update(state());
  expect(next.disabled).toBe(false); expect(bar.attrs["aria-busy"]).toBe("false");
  pager.update(state(2, null));
  expect(label.textContent).toBe("关系分片 2 / 2");
  expect(next.disabled).toBe(true); expect(first.disabled).toBe(false);
  next.click(); first.click(); first.click();
  expect(sent).toEqual([{ path: "src/dense.rs", cursor: "opaque:下一片/+==" }, { path: "src/dense.rs", cursor: null }]);
  pager.update({ ...state(), analysisArchive: null });
  expect(bar.hidden).toBe(true); expect(label.textContent).toBe("");
  next.click(); first.click(); expect(sent).toHaveLength(2);
  for (const changed of [
    { ...state(), analysisArchive: { ...state().analysisArchive, workingSnapshotId: "old" } },
    { ...state(), analysisArchive: { ...state().analysisArchive, projectId: "another-project" } },
    { ...state(), analysisArchive: { ...state().analysisArchive, filePage: { ...state().analysisArchive.filePage, totalPages: 1 } } }
  ]) { pager.update(changed); expect(bar.hidden).toBe(true); expect(archiveFilePage(changed)).toBeNull(); }
  pager.destroy();
  const rejected = installArchiveFilePager({ root, onRequest: () => null });
  rejected.update(state()); next.click();
  expect(next.disabled).toBe(false); expect(bar.attrs["aria-busy"]).toBe("false");
  rejected.update(null, { loading: true });
  expect(bar.hidden).toBe(true); expect(label.textContent).toBe("");
  rejected.update(state());
  expect(next.disabled).toBe(false);
  rejected.destroy();
});

test("关系分页绑定项目、快照、原文件和最新阅读请求，切换后丢弃旧整图回包", () => {
  const input = state(), gate = new RequestGate();
  const payload = boundPayload("archive-file-page", input, { path: "src/dense.rs", cursor: "opaque:下一片/+==",
    projectId: "spoof", expectedSnapshotId: "spoof" });
  expect(payload.projectId).toBe("project-a"); expect(payload.expectedSnapshotId).toBe("page-1");
  expect(payload.cursor).toBe("opaque:下一片/+==");
  const id = gate.begin("archive-file-page", input, payload);
  const response = { requestId: id, type: "state", responseType: "archive-file-page", data: state(2, null) };
  expect(gate.accepts(response, input)).toBe(true);
  const changedFile = state(); changedFile.analysisArchive.filePage.path = "src/other.rs";
  expect(gate.accepts(response, changedFile)).toBe(false);
  const changedProject = state(); changedProject.workspace.config.projectId = "project-b";
  expect(gate.accepts(response, changedProject)).toBe(false);
  expect(gate.accepts(response, state(2, null))).toBe(false);
  gate.begin("select-node", input, { nodeId: "other-file" });
  expect(gate.accepts(response, input, "other-file")).toBe(false);
  const latest = gate.begin("archive-file-page", input, payload);
  expect(gate.accepts({ ...response, requestId: latest }, input)).toBe(true);
  gate.begin("analyze-scope", input, { nodeId: "new-file" });
  expect(gate.accepts({ ...response, requestId: latest }, input)).toBe(false);
  gate.finish(id);
  expect(gate.accepts(response, input)).toBe(false);
});
