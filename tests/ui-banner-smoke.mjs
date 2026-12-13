/** 提示条关闭/自动收起的真实浏览器回归；仅使用内存宿主和虚拟时钟。 */
export async function verifyBannerNotices(page, check, screenshots) {
  await page.clock.install();
  const banner = page.locator("#banner"), close = page.getByRole("button", { name: "关闭提示", exact: true });
  const terminal = (id, fatal = false) => page.evaluate(({ id, fatal }) => {
    const memory = window.__ATLAS_TEST__, MiB = 1048576;
    memory.state.analysisMode = "scope";
    memory.state.analysisProgress = null;
    memory.state.status = fatal ? "error" : "paused";
    memory.state.warnings = [fatal ? "缓存写入失败；请检查项目写入权限，已有结果仍可阅读。" :
      "目录分析因预算停止（关系数据上限 16 MiB）。被拒批次未纳入，已保留结果仍可阅读。"];
    memory.state.analysisTask = {
      id, mode: "scope", status: fatal ? "failed" : "cancelled",
      reason: fatal ? "cache-write-failed" : "budget-limit",
      scope: { kind: "directory", path: "src", label: "src" },
      result: { completed: 16, attempted: 32, total: 64, retainedFiles: 16, unread: 32,
        budgetExceeded: fatal ? [] : [{ code: "maxEdgeBytes", limit: 16 * MiB, observed: 16 * MiB + 128, unit: "bytes" }] }
    };
    memory.state.analysisUsage = { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
      values: { maxFiles: 16, maxNodes: 200, maxEdges: 128, maxEdgeBytes: 10 * MiB } };
    memory.pushState();
  }, { id, fatal });
  const heartbeat = () => page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    memory.emit({ type: "analysis-progress", requestId: null, ok: true, data: {
      projectId: s.projectId, projectRoot: s.projectRoot, analysisMode: s.analysisMode,
      analysisTask: structuredClone(s.analysisTask), analysisProgress: null,
      status: s.status, warnings: structuredClone(s.warnings)
    } });
    memory.pushState();
  });
  const evidence = () => page.evaluate(() => JSON.stringify({
    task: window.__ATLAS_TEST__.state.analysisTask,
    coverage: window.__ATLAS_TEST__.state.graph.coverage,
    usage: window.__ATLAS_TEST__.state.analysisUsage
  }));
  const outside = () => page.mouse.move(1250, 820);

  await outside();
  await terminal("banner-budget-manual");
  await banner.waitFor({ state: "visible" });
  const before = await evidence();
  check(await close.isVisible() && await close.getAttribute("type") === "button" &&
    (await banner.textContent()).includes("16 MiB"), "预算停止提示提供有明确名称的关闭按钮");
  await page.setViewportSize({ width: 390, height: 844 });
  check(await close.evaluate(button => {
    const box = button.getBoundingClientRect(), parent = button.closest("#banner").getBoundingClientRect();
    return box.width > 20 && box.left >= 0 && box.right <= innerWidth &&
      box.top >= parent.top && box.bottom <= parent.bottom + 1;
  }) && await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
    "长预算提示在窄屏换行，关闭按钮保持完整可见且页面不横向溢出");
  await page.screenshot({ path: screenshots + "/banner-budget-narrow.png", fullPage: false });
  await page.setViewportSize({ width: 1360, height: 900 });
  await close.click();
  await heartbeat();
  await page.locator('[data-tab="overview"]').click();
  await page.locator('[data-tab="map"]').click();
  check(await banner.isHidden(), "手动关闭后，同一任务的心跳、state和重绘不会重新弹出提示");
  check(await evidence() === before && await page.locator("#analysis-budget-pending").isVisible() &&
    (await page.locator("#connection-status").textContent()).includes("目录预算停止"),
    "关闭只收起提示条，预算停止状态、已保留结果和详细证据不变");
  await page.locator("#analysis-budget-review").click();
  check(await page.locator("#analysis-budget-dialog").isVisible() &&
    (await page.locator("#analysis-budget-reasons").textContent()).includes("16 MiB"),
    "提示关闭后仍可从预算入口查看16 MiB触限证据");
  await page.locator("#analysis-budget-continue").click();

  await outside();
  await terminal("banner-budget-timeout");
  check(await banner.isVisible(), "新的任务即使提示正文相同也会再次显示");
  await page.clock.fastForward(7000);
  await heartbeat();
  check(await banner.isVisible(), "非致命任务提示在八秒之前保持可读，心跳不重置计时");
  await page.clock.fastForward(1500);
  await heartbeat();
  check(await banner.isHidden() && await page.locator("#analysis-budget-pending").isVisible(),
    "非致命任务提示约八秒自动收起，后续心跳不复现，预算详情保留");

  await outside();
  await terminal("banner-budget-hover");
  await page.clock.fastForward(3000);
  await banner.hover();
  await page.clock.fastForward(10000);
  await heartbeat();
  check(await banner.isVisible(), "鼠标悬停时暂停自动收起，重复状态不打断阅读");
  await outside();
  await page.clock.fastForward(3000);
  check(await banner.isVisible(), "鼠标移开后继续剩余阅读时间");
  await page.clock.fastForward(2500);
  check(await banner.isHidden(), "悬停结束后按剩余时间自动收起");

  await terminal("banner-budget-keyboard");
  await close.focus();
  await page.clock.fastForward(10000);
  await heartbeat();
  check(await banner.isVisible() && await close.evaluate(button => document.activeElement === button),
    "键盘焦点在关闭按钮上时暂停计时，状态更新不抢焦点");
  await page.keyboard.press("Tab");
  await page.clock.fastForward(8500);
  check(await banner.isHidden(), "键盘焦点移出提示条后恢复自动收起");

  await terminal("banner-budget-keyboard-close");
  await close.focus();
  await page.keyboard.press("Enter");
  await heartbeat();
  check(await banner.isHidden() && await page.locator("#analysis-budget-review").evaluate(button => document.activeElement === button),
    "Enter可关闭提示并将焦点移到预算详情入口，同一任务不再显示");

  await outside();
  await terminal("banner-fatal-cache", true);
  await page.clock.fastForward(15000);
  check(await banner.isVisible() && await banner.getAttribute("class").then(value => value.includes("error")),
    "缓存写入等致命错误不按非致命警告自动收起");
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/banner-fatal-dark.png", fullPage: false });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: false, vars: {} }));
  await close.click();
  await heartbeat();
  check(await banner.isHidden() && await page.evaluate(() =>
    window.__ATLAS_TEST__.state.analysisTask.status === "failed" && window.__ATLAS_TEST__.state.status === "error"),
    "致命任务错误也可手动关闭，错误状态仍保留且不会被心跳重新展开");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.analysisTask = null; memory.state.analysisMode = "on-demand";
    memory.state.status = "error"; memory.state.warnings = ["项目读取权限不足；请在插件权限中授权。"];
    memory.pushState();
  });
  await outside();
  await page.clock.fastForward(15000);
  check(await banner.isVisible(), "独立权限错误保持可见，不套用任务警告的自动收起时间");
  await close.click();
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  check(await banner.isHidden() && await page.evaluate(() => window.__ATLAS_TEST__.state.status === "error"),
    "权限错误关闭后重复state不重现，也不把错误状态改成就绪");

  // 通过真实刷新按钮产生两个请求 ID；同文案的新失败仍须提示，状态重放不能复活旧通知。
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, post = window.openidea.postMessage;
    memory.cacheFailures = [];
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type !== "refresh") return post(raw);
      memory.messages.push(message);
      const error = { code: "CACHE_ERROR", message: "缓存写入失败；请检查项目写入权限，已有结果仍可阅读。" };
      const failure = { requestId: message.requestId, type: message.type, ok: false, error };
      memory.cacheFailures.push(failure);
      memory.state.status = "error"; memory.state.warnings = [error.message + " [" + error.code + "]"];
      queueMicrotask(() => { memory.emit(failure); memory.pushState(); });
    };
  });
  await page.locator("#refresh").click();
  await banner.waitFor({ state: "visible" });
  check((await banner.textContent()).includes("[CACHE_ERROR]"),
    "主动刷新请求的缓存失败显示致命错误提示");
  await close.click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.pushState(); memory.emit(memory.cacheFailures.at(-1));
  });
  check(await banner.isHidden(), "关闭请求错误后，旧state和同一请求错误重放都不会重新弹出");
  await page.locator("#refresh").click();
  check(await banner.isVisible() && (await banner.textContent()).includes("[CACHE_ERROR]") &&
    await page.evaluate(() => {
      const failures = window.__ATLAS_TEST__.cacheFailures;
      return failures.length === 2 && failures[0].requestId !== failures[1].requestId &&
        JSON.stringify(failures[0].error) === JSON.stringify(failures[1].error);
    }), "再次主动刷新产生新请求时，同文案缓存失败会重新显示");
  await close.click();
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  check(await banner.isHidden(), "第二次请求错误关闭后，其重复state同样保持收起");
}
