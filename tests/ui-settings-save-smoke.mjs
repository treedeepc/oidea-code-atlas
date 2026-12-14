/** Real browser interactions with a synthetic host and key; no provider or system secret store. */
import { makeFixture } from "./ui-fixture.js";
export function makeSettingsSaveFixture() {
  const fixture = makeFixture();
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "build",
    expanded: ["root", "pkg", "lib", "index"], filters: ["layout:compact-v2"], path: ["build", "write"] };
  return fixture;
}
export async function verifySettingsSave(page, check, screenshots) {
  const form = page.locator("#settings-dialog"), status = page.locator("#settings-status");
  const button = page.locator("#save-config"), budget = page.locator("#config-max-files");
  const count = type => page.evaluate(type => window.__ATLAS_TEST__.messages.filter(message => message.type === type).length, type);
  const open = async () => { await page.locator("#settings-open").click(); await form.waitFor(); };
  const close = () => form.locator("[data-close-dialog]").click();
  const confirmed = async () => {
    await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success");
    check(await status.textContent() === "保存成功" && await button.textContent() === "保存配置" &&
      await form.isVisible(), "全部成功只显示保存成功，唯一按钮保持保存配置");
  };
  const save = async () => { await button.click(); await confirmed(); };
  await page.locator('[data-tab="map"]').click();
  await page.locator('.node-item[data-node-id="build"] .node-select').click();
  await open();
  check(await page.locator("#save-analysis-config").count() === 0 &&
    await form.locator(".form-actions button").count() === 1 &&
    await button.getAttribute("type") === "button", "设置仅保留一个明确click的保存配置按钮");
  check(!(await page.locator("#settings-draft-status").textContent()).includes("尚未保存") &&
    !((await form.textContent()).includes("可独立保存")), "初次打开读取生效设置，不再暗示两部分独立保存");
  check(await page.locator("#set-secret").count() === 0 &&
    (await page.locator("#config-secret-value").getAttribute("placeholder")).includes("留空保留"),
    "密钥随配置保存，留空保留已有密钥");
  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = true; });
  await budget.fill("0");
  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = false; });
  await page.locator("#config-mode").selectOption("compatible-api");
  await page.locator("#config-endpoint").fill("ftp://invalid.example");
  await page.locator("#config-model").fill("combined-model");
  await page.locator("#config-secret-value").fill("fixture-new-key");
  await page.locator("#config-mode").selectOption("host-agent");
  check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden() &&
    await page.locator("#config-secret-value").inputValue() === "fixture-new-key" && await count("save-config") === 0,
    "Agent模式隐藏API区，模式切换保留草稿且不自动保存");
  await page.locator("#config-mode").selectOption("compatible-api");
  check(await page.locator("#api-config").isVisible() && await page.locator("#host-config").isHidden(),
    "兼容API模式恢复API字段");
  await button.click();
  check((await status.textContent()).includes("HTTPS") && await count("save-config") === 0,
    "无效模型地址阻止整个保存并保留输入");
  await page.locator("#config-endpoint").fill("https://model.example/v1");
  await button.click();
  check(await status.getAttribute("data-state") === "error" && await count("save-config") === 0 &&
    await page.locator("#analysis-budget-settings").getAttribute("open") !== null &&
    await page.locator("#config-secret-value").inputValue() === "fixture-new-key",
    "折叠的无效预算也阻止整个保存，展开错误并保留模型和密钥");
  await budget.fill("1200");
  const beforeRevision = await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.revision);
  await save();
  check(await count("save-config") === 1 && await count("save-ai-config") === 0 && await count("set-secret") === 0 &&
    await page.evaluate(revision => {
      const memory = window.__ATLAS_TEST__, request = memory.messages.filter(message => message.type === "save-config").at(-1);
      return request.payload.config.ai.model === "combined-model" && request.payload.config.analysis.maxFiles === 1200 &&
        request.payload.analysisOnly !== true && request.payload.expectedRevision === revision &&
        request.payload.projectId === memory.state.projectId && request.payload.expectedSnapshotId === memory.state.graph.snapshotId &&
        memory.globalConfig.model === "combined-model" && memory.state.workspace.config.analysis.maxFiles === 1200 &&
        memory.state.workspace.revision === revision + 1 && memory.secretSet &&
        !JSON.stringify(memory.state.workspace.config).includes("fixture-new-key");
    }, beforeRevision) && await page.locator("#config-secret-value").inputValue() === "",
    "单次完整请求同时保存全局模型和项目预算，密钥不进入项目配置");
  check(await count("ai-request") === 0, "保存本身不调用模型");
  await page.screenshot({ path: screenshots + "/settings-unified-saved.png", fullPage: true });
  await close(); await open();
  check(await page.locator("#config-model").inputValue() === "combined-model" && await budget.inputValue() === "1200",
    "关闭重开同时读取已保存模型和预算");

  await page.locator("#config-endpoint").fill("inactive endpoint draft");
  await page.locator("#config-secret-value").fill("fixture-hidden-key");
  await page.locator("#config-mode").selectOption("host-agent");
  await save(); await close(); await open();
  check(await page.locator("#api-config").isHidden() && await page.locator("#host-config").isVisible() &&
    await page.locator("#config-endpoint").inputValue() === "inactive endpoint draft" &&
    await page.locator("#config-secret-value").inputValue() === "",
    "Agent统一保存不受非活动API草稿阻断，隐藏字段保留且密钥仅确认后清空");
  await page.locator("#config-mode").selectOption("compatible-api");
  const beforeInvalid = await count("save-config");
  await button.click();
  check((await status.textContent()).includes("完整") && await count("save-config") === beforeInvalid,
    "切回API模式恢复严格地址校验");
  await page.locator("#config-endpoint").fill("https://model.example/v1"); await save();

  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = true; });
  await budget.fill("1400"); await close();
  const beforeWindowMove = await count("set-window-mode");
  await page.locator("#open-window").click();
  check(await count("set-window-mode") === beforeWindowMove &&
    (await page.locator("#banner-text").textContent()).includes("设置仍有未保存"),
    "任一范围有草稿时切换窗口不会丢失输入");
  await open(); await save(); await close();
  await page.locator("#open-window").click();
  check(await count("set-window-mode") === beforeWindowMove + 1, "统一保存完成后可以切换窗口");
  await open(); await page.locator("#config-mode").selectOption("disabled");
  check((await page.locator("#settings-draft-status").textContent()).includes("尚未保存") &&
    (await page.locator("#ai-backend-description").textContent()).includes("combined-model"),
    "未保存模式不替换生效模型");
  await save(); await close();
  check(await page.locator("#ai-send").isDisabled() && await page.locator("#flow-explain-step").isDisabled() &&
    await page.locator("#flow-open-source").isEnabled() && await page.evaluate(() => window.__ATLAS_TEST__.secretSet),
    "保存关闭AI后入口同步禁用，源码阅读和已有密钥保留");
  await open(); await page.locator("#config-mode").selectOption("compatible-api"); await save(); await close();
  check(await page.locator("#ai-send").isEnabled() && await page.locator("#flow-explain-step").isEnabled() &&
    await page.locator("#reading-path .path-step").count() === 2, "重新启用AI即时恢复入口和阅读路线");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage.bind(window.openidea);
    memory.pendingSettings = []; memory.holdSettings = true;
    memory.releaseSettings = () => original(JSON.stringify(memory.pendingSettings.shift()));
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (["save-config", "save-ai-config"].includes(message.type) && memory.holdSettings) memory.pendingSettings.push(message);
      else original(raw);
    };
  });
  await open();
  await page.locator("#config-model").fill("partial-model");
  await page.locator("#config-secret-value").fill("fixture-retry-key");
  await page.locator("#analysis-budget-settings").evaluate(element => { element.open = true; });
  await budget.fill("1600"); await button.click();
  check(await button.isDisabled() && await button.textContent() === "正在保存…" &&
    await status.getAttribute("data-state") === "saving", "等待完整回执时显示保存中并禁用按钮");
  await button.evaluate(node => node.dispatchEvent(new MouseEvent("click", { bubbles: true })));
  await page.locator("#config-model").press("Enter");
  check(await page.evaluate(() => window.__ATLAS_TEST__.pendingSettings.length === 1),
    "保存中点击和Enter不会重复提交");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, message = memory.pendingSettings.shift();
    memory.globalConfig = structuredClone(message.payload.config.ai);
    memory.state.workspace.config = structuredClone(message.payload.config); memory.state.workspace.revision++;
    memory.emit({ requestId: message.requestId, type: "save-config", ok: false,
      error: { code: "CONFIG_SAVED_SECRET_FAILED", message: "配置已保存，但安全密钥保存失败；输入已保留。",
        globalAiUpdate: { scope: "global", config: memory.globalConfig, configurationSaved: true,
          secretUpdated: false, apiSecretSet: true },
        settingsUpdate: { projectId: memory.state.projectId, projectRoot: memory.state.projectRoot,
          revision: memory.state.workspace.revision, config: memory.state.workspace.config,
          status: "stale", settingsRefreshPending: true, secretUpdated: false } } });
  });
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("CONFIG_SAVED_SECRET_FAILED"));
  check(await status.getAttribute("data-state") === "error" && await page.locator("#config-secret-value").inputValue() === "fixture-retry-key" &&
    await budget.inputValue() === "1600" && (await page.locator("#ai-backend-description").textContent()).includes("partial-model"),
    "部分失败不报成功，保留两组草稿和密钥，并同步实际已保存模型");
  await button.click();
  check(await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    return memory.pendingSettings.at(-1).payload.expectedRevision === memory.state.workspace.revision;
  }), "部分保存后重试使用回读的新项目修订");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings()); await confirmed();
  check(await page.locator("#config-secret-value").inputValue() === "", "全部确认后才清空本次密钥输入");

  await page.locator("#config-model").fill("submitted-model");
  await page.locator("#config-secret-value").fill("fixture-submitted-key");
  await budget.fill("1800"); await button.click();
  await page.locator("#config-model").fill("newer-draft-model");
  await page.locator("#config-secret-value").fill("fixture-newer-draft");
  await budget.fill("2000");
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings());
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("提交后的新修改"));
  check(await page.locator("#config-model").inputValue() === "newer-draft-model" &&
    await page.locator("#config-secret-value").inputValue() === "fixture-newer-draft" && await budget.inputValue() === "2000" &&
    await page.evaluate(() => window.__ATLAS_TEST__.globalConfig.model === "submitted-model" &&
      window.__ATLAS_TEST__.state.workspace.config.analysis.maxFiles === 1800) &&
    await status.getAttribute("data-state") !== "success",
    "迟到成功仅确认原提交，不清空后来修改的模型、密钥和预算，也不冒报全部已保存");
  await button.click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.projectState = structuredClone(memory.state);
    const next = structuredClone(memory.state);
    next.projectId = next.workspace.config.projectId = next.graph.project.id = "other-settings-project";
    next.projectRoot = next.graph.project.root = "/other-settings-project";
    next.workspace.config.analysis.maxFiles = 6100;
    next.workspace.revision++; memory.state = next; memory.pushState();
  });
  await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings());
  check(await form.isVisible() && await page.locator("#config-secret-value").inputValue() === "fixture-newer-draft" &&
    await budget.inputValue() === "6100" && await status.getAttribute("data-state") !== "success" &&
    await page.evaluate(() => window.__ATLAS_TEST__.state.projectId === "other-settings-project"),
    "跨项目迟到回执不覆盖新项目预算或清空全局模型草稿");
  await button.click(); await page.evaluate(() => window.__ATLAS_TEST__.releaseSettings()); await confirmed();
  check(await page.evaluate(() => window.__ATLAS_TEST__.globalConfig.model === "newer-draft-model" &&
    window.__ATLAS_TEST__.state.workspace.config.analysis.maxFiles === 6100), "新项目统一保存仍复用全局模型，预算保持项目范围");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.holdSettings = false;
    const empty = structuredClone(memory.state);
    empty.projectId = empty.projectRoot = ""; empty.workspace.config.projectId = "";
    empty.workspace.revision = 0; empty.graph = null; memory.state = empty; memory.pushState();
  });
  await page.locator("#config-model").fill("saved-without-project"); await save();
  check(await budget.isDisabled() && await page.locator("#config-metadata").isDisabled() &&
    await page.locator("#restore-analysis-budgets").isDisabled() && await count("save-ai-config") === 1 &&
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, request = memory.messages.filter(message => message.type === "save-ai-config").at(-1);
      return memory.globalConfig.model === "saved-without-project" &&
        !["projectId", "expectedRevision", "expectedSnapshotId", "config"].some(key => Object.hasOwn(request.payload, key));
    }), "无项目仍由同一按钮保存全局模型，项目预算准确禁用且请求不绑定项目");
  await page.setViewportSize({ width: 390, height: 780 });
  check(await form.evaluate(node => node.getBoundingClientRect().width <= innerWidth && node.scrollWidth <= node.clientWidth + 1),
    "窄窗口设置弹窗无横向溢出");
  await page.screenshot({ path: screenshots + "/settings-unified-narrow.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/settings-unified-dark.png", fullPage: true });
  await page.setViewportSize({ width: 1360, height: 900 }); await close();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.state = memory.projectState; memory.pushState();
  });
  // Let the project-switch read settle before simulating a later save in another window.
  await page.waitForFunction(() => document.getElementById("ai-backend-description").textContent.includes("saved-without-project"));
  await page.evaluate(() => {
    window.__ATLAS_TEST__.globalConfig.model = "saved-in-another-window"; window.dispatchEvent(new Event("focus"));
  });
  await page.waitForFunction(() => document.getElementById("ai-backend-description").textContent.includes("saved-in-another-window"));
  await open();
  check(await page.locator("#config-model").inputValue() === "saved-in-another-window", "返回窗口和打开设置读取其他窗口保存的全局模型");
  await page.evaluate(() => { window.__ATLAS_TEST__.globalConfig.mode = "host-agent"; window.dispatchEvent(new Event("focus")); });
  await page.waitForFunction(() => document.getElementById("config-mode").value === "host-agent");
  check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden(),
    "外部模式变化同步字段显示");
  await page.evaluate(() => { window.__ATLAS_TEST__.globalConfig.mode = "compatible-api"; window.dispatchEvent(new Event("focus")); });
  await page.locator("#api-config").waitFor();
  await close(); await page.locator('[data-inspector="analysis"]').click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.secretSet = false; memory.state.capabilities.apiSecretSet = false;
  });
  await page.locator("#ai-send").click(); await form.waitFor();
  check(await count("ai-request") === 0 && (await status.textContent()).includes("宿主尚未保存密钥"),
    "AI发起前缺少密钥时准确提示，不发必然失败请求");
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
  await close(); await open(); await page.locator("#config-model").fill("draft-kept-after-read-error");
  await page.evaluate(() => { window.__ATLAS_TEST__.failGlobalRead = true; window.dispatchEvent(new Event("focus")); });
  await page.waitForFunction(() => document.getElementById("settings-status").textContent.includes("GLOBAL_MODEL_READ_FAILED"));
  check(await page.locator("#config-model").inputValue() === "draft-kept-after-read-error" &&
    (await page.locator("#ai-backend-description").textContent()).includes("saved-in-another-window"),
    "全局读取失败保留草稿及先前生效模型");
  await close(); await page.evaluate(() => { window.__ATLAS_TEST__.failGlobalRead = true; });
  await page.locator("#ai-send").click();
  await page.waitForFunction(() => document.getElementById("toast-region").textContent.includes("GLOBAL_MODEL_READ_FAILED"));
  check(await form.isHidden() && await count("ai-request") === 0, "AI前置读取失败不反复弹设置或提交请求");
  await open(); await page.locator("#config-model").fill("saved-in-another-window"); await save(); await close();
  await page.locator("#ai-send").click();
  await page.waitForFunction(() => window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request"));
  check(await form.isHidden(), "统一保存后AI解读正常提交，不循环弹出设置");
}
