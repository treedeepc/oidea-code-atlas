/** 真实浏览器交互：内存宿主与合成密钥，不访问模型或系统秘密存储。 */
import { makeFixture } from "./ui-fixture.js";
export function makeSettingsSaveFixture() {
  const fixture = makeFixture();
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "build",
    expanded: ["root", "pkg", "lib", "index"], filters: ["layout:compact-v2"], path: ["build", "write"] };
  return fixture;
}
export async function verifySettingsSave(page, check, screenshots) {
  const form = page.locator("#settings-dialog"), status = page.locator("#settings-status");
  const count = type => page.evaluate(type => window.__ATLAS_TEST__.messages.filter(message => message.type === type).length, type);
  const open = async () => { await page.locator("#settings-open").click(); await form.waitFor(); };
  const close = () => form.locator("[data-close-dialog]").click();
  const confirmed = async () => {
    await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success");
    check(await form.isVisible() && await status.isVisible() &&
      (await page.locator("#save-config").textContent()) === "已保存", "成功提示保留在弹窗内，按钮明确显示已保存");
  };
  const save = async () => { await page.locator("#save-config").click(); await confirmed(); };
  await page.locator('[data-tab="map"]').click();
  await page.locator('.node-item[data-node-id="build"] .node-select').click();
  await open();
  check(!(await page.locator("#settings-draft-status").textContent()).includes("尚未保存"),
    "初次打开读取全局生效配置");
  check(await page.locator("#set-secret").count() === 0 &&
    (await page.locator("#config-secret-value").getAttribute("placeholder")).includes("留空保留"),
    "模型和密钥统一保存，空密钥保留已有值");
  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = true; });
  const budget = page.locator("#config-max-files"), savedBudget = await budget.inputValue();
  await budget.fill("0");
  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = false; });
  await page.locator("#config-mode").selectOption("compatible-api");
  await page.locator("#config-endpoint").fill("ftp://invalid.example");
  await page.locator("#config-model").fill("combined-model");
  await page.locator("#config-secret-value").fill("fixture-new-key");
  await page.locator("#config-mode").selectOption("host-agent");
  check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden() &&
    await page.locator("#config-endpoint").inputValue() === "ftp://invalid.example" &&
    await page.locator("#config-model").inputValue() === "combined-model" &&
    await page.locator("#config-secret-value").inputValue() === "fixture-new-key" && await count("save-ai-config") === 0,
    "切到 IDE Agent 只显示宿主配置，API 和密钥草稿保留且不自动保存");
  await page.locator("#config-mode").selectOption("compatible-api");
  check(await page.locator("#host-config").isHidden() && await page.locator("#api-config").isVisible() &&
    await page.locator("#config-secret-value").inputValue() === "fixture-new-key",
    "切回独立兼容 API 恢复对应字段和原密钥草稿");
  const beforeRevision = await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.revision);
  await page.locator("#save-config").click();
  check((await status.textContent()).includes("HTTPS") && await count("save-ai-config") === 0,
    "无效模型地址显示错误且保留输入");
  await page.locator("#config-endpoint").fill("https://model.example/v1");
  await save();
  check(await count("save-ai-config") === 1 && await count("save-config") === 0 && await count("set-secret") === 0 &&
    await page.evaluate(revision => {
      const memory = window.__ATLAS_TEST__, request = memory.messages.filter(message => message.type === "save-ai-config").at(-1);
      return request.payload.secretValue === "fixture-new-key" && request.payload.ai.model === "combined-model" &&
        !["projectId", "projectRoot", "expectedRevision", "expectedSnapshotId", "config"].some(key => Object.hasOwn(request.payload, key)) &&
        memory.state.workspace.revision === revision && !JSON.stringify(memory.state.workspace.config).includes("fixture-new-key") &&
        memory.secretSet;
    }, beforeRevision) && await page.locator("#config-secret-value").inputValue() === "",
    "非法且折叠的分析预算不阻止全局模型保存，无项目字段或修订绑定，密钥不进项目配置");
  check((await status.textContent()).includes("所有项目通用") && await count("ai-request") === 0,
    "成功明确提示全局生效且不自动调用模型");
  await page.screenshot({ path: screenshots + "/settings-global-saved.png", fullPage: true });
  await page.locator("#config-endpoint").fill("inactive endpoint draft");
  await page.locator("#config-secret-value").fill("fixture-hidden-key");
  await page.locator("#config-mode").selectOption("host-agent");
  await save(); await close(); await open();
  check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden() &&
    await page.locator("#config-endpoint").inputValue() === "inactive endpoint draft" &&
    await page.locator("#config-model").inputValue() === "combined-model" &&
    await page.locator("#config-secret-value").inputValue() === "" && await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, request = memory.messages.filter(message => message.type === "save-ai-config").at(-1);
      return memory.globalConfig.mode === "host-agent" && request.payload.secretValue === "fixture-hidden-key" && memory.secretSet;
    }), "Agent 保存不受非活动 API 草稿阻断，重开仍保留字段与已确认密钥状态");
  await page.locator("#config-mode").selectOption("compatible-api");
  const beforeInactiveSave = await count("save-ai-config");
  await page.locator("#save-config").click();
  check(await page.locator("#api-config").isVisible() && await page.locator("#host-config").isHidden() &&
    (await status.textContent()).includes("完整") && await count("save-ai-config") === beforeInactiveSave,
    "切回独立 API 时显示保留字段，并恢复严格地址校验");
  await page.locator("#config-endpoint").fill("https://model.example/v1"); await save();
  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = true; });
  await page.locator("#save-analysis-config").click();
  check(await page.locator("#analysis-settings-status").getAttribute("data-state") === "error" && await count("save-config") === 0,
    "当前项目预算单独校验并显示错误");
  await budget.fill(savedBudget);
  await close();
  const beforeWindowMove = await count("set-window-mode");
  await page.locator("#open-window").click();
  check(await count("set-window-mode") === beforeWindowMove &&
    (await page.locator("#banner-text").textContent()).includes("设置仍有未保存"),
    "模型已保存但项目预算仍有草稿时，切换窗口不会丢失预算输入");
  await open();
  await page.locator("#save-analysis-config").click();
  await page.waitForFunction(() => document.getElementById("analysis-settings-status").dataset.state === "success");
  await close();
  await page.locator("#open-window").click();
  check(await count("set-window-mode") === beforeWindowMove + 1,
    "项目分析设置保存确认后可以正常切换窗口");
  await open();
  check(await page.locator("#config-model").inputValue() === "combined-model" &&
    (await page.locator("#settings-draft-status").textContent()).includes("当前生效：独立兼容 API"),
    "重新打开读取已保存全局模型");
  await page.locator("#config-mode").selectOption("disabled");
  check((await page.locator("#settings-draft-status").textContent()).includes("尚未保存"), "模式修改明确标识未保存");
  check((await page.locator("#ai-backend-description").textContent()).includes("combined-model"), "未保存模式不改变已生效后端");
  check(await page.locator("#flow-explain-step").isEnabled(), "未保存草稿不改变阅读向导");
  await save(); await close();
  check(await page.locator("#ai-send").isDisabled() && await page.locator("#flow-explain-step").isDisabled() &&
    await page.locator("#flow-open-source").isEnabled() && await page.evaluate(() => window.__ATLAS_TEST__.secretSet),
    "保存关闭后所有 AI 入口同步禁用，源码阅读和已有密钥保留");
  await open(); await page.locator("#config-mode").selectOption("compatible-api"); await save(); await close();
  check(await page.locator("#ai-send").isEnabled() && await page.locator("#flow-explain-step").isEnabled() &&
    await page.locator("#reading-path .path-step").count() === 2, "重新启用后即时恢复 AI 入口并保留阅读路线");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage.bind(window.openidea);
    memory.pendingSettings = []; memory.holdSettings = true;
    memory.releaseSettings = () => original(JSON.stringify(memory.pendingSettings.shift()));
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type === "save-ai-config" && memory.holdSettings) memory.pendingSettings.push(message);
      else original(raw);
    };
  });
  await open();
  await page.locator("#config-model").fill("partial-model");
  await page.locator("#config-secret-value").fill("fixture-retry-key");
  await page.locator("#save-config").click();
  check(await page.locator("#save-config").isDisabled() &&
    (await page.locator("#save-config").textContent()).includes("正在保存"), "等待回执时显示保存中并阻止重复提交");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, message = memory.pendingSettings.shift();
    memory.globalConfig = structuredClone(message.payload.ai);
    memory.state.workspace.config.ai = structuredClone(message.payload.ai);
    memory.emit({ requestId: message.requestId, type: "save-ai-config", ok: false,
      error: { code: "CONFIG_SAVED_SECRET_FAILED", message: "全局公开配置已保存，但安全密钥保存失败；输入已保留，可重试。",
        globalAiUpdate: { scope: "global", config: memory.globalConfig,
          configurationSaved: true, secretUpdated: false, apiSecretSet: true } } });
  });
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("CONFIG_SAVED_SECRET_FAILED"));
  check(await form.isVisible() && await page.locator("#config-secret-value").inputValue() === "fixture-retry-key" &&
    (await page.locator("#ai-backend-description").textContent()).includes("partial-model"),
    "部分失败显示实际原因，保留未保存密钥并同步已生效公开模型");
  await page.locator("#save-config").click();
  check(await page.evaluate(() => !Object.hasOwn(window.__ATLAS_TEST__.pendingSettings.at(-1).payload, "expectedRevision")),
    "原地重试不依赖项目修订");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings()); await confirmed();
  check(await page.locator("#config-secret-value").inputValue() === "", "密钥保存获确认后才清空输入");
  await page.locator("#config-model").fill("submitted-model");
  await page.locator("#config-secret-value").fill("fixture-submitted-key");
  await page.locator("#save-config").click();
  await page.locator("#config-model").fill("newer-draft-model");
  await page.locator("#config-secret-value").fill("fixture-newer-draft");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings());
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("提交后的新修改"));
  check(await page.locator("#config-model").inputValue() === "newer-draft-model" &&
    await page.locator("#config-secret-value").inputValue() === "fixture-newer-draft" &&
    (await page.locator("#ai-backend-description").textContent()).includes("submitted-model"),
    "迟到成功回执不清空提交后的新草稿");
  await page.locator("#save-config").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.projectState = structuredClone(memory.state);
    const next = structuredClone(memory.state);
    next.projectId = next.workspace.config.projectId = next.graph.project.id = "other-settings-project";
    next.projectRoot = next.graph.project.root = "/other-settings-project";
    next.workspace.config.ai = { ...next.workspace.config.ai, mode: "disabled" };
    next.workspace.revision += 1; memory.state = next; memory.pushState();
  });
  check(await form.isVisible() && await page.locator("#config-secret-value").inputValue() === "fixture-newer-draft",
    "切换项目保留全局模型草稿与待保存输入");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings()); await confirmed();
  check(await page.locator("#config-model").inputValue() === "newer-draft-model" &&
    (await page.locator("#ai-backend-description").textContent()).includes("newer-draft-model"),
    "跨项目仍接受全局保存回执，旧项目配置不覆盖全局模型");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.holdSettings = false;
    const empty = structuredClone(memory.state);
    empty.projectId = empty.projectRoot = ""; empty.workspace.config.projectId = "";
    empty.workspace.revision = 0; empty.graph = null; memory.state = empty; memory.pushState();
  });
  await page.locator("#config-model").fill("saved-without-project"); await save();
  check(await page.locator("#save-analysis-config").isDisabled() &&
    await page.evaluate(() => window.__ATLAS_TEST__.globalConfig.model === "saved-without-project"),
    "无项目仍能保存全局模型，项目分析设置准确禁用");
  await page.setViewportSize({ width: 390, height: 780 });
  check(await form.evaluate(node => node.getBoundingClientRect().width <= innerWidth && node.scrollWidth <= node.clientWidth + 1),
    "窄窗口设置弹窗与成功反馈不横向溢出");
  await page.screenshot({ path: screenshots + "/settings-global-narrow.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/settings-global-dark.png", fullPage: true });
  await page.setViewportSize({ width: 1360, height: 900 }); await close();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state = memory.projectState; memory.pushState();
  });
  check(await count("ai-request") === 0, "设置操作本身不会调用模型");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.globalConfig.model = "saved-in-another-window";
    window.dispatchEvent(new Event("focus"));
  });
  await page.waitForFunction(() => document.getElementById("ai-backend-description").textContent.includes("saved-in-another-window"));
  await open();
  check(await page.locator("#config-model").inputValue() === "saved-in-another-window", "返回窗口和打开设置均重新读取其他窗口保存的全局模型");
  await page.evaluate(() => {
    window.__ATLAS_TEST__.globalConfig.mode = "host-agent"; window.dispatchEvent(new Event("focus"));
  });
  await page.waitForFunction(() => document.getElementById("config-mode").value === "host-agent");
  check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden(),
    "其他窗口切换后端后，打开中的设置字段随全局回包同步显示");
  await page.evaluate(() => {
    window.__ATLAS_TEST__.globalConfig.mode = "compatible-api"; window.dispatchEvent(new Event("focus"));
  });
  await page.locator("#api-config").waitFor();
  check(await page.locator("#host-config").isHidden() && await page.locator("#config-model").inputValue() === "saved-in-another-window",
    "重新同步独立 API 后恢复已保存字段，不清空模型");
  await close();
  await page.locator('[data-inspector="analysis"]').click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.secretSet = false; memory.state.capabilities.apiSecretSet = false;
  });
  await page.locator("#ai-send").click();
  await form.waitFor();
  check(await count("ai-request") === 0 && (await status.textContent()).includes("宿主尚未保存密钥"),
    "仅有地址与模型而缺少密钥时明确引导补充，不发出必然失败的 AI 请求");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage.bind(window.openidea);
    memory.secretSet = true; memory.state.capabilities.apiSecretSet = true;
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type === "get-ai-config" && memory.failGlobalRead) {
        memory.failGlobalRead = false;
        queueMicrotask(() => memory.emit({ requestId: message.requestId, type: message.type, ok: false,
          error: { code: "GLOBAL_MODEL_READ_FAILED", message: "合成宿主读取失败" } }));
      } else original(raw);
    };
  });
  await close(); await open();
  await page.locator("#config-model").fill("draft-kept-after-read-error");
  await page.evaluate(() => {
    window.__ATLAS_TEST__.failGlobalRead = true;
    window.dispatchEvent(new Event("focus"));
  });
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("GLOBAL_MODEL_READ_FAILED"));
  check(await page.locator("#config-model").inputValue() === "draft-kept-after-read-error" &&
    (await page.locator("#ai-backend-description").textContent()).includes("saved-in-another-window") &&
    await count("ai-request") === 0, "全局读取失败清晰显示错误，保留模型草稿与先前生效配置");
  await close();
  await page.evaluate(() => { window.__ATLAS_TEST__.failGlobalRead = true; });
  await page.locator("#ai-send").click();
  await page.waitForFunction(() => document.getElementById("toast-region").textContent.includes("GLOBAL_MODEL_READ_FAILED"));
  check(await form.isHidden() && await count("ai-request") === 0,
    "AI 发起前读取失败只报告原因，不重复弹设置或提交模型请求");
  await open();
  await page.locator("#config-model").fill("saved-in-another-window"); await save(); await close();
  await page.locator("#ai-send").click();
  await page.waitForFunction(() => window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request"));
  check(await form.isHidden(), "保存成功后点击 AI 解读正常提交请求，不再循环弹出配置");
}
