/** 隔离目录 AI 交互，只使用合成内存宿主与明确标记的模拟结果。 */
import { makeFixture } from "./ui-fixture.js";

export function makeAiScopeFixture() {
  const fixture = makeFixture(), root = fixture.graph.nodes.find(node => node.id === "root");
  fixture.scopeSourceTemplate = structuredClone(fixture.graph.nodes.find(node => node.id === "build").source);
  fixture.graph.nodes = [root, { id: "scope-dir", kind: "directory", name: "converter",
    qualifiedName: "src/converter", parentId: root.id, packageId: "", source: null, external: false,
    pendingSource: { path: "src/converter", kind: "directory" } }];
  fixture.graph.edges = [{ id: "scope-contains", from: root.id, to: "scope-dir", kind: "contains",
    confidence: "confirmed", evidence: "合成目录清单" }];
  fixture.graph.coverage = { filesDiscovered: 20, filesAnalyzed: 0, truncated: true, limitations: [], errors: [] };
  fixture.workspace.config.ai = { ...fixture.workspace.config.ai, mode: "host-agent", providerId: "mock-only-provider" };
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "scope-dir", expanded: ["root"] };
  return fixture;
}

export async function verifyAiScope(page, check, screenshots) {
  await page.locator('[data-tab="map"]').click();
  await page.locator('.node-item[data-node-id="scope-dir"] .node-select').click();
  await page.locator('[data-inspector="analysis"]').click();
  check(await page.locator("#ai-send").isEnabled(), "无源码锚点的真实目录可发起AI解读");
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__;
    m.state.capabilities.apiSecretSet = false;
    Object.assign(m.state.workspace.config.ai, { mode: "compatible-api", model: "fixture", endpoint: "https://model.example/v1" });
    m.pushState();
  });
  await page.locator("#ai-send").click();
  check(await page.locator("#settings-dialog").isVisible() &&
    (await page.locator("#api-secret-status").textContent()).includes("尚未保存") &&
    !await page.evaluate(() => window.__ATLAS_TEST__.messages.some(m => m.type === "ai-request")),
    "未保存密钥时明确引导设置，未发模型请求");
  await page.locator("#settings-dialog [data-close-dialog]").click();
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__, original = window.openidea.postMessage;
    m.state.capabilities.apiSecretSet = true;
    m.pushState();
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type !== "ai-request") return original.call(window.openidea, raw);
      m.heldAi = message;
      window.openidea.postMessage = original;
    };
  });
  await page.locator("#ai-send").click();
  check(await page.locator("#ai-send").isDisabled() &&
    (await page.locator("#ai-feedback").textContent()).includes("等待宿主"), "请求延迟时立即显示等待状态");
  await page.evaluate(() => {
    const m = window.__ATLAS_TEST__;
    m.emit({ requestId: m.heldAi.requestId, type: "ai-request", ok: false,
      error: { code: "AI_HTTP", message: "模型服务返回 HTTP 401" } });
  });
  check(await page.locator("#ai-send").isEnabled() &&
    (await page.locator("#ai-feedback").textContent()).includes("HTTP 401"), "请求失败后面板保留错误且可重试");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage.bind(window.openidea);
    memory.state.workspace.config.ai.mode = "host-agent";
    memory.pushState();
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (message.type !== "ai-request") return original(raw);
      memory.messages.push(message);
      const old = memory.state.graph.snapshotId, current = old + "-scope-evidence";
      memory.scopeOldSnapshot = old;
      memory.state.graph.snapshotId = current;
      const anchors = [0, 1].map(index => ({ ...structuredClone(memory.state.scopeSourceTemplate),
        snapshotId: current, path: "src/converter/part" + index + ".rs", symbol: "part" + index + ".rs", kind: "file",
        excerpt: "// 明确标记的合成UI原文证据\npub fn part" + index + "() {}" }));
      for (const [index, source] of anchors.entries()) memory.state.graph.nodes.push({
        id: "scope-file-" + index, name: "part" + index + ".rs", kind: "file", parentId: "scope-dir",
        packageId: source.package.id, qualifiedName: source.path, source, sourceEvidenceOnly: true, external: false
      });
      const scopeBinding = { scopes: [{ nodeId: "scope-dir", name: "converter", kind: "directory",
        path: "src/converter", packageId: "" }], selectedNodeIds: ["scope-dir"],
        filesDiscovered: 20, sourceFiles: 2, analyzedFiles: 0, evidenceFiles: 2, sampled: true,
        limitations: ["仅有界原文取样，未执行语法或关系分析"] };
      const request = { id: "scope-request", projectId: memory.state.projectId, graphSnapshotId: current,
        kind: message.payload.kind, question: message.payload.question, anchors, scopeBinding,
        status: "handed-off", createdAt: "2026-12-13", hostAgent: { taskId: "mock-only", mcpAvailable: false, contextReceived: false } };
      memory.state.workspace.requests.push(request); memory.state.workspace.revision++;
      memory.pushState();
      memory.emit({ requestId: message.requestId, type: message.type, ok: true,
        data: { request, projectId: memory.state.projectId, snapshotId: current, delivery: "host-prefill" } });
    };
  });
  await page.locator("#ai-send").click();
  await page.locator('.request-card[data-request-id="scope-request"]').waitFor();
  check(await page.locator("#ai-send").isEnabled() && !(await page.evaluate(() => document.getElementById("banner")?.textContent || "")).includes("过期"),
    "目录原文准备发布新快照后，原AI请求回执正确接收并结束提交状态");
  check((await page.locator("#ai-request-list").textContent()).includes("已解析 0") &&
    (await page.locator("#ai-request-list").textContent()).includes("部分取样"),
    "请求明确显示取样覆盖，原文不冒充完整分析");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.find(request => request.id === "scope-request");
    request.status = "completed"; request.resultId = "scope-result";
    memory.state.workspace.analyses.push({
      id: "scope-result", requestId: request.id, kind: request.kind, title: "合成目录解读",
      markdown: "此处仅为UI测试模拟结果。取样目录职责需用户核对。",
      anchors: structuredClone(request.anchors), scopeBinding: structuredClone(request.scopeBinding),
      graphSnapshotId: request.graphSnapshotId, origin: "host-agent", status: "saved", createdAt: request.createdAt
    });
    memory.state.workspace.revision++; memory.pushState();
  });
  const result = page.locator('[data-analysis-id="scope-result"]');
  await result.waitFor();
  check((await result.textContent()).includes("当前快照") && await result.locator(".analysis-anchors button").count() === 2,
    "解读绑定原目录并保留每条真实文件引用");
  const add = result.getByRole("button", { name: "添加到笔记", exact: true });
  check(await add.isDisabled(), "目录笔记必须明确选择源码引用，不自动拿第一份文件");
  await result.locator(".analysis-note-source").selectOption("1");
  await add.click();
  await page.locator("#note-title").waitFor();
  check((await page.locator("#note-body").inputValue()).includes("解读范围：converter"),
    "目录解读可形成保留范围说明的笔记草稿");
  check(await page.locator("#save-note").isEnabled(), "目录的明确引用草稿可以保存");
  await page.locator("#save-note").click();
  await page.waitForFunction(() => window.__ATLAS_TEST__.messages.some(message => message.type === "save-analysis-note"));
  check(await page.evaluate(() => {
    const message = window.__ATLAS_TEST__.messages.filter(message => message.type === "save-analysis-note").at(-1);
    return message.payload.sourceIndex === 1 && message.payload.analysisId === "scope-result" && !message.payload.anchor;
  }), "保存仅提交原解读和明确来源序号，来源由后端核验");
  await page.locator('[data-inspector="analysis"]').click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.globalConfig = { ...memory.state.workspace.config.ai, mode: "disabled" };
    memory.emit({ type: "global-ai-config", ok: true, data: { globalAiUpdate: {
      scope: "global", config: memory.globalConfig, configurationSaved: true, apiSecretSet: true
    } } });
  });
  check(await page.locator("#ai-send").isDisabled(), "目录能力不会绕过已经生效的关闭AI设置");
  await page.screenshot({ path: screenshots + "/ai-scope.png", fullPage: true });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, s = memory.state;
    s.analysisMode = "scope";
    s.analysisTask = { id: "recursive", mode: "scope", status: "completed",
      scope: { kind: "directory", path: "src", label: "src" },
      result: { completed: 20, total: 20, attempted: 20, unread: 0, retainedFiles: 20 } };
    s.analysisArchive = { taskId: "recursive", runId: "recursive", status: "completed",
      projectId: s.projectId, projectRoot: s.projectRoot, snapshotId: "archive-1", generation: 1,
      workingSnapshotId: s.graph.snapshotId, completed: 20, total: 20, retainedFiles: 20, errorCount: 2,
      usage: { maxFiles: 20 }, limits: { maxEdgeBytes: 100000000 } };
    s.graph.coverage.limitations = ["graph-byte-limit: maxEdgeBytes=4194304; observed>=5349271; budget exceeded (bytes)"];
    memory.pushState();
  });
  await page.locator('[data-inspector="source"]').click();
  const coverage = await page.evaluate(() => ["graph-nodes", "connection-status", "graph-archive-summary", "graph-info", "source-notice"]
    .map(id => document.getElementById(id).textContent));
  check(coverage[0].includes("已归档") && coverage[1].includes("20 / 20") &&
    coverage[2].includes("2 条诊断") && coverage[3].includes("本批工作窗口受限") &&
    coverage[4].includes("归档范围"),
    "递归目录归档后子目录、源码提示、关系预算和诊断分别反映真实状态");
}
