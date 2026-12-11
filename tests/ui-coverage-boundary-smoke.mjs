/** 合成覆盖边界验证：不解析实际仓库，不调用模型。 */
export async function verifyCoverageBoundary(page, check, screenshots) {
  const before = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  const surfaces = () => page.evaluate(() => Object.fromEntries(
    ["coverage-badge", "coverage-detail", "graph-info", "footer-coverage"].map(id =>
      [id, document.getElementById(id).textContent])));
  const claimsBudget = value => /触及分析上限|达到预算/.test(value);
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, state = memory.state;
    state.analysisMode = "on-demand"; state.status = "partial";
    state.analysisProgress = null; state.analysisTask = null;
    state.error = null; state.fileAnalysisError = null; state.warnings = [];
    state.activeAnalysisConfig = { ...state.graph.config, maxEdgeBytes: 2097152 };
    state.graph.coverage = {
      filesAnalyzed: 18, filesDiscovered: 1437, truncated: true, errors: [], budgetExceeded: [],
      limitations: ["on-demand-scope: 合成的已解析范围，未解析文件留在目录。"]
    };
    const cache = state.workspace.analyses.find(item => item.id === state.overview.analysisId).overview;
    cache.coverage = { ...cache.coverage, filesAnalyzed: 18, filesDiscovered: 1437,
      evidenceFiles: 16, sourceFiles: 16, sampled: false, truncated: true };
    memory.pushState();
  });
  await page.waitForFunction(() => document.getElementById("coverage-badge").textContent === "按需范围");
  let text = await surfaces();
  check(Object.values(text).every(value => !claimsBudget(value)) &&
    ["coverage-detail", "graph-info", "footer-coverage"].every(id => text[id].includes("其余源码尚未解析")),
    "按需 partial 的总览、地图和底栏统一说明范围，不能凭 truncated 推断达到预算");
  const architecture = await page.locator("[data-overview-coverage]").textContent();
  check(architecture.includes("部分证据") && architecture.includes("18 / 1437 个输入文件") &&
    architecture.includes("16 / 16 个可取证源码文件") && architecture.includes("生成时已解析") &&
    architecture.includes("有限源码摘录") && architecture.includes("未解析源码不在本次证据中"),
    "16 / 16 明确是生成时已解析可取证文件的有限摘录，仍标记部分证据");
  await page.screenshot({ path: screenshots + "/on-demand-overview-coverage.png", fullPage: false });
  await page.locator('[data-tab="map"]').click();
  check(await page.locator("#graph-info").isVisible() &&
    (await page.locator("#graph-info").textContent()).includes("按需范围"),
    "进入地图后按需范围说明可见，不显示正常范围已被预算截断");
  await page.screenshot({ path: screenshots + "/on-demand-map-coverage.png", fullPage: false });

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.coverage.errors = ["parse: 合成解析诊断仍需处理"];
    memory.state.warnings = ["合成警告：有来源尚未核对"];
    memory.pushState();
  });
  await page.waitForFunction(() => document.getElementById("coverage-detail").textContent.includes("合成解析诊断仍需处理"));
  text = await surfaces();
  check(text["coverage-detail"].includes("合成警告：有来源尚未核对") &&
    Object.values(text).every(value => !claimsBudget(value)),
    "非预算解析错误和警告保持可见，不改称预算问题");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.coverage.budgetExceeded = [
      { code: "maxEdgeBytes", limit: 2097152, observed: 2097719, unit: "bytes" }
    ];
    memory.pushState();
  });
  await page.waitForFunction(() => document.getElementById("coverage-badge").textContent === "达到预算");
  text = await surfaces();
  check(Object.values(text).every(claimsBudget) && text["graph-info"].includes("已截断") &&
    text["footer-coverage"].includes("已截断") && text["coverage-detail"].includes("合成解析诊断仍需处理") &&
    await page.locator("#analysis-budget-pending").isVisible() &&
    !await page.locator("#analysis-budget-dialog").evaluate(dialog => dialog.open),
    "实际预算证据在三处明确提示达到预算，保留截断、诊断和非模态详情入口");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.analysisMode = "full";
    memory.state.graph.coverage.budgetExceeded = [];
    memory.pushState();
  });
  await page.waitForFunction(() => document.getElementById("coverage-badge").textContent === "部分覆盖");
  text = await surfaces();
  check(Object.values(text).every(value => !claimsBudget(value)) &&
    text["coverage-detail"].includes("覆盖尚未完成") &&
    text["coverage-detail"].includes("合成解析诊断仍需处理") &&
    text["graph-info"].includes("源码分析已截断"),
    "非按需的截断仍说明部分覆盖并保留诊断，缺少预算证据时不虚构触限原因");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.analysisMode = "on-demand";
    memory.state.graph.coverage.filesDiscovered = 18;
    memory.state.graph.coverage.errors = []; memory.state.warnings = [];
    memory.pushState();
  });
  await page.waitForFunction(() => document.getElementById("footer-coverage").textContent.includes("仅覆盖本次解析范围"));
  text = await surfaces();
  check(text["coverage-detail"].includes("仅覆盖本次解析范围") &&
    Object.values(text).every(value => !value.includes("其余源码尚未解析") && !claimsBudget(value)),
    "当前输入计数相等时只声明本次解析范围，不据此承诺完整架构或虚构剩余输入");

  check(await page.evaluate(before => !window.__ATLAS_TEST__.messages.slice(before).some(message =>
    ["analyze-project", "analyze-scope", "refresh", "overview-request", "ai-request"].includes(message.type)), before),
    "覆盖说明、缓存图与状态变化不会自动发起分析或模型请求");
}
