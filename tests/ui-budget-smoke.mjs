// 预算设置与超限提示的隔离浏览器回归；复用主 harness 的内存宿主，不调用模型。
import { makeFixture } from "./ui-fixture.js";

const MiB = 1024 * 1024;
const defaults = { maxFiles: 100000, maxFileBytes: 4 * MiB, maxTotalBytes: 512 * MiB, maxNodes: 500000,
  maxEdges: 2000000, maxNodeBytes: 256 * MiB, maxEdgeBytes: 256 * MiB, maxGraphBytes: 768 * MiB };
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
  check(await value("config-max-total-mib") === "512" && await value("config-max-node-mib") === "256" &&
    await value("config-max-edge-mib") === "256" && await value("config-max-graph-mib") === "768",
    "旧配置缺少的新字段采用宿主提供的最新推荐预算");
  await page.locator("#config-provider").fill("keep-provider");
  await page.locator("#config-metadata").check();
  const beforeRestore = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.locator("#restore-analysis-budgets").click();
  check(await page.evaluate(count => window.__ATLAS_TEST__.messages.length === count &&
    window.__ATLAS_TEST__.state.workspace.config.analysis.maxFiles === 800, beforeRestore),
    "恢复推荐只修改设置草稿，不保存、不启动分析");
  await includes(page, "analysis-budget-settings-status", "保存后更新目录");
  check(await value("config-max-files") === "100000" && await value("config-max-nodes") === "500000" &&
    await value("config-max-edges") === "2000000" &&
    await value("config-max-file-kib") === "4096" && await value("config-max-node-mib") === "256" &&
    await value("config-max-edge-mib") === "256" && await value("config-max-graph-mib") === "768" &&
    await value("config-provider") === "keep-provider" &&
    await page.locator("#config-metadata").isChecked(), "恢复推荐预算只更新八项数字，保留其它设置草稿");
  await page.locator("#config-max-node-mib").fill("600");
  await page.locator("#config-max-edge-mib").fill("500");
  const beforeInvalid = await saveCount();
  await page.locator("#save-analysis-config").click();
  await includes(page, "analysis-settings-status", "预算之和不能超过");
  check(await saveCount() === beforeInvalid && await settings.isVisible(),
    "节点与关系数据预算之和超过图总量时阻止发送保存");
  await page.locator("#restore-analysis-budgets").click();
  const fields = { "config-max-files": "2100", "config-max-file-kib": "768", "config-max-total-mib": "40",
    "config-max-nodes": "13000", "config-max-edges": "70000", "config-max-node-mib": "6",
    "config-max-edge-mib": "2", "config-max-graph-mib": "10" };
  for (const [id, number] of Object.entries(fields)) await page.locator("#" + id).fill(number);
  await page.locator("#save-analysis-config").click();
  await page.waitForFunction(() => document.getElementById("analysis-settings-status").dataset.state === "success");
  await settings.locator("[data-close-dialog]").click();
  check(await page.evaluate(() => {
    const config = window.__ATLAS_TEST__.state.workspace.config, a = config.analysis;
    return a.maxFiles === 2100 && a.maxFileBytes === 768 * 1024 && a.maxTotalBytes === 40 * 1048576 &&
      a.maxNodes === 13000 && a.maxEdges === 70000 && a.maxNodeBytes === 6 * 1048576 &&
      a.maxEdgeBytes === 2 * 1048576 && a.maxGraphBytes === 10 * 1048576 &&
      a.features.join() === "keep-feature" && a.exclude.includes("keep-folder") && a.target === "keep-target" &&
      a.useCargoMetadata && config.ai.providerId !== "keep-provider";
  }), "八项预算按字节与整数正确保存，保留features/exclude/target，不提交尚未保存的模型草稿");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["refresh", "analyze-project", "analyze-scope", "ai-request", "overview-request"].includes(message.type))),
    "保存预算只提交save-config更新目录，不隐式启动全量、按需解析或模型请求");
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
    const save = document.getElementById("save-analysis-config"), box = save.getBoundingClientRect();
    return last.top >= body.top && last.bottom <= body.bottom && box.top >= body.top &&
      box.bottom <= dialog.bottom && document.activeElement === save;
  }), "下部预算字段可滚入视区，Tab可达分析保存按钮，隐藏滚动条没有截断表单");
  await page.screenshot({ path: screenshots + "/analysis-budget-settings-narrow.png", fullPage: false });
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.locator("#settings-dialog [data-close-dialog]").click();

  await page.evaluate(() => {
    const s = window.__ATLAS_TEST__.state;
    s.graph.snapshotId = "budget-files-result";
    s.graph.config = { ...s.graph.config, maxTotalBytes: 32 * 1048576, maxEdges: 60000,
      maxNodeBytes: 5 * 1048576, maxEdgeBytes: 2 * 1048576, maxGraphBytes: 8 * 1048576 };
    s.graph.coverage.truncated = true;
    s.graph.coverage.budgetExceeded = [{ code: "maxFiles", limit: 800, observed: 801, unit: "files" }];
    s.status = "partial";
    window.__ATLAS_TEST__.pushState();
  });
  await page.locator("#analysis-budget-pending").waitFor({ state: "visible" });
  check(await dialog.isHidden(), "触发项已提高时以非模态提示保留旧图，不自动弹出历史800上限");
  await page.locator("#analysis-budget-review").click();
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("800 个文件") &&
    (await page.locator("#analysis-budget-reasons").textContent()).includes("801 个文件") &&
    (await page.locator("#analysis-budget-summary").textContent()).includes("不代表不存在"),
    "主动查看仍显示旧图实际800上限与至少801文件，不把当前2100设置当作运行事实");
  const fileRow = page.locator("#analysis-budget-current > div").filter({ has: page.locator("dt", { hasText: "最多读取文件" }) });
  check((await fileRow.locator(".analysis-budget-usage strong").textContent()) === "未记录" &&
    (await fileRow.locator(".analysis-budget-used").textContent()).includes("本次上限") &&
    (await fileRow.locator(".analysis-budget-used").textContent()).includes("800 个文件") &&
    (await fileRow.locator(".analysis-budget-saved").textContent()).includes("2,100 个文件") &&
    (await fileRow.locator(".analysis-budget-saved").textContent()).includes("当前设置（下次分析使用）"),
    "预算表明确区分未知实际用量、800本次上限与2100当前设置，不把上限冒充已用量");
  check(await page.locator("#analysis-budget-continue").textContent() === "继续查看部分结果" &&
    await page.locator(".graph-node").count() > 0, "预算弹窗保留已分析关系图，并明确可继续查看部分结果");
  await page.screenshot({ path: screenshots + "/analysis-budget-popup.png", fullPage: false });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/analysis-budget-popup-dark.png", fullPage: false });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: false, vars: {} }));
  await page.setViewportSize({ width: 390, height: 780 });
  check(await page.locator("#analysis-budget-current").evaluate(node => node.scrollWidth <= node.clientWidth + 1),
    "窄窗口的旧图与当前预算对照不横向溢出");
  await page.screenshot({ path: screenshots + "/analysis-budget-comparison-narrow.png", fullPage: false });
  await page.setViewportSize({ width: 1360, height: 900 });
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
    s.graph.config.maxNodes = 100;
    s.workspace.config.analysis.maxNodes = 100;
    s.graph.coverage.budgetExceeded = [{ code: "maxNodes", limit: 100, observed: 101, unit: "nodes" }];
    window.__ATLAS_TEST__.pushState();
  });
  check(await dialog.isHidden() && await settings.isVisible(), "编辑设置时预算提示延后，保留当前对话框");
  await page.locator("#settings-dialog [data-close-dialog]").click();
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("100 个节点"),
    "实际触发项仍未调高时，关闭原对话框后显示节点预算提示");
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
  check(await dialog.isHidden() && await settings.isVisible(), "切换项目清除旧预算提示，保留全局模型设置弹窗");
  await settings.locator("[data-close-dialog]").click();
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
    s.graph.config.maxTotalBytes = s.workspace.config.analysis.maxTotalBytes = 1048576;
    s.graph.coverage.budgetExceeded = [{ code: "maxTotalBytes", limit: 1048576, observed: 1049600, unit: "bytes" }];
    s.graph.coverage.truncated = true; s.status = "loading";
    memory.pushState();
  });
  check(await dialog.isHidden(), "正在分析时不会依据旧图弹出预算提示");
  await includes(page, "analysis-budget-pending-message", "正在按当前预算重新分析");
  await page.evaluate(() => { window.__ATLAS_TEST__.state.status = "partial"; window.__ATLAS_TEST__.pushState(); });
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("源码总量达到预算"),
    "本轮分析结束后再显示新结果的预算提示");
  await page.keyboard.press("Escape");
  check(await dialog.isHidden() && await page.locator(".graph-node").count() > 0,
    "Escape仅关闭预算提示，部分关系图保持可阅读");
  await page.locator('.node-item[data-node-id="root"] .node-select').click();
  await page.locator("#node-search").focus();
  const beforeDemand = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.analysisMode = "on-demand"; s.graph.snapshotId = "demand-budget-scope";
    s.graph.config = { ...s.graph.config, maxFiles: 40, maxFileBytes: 2 * 1048576, maxTotalBytes: 12 * 1048576,
      maxNodes: 6000, maxEdges: 24000, maxNodeBytes: 6 * 1048576, maxEdgeBytes: 2 * 1048576, maxGraphBytes: 8 * 1048576 };
    s.workspace.config.analysis.maxNodeBytes = 44 * 1048576;
    s.activeAnalysisConfig = { ...s.graph.config };
    s.graph.coverage.errors = [];
    s.graph.coverage.limitations = ["graph-byte-limit: maxEdgeBytes=2097152; observed>=2097719; bounded relationship records"];
    s.graph.coverage.budgetExceeded = [{ code: "maxEdgeBytes", limit: 2 * 1048576, observed: 2097719, unit: "bytes" }];
    s.analysisUsage = { projectId: s.projectId, snapshotId: s.graph.snapshotId, values: {
      maxFiles: 8, maxTotalBytes: 0.625 * 1048576, maxNodes: 240, maxEdges: 1500,
      maxNodeBytes: 1.5 * 1048576, maxEdgeBytes: 1.25 * 1048576, maxGraphBytes: 3 * 1048576
    } };
    memory.pushState();
  });
  await page.locator("#analysis-budget-pending").waitFor({ state: "visible" });
  check(await dialog.isHidden() &&
    (await page.locator("#analysis-budget-pending-message").textContent()).includes("关系数据上限 2 MiB") &&
    (await page.locator("#graph-info").textContent()).includes("已截断") &&
    await page.evaluate(() => document.activeElement.id === "node-search" &&
      document.querySelector('.node-item[data-node-id="root"]').classList.contains("active")),
    "按需触限显示持续非模态提示和真实截断状态，保留当前节点与输入焦点");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.graph.snapshotId = "demand-budget-next-file";
    s.analysisUsage.snapshotId = s.graph.snapshotId;
    Object.assign(s.analysisUsage.values, { maxFiles: 9, maxNodes: 260, maxEdgeBytes: 1.75 * 1048576 });
    memory.pushState();
  });
  check(await dialog.isHidden() && await page.evaluate(() => document.activeElement.id === "node-search" &&
    document.querySelector('.node-item[data-node-id="root"]').classList.contains("active")),
    "连续展开得到新快照只更新限制来源，不弹窗打断或抢走原节点和输入焦点");
  await page.locator("#maximize-map").click();
  check(await page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized")) &&
    await page.locator("#analysis-budget-pending").isVisible() &&
    await page.locator("#analysis-budget-review").isVisible() &&
    await page.locator("#analysis-budget-review").evaluate(node => {
      const box = node.getBoundingClientRect();
      return box.top >= 0 && box.bottom <= innerHeight && box.left >= 0 && box.right <= innerWidth;
    }), "最大化地图仍可见按需限制横幅与详情入口");
  await page.screenshot({ path: screenshots + "/analysis-budget-demand-nonmodal.png", fullPage: false });
  await page.locator("#analysis-budget-review").focus();
  await page.keyboard.press("Enter");
  await dialog.waitFor({ state: "visible" });
  const budgetRow = label => page.locator("#analysis-budget-current > div").filter({ has: page.locator("dt", { hasText: label }) });
  const edgeRow = budgetRow("关系数据"), nodeRow = budgetRow("最多图节点"), demandFiles = budgetRow("最多读取文件");
  check((await edgeRow.locator(".analysis-budget-usage strong").textContent()) === "1.75 MiB" &&
    (await edgeRow.locator(".analysis-budget-limit strong").textContent()) === "2 MiB" &&
    (await edgeRow.locator(".analysis-budget-saved strong").textContent()) === "2 MiB" &&
    (await edgeRow.locator(".analysis-budget-saved").textContent()).includes("当前按需上限") &&
    (await nodeRow.locator(".analysis-budget-usage strong").textContent()) === "260 个节点" &&
    (await nodeRow.locator(".analysis-budget-limit strong").textContent()) === "6,000 个节点" &&
    (await demandFiles.locator(".analysis-budget-usage strong").textContent()) === "9 个文件" &&
    (await demandFiles.locator(".analysis-budget-limit strong").textContent()) === "40 个文件",
    "主动查看三栏分别呈现本片段真实用量、本次上限、当前按需上限，40和6000不冒充已用量");
  check((await budgetRow("单文件大小").locator(".analysis-budget-usage strong").textContent()) === "未记录" &&
    (await page.locator("#analysis-budget-reasons").textContent()).includes("触发时已发现或尝试至少") &&
    (await page.locator("#analysis-budget-reasons").textContent()).includes("不代表最终保留用量") &&
    (await page.locator("#analysis-budget-summary").textContent()).includes("图数据不含附加目录清单") &&
    !(await page.locator("#analysis-budget-summary").textContent()).includes("触发项的预算已提高") &&
    !(await page.locator("#analysis-budget-current").textContent()).includes("本图使用"),
    "缺少真实用量显示未记录，尝试下界独立说明且不把全量44MiB当作本次按需上限");
  await page.screenshot({ path: screenshots + "/analysis-budget-demand-details.png", fullPage: false });
  await page.locator("#analysis-budget-details").evaluate(node => { node.open = true; });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.graph.snapshotId = "demand-budget-live-details";
    s.analysisUsage.snapshotId = s.graph.snapshotId; s.analysisUsage.values.maxEdgeBytes = 1.5 * 1048576;
    memory.pushState();
  });
  check(await dialog.isVisible() && await page.locator("#analysis-budget-details").getAttribute("open") !== null &&
    (await edgeRow.locator(".analysis-budget-usage strong").textContent()) === "1.5 MiB",
    "主动打开的详情收到新按需快照时原地更新，保留展开的原始证据");
  await page.setViewportSize({ width: 390, height: 780 });
  check(await page.locator("#analysis-budget-current").evaluate(node => node.scrollWidth <= node.clientWidth + 1) &&
    await dialog.evaluate(node => node.getBoundingClientRect().width <= innerWidth),
    "窄窗口的实际用量、运行上限与当前上限三栏不横向溢出");
  await page.screenshot({ path: screenshots + "/analysis-budget-demand-details-narrow.png", fullPage: false });
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.keyboard.press("Escape");
  check(await dialog.isHidden() && await page.locator("#analysis-budget-pending").isVisible() &&
    await page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized")),
    "Escape关闭主动详情后仍保持最大化地图和持续限制入口");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.snapshotId = "demand-budget-old-usage";
    memory.pushState();
  });
  check(await dialog.isHidden(), "再一个新快照不会重开已关闭的按需详情");
  await page.locator("#analysis-budget-review").click();
  check(await page.locator(".analysis-budget-usage strong").evaluateAll(nodes =>
    nodes.length === 8 && nodes.every(node => node.textContent === "未记录")),
    "快照不匹配的旧usage全部显示未知，不沿用旧片段数据或从上限补值");
  await page.keyboard.press("Escape");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.fileAnalysisError = { code: "FILE_ANALYSIS_LIMIT", message: "合成按需失败：新目录关系数据超过本次限制",
      budgetExceeded: [{ code: "maxEdgeBytes", limit: 2 * 1048576, observed: 2 * 1048576 + 1, unit: "bytes" }] };
    s.status = "error"; memory.pushState();
  });
  check(await dialog.isHidden() && await page.locator("#analysis-budget-pending").isVisible() &&
    (await page.locator("#analysis-budget-pending-message").textContent()).includes("按需范围分析未完成"),
    "按需硬失败也持续可见但不自动阻断，已有地图仍保留");
  await page.locator("#analysis-budget-review").click();
  check((await page.locator("#analysis-budget-raw").textContent()).includes("合成按需失败") &&
    (await edgeRow.locator(".analysis-budget-usage strong").textContent()) === "未记录" &&
    (await edgeRow.locator(".analysis-budget-limit strong").textContent()) === "2 MiB",
    "失败详情保留真实错误和本次上限，旧图用量不冒充失败范围用量");
  await page.keyboard.press("Escape");
  check(await page.evaluate(before => !window.__ATLAS_TEST__.messages.slice(before).some(message =>
    ["refresh", "analyze-project", "analyze-scope", "ai-request", "overview-request", "save-config"].includes(message.type)), beforeDemand),
    "预算提示、详情、关闭与新快照没有自动分析、模型调用或设置写入");
}
