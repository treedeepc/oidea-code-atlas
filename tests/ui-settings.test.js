import { test, expect } from "bun:test";
import { RequestGate } from "../web/atlas-core.js";
import { mergeSettingsUpdate, settingsBackendLabel } from "../web/atlas-settings.js";

const state = () => ({ projectRoot: "/project", graph: null, capabilities: { backend: "compatible-api" },
  workspace: { revision: 4, config: { projectId: "p", ai: { mode: "compatible-api", model: "saved-model" } },
    requests: [{ id: "old-task", status: "streaming" }] } });
test("设置失败回执只同步本项目公开配置与新修订，保留后续重试能力", () => {
  const current = state(), entry = { type: "save-config", projectId: "p", root: "/project" };
  const update = { projectId: "p", projectRoot: "/project", revision: 5,
    config: { projectId: "p", ai: { mode: "disabled" } }, status: "stale", cancelledRequestIds: ["old-task"] };
  const result = mergeSettingsUpdate(current, update, entry);
  expect(result.workspace.revision).toBe(5);
  expect(result.workspace.config.ai.mode).toBe("disabled");
  expect(result.status).toBe("stale");
  expect(mergeSettingsUpdate(current, { ...update, status: "ready", settingsRefreshPending: true }, entry).status).toBe("stale");
  expect(result.workspace.requests[0].status).toBe("cancelled");
  expect(current.workspace.revision).toBe(4);
  for (const bad of [{ ...update, projectId: "other" }, { ...update, projectRoot: "/other" },
    { ...update, revision: 3 }, { ...update, config: { projectId: "other" } }]) {
    expect(mergeSettingsUpdate(current, bad, entry)).toBeNull();
  }
});
test("配置请求关联队列不持有密钥，已替换或已消费的回执不能覆盖新提交", () => {
  const current = state(), gate = new RequestGate();
  const payload = { config: current.workspace.config, secretValue: "fixture-transient-key" };
  const first = gate.begin("save-config", current, payload);
  expect(gate.get(first).payload.secretValue).toBeUndefined();
  expect(payload.secretValue).toBe("fixture-transient-key");
  const second = gate.begin("save-config", current, { config: current.workspace.config });
  const response = id => ({ requestId: id, type: "save-config", ok: true, data: {} });
  expect(gate.accepts(response(first), current, null)).toBe(false);
  expect(gate.accepts(response(second), current, null)).toBe(true);
  gate.finish(second);
  expect(gate.accepts(response(second), current, null)).toBe(false);
  const legacy = gate.begin("set-secret", current, { value: "fixture-transient-key" });
  expect(gate.get(legacy).payload.value).toBeUndefined();
});
test("设置状态文案使用实际模型后端并准确显示全局关闭", () => {
  expect(settingsBackendLabel({ mode: "disabled" })).toBe("AI 已关闭");
  expect(settingsBackendLabel({ mode: "compatible-api", model: "saved" })).toBe("独立兼容 API · saved");
});
