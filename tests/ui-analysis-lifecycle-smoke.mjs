import { makeFixture } from "./ui-fixture.js";

export function makeAnalysisLifecycleFixture() {
  const fixture = makeFixture();
  fixture.analysisMode = "on-demand";
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "build",
    expanded: ["root", "pkg", "lib", "index", "store"], filters: ["layout:compact-v2"] };
  return fixture;
}


export function makeDemandCatalogFixture() {
  const fixture = makeFixture();
  fixture.analysisMode = "on-demand"; fixture.status = "catalog";
  fixture.graph.snapshotId = "synthetic-directory-catalog";
  fixture.graph.project.name = "按需目录 · 合成验证项目";
  // 与真实 catalog_graph 合同一致：仅目录清单，不携带解析后的包身份、源码或入口推断。
  const files = [
    ["root", "", "project", null],
    ["catalog-src", "src", "directory", "root"],
    ["catalog-main", "src/main.rs", "file", "catalog-src"],
    ["catalog-service", "src/service.rs", "file", "catalog-src"],
    ["catalog-api", "src/api", "directory", "catalog-src"],
    ["catalog-handler", "src/api/handler.rs", "file", "catalog-api"]
  ];
  fixture.graph.packages = [];
  fixture.graph.nodes = files.map(([id, path, kind, parentId]) => ({
    id, parentId, name: path.split("/").at(-1) || fixture.graph.project.name, qualifiedName: path,
    kind, packageId: null, source: null, signature: "", documentation: "", visibility: "",
    external: false, entryPoint: false, conditions: [],
    pendingSource: { path, kind: kind === "file" ? "file" : "directory" },
    summary: kind === "file" ? "尚未解析；点击后读取此文件及必要的模块入口" : "真实目录；点击后只解析所选范围"
  }));
  fixture.graph.edges = fixture.graph.nodes.filter(node => node.parentId).map(node => ({
    id: "catalog-contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "合成夹具的目录清单包含关系", conditions: []
  }));
  fixture.graph.coverage = { filesDiscovered: 3, filesAnalyzed: 0, truncated: true, errors: [],
    limitations: ["on-demand-catalog: 仅列出目录和文件，未读取源码；函数、类型和调用关系按需解析。"] };
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "catalog-main",
    expanded: ["root", "catalog-src", "catalog-api"], filters: ["layout:compact-v2"] };
  return fixture;
}

export async function verifyDemandCatalog(page, check, screenshots) {
  await page.locator("#kind-filter").selectOption("module");
  const directories = await page.locator('.node-item[data-node-kind="directory"]').evaluateAll(rows =>
    rows.length === 2 && rows.every(row => row.querySelector(".node-type").textContent === "目录" &&
      row.querySelector(".kind-project") && !row.querySelector(".expand-button").disabled));
  await page.locator("#kind-filter").selectOption("all");
  check(directories && (await page.locator("#connection-status").textContent()).includes("目录已就绪") &&
    await page.locator("#refresh").isEnabled() && await page.locator("#analyze-project").isEnabled() &&
    await page.locator("#analysis-cancel").isHidden() &&
    (await page.locator("#graph-info").textContent()).includes("目录清单 · 按需读取") &&
    (await page.locator("#footer-coverage").textContent()).includes("尚未解析") &&
    !(await page.locator("#coverage-detail").textContent()).includes("触及分析上限") && await page.evaluate(() => {
      const graph = window.__ATLAS_TEST__.state.graph;
      return graph.packages.length === 0 && graph.nodes.every(node =>
        ["project", "directory", "file"].includes(node.kind) && !node.source && !node.packageId && node.pendingSource) &&
        [...document.querySelectorAll(".graph-node")].length === graph.nodes.length &&
        !document.querySelector("#graph-nodes").textContent.includes("0.1.0");
    }), "真实目录类型正确显示、筛选和布局，无未解析包身份，顶部提供目录更新与手动全量");
  check((await page.locator("#source-notice").textContent()).includes("点击分析此文件") &&
    await page.locator("#source-analyze").isEnabled() &&
    (await page.locator('.graph-node[data-node-id="catalog-main"] .node-directory').textContent()) === "src" &&
    await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
      ["analyze-project", "analyze-scope"].includes(message.type))),
    "恢复选中的目录占位文件只说明待解析并显示真实路径，不因渲染或恢复视图隐式分析");
  await page.screenshot({ path: screenshots + "/on-demand-catalog-wide.png", fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  const narrow = await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1) &&
    await page.locator("#refresh").isVisible() && await page.locator("#analyze-project").isVisible();
  await page.screenshot({ path: screenshots + "/on-demand-catalog-narrow.png", fullPage: true });
  await page.setViewportSize({ width: 1360, height: 900 });
  const expand = page.locator('.node-item[data-node-id="catalog-api"] .expand-button');
  await expand.click();
  await expand.click();
  await page.locator('.node-item[data-node-id="catalog-api"] .node-select').click();
  const browsingOnly = await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message => message.type === "analyze-scope"));
  await page.locator("#source-analyze").click();
  const explicitScope = browsingOnly && await page.evaluate(() => {
    const scopes = window.__ATLAS_TEST__.messages.filter(message => message.type === "analyze-scope");
    return scopes.length === 1 && scopes[0].payload.nodeId === "catalog-api" &&
      scopes[0].payload.directoryAnalysis === true && !("path" in scopes[0].payload);
  });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.coverage.budgetExceeded = [{ code: "maxNodes", limit: 5, observed: 6 }];
    memory.state.graph.coverage.errors = ["合成检查：实际预算命中不能被目录文案掩盖"];
    memory.pushState();
  });
  check(narrow && explicitScope &&
    (await page.locator("#graph-info").textContent()).includes("已截断") &&
    (await page.locator("#footer-coverage").textContent()).includes("已截断") &&
    (await page.locator("#coverage-detail").textContent()).includes("实际预算命中"),
    "目录窄屏无溢出，展开和选择只浏览，明确按钮带flag启动一次；真实预算触发与错误仍保留");
}

/** 真实 UI 消息入口 + 合成宿主/虚拟时钟；不分析真实项目、不调用模型。 */
export async function verifyAnalysisLifecycle(page, check) {
  await page.locator("#note-body").waitFor({ state: "attached" });
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-body").fill("分批分析期间必须保留的未保存笔记");
  await page.clock.install();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage;
    memory.analysisHeld = [];
    memory.analysisOldGraph = document.querySelector("#graph-nodes").firstElementChild;
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type === "analysis-status") {
        memory.messages.push(message);
        if (memory.heartbeatData) queueMicrotask(() => memory.emit({
          requestId:message.requestId, type:message.type, ok:true,
          data:structuredClone(memory.heartbeatData)
        }));
        return;
      }
      if (!["analyze-project", "analysis-cancel", "analyze-scope"].includes(message.type)) return original(raw);
      memory.messages.push(message); memory.analysisHeld.push(message);
    };
    memory.analysisData = (message, id, status = "running", completed = 0) => ({
      projectId: memory.state.projectId, projectRoot: memory.state.projectRoot,
      status: status === "running" ? "loading" : status === "cancelled" ? "paused" : "partial",
      analysisTask: { id, requestId: message.requestId, status },
      analysisProgress: status === "running" ? { phase: "analyzing", completed, total: 96, batchSize: 32, resumable: true } : null
    });
    memory.analysisEmit = (data, request = null) => {
      if (data.analysisTask && data.projectRoot === memory.state.projectRoot) memory.heartbeatData = structuredClone(data);
      memory.emit({ requestId: request?.requestId || null,
        type: request?.type || "analysis-progress", ok: true, data });
    };
  });
  const restartFull = async () => {
    await page.locator("#analyze-project").click();
    await page.locator("#analysis-restart").click();
  };
  const manualCount = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => m.type === "analyze-project").length);
  const scopeCount = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => m.type === "analyze-scope").length);
  check(await manualCount() === 0 && await scopeCount() === 0 &&
    (await page.locator("#refresh").textContent()).includes("更新目录"), "初次目录状态不隐式发起全量或按需源码解析");
  await restartFull();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.taskARequest = memory.analysisHeld.at(-1);
    document.getElementById("analysis-cancel").dispatchEvent(new MouseEvent("click", { bubbles: true }));
    const wrong = memory.analysisData(memory.taskARequest, "task-a", "running", 64);
    wrong.projectRoot = "/wrong/root"; memory.analysisEmit(wrong, memory.taskARequest);
  });
  check(await page.locator("#analyze-project").isDisabled() &&
    await page.locator("#analysis-cancel").isHidden() && await page.locator("#analysis-status-dot").isVisible() &&
    await page.evaluate(() => !window.__ATLAS_TEST__.analysisHeld.some(message => message.type === "analysis-cancel")) &&
    !(await page.locator("#connection-status").textContent()).includes("64 / 96"),
    "准备中尚无有效任务ID时只显示状态点，错误root进度及伪造停止点击都不能发送无主取消");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.analysisEmit(memory.analysisData(memory.taskARequest, "task-a", "running", 32));
  });
  await page.clock.fastForward(46000);
  check(await page.locator("#analyze-project").isVisible() && await page.locator("#analyze-project").isDisabled() &&
    await page.locator("#analyze-project svg").isVisible() && await page.locator("#analysis-project-menu").isHidden(),
    "分析中保留分析全项目按钮和箭头，禁用操作并关闭菜单");
  check(await page.locator("#refresh").isDisabled() && await page.locator("#analysis-cancel").isVisible() &&
    await page.locator("#analysis-status-dot").isHidden() &&
    await page.locator("#analysis-cancel").getAttribute("aria-label") === "停止当前分析" &&
    await page.locator("#analysis-cancel").evaluate(button => button.parentElement.id === "connection-status" &&
      button.type === "button" && button.querySelector("svg") && button.getBoundingClientRect().width >= 24 &&
      button.getBoundingClientRect().height >= 24) &&
    (await page.locator("#connection-status").textContent()).includes("32 / 96") &&
    !(await page.locator("#toast-region").textContent()).includes("宿主回执") &&
    await page.evaluate(() => window.__ATLAS_TEST__.analysisOldGraph === document.querySelector("#graph-nodes").firstElementChild) &&
    await page.locator("#note-body").inputValue() === "分批分析期间必须保留的未保存笔记",
    "精确任务进度后状态点替换为24px停止图标，旧图与笔记保持，更新按钮持续禁用");
  await page.setViewportSize({ width: 390, height: 844 });
  check(await page.locator("#analysis-cancel").isVisible() && await page.locator("#analysis-cancel svg").isVisible() &&
    await page.evaluate(() => {
      const box = document.getElementById("analysis-cancel").getBoundingClientRect();
      return box.left >= 0 && box.right <= innerWidth && document.documentElement.scrollWidth <= innerWidth + 1;
    }), "390px窄窗口隐藏状态文字时仍保留可点击的停止图标，无横向溢出");
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.pushState(); // 无任务终态的普通state不能假完成正在运行的任务。
    document.getElementById("refresh").dispatchEvent(new MouseEvent("click", { bubbles: true }));
    document.getElementById("analyze-project").dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
  await page.clock.fastForward(90000);
  check(await manualCount() === 1 && await page.locator("#refresh").isDisabled() &&
    (await page.locator("#connection-status").textContent()).includes("32 / 96"),
    "普通state、重复点击与时间流逝都不会清除真实运行状态或重启全量");
  await page.locator("#analysis-cancel").focus();
  await page.keyboard.press("Space");
  await page.evaluate(() => document.getElementById("analysis-cancel").dispatchEvent(new MouseEvent("click", { bubbles: true })));
  check(await page.locator("#analysis-cancel").isDisabled() && await page.locator("#refresh").isDisabled() &&
    await page.locator("#analysis-cancel").getAttribute("aria-busy") === "true" &&
    (await page.locator("#connection-status").textContent()).includes("正在停止… · 32 / 96") &&
    await page.evaluate(() => window.__ATLAS_TEST__.analysisHeld.at(-1).payload.taskId === "task-a" &&
      window.__ATLAS_TEST__.analysisHeld.filter(message => message.type === "analysis-cancel").length === 1),
    "Space停止仅发送一次当前taskId，图标禁用并显示停止中，宿主确认前不伪造完成");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, cancel = memory.analysisHeld.at(-1);
    memory.analysisEmit(memory.analysisData(memory.taskARequest, "task-a", "cancelled", 32), cancel);
  });
  check(await page.locator("#analyze-project").isEnabled() && await page.locator("#analysis-cancel").isHidden() &&
    await page.locator("#analysis-status-dot").isVisible() &&
    (await page.locator("#connection-status").textContent()).includes("分析待续"), "cancelled确认后恢复状态点与操作，保留已分析地图");
  await restartFull();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.taskBRequest = memory.analysisHeld.at(-1);
    memory.analysisEmit(memory.analysisData(memory.taskBRequest, "task-b", "running", 32), memory.taskBRequest);
    memory.analysisEmit(memory.analysisData(memory.taskBRequest, "task-b", "running", 1));
    const retired = { ...structuredClone(memory.state), ...memory.analysisData(memory.taskARequest, "task-a", "completed") };
    retired.graph.snapshotId = "retired-graph-must-not-replace-current";
    memory.emit({ type: "state", ok: true, data: retired });
  });
  check((await page.locator("#connection-status").textContent()).includes("32 / 96") &&
    !(await page.locator("#overview-snapshot").textContent()).includes("retired"),
    "新任务回执立即生效，同任务倒退进度和退休任务完整图均被拒绝");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state = { ...memory.state, ...memory.analysisData(memory.taskBRequest, "task-b", "completed") };
    memory.state.graph.snapshotId = "analysis-completed-b";
    for (const node of memory.state.graph.nodes) if (node.source) node.source.snapshotId = memory.state.graph.snapshotId;
    memory.pushState();
    memory.analysisEmit(memory.analysisData(memory.taskBRequest, "task-b", "running", 0), memory.taskBRequest);
  });
  check(await page.locator("#refresh").isEnabled() && await page.locator("#analyze-project").isEnabled() &&
    !(await page.locator("#connection-status").textContent()).includes("正在分析") &&
    await page.locator("#note-body").inputValue() === "分批分析期间必须保留的未保存笔记",
    "终态完整图完成后恢复操作，迟到启动回执不能回滚成loading，笔记仍未改写");

  await restartFull();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.taskCRequest = memory.analysisHeld.at(-1); memory.pushState();
  });
  await page.clock.fastForward(45001);
  check((await page.locator("#toast-region").textContent()).includes("尚未收到「重新分析」的宿主回执") &&
    await page.locator("#analyze-project").isEnabled(), "没有匹配ack或任务进度时仍有真实回执超时，普通state不能伪造成功");
  await restartFull();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.taskDRequest = memory.analysisHeld.at(-1);
    memory.analysisEmit(memory.analysisData(memory.taskCRequest, "task-c", "running", 64), memory.taskCRequest);
    memory.state = { ...memory.state, ...memory.analysisData(memory.taskDRequest, "task-d", "completed") };
    memory.pushState();
  });
  check(await page.locator("#analyze-project").isEnabled() &&
    !(await page.locator("#connection-status").textContent()).includes("64 / 96"), "重试后的旧请求即使迟到仍不能抢占当前任务");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, template = memory.state.graph.nodes.find(node => node.id === "build");
    for (const [id, path, kind] of [["demand-file", "src/demand.rs", "file"], ["demand-dir", "src/lazy", "directory"]]) {
      memory.state.graph.nodes.push({ ...structuredClone(template), id, name: path.split("/").at(-1), parentId: "lib",
        qualifiedName: path, kind, source: null, signature: "", entryPoint: false,
        pendingSource: { path, kind } });
      memory.state.graph.edges.push({ id: "contains-" + id, from: "lib", to: id, kind: "contains",
        confidence: "confirmed", evidence: "合成文件清单", conditions: [] });
    }
    memory.state.analysisMode = "on-demand"; memory.pushState(); memory.pushState();
  });
  check(await scopeCount() === 0, "新增真实目录占位节点与重复state不自动解析源码");
  await page.locator('[data-inspector="source"]').click();
  const file = page.locator('.node-item[data-node-id="demand-file"] .node-select');
  await file.focus(); await page.keyboard.press("Enter");
  check(await scopeCount() === 1 && (await page.locator("#source-notice").textContent()).includes("正在分析所选文件") &&
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, request = memory.analysisHeld.at(-1);
      return request.type === "analyze-scope" && request.payload.nodeId === "demand-file" &&
        request.payload.expectedSnapshotId === memory.state.graph.snapshotId && !Object.hasOwn(request.payload, "path") &&
        !memory.messages.some(item => item.type === "select-node" && item.payload.nodeId === "demand-file");
    }), "键盘选择待解析文件仅发送一次nodeId绑定按需请求，不把占位节点当历史损坏源码");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.analysisHeld.at(-1);
    const node = memory.state.graph.nodes.find(item => item.id === "demand-file");
    node.id = "demand-file-parsed"; node.pendingSource = null;
    node.source = { ...structuredClone(memory.state.graph.nodes.find(item => item.id === "build").source),
      path: "src/demand.rs", excerpt: "pub fn demand() {}" };
    memory.state.graph.edges.find(edge => edge.to === "demand-file").to = node.id;
    memory.state.graph.snapshotId = "demand-file-result";
    for (const item of memory.state.graph.nodes) if (item.source) item.source.snapshotId = memory.state.graph.snapshotId;
    memory.state.selectedNodeId = node.id;
    memory.state.demandScope = { path: "src/demand.rs", kind: "file", completed: 1, total: 1, hasMore: false, cacheHit: false };
    memory.emit({ requestId: request.requestId, type: request.type, ok: true, data: structuredClone(memory.state) });
  });
  check((await page.locator("#source-code").textContent()).includes("pub fn demand") &&
    await page.locator("#source-analyze").count() === 0 && await scopeCount() === 1,
    "按需结果切换到实际文件节点和源码，新snapshot渲染不递归启动分析");
  check(await page.locator('.node-item[data-node-id="demand-dir"] .expand-button').isDisabled(),
    "真实空目录没有虚假的展开箭头");
  await page.locator('.node-item[data-node-id="demand-dir"] .node-select').click();
  check(await scopeCount() === 1 && await page.locator("#source-analyze").isEnabled(),
    "选择目录只浏览说明，明确分析按钮仍可用");
  await page.locator("#source-analyze").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.analysisHeld.at(-1);
    memory.directoryRequest = request;
    const data = memory.analysisData(request, "directory-basic", "running", 16);
    data.analysisMode = "scope"; data.analysisProgress.total = 70; data.analysisProgress.batchSize = 16;
    data.analysisTask.mode = "scope"; data.analysisTask.scope = { kind: "directory", path: "src/lazy", label: "lazy" };
    data.analysisTask.result = { completed: 16, attempted: 16, total: 70, retainedFiles: 16, unread: 54 };
    data.demandScope = { path: "src/lazy", kind: "directory", taskId: "directory-basic", completed: 16,
      attempted: 16, total: 70, retainedFiles: 16, hasMore: true };
    memory.state = { ...memory.state, ...data };
    memory.analysisEmit(data, request);
  });
  await page.clock.fastForward(46000);
  check(await scopeCount() === 2 && await page.locator("#source-analyze").isDisabled() &&
    (await page.locator("#source-notice").textContent()).includes("后台会自动处理后续批次") &&
    !(await page.locator("#toast-region").textContent()).includes("宿主回执") &&
    await page.evaluate(() => window.__ATLAS_TEST__.directoryRequest.payload.directoryAnalysis === true),
    "目录显式启动一次带授权flag，真实任务接手超时，后续批次由宿主推进");
  await page.locator('.node-item[data-node-id="demand-file-parsed"] .node-select').click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, data = structuredClone(memory.state);
    data.analysisTask.result.completed = 32; data.analysisTask.result.attempted = 32; data.analysisTask.result.unread = 38;
    data.analysisProgress.completed = 32;
    data.demandScope.completed = 32; data.demandScope.attempted = 32;
    memory.state = data;
    const { graph, workspace, ...progress } = data;
    memory.analysisEmit(progress);
  });
  check(await scopeCount() === 2 && (await page.locator("#inspector-title").textContent()).includes("demand.rs") &&
    (await page.locator("#source-code").textContent()).includes("pub fn demand") &&
    (await page.locator("#footer-coverage").textContent()).includes("已完成 32 / 70"),
    "后台自动批次不产生前端翻页请求，不抢回后续选择，已读源码持续可见");
  await page.locator("#analysis-cancel").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, cancel = memory.analysisHeld.at(-1);
    memory.state.analysisTask.status = "cancelled"; memory.state.analysisProgress = null; memory.state.status = "paused";
    const { graph, workspace, ...data } = memory.state;
    memory.analysisEmit(structuredClone(data), cancel); memory.pushState();
  });
  check(await scopeCount() === 2 && await page.locator("#analysis-cancel").isHidden() &&
    (await page.locator("#connection-status").textContent()).includes("目录分析已停止"),
    "目录停止复用taskId合同，保留已完成前缀，不自动继续下一批");
  await page.setViewportSize({ width: 390, height: 844 });
  check(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1) &&
    await page.locator("#refresh").isVisible() && await page.locator("#analyze-project").isVisible(),
    "窄窗口同时保留目录更新与手动全量入口，页面不横向溢出");
  await page.setViewportSize({ width: 1360, height: 900 });
  const beforeRecovery = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.staleNext = "select-node";
    return { ready: memory.messages.filter(message => message.type === "ready").length,
      full: memory.messages.filter(message => message.type === "analyze-project").length,
      scope: memory.messages.filter(message => message.type === "analyze-scope").length };
  });
  await page.locator('.node-item[data-node-id="build"] .node-select').click();
  await page.waitForFunction(() => document.getElementById("toast-region").textContent.includes("地图已更新"));
  check(await page.evaluate(before => {
    const memory = window.__ATLAS_TEST__;
    return memory.messages.filter(message => message.type === "ready").length === before.ready + 1 &&
      memory.messages.filter(message => message.type === "analyze-project").length === before.full &&
      memory.messages.filter(message => message.type === "analyze-scope").length === before.scope;
  }, beforeRecovery), "过期源码恢复只读取ready当前范围，不隐式全量或重放按需解析");
}
