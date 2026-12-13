/** 累计归档统计与当前阅读工作集分离；只注入合成宿主 state/进度消息。 */
export async function verifyArchiveStatus(page, check, screenshots) {
  const summary = page.locator("#graph-archive-summary");
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  check(await summary.isHidden(), "无归档状态时保留原图状态界面");
  const loaded = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state, MiB = 1048576;
    s.analysisMode = "full"; s.status = "loading"; s.warnings = [];
    s.analysisTask = { id: "archive-task-a", requestId: null, mode: "full", status: "running", reason: null };
    s.analysisProgress = { completed: 12000, total: 80000 };
    s.graph.coverage.truncated = true; s.graph.coverage.limitations = [];
    s.graph.coverage.errors = []; s.graph.coverage.budgetExceeded = [];
    s.analysisArchive = {
      projectId: s.projectId, projectRoot: s.projectRoot, runId: "archive-run-a", taskId: s.analysisTask.id,
      configHash: "synthetic-config-hash", generation: 3, snapshotId: "archive-snapshot-3",
      workingSnapshotId: s.graph.snapshotId, status: "running", completed: 12000, total: 80000,
      discoveryLimited: false, shardCount: 400,
      usage: { maxFiles: 12000, maxFileBytes: MiB, maxTotalBytes: 180 * MiB,
        maxNodes: 180000, maxEdges: 540000, maxNodeBytes: 140 * MiB, maxEdgeBytes: 100 * MiB, maxGraphBytes: 240 * MiB },
      limits: { maxFiles: 100000, maxFileBytes: 4 * MiB, maxTotalBytes: 1024 * MiB,
        maxNodes: 500000, maxEdges: 2000000, maxNodeBytes: 600 * MiB, maxEdgeBytes: 500 * MiB, maxGraphBytes: 1536 * MiB }
    };
    memory.pushState();
    return s.graph.nodes.length;
  });
  await summary.waitFor({ state: "visible" });
  const text = await summary.textContent();
  check(text.includes("12,000 个文件") && text.includes("180,000 个节点") &&
    text.includes("540,000 条关系") && text.includes("当前载入 " + loaded + " 个节点"),
    "累计文件、节点、关系读取归档实际用量，当前载入节点读取工作图");
  check(text.includes("其余已分析结果已保存，选择文件时加载") &&
    !/archive-run|synthetic-config|shard|generation/.test(text) &&
    (await page.locator("#connection-status").getAttribute("title")).includes("累计读取"),
    "图状态和任务说明区分累计结果与阅读范围，不展示内部归档字段");
  check(await page.locator("#analysis-budget-dialog").isHidden() && await page.locator("#analysis-budget-pending").isHidden(),
    "仅因工作图投影而truncated不会自动弹预算警告");
  await page.locator("#maximize-map").click(); await settle();
  check(await summary.isVisible() && await summary.evaluate(node => {
    const r = node.getBoundingClientRect(), graph = document.getElementById("graph-viewport").getBoundingClientRect();
    return r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth + 1 && graph.height > 80;
  }), "最大化画布仍展示累计与载入区别，地图保留可用高度");
  await page.screenshot({ path: screenshots + "/archive-status-max.png", fullPage: false });

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.analysisProgress.completed = 13000; s.analysisArchive.completed = 13000;
    Object.assign(s.analysisArchive.usage, { maxFiles: 13000, maxNodes: 200000, maxEdges: 600000 });
    memory.emit({ type: "analysis-progress", requestId: null, ok: true, data: {
      projectId: s.projectId, projectRoot: s.projectRoot, analysisMode: s.analysisMode,
      analysisTask: structuredClone(s.analysisTask), analysisProgress: structuredClone(s.analysisProgress),
      analysisArchive: structuredClone(s.analysisArchive), warnings: []
    } });
  });
  check((await summary.textContent()).includes("13,000 个文件") && (await summary.textContent()).includes("200,000 个节点") &&
    (await summary.textContent()).includes("当前载入 " + loaded + " 个节点"),
    "小进度回执更新累计统计，不把工作图节点数量当作任务完成量");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.analysisTask = { id: "archive-task-b", requestId: null, mode: "full", status: "running", reason: null };
    memory.state.analysisProgress = { completed: 0, total: 80000 }; memory.pushState();
  });
  check(await summary.isHidden(), "新任务开始时拒绝旧任务归档摘要");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.analysisArchive.taskId = s.analysisTask.id;
    s.analysisArchive.projectId = "another-project"; memory.pushState();
  });
  check(await summary.isHidden(), "同任务字段也不能使其它项目的摘要串入当前图");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.analysisArchive.projectId = s.projectId; s.analysisArchive.workingSnapshotId = "old-working-snapshot"; memory.pushState();
  });
  check(await summary.isHidden(), "旧工作图快照绑定的归档摘要保持隐藏");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.analysisArchive.workingSnapshotId = s.graph.snapshotId; memory.pushState();
  });
  check(await summary.isVisible(), "当前项目、任务与工作图绑定恢复后显示有效摘要");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.projectId = "archive-project-b"; s.projectRoot = "/synthetic/other-project";
    s.workspace.config.projectId = s.projectId; s.graph.project.id = s.projectId; s.graph.project.root = s.projectRoot;
    s.graph.snapshotId = "other-working-snapshot"; s.analysisTask = null; s.analysisProgress = null;
    s.analysisMode = "on-demand"; s.status = "catalog"; memory.pushState();
  });
  check(await summary.isHidden() && !(await page.locator("#connection-status").getAttribute("title")).includes("累计读取"),
    "真正切换项目时移除上一项目摘要与任务tooltip");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state, archive = s.analysisArchive;
    Object.assign(archive, { projectId: s.projectId, projectRoot: s.projectRoot, loadedForReading: true,
      workingSnapshotId: s.graph.snapshotId, status: "completed" }); memory.pushState();
  });
  check(await summary.isVisible(), "无活动任务时，明确按需载入的归档可显示累计结果");
  await page.locator("#maximize-map").click(); await settle();
  await page.setViewportSize({ width: 390, height: 700 }); await settle();
  check(await summary.isVisible() && await summary.evaluate(node => {
    const r = node.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth + 1 &&
      document.documentElement.scrollWidth <= innerWidth + 1;
  }), "窄窗最大化累计说明正常换行，不造成横向溢出");
  await page.screenshot({ path: screenshots + "/archive-status-narrow.png", fullPage: false });
  const priorReadingArchive = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.analysisArchive));
  await page.evaluate(() => { const memory = window.__ATLAS_TEST__; delete memory.state.analysisArchive; memory.pushState(); });
  check(await summary.isHidden() && !(await page.locator("#connection-status").getAttribute("title")).includes("累计读取"),
    "新的完整state缺少archive时清除摘要，不沿用上一次缓存");

  // 首批未提交时仍保留旧工作图；终态预算证据不能依赖新归档已经存在。
  await page.setViewportSize({ width: 1360, height: 900 }); await settle();
  if (await page.locator("#maximize-map").getAttribute("aria-pressed") === "true")
    await page.locator("#maximize-map").click();
  const dialog = page.locator("#analysis-budget-dialog");
  const budgetRow = label => page.locator("#analysis-budget-current > div")
    .filter({ has: page.locator("dt", { hasText: label }) });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state, MiB = 1048576;
    s.analysisMode = "full"; s.status = "paused"; s.analysisProgress = null;
    s.error = null; s.fileAnalysisError = null; s.warnings = [];
    s.workspace.config.analysis.maxTotalBytes = MiB;
    s.analysisUsage = { projectId: s.projectId, snapshotId: s.graph.snapshotId,
      values: { maxFiles: 16, maxFileBytes: MiB, maxTotalBytes: 6 * MiB,
        maxNodes: 100, maxEdges: 250, maxNodeBytes: MiB, maxEdgeBytes: MiB, maxGraphBytes: 2 * MiB } };
    s.analysisTask = { id: "first-batch-budget-task", requestId: null, mode: "full", status: "cancelled",
      reason: "budget-limit", result: { completed: 0, attempted: 1, total: 80, retainedFiles: 0, unread: 80,
        budgetExceeded: [{ code: "maxTotalBytes", unit: "bytes", limit: MiB, observed: 2 * MiB }] } };
    memory.pushState();
  });
  await dialog.waitFor({ state: "visible" });
  check(await summary.isHidden() && await page.locator(".graph-node").count() > 0,
    "全项目首批尚无归档即因预算停止时显示限制详情，旧工作图仍可阅读");
  const stoppedReasons = await page.locator("#analysis-budget-reasons").textContent();
  check(stoppedReasons.includes("源码总量") && stoppedReasons.includes("本次上限 1 MiB") &&
    stoppedReasons.includes("尝试至少 2 MiB"),
    "首批停止提示保留真实触发项、1 MiB上限与2 MiB尝试下界");
  const usage = await dialog.locator(".analysis-budget-usage strong").allTextContents();
  check(usage.length === 8 && usage.every(value => value === "未记录") &&
    await budgetRow("关系图总量").locator(".analysis-budget-used strong").textContent() === "未记录",
    "无本任务归档时八项实际使用量与未记录的本次上限保持未知，不借用旧工作图");
  await page.locator("#analysis-budget-details > summary").click();
  const raw = await page.locator("#analysis-budget-raw").textContent();
  check(await page.locator("#analysis-budget-raw").isVisible() && raw.includes("first-batch-budget-task") &&
    raw.includes('"completed": 0') && raw.includes("maxTotalBytes") && raw.includes("1048576") && raw.includes("2097152"),
    "可展开首批停止的完整任务与预算证据，包含零已提交目标及精确字节数");
  await page.screenshot({ path: screenshots + "/archive-first-batch-stop.png", fullPage: false });
  await page.locator("#analysis-budget-continue").click();

  // 停止后进入按需阅读的旧归档属于其它任务，不能冒充本任务累计使用量。
  await page.evaluate(archive => {
    const memory = window.__ATLAS_TEST__, s = memory.state, MiB = 1048576;
    s.analysisMode = "on-demand";
    s.activeAnalysisConfig = { ...s.workspace.config.analysis, maxTotalBytes: 8 * MiB };
    s.analysisTask.id = "stopped-without-archive-task";
    Object.assign(s.analysisTask.result, { completed: 8, attempted: 9, retainedFiles: 8, unread: 72 });
    s.analysisArchive = { ...archive, taskId: "unrelated-reading-task", loadedForReading: true };
    memory.pushState();
  }, priorReadingArchive);
  await page.locator("#analysis-budget-pending").waitFor({ state: "visible" });
  await page.locator("#analysis-budget-review").click();
  await dialog.waitFor({ state: "visible" });
  check((await page.locator("#analysis-budget-reasons").textContent()).includes("尝试至少 2 MiB") &&
    (await page.locator("#analysis-budget-raw").textContent()).includes("stopped-without-archive-task"),
    "返回按需模式后仍能主动查看全项目停止证据，详情绑定当前停止任务");
  const unrelatedUsage = await dialog.locator(".analysis-budget-usage strong").allTextContents();
  check(unrelatedUsage.length === 8 && unrelatedUsage.every(value => value === "未记录") &&
    await budgetRow("关系图总量").locator(".analysis-budget-used strong").textContent() === "未记录" &&
    await budgetRow("源码总量").locator(".analysis-budget-saved strong").textContent() === "1 MiB" &&
    !(await page.locator("#analysis-budget-summary").textContent()).includes("按已提交的分片归档累计"),
    "其它loadedForReading归档不冒充停止任务的使用量或上限，当前设置也不借用按需工作预算");
  await page.screenshot({ path: screenshots + "/archive-unrelated-stop.png", fullPage: false });
  await page.locator("#analysis-budget-continue").click();
}
