// 预算设置与超限提示的隔离浏览器回归；复用主 harness 的内存宿主，不调用模型。
import { makeFixture } from "./ui-fixture.js";

const MiB = 1024 * 1024;
const defaults = { maxFiles: 5000, maxFileBytes: 2 * MiB, maxTotalBytes: 64 * MiB, maxNodes: 25000,
  maxEdges: 100000, maxNodeBytes: 12 * MiB, maxEdgeBytes: 6 * MiB, maxGraphBytes: 24 * MiB };
export function makeAnalysisBudgetFixture() {
  const state = makeFixture();
  state.analysisBudgetDefaults = { ...defaults };
  state.workspace.config.analysis.features = ["keep-feature"];
  state.workspace.config.analysis.exclude = [".atlas", "target", "keep-folder"];
  state.workspace.config.analysis.target = "keep-target";
  state.workspace.view.tab = "map";
  return state;
}

export async function verifyAnalysisBudgets(page, { check, includes, screenshots }) {
  const dialog = page.locator("#analysis-budget-dialog");
  const settings = page.locator("#settings-dialog");
  const value = id => page.locator("#" + id).inputValue();
  const saveCount = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "save-config").length);
  const openSettings = async () => {
    await page.locator("#settings-open").click();
    await page.locator("#analysis-budget-settings").evaluate(node => { node.open = true; });
  };
  await openSettings();
  check(await settings.locator("[data-analysis-budget]").count() === 8,
    "设置提供八项实际预算，数值输入与单位齐全");
  check(await value("config-max-files") === "800" && await value("config-max-nodes") === "6000" &&
    await value("config-max-file-kib") === "512", "已保存的旧预算保持原值，不被新默认值覆盖");
  check(await value("config-max-total-mib") === "64" && await value("config-max-node-mib") === "12" &&
    await value("config-max-edge-mib") === "6" && await value("config-max-graph-mib") === "24",
    "旧配置缺少的新字段采用宿主推荐预算");
  await page.locator("#config-provider").fill("keep-provider");
  await page.locator("#config-metadata").check();
  await page.locator("#restore-analysis-budgets").click();
  check(await value("config-max-files") === "5000" && await value("config-max-nodes") === "25000" &&
    await value("config-max-file-kib") === "2048" && await value("config-provider") === "keep-provider" &&
    await page.locator("#config-metadata").isChecked(), "恢复推荐预算只更新八项数字，保留其它设置草稿");
  await page.locator("#config-max-node-mib").fill("48");
  await page.locator("#config-max-edge-mib").fill("32");
  const beforeInvalid = await saveCount();
  await page.locator("#save-config").click();
  await includes(page, "settings-status", "预算之和不能超过");
  check(await saveCount() === beforeInvalid && await settings.isVisible(),
    "节点与关系数据预算之和超过图总量时阻止发送保存");
  await page.locator("#restore-analysis-budgets").click();
  const fields = { "config-max-files": "2100", "config-max-file-kib": "768", "config-max-total-mib": "40",
    "config-max-nodes": "13000", "config-max-edges": "70000", "config-max-node-mib": "6",
    "config-max-edge-mib": "2", "config-max-graph-mib": "10" };
  for (const [id, number] of Object.entries(fields)) await page.locator("#" + id).fill(number);
  await page.locator("#save-config").click();
  await settings.waitFor({ state: "hidden" });
  check(await page.evaluate(() => {
    const config = window.__ATLAS_TEST__.state.workspace.config, a = config.analysis;
    return a.maxFiles === 2100 && a.maxFileBytes === 768 * 1024 && a.maxTotalBytes === 40 * 1048576 &&
      a.maxNodes === 13000 && a.maxEdges === 70000 && a.maxNodeBytes === 6 * 1048576 &&
      a.maxEdgeBytes === 2 * 1048576 && a.maxGraphBytes === 10 * 1048576 &&
      a.features.join() === "keep-feature" && a.exclude.includes("keep-folder") && a.target === "keep-target" &&
      a.useCargoMetadata && config.ai.providerId === "keep-provider";
  }), "八项预算按字节与整数正确保存，保留features/exclude/target和模型设置");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["refresh", "ai-request", "overview-request"].includes(message.type))),
    "保存预算不会自动发起源码分析或模型请求");
  await openSettings();
  check(await value("config-max-total-mib") === "40" && await value("config-max-file-kib") === "768",
    "保存后重新打开设置，预算单位往返正确");
  await page.screenshot({ path: screenshots + "/analysis-budget-settings.png", fullPage: false });
  await page.setViewportSize({ width: 390, height: 780 });
  check(await page.evaluate(() => {
    const form = document.getElementById("settings-dialog"), grid = document.querySelector(".analysis-budget-fields");
    return form.getBoundingClientRect().width <= innerWidth && grid.scrollWidth <= grid.clientWidth + 1;
  }), "窄窗口预算表单不横向溢出");
  const settingsBody = page.locator("#settings-body");
  await settingsBody.evaluate(node => { node.scrollTop = 0; });
  const headingTop = await settings.locator(".dialog-heading").evaluate(node => node.getBoundingClientRect().top);
  const bodyBox = await settingsBody.boundingBox();
  await page.mouse.move(bodyBox.x + 6, bodyBox.y + bodyBox.height / 2);
  await page.mouse.wheel(0, 700);
  await page.waitForFunction(() => document.getElementById("settings-body").scrollTop > 0);
  check(await page.evaluate(before => {
    const dialog = document.getElementById("settings-dialog"), body = document.getElementById("settings-body");
    const heading = dialog.querySelector(".dialog-heading"), close = heading.querySelector("[data-close-dialog]");
    return body.scrollTop > 0 && dialog.scrollTop === 0 &&
      Math.abs(heading.getBoundingClientRect().top - before) < 1 &&
      close.getBoundingClientRect().top >= dialog.getBoundingClientRect().top &&
      getComputedStyle(body).overflowY === "auto" && getComputedStyle(body).scrollbarWidth === "none" &&
      getComputedStyle(body, "::-webkit-scrollbar").display === "none";
  }, headingTop), "真实滚轮只滚设置内容，标题与关闭保持固定，滚动条不可见");
  await page.locator("#config-max-graph-mib").focus();
  await page.keyboard.press("Tab");
  check(await page.evaluate(() => {
    const dialog = document.getElementById("settings-dialog").getBoundingClientRect();
    const body = document.getElementById("settings-body").getBoundingClientRect();
    const last = document.getElementById("config-max-graph-mib").getBoundingClientRect();
    const save = document.getElementById("save-config"), box = save.getBoundingClientRect();
    return last.top >= body.top && last.bottom <= body.bottom && box.top >= body.bottom &&
      box.bottom <= dialog.bottom && document.activeElement === save;
  }), "下部预算字段可滚入视区，Tab可达固定保存按钮，隐藏滚动条没有截断表单");
  await page.screenshot({ path: screenshots + "/analysis-budget-settings-narrow.png", fullPage: false });
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.locator("#settings-dialog [data-close-dialog]").click();

  await page.evaluate(() => {
    const s = window.__ATLAS_TEST__.state;
    s.graph.snapshotId = "budget-files-result";
    s.graph.coverage.truncated = true;
    s.graph.coverage.budgetExceeded = [{ code: "maxFiles", limit: 800, observed: 801, unit: "files" }];
    s.status = "partial";
    window.__ATLAS_TEST__.pushState();
  });
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("800 个文件") &&
    (await page.locator("#analysis-budget-reasons").textContent()).includes("801 个文件") &&
    (await page.locator("#analysis-budget-summary").textContent()).includes("不代表不存在"),
    "超限弹窗显示本次实际800上限与至少801文件，不误用当前2100设置");
  check(await page.locator("#analysis-budget-continue").textContent() === "继续查看部分结果" &&
    await page.locator(".graph-node").count() > 0, "预算弹窗保留已分析关系图，并明确可继续查看部分结果");
  await page.screenshot({ path: screenshots + "/analysis-budget-popup.png", fullPage: false });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/analysis-budget-popup-dark.png", fullPage: false });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: false, vars: {} }));
  await page.locator("#analysis-budget-continue").click();
  await page.evaluate(() => {
    window.__ATLAS_TEST__.state.graph.coverage.budgetExceeded[0].observed = 900;
    window.__ATLAS_TEST__.pushState();
    window.__ATLAS_TEST__.pushState();
  });
  check(await dialog.isHidden(), "同一快照与上限重复回执、计数增长不会反复弹窗");

  await openSettings();
  await page.locator("#config-provider").fill("unsaved-provider");
  await page.evaluate(() => {
    const s = window.__ATLAS_TEST__.state;
    s.graph.snapshotId = "budget-nodes-result";
    s.graph.coverage.budgetExceeded = [{ code: "maxNodes", limit: 100, observed: 101, unit: "nodes" }];
    window.__ATLAS_TEST__.pushState();
  });
  check(await dialog.isHidden() && await settings.isVisible(), "编辑设置时预算提示延后，保留当前对话框");
  await page.locator("#settings-dialog [data-close-dialog]").click();
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("100 个节点"),
    "关闭原对话框后显示等待中的实际节点预算提示");
  await page.locator("#analysis-budget-adjust").click();
  check(await settings.isVisible() && await dialog.isHidden() &&
    await page.locator("#analysis-budget-settings").getAttribute("open") !== null &&
    await page.locator("#config-max-nodes").evaluate(node => document.activeElement === node) &&
    await value("config-provider") === "unsaved-provider",
    "调整预算直接打开预算区并聚焦触发项，同时保留未保存设置");
  await page.locator("#settings-dialog [data-close-dialog]").click();
  await page.evaluate(() => {
    const s = window.__ATLAS_TEST__.state;
    s.graph.snapshotId = "nonbudget-partial";
    s.graph.coverage.budgetExceeded = [];
    s.graph.coverage.errors = ["parse:语法错误"];
    s.graph.coverage.limitations = ["exclude:用户排除目录"];
    window.__ATLAS_TEST__.pushState();
  });
  check(await dialog.isHidden(), "普通解析错误与排除规则不会被误报为预算不足");

  await openSettings();
  await page.evaluate(() => {
    const s = window.__ATLAS_TEST__.state;
    s.graph.snapshotId = "pending-old-project";
    s.graph.coverage.budgetExceeded = [{ code: "maxEdges", limit: 100, observed: 101, unit: "edges" }];
    window.__ATLAS_TEST__.pushState();
    s.projectId = s.workspace.config.projectId = s.graph.project.id = "budget-project-b";
    s.projectRoot = s.graph.project.root = "/test/budget-project-b";
    s.graph.snapshotId = "project-b-ready";
    s.graph.coverage.budgetExceeded = [];
    s.graph.coverage.truncated = false;
    for (const node of s.graph.nodes) if (node.source) node.source.projectId = s.projectId;
    s.status = "ready";
    window.__ATLAS_TEST__.pushState();
  });
  check(await dialog.isHidden() && await settings.isHidden(), "切换项目清除旧预算等待提示与旧设置弹窗");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    memory.savedGraph = structuredClone(s.graph);
    s.graph = null; s.status = "loading"; memory.pushState();
    memory.limitError = { code: "FILE_ANALYSIS_LIMIT", message: "所选范围超过节点数据预算",
      budgetExceeded: [{ code: "maxNodeBytes", limit: 524288, observed: 524600, unit: "bytes" }] };
    memory.emit({ type: "analyze-current", ok: false, error: memory.limitError });
  });
  await dialog.waitFor({ state: "visible" });
  check(await page.locator("#analysis-budget-continue").textContent() === "暂时关闭" &&
    (await page.locator("#analysis-budget-reasons").textContent()).includes("0.5 MiB"),
    "尚未生成新图的即时预算失败也弹窗，并显示真实字节上限");
  await page.locator("#analysis-budget-continue").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.status = "error";
    memory.state.fileAnalysisError = memory.limitError;
    memory.pushState();
  });
  check(await dialog.isHidden(), "即时失败与后续完整状态按同一证据去重");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.fileAnalysisError = null; s.graph = memory.savedGraph;
    s.graph.snapshotId = "new-loading-result";
    s.graph.coverage.budgetExceeded = [{ code: "maxTotalBytes", limit: 1048576, observed: 1049600, unit: "bytes" }];
    s.graph.coverage.truncated = true; s.status = "loading";
    memory.pushState();
  });
  check(await dialog.isHidden(), "正在分析时不会依据旧图弹出预算提示");
  await page.evaluate(() => { window.__ATLAS_TEST__.state.status = "partial"; window.__ATLAS_TEST__.pushState(); });
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("源码总量达到预算"),
    "本轮分析结束后再显示新结果的预算提示");
  await page.keyboard.press("Escape");
  check(await dialog.isHidden() && await page.locator(".graph-node").count() > 0,
    "Escape仅关闭预算提示，部分关系图保持可阅读");
}
