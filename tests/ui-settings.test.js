import { test, expect } from "bun:test";
import { RequestGate } from "../web/atlas-core.js";
import { mergeSettingsUpdate, mergeGlobalSettingsUpdate, settingsBackendLabel } from "../web/atlas-settings.js";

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

test("模型请求无项目绑定，跨项目回执有效，密钥不保留在关联队列", () => {
  const current = state(), gate = new RequestGate();
  const id = gate.begin("save-ai-config", current, { ai: current.workspace.config.ai, secretValue: "fixture-only" });
  const entry = gate.get(id);
  expect(entry.projectId).toBe("");
  expect(entry.root).toBe("");
  expect(entry.snapshot).toBe("");
  expect(entry.payload.secretValue).toBeUndefined();
  const moved = { ...current, projectRoot: "/other", workspace: { config: { projectId: "other" } } };
  expect(gate.accepts({ requestId: id, type: "save-ai-config", ok: true }, moved, null)).toBe(true);
  gate.finish(id);
  expect(gate.accepts({ requestId: id, type: "save-ai-config", ok: true }, moved, null)).toBe(false);
});
test("保存模型使先发出的读取回执失效，最新保存不会被旧回执覆盖", () => {
  const current = state(), gate = new RequestGate();
  const read = gate.begin("get-ai-config", current), first = gate.begin("save-ai-config", current);
  const second = gate.begin("save-ai-config", current);
  const response = (requestId, type) => ({ requestId, type, ok: true });
  expect(gate.accepts(response(read, "get-ai-config"), current)).toBe(false);
  expect(gate.accepts(response(first, "save-ai-config"), current)).toBe(false);
  expect(gate.accepts(response(second, "save-ai-config"), current)).toBe(true);
  expect(gate.accepts({ type: "global-ai-config", data: { globalAiUpdate: { scope: "global" } } }, current)).toBe(false);
});
test("无项目也可接受全局模型状态，保留项目预算、修订和读取记录", () => {
  const update = { scope: "global", config: { mode: "compatible-api", endpoint: "https://model.example/v1",
    model: "fixture-model", providerId: "" }, apiSecretSet: true, overviewConfig: { configReady: true } };
  const empty = mergeGlobalSettingsUpdate({}, update);
  expect(empty.workspace.config.ai.model).toBe("fixture-model");
  expect(empty.workspace.config.projectId).toBeUndefined();
  const current = state();
  current.workspace.config.analysis = { maxFiles: 800 };
  const merged = mergeGlobalSettingsUpdate(current, update);
  expect(merged.workspace.revision).toBe(4);
  expect(merged.workspace.config.analysis.maxFiles).toBe(800);
  expect(merged.workspace.requests).toEqual(current.workspace.requests);
  expect(merged.capabilities.apiSecretSet).toBe(true);
  expect(merged.overview.configReady).toBe(true);
  expect(mergeGlobalSettingsUpdate(current, { ...update, scope: "project" })).toBeNull();
  expect(mergeGlobalSettingsUpdate(current, { ...update, apiSecretSet: "yes" })).toBeNull();
});
