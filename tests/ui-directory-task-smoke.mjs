/** 合成宿主的目录后台任务/累计图验证；不分析真实项目、不请求模型。 */
export async function verifyDirectoryTask(page, check, screenshots) {
  await page.clock.install();
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, original = window.openidea.postMessage;
    m.scopeHeld = []; m.syncHeld = []; m.pauseReady = false;
    const template = m.state.graph.nodes.find(node => node.id === "build");
    m.state.graph.nodes.find(node => node.id === "root").pendingSource = { kind: "directory", path: "" };
    for (const [id, path, kind, parentId] of [
      ["scope-dir", "src/lazy", "directory", "root"], ["scope-pending", "src/lazy/pending.rs", "file", "scope-dir"],
      ["scope-other", "src/other", "directory", "root"], ["scope-empty", "src/empty", "directory", "root"]
    ]) {
      m.state.graph.nodes.push({ ...structuredClone(template), id, kind, parentId, name: path.split("/").at(-1),
        qualifiedName: path, source: null, packageId: null, entryPoint: false, signature: "", pendingSource: { path, kind } });
      m.state.graph.edges.push({ id: "contains-" + id, from: parentId, to: id, kind: "contains", confidence: "confirmed" });
    }
    m.state.analysisMode = "on-demand"; m.pushState();
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (["analyze-scope", "analysis-cancel"].includes(message.type)) {
        m.messages.push(message); m.scopeHeld.push(message); return;
      }
      if (message.type === "ready" && m.pauseReady) {
        m.messages.push(message); m.syncHeld.push(message); return;
      }
      if (message.type === "select-node" && message.payload.nodeId === "scope-one") {
        m.messages.push(message);
        const node = structuredClone(m.state.graph.nodes.find(node => node.id === "scope-one"));
        m.emit({ requestId: message.requestId, type: message.type, ok: true,
          data: { node, source: { path: node.source.path, range: node.source.range,
            text: "PREVIEW ORIGINAL\n" + node.source.excerpt, available: true, historical: false }, notes: [], analyses: [] } });
        return;
      }
      return original(raw);
    };
    m.makeScopeTask = (id, requestId, path, completed = 0) => ({
      id, requestId, mode: "scope", scope: { kind: "directory", path, label: path || "项目目录" }, status: "running",
      result: { completed, attempted: completed, total: 64, retainedFiles: completed, unread: 64 - completed }
    });
    m.scopeData = task => ({
      projectId: m.state.projectId, projectRoot: m.state.projectRoot, status: task.status === "running" ? "loading" : "partial",
      analysisMode: "scope", analysisTask: structuredClone(task),
      analysisProgress: task.status === "running" ? { completed: task.result.completed, attempted: task.result.attempted,
        total: task.result.total, batchSize: 16, phase: "analyzing", resumable: false } : null,
      demandScope: { ...task.result, path: task.scope.path, kind: "directory", taskId: task.id,
        hasMore: task.result.unread > 0, reason: task.reason || null }
    });
    m.emitScope = (task, request = null, extra = {}) => {
      const data = { ...m.scopeData(task), ...extra };
      m.state = { ...m.state, ...data };
      delete m.state.graphDelta;
      m.emit({ type: request?.type || "analysis-progress", requestId: request?.requestId || null, ok: true, data });
    };
    m.sourceNode = (id, path, hash = "a", excerpt = "pub fn " + id.replaceAll("-", "_") + "() {}") => ({
      ...structuredClone(template), id, name: path.split("/").at(-1), qualifiedName: path, kind: "file",
      parentId: path.startsWith("src/other") ? "scope-other" : "scope-dir", entryPoint: false, pendingSource: null,
      source: { ...structuredClone(template.source), kind: "file", path, contentHash: hash.repeat(64), excerpt }
    });
    m.commitBatch = (task, snapshotId, nodes = [], edges = []) => {
      const before = m.state.graph, nodeMap = new Map(before.nodes.map(node => [node.id, node]));
      const edgeMap = new Map(before.edges.map(edge => [edge.id, edge]));
      for (const node of nodes) nodeMap.set(node.id, structuredClone(node));
      for (const edge of edges) edgeMap.set(edge.id, structuredClone(edge));
      const graph = { ...before, snapshotId,
        coverage: { ...before.coverage, truncated: true, budgetExceeded: [], filesAnalyzed: task.result.completed,
          filesDiscovered: 120, errors: [], limitations: ["合成目录累计范围"] },
        nodes: [...nodeMap.values()].map(node => ({ ...node, ...(node.source ? { source: { ...node.source, snapshotId } } : {}) })),
        edges: [...edgeMap.values()].map(edge => ({ ...edge, ...(edge.source ? { source: { ...edge.source, snapshotId } } : {}) })) };
      const delta = { baseSnapshotId: before.snapshotId, snapshotId, project: graph.project, schemaVersion: graph.schemaVersion,
        config: graph.config, packages: graph.packages, coverage: graph.coverage,
        upsertNodes: nodes, upsertEdges: edges, removeNodeIds: [], removeEdgeIds: [] };
      m.state.graph = graph;
      const analysisUsage = { projectId: m.state.projectId, snapshotId, values: { maxFiles: task.result.completed, maxNodes: 200, maxEdges: 30 } };
      m.emitScope(task, null, { graphDelta: delta, analysisUsage });
    };
    m.terminal = task => {
      m.state = { ...m.state, ...m.scopeData(task) };
      m.pushState();
    };
  });
  const count = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "analyze-scope").length);
  const row = id => page.locator('.node-item[data-node-id="' + id + '"] .node-select');
  const snap = () => page.locator("#overview-snapshot").textContent();
  await page.locator('[data-inspector="source"]').click();
  const expand = page.locator('.node-item[data-node-id="scope-dir"] .expand-button');
  await expand.click(); await expand.click(); await row("scope-dir").click(); await expand.click();
  check(await count() === 0 && await page.locator('.node-item[data-node-id="scope-empty"] .expand-button').isDisabled() &&
    (await page.locator("#source-notice").textContent()).includes("目录展开仅展示"),
    "目录名称与折叠展开零解析，空目录不提供虚假的展开箭头");
  await page.locator("#source-analyze").click();
  await page.evaluate(() => document.getElementById("source-analyze").dispatchEvent(new MouseEvent("click", { bubbles: true })));
  check(await count() === 1 && await page.evaluate(() => {
    const request = window.__ATLAS_TEST__.scopeHeld[0];
    return request.payload.directoryAnalysis === true && request.payload.nodeId === "scope-dir" && !("path" in request.payload);
  }), "显式目录按钮仅启动一次，携带directoryAnalysis授权标记，不接受任意路径");
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, request = m.scopeHeld[0];
    m.taskA = m.makeScopeTask("scope-task-a", request.requestId, "src/lazy");
    m.emitScope(m.taskA, request);
    m.taskA = m.makeScopeTask("scope-task-a", request.requestId, "src/lazy", 16);
    m.commitBatch(m.taskA, "dir-one", [m.sourceNode("scope-one", "src/lazy/first.rs")],
      [{ id: "scope-first", from: "scope-dir", to: "scope-one", kind: "contains", confidence: "confirmed" }]);
  });
  await page.clock.fastForward(46000);
  check(await count() === 1 && (await snap()).includes("dir-one") && await page.locator("#analysis-cancel").isVisible() &&
    (await page.locator("#source-notice").textContent()).includes("已完成 16 / 64") &&
    (await page.locator("#source-notice").textContent()).includes("尚未读取 48") &&
    (await page.locator("#graph-info").textContent()).includes("目录范围 · 后台读取") &&
    !(await page.locator("#graph-info").textContent()).includes("源码分析已截断") &&
    !(await page.locator("#toast-region").textContent()).includes("宿主回执"),
    "首批自动呈现且任务解除45秒回执等待，完成/尝试/剩余与停止入口同时可见");
  await page.screenshot({ path: screenshots + "/directory-auto-running.png", fullPage: false });
  await row("scope-one").click();
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-body").fill("累计批次期间保留的未保存草稿");
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__;
    m.taskA.result = { completed: 32, attempted: 32, total: 64, retainedFiles: 32, unread: 32 };
    m.commitBatch(m.taskA, "dir-two", [m.sourceNode("scope-two", "src/lazy/second.rs")],
      [{ id: "scope-cross", from: "scope-one", to: "scope-two", kind: "calls", confidence: "candidate",
        source: structuredClone(m.state.graph.nodes.find(node => node.id === "scope-one").source) }]);
  });
  check((await snap()).includes("dir-two") && await row("scope-one").count() === 1 && await row("scope-two").count() === 1 &&
    (await page.locator("#inspector-title").textContent()).includes("first.rs") &&
    (await page.locator("#source-code").textContent()).includes("PREVIEW ORIGINAL") &&
    await page.locator("#note-body").inputValue() === "累计批次期间保留的未保存草稿" &&
    await page.evaluate(() => document.activeElement.id === "note-body") && await count() === 1,
    "新批累计保留前缀和跨批关系，不抢回目录；相同contentHash预览、草稿及输入焦点保持");

  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, base = m.scopeData(m.taskA);
    const delta = { baseSnapshotId: "dir-two", snapshotId: "foreign", project: m.state.graph.project,
      config: m.state.graph.config, packages: m.state.graph.packages, coverage: m.state.graph.coverage,
      upsertNodes: [], upsertEdges: [], removeNodeIds: [], removeEdgeIds: [] };
    for (const mutate of [
      data => { data.projectRoot = "/other/root"; },
      data => { data.analysisTask.id = "unrelated-task"; },
      data => { data.analysisTask.scope.path = "src/foreign"; },
      data => { data.graphDelta.project.id = "foreign"; }
    ]) {
      const data = { ...structuredClone(base), graphDelta: structuredClone(delta) }; mutate(data);
      m.emit({ type: "analysis-progress", requestId: null, ok: true, data });
    }
  });
  check((await snap()).includes("dir-two") && await count() === 1,
    "异root、异task、任务scope变化或异项目增量全部拒绝，不污染当前图");

  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__;
    m.taskA.result = { completed: 40, attempted: 40, total: 64, retainedFiles: 40, unread: 24 };
    m.commitBatch(m.taskA, "dir-three", [m.sourceNode("scope-one", "src/lazy/first.rs", "b", "pub fn changed_source() {}")]);
  });
  check((await page.locator("#source-code").textContent()).includes("changed_source") &&
    !(await page.locator("#source-code").textContent()).includes("PREVIEW ORIGINAL") &&
    await page.locator("#note-body").inputValue() === "累计批次期间保留的未保存草稿",
    "相同路径/range但contentHash已变时丢弃旧预览；草稿仍保留原来源不自动改绑");

  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__; m.pauseReady = true;
    m.taskA.result = { completed: 48, attempted: 48, total: 64, retainedFiles: 48, unread: 16 };
    m.state.graph.snapshotId = "sync-new";
    for (const item of [...m.state.graph.nodes, ...m.state.graph.edges]) if (item.source) item.source.snapshotId = "sync-new";
    const data = { ...m.scopeData(m.taskA), graphDelta: {
      baseSnapshotId: "missed", snapshotId: "sync-new", project: m.state.graph.project, config: m.state.graph.config,
      packages: m.state.graph.packages, coverage: m.state.graph.coverage, upsertNodes: [], upsertEdges: [],
      removeNodeIds: [], removeEdgeIds: [] } };
    m.state = { ...m.state, ...m.scopeData(m.taskA) };
    for (let i = 0; i < 3; i++) m.emit({ type: "analysis-progress", requestId: null, ok: true, data: structuredClone(data) });
  });
  check(await page.evaluate(() => window.__ATLAS_TEST__.syncHeld.length === 1) && await count() === 1 &&
    !(await snap()).includes("sync-new"), "增量基线缺失只请求一次ready同步，未接纳错基线也不重启分析");
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, request = m.syncHeld[0]; m.pauseReady = false;
    m.emit({ type: "state", requestId: request.requestId, ok: true, data: structuredClone(m.state) });
  });
  check((await snap()).includes("sync-new") && (await page.locator("#inspector-title").textContent()).includes("first.rs") &&
    await page.locator("#note-body").inputValue() === "累计批次期间保留的未保存草稿",
    "关联ready恢复累计图后继续保持当前选择与草稿");
  await page.locator("#analysis-cancel").focus();
  await page.keyboard.press("Enter");
  check(await page.locator("#analysis-cancel").isDisabled() &&
    (await page.locator("#connection-status").textContent()).includes("正在停止…") &&
    await page.evaluate(() => window.__ATLAS_TEST__.scopeHeld.at(-1).payload.taskId === "scope-task-a"),
    "目录任务可用Enter停止，状态图标绑定当前目录任务并等待宿主确认");
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, cancel = m.scopeHeld.at(-1);
    m.taskA.status = "cancelled"; m.emitScope(m.taskA, cancel); m.terminal(m.taskA);
    const late = structuredClone(m.taskA); late.status = "running"; late.result.completed = 64;
    m.emit({ type: "analysis-progress", requestId: null, ok: true, data: m.scopeData(late) });
  });
  check((await snap()).includes("sync-new") && await page.locator("#analysis-cancel").isHidden() &&
    (await page.locator("#connection-status").textContent()).includes("目录分析已停止") &&
    await page.locator("#note-body").inputValue() === "累计批次期间保留的未保存草稿",
    "停止保留累计图和草稿，终态后的迟到运行进度不能复活任务");

  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__;
    m.taskB = m.makeScopeTask("native-root-task", "native-command", "");
    m.state = { ...m.state, ...m.scopeData(m.taskB),
      pendingFileFocus: { commandId: "native-command", nodeId: "root", projectId: m.state.projectId,
        snapshotId: m.state.graph.snapshotId, focusMode: "path-relations", analysisScope: m.taskB.scope } };
    m.pushState();
    m.taskB.result = { completed: 16, attempted: 16, total: 64, retainedFiles: 16, unread: 48 };
    m.commitBatch(m.taskB, "native-1");
  });
  check(await count() === 1 && (await snap()).includes("native-1") &&
    (await page.locator("#inspector-title").textContent()).includes("atlas-ui-fixture") &&
    await page.locator("#analysis-cancel").isVisible(),
    "native无requestId完整state绑定根目录任务并接纳后续增量，不补发第二次分析");
  // 返回普通地图，选择新的目录只是浏览，按钮是唯一替换任务的动作。
  await page.locator("#reset-map").click();
  await row("scope-other").click();
  check(await count() === 1 && await page.locator("#source-analyze").isEnabled() &&
    (await page.locator("#source-notice").textContent()).includes("停止当前目录任务"),
    "明确另一目录提供一次替换入口，普通选择不会取消或并发启动任务");
  await page.locator("#source-analyze").click();
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, request = m.scopeHeld.at(-1); m.newScopeRequest = request;
    const oldDelta = { ...m.scopeData(m.taskB), graphDelta: { baseSnapshotId: "old-base", snapshotId: "obsolete",
      project: m.state.graph.project, config: m.state.graph.config, packages: m.state.graph.packages,
      coverage: m.state.graph.coverage, upsertNodes: [], upsertEdges: [], removeNodeIds: [], removeEdgeIds: [] } };
    m.emit({ type: "analysis-progress", requestId: null, ok: true, data: oldDelta });
    const old = structuredClone(m.taskB); old.status = "cancelled"; old.reason = "replaced";
    m.terminal(old); m.oldTerminal = structuredClone(m.state);
    m.taskC = m.makeScopeTask("scope-task-c", request.requestId, "src/other");
    m.emitScope(m.taskC, request);
    m.emit({ type: "state", requestId: null, ok: true, data: m.oldTerminal });
  });
  check(await count() === 2 && await page.evaluate(() => window.__ATLAS_TEST__.syncHeld.length === 1) &&
    (await page.locator("#footer-coverage").textContent()).includes("src/other") &&
    (await page.locator("#connection-status").textContent()).includes("目录分析中"),
    "新目录启动期间忽略旧delta，旧terminal在新ack前后都不能清掉新请求或覆盖新任务");

  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__;
    m.taskC.result = { completed: 16, attempted: 16, total: 64, retainedFiles: 16, unread: 48 };
    m.commitBatch(m.taskC, "budget-prefix", [m.sourceNode("scope-other-file", "src/other/service.rs")],
      [{ id: "scope-other-child", from: "scope-other", to: "scope-other-file", kind: "contains", confidence: "confirmed" }]);
    m.taskC.status = "cancelled"; m.taskC.reason = "budget-limit"; m.taskC.result.attempted = 32;
    m.taskC.result.budgetExceeded = [
      { code: "maxNodes", limit: 300, observed: 401, unit: "nodes" },
      { code: "batchMaxTotalBytes", limit: 8388608, observed: 8388700, unit: "bytes" }
    ];
    m.terminal(m.taskC);
  });
  check((await page.locator("#connection-status").textContent()).includes("目录预算停止") &&
    (await page.locator("#footer-coverage").textContent()).includes("已完成 16 / 64") &&
    (await page.locator("#footer-coverage").textContent()).includes("已尝试 32") &&
    await page.locator("#analysis-budget-pending").isVisible() && !await page.locator("#analysis-budget-dialog").evaluate(dialog => dialog.open),
    "预算拒绝批次不计入完成，保留累计前缀并以非模态提示准确说明停止原因");
  await page.locator("#analysis-budget-review").click();
  const detailEvidence = await page.evaluate(() => {
    const row = [...document.querySelectorAll("#analysis-budget-current > div")].find(row =>
      row.querySelector("dt").textContent === "最多图节点");
    return { summary: document.getElementById("analysis-budget-summary").textContent,
      values: document.getElementById("analysis-budget-current").textContent,
      reasons: document.getElementById("analysis-budget-reasons").textContent,
      usage: row?.querySelector(".analysis-budget-usage strong")?.textContent,
      limit: row?.querySelector(".analysis-budget-limit strong")?.textContent };
  });
  await page.screenshot({ path: screenshots + "/directory-budget-details.png", fullPage: false });
  check(detailEvidence.summary.includes("该批次未纳入") && detailEvidence.values.includes("当前目录设置") &&
    detailEvidence.reasons.includes("batchMaxTotalBytes") && detailEvidence.reasons.includes("8388700") &&
    detailEvidence.usage?.includes("200") && detailEvidence.limit?.includes("300"),
    "目录详情区分前缀实际200、触发上限300与保存设置，未知单批预算仍保留code/limit/observed：" + JSON.stringify(detailEvidence));
  await page.locator("#analysis-budget-continue").click();
  await page.screenshot({ path: screenshots + "/directory-budget-stopped.png", fullPage: false });
  await page.locator("#source-analyze").click();
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, request = m.scopeHeld.at(-1);
    const task = m.makeScopeTask("scope-buffer-task", request.requestId, "src/other");
    m.emitScope(task, request);
    task.status = "cancelled"; task.reason = "relation-buffer-limit";
    m.state.warnings = ["单批关系候选缓冲达到上限；本批未纳入，后续未读取"];
    m.terminal(task);
  });
  check((await page.locator("#connection-status").textContent()).includes("关系缓冲停止") &&
    (await page.locator("#banner-text").textContent()).includes("单批关系候选缓冲达到上限") &&
    await page.locator("#analysis-budget-pending").isHidden() && await count() === 3,
    "关系候选缓冲停止保留真实警告，不冒充预算证据、用户停止或全部完成");
}
