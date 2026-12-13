/** 真实浏览器交互：内存宿主与合成密钥，不访问模型或系统秘密存储。 */
import { makeFixture } from "./ui-fixture.js";
export function makeSettingsSaveFixture() {
  const fixture = makeFixture();
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "build",
    expanded: ["root", "pkg", "lib", "index"], filters: ["layout:compact-v2"], path: ["build", "write"] };
  return fixture;
}
export async function verifySettingsSave(page, check, screenshots) {
  const form = page.locator("#settings-dialog");
  const status = page.locator("#settings-status");
  const count = type => page.evaluate(type => window.__ATLAS_TEST__.messages.filter(message => message.type === type).length, type);
  const open = async () => { await page.locator("#settings-open").click(); await form.waitFor(); };
  const save = async () => { await page.locator("#save-config").click(); await form.waitFor({ state: "hidden" }); };
  await page.locator('[data-tab="map"]').click();
  await page.locator('.node-item[data-node-id="build"] .node-select').click();
  check(await page.locator("#flow-explain-step").isEnabled() && await page.locator("#flow-explain").isEnabled(),
    "已生效的开启状态允许讲解保留路线及当前步骤");
  await open();
  check(await page.locator("#config-mode").inputValue() === await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.mode) &&
    !(await page.locator("#settings-draft-status").textContent()).includes("尚未保存"),
    "初次打开设置来自实际生效配置，不使用默认关闭值");
  check(await page.locator("#set-secret").count() === 0 &&
    (await page.locator("#api-endpoint-help").textContent()).includes("留空会保留"),
    "只保留底部保存配置，明确空密钥保持原值");
  await page.locator("#config-mode").selectOption("compatible-api");
  await page.locator("#config-endpoint").fill("ftp://invalid.example");
  await page.locator("#config-model").fill("combined-model");
  await page.locator("#config-secret-value").fill("fixture-new-key");
  await page.locator("#save-config").click();
  check((await status.textContent()).includes("HTTPS") && await count("save-config") === 0,
    "公开字段无效时整次保存均不提交");
  await page.locator("#config-endpoint").fill("https://model.example/v1");
  await save();
  check(await count("save-config") === 1 && await count("set-secret") === 0 &&
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, request = memory.messages.filter(message => message.type === "save-config").at(-1);
      return request.payload.secretValue === "fixture-new-key" && request.payload.config.ai.model === "combined-model" &&
        !JSON.stringify(memory.state.workspace.config).includes("fixture-new-key") && memory.secretSet;
    }) && await page.locator("#config-secret-value").inputValue() === "",
    "一次提交地址模型密钥，成功确认后清空输入，密钥不进配置");
  check((await status.textContent()).includes("配置和 API 密钥已保存") && await count("ai-request") === 0,
    "保存成功明确回显且不自动发起模型请求");
  await open();
  check(await page.locator("#config-mode").inputValue() === "compatible-api" &&
    await page.locator("#config-model").inputValue() === "combined-model" &&
    (await page.locator("#settings-draft-status").textContent()).includes("当前生效：独立兼容 API"),
    "保存后重开读取生效模式及模型");
  await page.locator("#config-mode").selectOption("disabled");
  check((await page.locator("#settings-draft-status").textContent()).includes("尚未保存") &&
    (await page.locator("#disabled-config").textContent()).includes("保存配置后") &&
    (await page.locator("#ai-backend-description").textContent()).includes("combined-model") &&
    await page.locator("#ai-send").isEnabled(), "关闭选项尚为草稿，明确标注且不改变已生效右栏");
  check(await page.locator("#flow-explain-step").isEnabled() && await page.locator("#flow-explain").isEnabled(),
    "尚未保存的关闭草稿不会提前禁用阅读向导讲解");
  await page.screenshot({ path: screenshots + "/settings-unsaved-disabled.png", fullPage: true });
  await form.locator("[data-close-dialog]").click();
  check(await page.locator("#ai-send").isEnabled() && await count("ai-request") === 0,
    "关闭未保存表单不使草稿生效、不触发模型");
  await open();
  await save();
  check(await page.locator("#ai-send").isDisabled() &&
    (await page.locator("#ai-backend-description").textContent()).includes("AI 已关闭") &&
    !(await page.locator("#ai-backend-description").textContent()).includes("本项目") &&
    await page.evaluate(() => window.__ATLAS_TEST__.secretSet), "保存关闭后右栏即时禁用，保留已有密钥");
  check(await page.locator("#flow-explain-step").isDisabled() && await page.locator("#flow-explain").isDisabled() &&
    (await page.locator("#flow-explain-step").getAttribute("title")).includes("AI 已关闭") &&
    (await page.locator("#flow-explain").getAttribute("aria-label")).includes("AI 已关闭") &&
    await page.locator("#flow-open-source").isEnabled(),
    "保存关闭后两处向导讲解同步禁用并说明原因，源码阅读仍可用");
  await open();
  check(await page.locator("#config-mode").inputValue() === "disabled" &&
    !(await page.locator("#settings-draft-status").textContent()).includes("尚未保存"),
    "重新打开与已保存关闭状态一致");
  await page.locator("#config-mode").selectOption("compatible-api");
  check(await page.locator("#flow-explain-step").isDisabled() && await page.locator("#flow-explain").isDisabled(),
    "尚未保存的开启草稿不会恢复已关闭的向导讲解");
  await save();
  check(await page.locator("#ai-send").isEnabled() && (await page.locator("#ai-backend-description").textContent()).includes("combined-model"),
    "重新启用保存后右栏即时恢复");
  check(await page.locator("#flow-explain-step").isEnabled() && await page.locator("#flow-explain").isEnabled() &&
    !(await page.locator("#flow-explain").getAttribute("title")).includes("AI 已关闭") &&
    await page.locator("#reading-path .path-step").count() === 2 && await count("ai-request") === 0,
    "保存开启后两处向导讲解恢复且清除关闭提示，保留路线并不自动请求模型");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage.bind(window.openidea);
    memory.pendingSettings = []; memory.holdSettings = true;
    memory.releaseSettings = () => original(JSON.stringify(memory.pendingSettings.shift()));
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type === "save-config" && memory.holdSettings) memory.pendingSettings.push(message);
      else original(raw);
    };
  });
  await open();
  await page.locator("#config-model").fill("partial-model");
  await page.locator("#config-secret-value").fill("fixture-retry-key");
  await page.locator("#save-config").click();
  check(await page.locator("#save-config").isDisabled() &&
    (await page.locator("#save-config").textContent()).includes("正在保存"),
    "等待保存回执时阻止重复提交");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, message = memory.pendingSettings.shift();
    memory.state.workspace.config = structuredClone(message.payload.config);
    memory.state.workspace.revision++;
    memory.partialRevision = memory.state.workspace.revision;
    memory.emit({ requestId: message.requestId, type: "save-config", ok: false,
      error: { code: "CONFIG_SAVED_SECRET_FAILED", message: "公开配置已保存，但安全密钥服务未获授权；输入已保留，可再次保存。",
        settingsUpdate: { projectId: memory.state.projectId, projectRoot: memory.state.projectRoot,
          revision: memory.partialRevision, config: memory.state.workspace.config, secretUpdated: false, cancelledRequestIds: [] } } });
  });
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("CONFIG_SAVED_SECRET_FAILED"));
  check(await form.isVisible() && await page.locator("#config-secret-value").inputValue() === "fixture-retry-key" &&
    await page.locator("#config-model").inputValue() === "partial-model" &&
    (await page.locator("#ai-backend-description").textContent()).includes("partial-model"),
    "部分失败明确显示未保存密钥，保留草稿并同步已生效公开配置");
  await page.locator("#save-config").click();
  check(await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    return memory.pendingSettings.at(-1).payload.expectedRevision === memory.partialRevision;
  }), "部分保存失败后的第二次提交使用最新修订，避免反复冲突");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings());
  await form.waitFor({ state: "hidden" });
  check(await page.locator("#config-secret-value").inputValue() === "" &&
    (await status.textContent()).includes("配置和 API 密钥已保存"), "修复权限后的原地重试可确认成功");
  await open();
  await page.locator("#config-model").fill("submitted-model");
  await page.locator("#config-secret-value").fill("fixture-submitted-key");
  await page.locator("#save-config").click();
  await page.locator("#config-model").fill("newer-draft-model");
  await page.locator("#config-secret-value").fill("fixture-newer-draft");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings());
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("提交后的新修改"));
  check(await form.isVisible() && await page.locator("#config-model").inputValue() === "newer-draft-model" &&
    await page.locator("#config-secret-value").inputValue() === "fixture-newer-draft" &&
    (await page.locator("#ai-backend-description").textContent()).includes("submitted-model"),
    "保存回执不清空提交后的新草稿，已生效状态仍准确");
  await page.locator("#save-config").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.previousSettingsState = structuredClone(memory.state);
    const next = structuredClone(memory.state);
    next.projectId = next.workspace.config.projectId = next.graph.project.id = "other-settings-project";
    next.projectRoot = next.graph.project.root = "/other-settings-project";
    next.workspace.config.ai = { ...next.workspace.config.ai, mode: "disabled" };
    next.workspace.revision += 1;
    memory.state = next; memory.pushState();
  });
  await form.waitFor({ state: "hidden" });
  check(await page.locator("#config-secret-value").inputValue() === "", "切换项目及时清理未提交密钥及旧草稿");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, message = memory.pendingSettings.shift(), old = memory.previousSettingsState;
    old.workspace.config = structuredClone(message.payload.config); old.workspace.revision += 1;
    memory.emit({ requestId: message.requestId, type: "save-config", ok: true,
      data: { ...old, settingsSave: { configurationSaved: true, secretUpdated: true } } });
  });
  await open();
  check(await page.locator("#config-mode").inputValue() === "disabled" &&
    !(await page.locator("#settings-draft-status").textContent()).includes("尚未保存") &&
    (await page.locator("#ai-backend-description").textContent()).includes("AI 已关闭"),
    "项目切换后初次打开匹配新项目生效全局模式，旧项目迟到回执不能污染");
  check(await count("ai-request") === 0, "全部设置交互不自动调用模型");
  await page.screenshot({ path: screenshots + "/settings-saved-disabled.png", fullPage: true });
  await form.locator("[data-close-dialog]").click();
}
