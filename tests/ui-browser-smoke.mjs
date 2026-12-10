/**
 * 隔离浏览器交互验证。使用明确标记的合成夹具与内存宿主，不安装插件、不调用模型。
 * 运行：ATLAS_PLAYWRIGHT_MODULE=<已有 playwright 入口> ATLAS_BROWSER_EXECUTABLE=<已有 Chrome> bun tests/ui-browser-smoke.mjs
 */
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { makeFixture } from "./ui-fixture.js";

const { chromium } = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
const root = fileURLToPath(new URL("../web/", import.meta.url));
const allowed = new Set(["index.html", "atlas.js", "atlas-core.js", "atlas-transport.js", "atlas-markdown.js", "vendor/marked.esm.js", "atlas.css", "icon.svg"]);
const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch(request) {
  const name = new URL(request.url).pathname.slice(1) || "index.html";
  if (!allowed.has(name)) return new Response("Not found", { status: 404 });
  return new Response(Bun.file(root + name));
}});
const origin = server.url.toString();
const browser = await chromium.launch({ headless: true, ...(process.env.ATLAS_BROWSER_EXECUTABLE ?
  { executablePath: process.env.ATLAS_BROWSER_EXECUTABLE } : {}) });
const errors = [], screenshots = process.env.ATLAS_UI_SCREENSHOTS || "/tmp/atlas-ui-qa";
await mkdir(screenshots, { recursive: true });
let checks = 0;
const check = (condition, description) => { assert.ok(condition, description); checks++; console.log("PASS " + description); };
const createPage = async (options = {}) => {
  const context = await browser.newContext({ viewport: { width: 1360, height: 900 }, ...options });
  const page = await context.newPage();
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/*", route => route.request().url().startsWith(origin) ? route.continue() : route.abort());
  return page;
};
const includes = async (page, id, expected) => {
  await page.waitForFunction(([id, value]) => document.getElementById(id)?.textContent.includes(value), [id, expected]);
  return true;
};

/** 本轮仅验证 Agent 交接接收、错误保留与地址配置；可用同一夹具单独运行。 */
async function verifyAgentResultFlow(page) {
  await page.locator('[data-inspector="analysis"]').click();
  await page.locator("#ai-question").fill("接收任务一：解释索引失败路径");
  await page.locator("#ai-send").click();
  await includes(page, "ai-request-list", "已交给 IDE Agent");
  const first = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.requests.at(-1)));
  await page.locator("#ai-question").fill("接收任务二：解释保存模块职责");
  await page.locator("#ai-send").click();
  const second = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.requests.at(-1)));
  const card = id => page.locator('.request-card[data-request-id="' + id + '"]');
  check(first.id !== second.id && (await card(first.id).textContent()).includes(first.question) &&
    (await card(second.id).textContent()).includes(second.id.slice(-10)) &&
    (await card(second.id).textContent()).includes("尚未收到结果"),
    "交接卡片区分问题、时间和任务ID，对话结束不伪称Atlas已收到结果");
  await page.evaluate(id => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.find(item => item.id === id);
    request.hostAgent = { taskId: "fixture-task", mcpAvailable: false, contextReceived: true };
    memory.state.hostReceivers = { [id]: { status: "paused" } }; memory.pushState();
  }, second.id);
  check((await card(second.id).textContent()).includes("自动检查已暂停") &&
    (await card(second.id).textContent()).includes("已读取此任务") &&
    !(await card(second.id).textContent()).includes("正在生成"),
    "结果轮询暂停与上下文已读取分别说明，不把Agent推断为失败或运行中");
  await card(first.id).getByRole("button", { name: "检查结果", exact: true }).click();
  await includes(page, "toast-region", "尚未找到任务结果");
  check(await page.evaluate(id => window.__ATLAS_TEST__.state.workspace.requests.find(item => item.id === id).status === "handed-off", first.id),
    "检查缺失结果保留交接状态，不伪造完成");
  await card(first.id).getByRole("button", { name: "接收结果", exact: true }).click();
  check((await page.locator("#ai-result-request-id").textContent()) === first.id &&
    (await page.locator("#ai-result-snapshot").textContent()) === first.graphSnapshotId &&
    await page.locator("#confirm-ai-result").isDisabled(),
    "手动接收弹窗明确绑定原请求和原快照，空输入不可提交");
  await page.locator("#ai-result-content").fill("任务一尚未提交的输入");
  await page.locator("#ai-result-dialog [data-close-dialog]").click();
  await card(second.id).getByRole("button", { name: "接收结果", exact: true }).click();
  check(await page.locator("#ai-result-content").inputValue() === "", "不同任务的JSON草稿彼此隔离");
  await page.locator("#ai-result-content").fill("任务二草稿");
  await page.locator("#ai-result-dialog [data-close-dialog]").click();
  await card(first.id).getByRole("button", { name: "接收结果", exact: true }).click();
  check(await page.locator("#ai-result-content").inputValue() === "任务一尚未提交的输入", "关闭再打开接收弹窗可恢复该任务草稿");
  await page.locator("#ai-result-content").fill("{invalid");
  await page.locator("#confirm-ai-result").click();
  await includes(page, "ai-result-status", "输入已保留");
  check(await page.locator("#ai-result-dialog").isVisible() && await page.locator("#ai-result-content").inputValue() === "{invalid",
    "无效结果由后端拒绝，弹窗和原文保留");
  const beforeOversize = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(item => item.type === "ai-import-result").length);
  await page.locator("#ai-result-content").fill("界".repeat(350000));
  await page.locator("#confirm-ai-result").click();
  await includes(page, "ai-result-status", "1 MiB");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(item => item.type === "ai-import-result").length) === beforeOversize,
    "手动结果按UTF-8限制1MiB，超限不发送请求");
  const legacyResult = JSON.stringify({ title: "旧Agent结果已接收", markdown: "索引失败时保留上下文。<svg onload=alert(1)>", citations: [] });
  await page.locator("#ai-result-content").fill(legacyResult);
  check(!(await page.locator("#ai-result-status").textContent()).includes("超过"), "修正超限输入后及时清除已失效的局部错误提示");
  await page.screenshot({ path: screenshots + "/agent-result-dialog.png", fullPage: true });
  await page.evaluate(() => { window.__ATLAS_TEST__.failNext = "ai-import-result"; });
  await page.locator("#confirm-ai-result").click();
  await includes(page, "ai-result-status", "输入已保留");
  check(await page.locator("#ai-result-content").inputValue() === legacyResult, "保存失败保留完整Agent JSON，可明确重试");
  await page.locator("#confirm-ai-result").click();
  await page.locator("#ai-result-dialog").waitFor({ state: "hidden" });
  await includes(page, "analysis-list", "旧Agent结果已接收");
  check(await page.evaluate(({ id, raw }) => {
    const memory = window.__ATLAS_TEST__, sent = memory.messages.filter(item => item.type === "ai-import-result").at(-1);
    return sent.payload.requestId === id && sent.payload.resultText === raw &&
      sent.payload.projectId === memory.state.workspace.config.projectId && Number.isInteger(sent.payload.expectedRevision) &&
      !Object.hasOwn(sent.payload, "expectedSnapshotId") &&
      memory.state.workspace.requests.find(item => item.id === id).status === "completed" &&
      memory.state.workspace.analyses.some(item => item.requestId === id && item.graphSnapshotId === memory.state.graph.snapshotId);
  }, { id: first.id, raw: legacyResult }) && await page.evaluate(() => window.__ATLAS_TEST__.dialogs === 0),
    "接收原JSON并经完整state确认落盘，绑定原任务且原始HTML不执行");
  await page.locator("#refresh").click();
  await includes(page, "analysis-list", "旧Agent结果已接收");
  check((await card(first.id).textContent()).includes("已回写") &&
    await card(first.id).getByRole("button", { name: "接收结果", exact: true }).count() === 0,
    "已保存结果可经状态刷新恢复，完成任务不再提供重复接收入口");
  await page.evaluate(() => { window.__ATLAS_TEST__.nextResultCheck = "pending"; });
  await card(second.id).getByRole("button", { name: "检查结果", exact: true }).click();
  await includes(page, "toast-region", "当前仍在检查任务结果");
  check(await page.evaluate(id => window.__ATLAS_TEST__.state.workspace.requests.find(item => item.id === id).status === "handed-off", second.id),
    "后端pending检查不会把任务提前标为已完成");
  await page.evaluate(id => {
    window.__ATLAS_TEST__.resultFiles[id] = JSON.stringify({ title: "从项目结果文件接收", markdown: "保存模块的职责已核对。", citations: [] });
  }, second.id);
  await card(second.id).getByRole("button", { name: "检查结果", exact: true }).click();
  await includes(page, "analysis-list", "从项目结果文件接收");
  check((await card(second.id).textContent()).includes("已回写") &&
    await page.evaluate(id => window.__ATLAS_TEST__.messages.some(item => item.type === "ai-check-result" &&
      item.payload.requestId === id && !Object.hasOwn(item.payload, "expectedSnapshotId")), second.id),
    "检查结果使用正式项目绑定命令，成功state更新任务和解读列表");
  await page.screenshot({ path: screenshots + "/agent-results-accepted.png", fullPage: true });
  await page.locator("#settings-open").click();
  await page.locator("#config-mode").selectOption("compatible-api");
  await page.locator("#config-endpoint").fill("https://example.invalid/v1/responses");
  await page.locator("#config-model").fill("fixture-responses-model");
  check((await page.locator("#api-config").textContent()).includes("模型 API 地址") &&
    (await page.locator("#api-endpoint-help").textContent()).includes("/v1/chat/completions") &&
    (await page.locator("#api-endpoint-help").textContent()).includes("/v1/responses"),
    "设置同时说明Chat Completions与Responses地址");
  await page.screenshot({ path: screenshots + "/responses-api-settings.png", fullPage: true });
  await page.locator("#save-config").click();
  await page.locator("#settings-dialog").waitFor({ state: "hidden" });
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.endpoint === "https://example.invalid/v1/responses") &&
    await page.locator("#ai-send").textContent() === "AI 解读",
    "Responses地址可通过前端校验保存，兼容API按钮保留AI解读文案");
}


/** Markdown 预览的定向回归；复用真实前端与内存宿主，不调用模型或外部网站。 */
async function verifyMarkdownPreview(page) {
  const externalRequests = [];
  page.on("request", request => {
    if (!request.url().startsWith(origin)) externalRequests.push(request.url());
  });
  const tick = String.fromCharCode(96), fence = tick.repeat(3);
  const code = "impl Verified {\n    fn row(&self) -> &PgRow { &self.row }\n}\n// " + "long_source_identifier_".repeat(35);
  const markdown = [
    "### 源码事实", "",
    tick + "impl Verified" + tick + " 定义了 **两个方法**，通过 " + tick + "&self" + tick + " 借用实例。",
    "这是 *语法候选*，~~旧结论~~需要重新核对。", "",
    "实体：&amp; &lt; &gt; &copy; &#x4E2D; &amp;lt; &#38;amp; \\&amp;",
    "代码实体原样：" + tick + "&amp; <T>" + tick + "。", "",
    "> 返回值来自当前实例。", "",
    "- 方法职责", "  - 读取原行", "  - 读取策略", "",
    "3. 检查入口", "4. 核对返回值", "",
    "- [x] 已阅读", "- [ ] 待验证", "",
    fence + "rust", code, fence, "",
    "| 方法 | 类型 | 调用方 | 来源 | 版本 | 条件 | 证据 |",
    "| :--- | --- | --- | --- | --- | --- | ---: |",
    "| " + ["row", "PgRow", "Verified", "workspace", "snapshot", "readonly", "confirmed"].map(value =>
      tick + value.repeat(14) + tick).join(" | ") + " |", "",
    "---", "",
    "[API 文档](https://docs.rs/atlas-fixture/latest/?a=1&amp;b=2)", "",
    "[参考链接][guide]", "",
    "[guide]: https://docs.rs/atlas-reference/latest/ \"参考文档\"", "",
    "<https://example.invalid/atlas-angle?a=1&amp;b=2>", "",
    "https://example.invalid/atlas-bare?a=1&amp;b=2", "",
    "[邮件](mailto:reader@example.invalid)",
    "[相对路径](../src/lib.rs)",
    "[本地路径](file:///tmp/atlas-preview-fixture.rs)", "",
    "![流程图](https://images.example.invalid/atlas-preview-fixture.png)", "",
    "<b>原始标签</b>", ""
  ].join("\n");
  const stored = await page.evaluate(markdown => {
    const memory = window.__ATLAS_TEST__, source = memory.state.graph.nodes.find(node => node.id === "build").source;
    const analysis = { id: "fixture-markdown-preview", requestId: "fixture-markdown-request", kind: "explain",
      title: "Verified 的原行引用与策略指纹读取", markdown, anchors: [structuredClone(source)],
      graphSnapshotId: memory.state.graph.snapshotId, origin: "fixture", status: "saved", createdAt: "2026-12-10T20:07:00Z" };
    memory.state.workspace.analyses = [analysis];
    memory.state.workspace.view = { ...memory.state.workspace.view, selectedNode: "build", focusedNode: null,
      expanded: ["root", "pkg", "lib", "index"], tab: "map", panelWidths: { navigation: 260, inspector: 380 } };
    memory.pushState();
    return JSON.stringify(analysis);
  }, markdown);
  await page.locator("#restore-view").click();
  await page.locator('[data-tab="map"]').click();
  await page.locator('[data-inspector="analysis"]').click();
  await includes(page, "analysis-list", "Verified 的原行引用");
  const preview = page.locator("#analysis-list .analysis-markdown");
  check(await preview.locator("h3").textContent() === "源码事实" &&
    await preview.locator("strong").textContent() === "两个方法" &&
    await preview.locator("code").filter({ hasText: "impl Verified" }).count() >= 1 &&
    !(await preview.textContent()).includes("### 源码事实"),
    "已有解读默认显示标题、强调和行内代码，不再显示Markdown格式标记");
  check(await preview.locator("em").textContent() === "语法候选" &&
    await preview.locator("del").textContent() === "旧结论" &&
    await preview.locator("blockquote").textContent().then(text => text.includes("返回值来自当前实例")) &&
    await preview.locator("ul ul li").count() === 2 &&
    await preview.locator("ol").getAttribute("start") === "3" &&
    await preview.locator("hr").count() === 1,
    "引用、嵌套列表、指定起点的编号列表和分隔线保持Markdown结构");
  check(await preview.locator('input[type="checkbox"]').count() === 2 &&
    await preview.locator('input[type="checkbox"]').evaluateAll(nodes =>
      nodes.every(node => node.disabled) && nodes[0].checked && !nodes[1].checked),
    "任务列表只读显示已完成和未完成状态，不变成可编辑配置");
  const rendered = await preview.textContent();
  check(rendered.includes("实体：& < > © 中 &lt; &amp; &amp;") &&
    await preview.locator("code").filter({ hasText: "&amp; <T>" }).count() === 1,
    "普通文字字符实体只解码一次，代码中的实体保持原样");
  check((await preview.locator("pre code").textContent()).includes(code),
    "代码块保留原始换行、缩进、Rust借用符号与长行");
  check(await preview.locator("table thead th").count() === 7 &&
    await preview.locator("table tbody td").count() === 7,
    "Markdown表格按表头和正文单元格预览");
  check((await preview.textContent()).includes("<b>原始标签</b>") &&
    await preview.locator("b, img, iframe, object, script").count() === 0 &&
    externalRequests.length === 0 &&
    await page.evaluate(() => window.__ATLAS_TEST__.dialogs === 0),
    "原始HTML按文字保留，图片不触发自动资源请求");
  check((await preview.textContent()).includes("流程图") &&
    await preview.locator('a[href^="mailto:"],a[href^="file:"],a[href^="../"]').count() === 0,
    "图片有可读说明，不支持的邮件、本地与相对地址不激活导航");
  check(await preview.getByRole("link", { name: "参考链接", exact: true }).getAttribute("href") ===
    "https://docs.rs/atlas-reference/latest/" && !(await preview.textContent()).includes("[guide]:"),
    "参考式链接正确预览，参考定义不作为正文重复显示");
  const autoLinks = await preview.locator("a").evaluateAll(links =>
    links.map(link => ({ href: link.getAttribute("href"), label: link.textContent })));
  check(["https://example.invalid/atlas-angle?a=1&amp;b=2", "https://example.invalid/atlas-bare?a=1&amp;b=2"]
    .every(url => autoLinks.some(link => link.href === url && link.label === url)),
    "尖括号与裸URL自动链接保留字面实体，不改写目标参数或显示值");
  const urlBefore = page.url();
  await preview.getByRole("link", { name: "API 文档", exact: true }).click();
  await page.waitForFunction(() => window.__ATLAS_TEST__.messages.some(message => message.type === "open-external-link"));
  check(await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, message = memory.messages.find(item => item.type === "open-external-link");
    return message.payload.url === "https://docs.rs/atlas-fixture/latest/?a=1&b=2" &&
      message.payload.projectId === memory.state.workspace.config.projectId;
  }) && page.url() === urlBefore && externalRequests.length === 0,
    "用户点击HTTP链接通过项目绑定宿主消息打开，不导航或加载iframe页面");
  await page.locator("#refresh").click();
  await includes(page, "analysis-list", "Verified 的原行引用");
  check(await preview.locator("h3").textContent() === "源码事实" &&
    await page.evaluate(stored => JSON.stringify(window.__ATLAS_TEST__.state.workspace.analyses[0]) === stored, stored) &&
    (await page.locator("#analysis-list .analysis-meta").textContent()).includes("当前快照"),
    "状态刷新仍显示预览，原始Markdown、来源锚点和快照信息保持不变");

  await page.setViewportSize({ width: 920, height: 900 });
  await page.waitForFunction(() => document.querySelector("#inspector").getBoundingClientRect().width <= 420);
  const withinPanel = () => page.evaluate(() => {
    const preview = document.querySelector("#analysis-list .analysis-markdown");
    const panel = document.querySelector("#analysis-panel");
    const root = document.documentElement;
    const pre = preview.querySelector("pre");
    const table = preview.querySelector(".markdown-table");
    return root.scrollWidth <= root.clientWidth + 1 && panel.scrollWidth <= panel.clientWidth + 1 &&
      pre.scrollWidth > pre.clientWidth && ["auto", "scroll"].includes(getComputedStyle(pre).overflowX) &&
      table.scrollWidth > table.clientWidth && ["auto", "scroll"].includes(getComputedStyle(table).overflowX);
  });
  check(await withinPanel(), "窄侧栏的长代码和宽表格在局部滚动，整页和阅读面板不横向溢出");
  await preview.locator("h3").scrollIntoViewIfNeeded();
  await page.screenshot({ path: screenshots + "/markdown-preview-light.png", fullPage: true });
  await preview.locator(".markdown-table").scrollIntoViewIfNeeded();
  await page.screenshot({ path: screenshots + "/markdown-table-light.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.waitForFunction(() => document.documentElement.dataset.theme === "dark");
  check(await withinPanel() && await preview.locator("h3").evaluate(node => {
    const style = getComputedStyle(node);
    return style.color !== "rgba(0, 0, 0, 0)" && style.visibility === "visible";
  }), "暗主题保持预览内容与局部滚动布局");
  await preview.locator("h3").scrollIntoViewIfNeeded();
  await page.screenshot({ path: screenshots + "/markdown-preview-dark.png", fullPage: true });
}

try {
  const empty = await createPage();
  await empty.goto(origin);
  await includes(empty, "banner", "未连接");
  check(await empty.locator(".graph-node").count() === 0, "静态页面不生成演示结果");
  check(await empty.locator("#empty-analyze").isDisabled(), "无宿主时分析按钮准确禁用");
  await empty.screenshot({ path: screenshots + "/empty.png", fullPage: true });
  await empty.close();

  const page = await createPage();
  await page.addInitScript(fixture => {
    const memory = {
      state: fixture, messages: [], callbacks: [], holdNote: false, holdSelect: false, pendingNotes: [], pendingSelect: [],
      failNext: null, staleNext: null, stalePreviewNext: false, windowError: null, resultFiles: {}, nextResultCheck: null, exports: [], imported: [], secretSet: false, dialogs: 0, transfers: new Map()
    };
    const copy = value => structuredClone(value);
    const emit = message => memory.callbacks.forEach(callback => callback(JSON.stringify(message)));
    const respond = (message, data, type = message.type) => queueMicrotask(() => emit({
      requestId: message.requestId, type, ok: true, data: copy(data)
    }));
    const stateResponse = message => respond(message, memory.state);
    const receiveResult = (requestId, raw) => {
      const request = memory.state.workspace.requests.find(item => item.id === requestId);
      if (!request || request.status !== "handed-off") throw new Error("该任务已不处于接收状态。");
      if (request.graphSnapshotId !== memory.state.graph.snapshotId) throw new Error("原任务源码快照已变化，请重新发起解读。");
      const result = JSON.parse(raw.replace(/^```(?:json)?\s*([\s\S]*?)\s*```$/i, "$1"));
      if (typeof result.title !== "string" || typeof result.markdown !== "string") throw new Error("结果缺少 title 或 markdown。");
      const analysis = { id: "fixture-result-" + request.id, requestId: request.id, kind: request.kind,
        title: result.title, markdown: result.markdown, anchors: copy(request.anchors), graphSnapshotId: request.graphSnapshotId,
        status: "saved", origin: "host-agent", createdAt: new Date().toISOString() };
      request.status = "completed"; request.resultId = analysis.id; request.error = null;
      memory.state.workspace.analyses.push(analysis); memory.state.workspace.revision++;
      return { request, analysis };
    };
    const saveNote = message => {
      const payload = message.payload, node = memory.state.graph.nodes.find(n => n.id === payload.nodeId);
      let note = memory.state.workspace.notes.find(n => n.id === payload.noteId);
      if (!note) {
        note = { id: "fixture-note-" + memory.state.workspace.notes.length, title: "", author: "", scope: payload.scope,
          status: "", tags: [], revisions: [], bindings: [], createdAt: payload.createdAt, updatedAt: payload.createdAt };
        memory.state.workspace.notes.push(note);
      }
      note.title = payload.title; note.author = payload.author; note.status = payload.status; note.tags = payload.tags;
      note.updatedAt = payload.createdAt;
      const rev = { id: "fixture-rev-" + note.revisions.length, body: payload.body, createdAt: payload.createdAt, origin: "manual" };
      note.revisions.push(rev);
      note.bindings.push({ id: "fixture-binding-" + note.bindings.length, anchor: copy(node.source), revisionId: rev.id,
        migratedFrom: null, confirmedAt: payload.createdAt });
      memory.state.workspace.revision++;
      stateResponse(message);
    };
    memory.completeNote = () => { memory.holdNote = false; saveNote(memory.pendingNotes.shift()); };
    memory.pushState = () => emit({ requestId: null, type: "state", ok: true, data: copy(memory.state) });
    memory.emit = emit;
    memory.applyTheme = theme => memory.themeCallback?.(theme);
    window.__ATLAS_TEST__ = memory;
    window.alert = () => { memory.dialogs++; };
    window.openidea = {
      theme: { dark: false, vars: {} },
      onThemeChange: callback => { memory.themeCallback = callback; },
      onMessage: callback => { memory.callbacks.push(callback); },
      postMessage: raw => {
        const message = JSON.parse(raw), payload = message.payload;
        memory.messages.push(message);
        if (message.type === "transport-chunk") {
          const transfer = memory.transfers.get(payload.transferId) || [];
          transfer[payload.index] = payload.chunk; memory.transfers.set(payload.transferId, transfer);
          if (transfer.filter(value => typeof value === "string").length === payload.total) {
            memory.transfers.delete(payload.transferId); window.openidea.postMessage(transfer.join(""));
          }
          return;
        }
        const sourceBound = new Set(["select-node", "open-source", "semantic", "expand-dependency", "save-note", "migrate-note", "save-reading", "save-view", "ai-request"]);
        if (message.type !== "ready" && payload.projectId !== memory.state.workspace.config.projectId ||
          sourceBound.has(message.type) && payload.expectedSnapshotId !== memory.state.graph.snapshotId) {
          queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: false,
            error: { code: "CONTEXT_FIXTURE_REJECTION", message: "请求项目或源码快照不匹配。" } }));
          return;
        }
        if (memory.staleNext === message.type) {
          memory.staleNext = null; memory.state.status = "stale";
          queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: false,
            error: { code: "STALE_SOURCE", message: "项目有源码更新，请先重新分析。" } }));
          return;
        }
        if (memory.failNext === message.type) {
          memory.failNext = null;
          queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: false,
            error: { code: "FIXTURE_SAVE_FAILURE", message: "测试失败：保存未完成，输入保留。" } }));
          return;
        }
        switch (message.type) {
          case "ready": stateResponse(message); break;
          case "refresh":
            if (memory.state.status === "stale") memory.state.status = "partial";
            stateResponse(message); break;
          case "select-node": {
            const node = memory.state.graph.nodes.find(n => n.id === payload.nodeId);
            const data = { node, source: { text: node?.source?.excerpt || "", path: node?.source?.path || "",
              range: node?.source?.range, available: Boolean(node?.source), historical: false },
              notes: memory.state.workspace.notes, analyses: memory.state.workspace.analyses };
            if (memory.stalePreviewNext) {
              memory.stalePreviewNext = false; memory.state.status = "stale"; memory.pushState();
              data.source.available = false; data.source.historical = true;
            }
            if (memory.holdSelect) memory.pendingSelect.push({ message, data });
            else respond(message, data);
            break;
          }
          case "save-note":
            if (memory.holdNote) memory.pendingNotes.push(message); else saveNote(message);
            break;
          case "migrate-note": {
            const note = memory.state.workspace.notes.find(n => n.id === payload.noteId);
            const node = memory.state.graph.nodes.find(n => n.id === payload.nodeId);
            note.bindings.push({ id: "migrated-fixture-" + note.bindings.length, anchor: copy(node.source),
              revisionId: note.revisions.at(-1).id, migratedFrom: note.bindings.at(-1).id, confirmedAt: payload.createdAt });
            memory.state.workspace.revision++; stateResponse(message); break;
          }
          case "save-reading": {
            const index = memory.state.workspace.readings.findIndex(r => r.id === payload.record.id);
            if (index < 0) memory.state.workspace.readings.push(copy(payload.record));
            else memory.state.workspace.readings[index] = copy(payload.record);
            memory.state.workspace.revision++; stateResponse(message); break;
          }
          case "save-view": memory.state.workspace.view = copy(payload.view); memory.state.workspace.revision++; stateResponse(message); break;
          case "save-config": memory.state.workspace.config = copy(payload.config); memory.state.workspace.revision++; stateResponse(message); break;
          case "set-secret": memory.secretSet = true; respond(message, { stored: true }); break;
          case "set-window-mode":
            if (memory.windowError) queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: false,
              error: { code: memory.windowError, message: memory.windowError === "WINDOW_MODE_UNAVAILABLE" ?
                "当前宿主不支持原生独立工具窗口，请使用支持该能力的 OpenIDEA。" : "请在 Atlas 插件权限中授权 ide.commands。" } }));
            else respond(message, { projectId: payload.projectId, mode: payload.mode, status: "requested",
              message: payload.mode === "window" ? "已请求宿主打开独立窗口。" : "已请求宿主停靠窗口。" });
            break;
          case "ai-request": {
            const request = { id: "fixture-ai-" + memory.state.workspace.requests.length, projectId: memory.state.workspace.config.projectId,
              kind: payload.kind, question: payload.question, graphSnapshotId: memory.state.graph.snapshotId,
              anchors: payload.nodeIds.map(id => memory.state.graph.nodes.find(n => n.id === id).source),
              status: "handed-off", createdAt: payload.createdAt, resultId: null, error: null };
            memory.state.workspace.requests.push(request);
            respond(message, { request, projectId: request.projectId, snapshotId: request.graphSnapshotId, delivery: "host-prefill" });
            break;
          }
          case "ai-import-result": case "ai-check-result": {
            try {
              if (message.type === "ai-check-result") {
                const pending = memory.nextResultCheck === "pending"; memory.nextResultCheck = null;
                if (pending || !memory.resultFiles[payload.requestId]) {
                  respond(message, { ...memory.state, resultCheck: { status: pending ? "pending" : "missing",
                    message: pending ? "当前仍在检查任务结果。" : "尚未找到任务结果，可稍后再检查或手动接收。" } });
                  break;
                }
              }
              const result = receiveResult(payload.requestId, message.type === "ai-import-result" ? payload.resultText : memory.resultFiles[payload.requestId]);
              respond(message, { ...memory.state, ...result, ...(message.type === "ai-check-result" ?
                { resultCheck: { status: "accepted", message: "已接收并保存任务结果。" } } : {}) });
            } catch (error) {
              queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: false,
                error: { code: "INVALID_AI_RESULT", message: error.message } }));
            }
            break;
          }
          case "ai-cancel": {
            const request = memory.state.workspace.requests.find(r => r.id === payload.requestId);
            request.status = "cancelled"; respond(message, { request }); break;
          }
          case "export": respond(message, { filename: "atlas-fixture-export.json", content: JSON.stringify(memory.state.workspace) }); break;
          case "import": memory.imported.push(payload.bundle); memory.state.workspace.revision++; stateResponse(message); break;
          case "expand-dependency": case "semantic": stateResponse(message); break;
          default: respond(message, {}); break;
        }
      },
      saveFile: async data => { memory.exports.push(data); return "/test/export.json"; },
      openFile: async () => ({ name: "fixture-export.json", data: new TextEncoder().encode(memory.importFileContent || JSON.stringify(memory.state.workspace)) })
    };
  }, makeFixture());
  await page.goto(origin);
  await includes(page, "project-name", "atlas-ui-fixture");
  if (process.env.ATLAS_UI_ONLY === "markdown") {
    await verifyMarkdownPreview(page);
  } else {
  check(await page.locator("#overview-content").isVisible(), "真实state契约渲染总览与部分覆盖");
  check((await page.locator("#coverage-detail").textContent()).includes("4 / 5"), "覆盖范围如实显示");
  await page.screenshot({ path: screenshots + "/overview-light.png", fullPage: true });
  await page.locator("#open-window").click();
  await includes(page, "toast-region", "已请求宿主打开独立窗口");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.some(message => message.type === "set-window-mode" &&
    message.payload.mode === "window" && message.payload.projectId === "ui-test-project")), "独立窗口入口发送正式项目绑定命令且只宣告已请求");
  await page.locator("#dock-window").click();
  await includes(page, "toast-region", "已请求宿主停靠窗口");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.some(message => message.type === "set-window-mode" &&
    message.payload.mode === "dockPinned")), "停靠入口独立可用，不依赖前端猜测原生窗口状态");
  await page.evaluate(() => { window.__ATLAS_TEST__.windowError = "WINDOW_MODE_UNAVAILABLE"; });
  await page.locator("#open-window").click();
  await includes(page, "banner", "当前 OpenIDEA 不支持插件独立窗口");
  check((await page.locator("#banner-text").textContent()).includes("不支持") &&
    !(await page.locator("#banner").getAttribute("class")).includes("error") &&
    await page.locator("#open-window").isDisabled() && !(await page.locator("#dock-window").isDisabled()),
    "旧IDE窗口能力缺失显示中性说明，仅禁用独立窗口入口");
  await page.evaluate(() => { window.__ATLAS_TEST__.windowError = "PERMISSION_DENIED"; });
  await page.locator("#dock-window").click();
  await includes(page, "banner", "ide.commands");
  check((await page.locator("#banner-text").textContent()).includes("PERMISSION_DENIED"), "窗口权限拒绝显示宿主错误与可执行说明");
  await page.evaluate(() => { window.__ATLAS_TEST__.windowError = null; });
  await page.locator("#banner-dismiss").click();

  await page.locator('[data-tab="map"]').click();
  check(await page.locator('.node-select').filter({ hasText: "emit" }).count() === 0, "外部依赖初始折叠");

  check(await page.locator('.navigation-group[data-section="dependencies"]').evaluate(el => !el.open) &&
    await page.locator('.navigation-group[data-section="workspace"]').evaluate(el => el.open),
    "源码与第三方依赖分区清楚，依赖导航默认收起");
  check(await page.locator('.node-item[data-node-id="index"] .node-kind-icon svg').count() === 1 &&
    (await page.locator('.node-item[data-node-id="index"] .node-type').textContent()) === "模块" &&
    (await page.locator('.node-item[data-node-id="index"] .node-location').textContent()).includes("src/lib.rs"),
    "导航提供图标、中文类型和源码路径，不再依赖单字母图标");
  await page.locator('.navigation-group[data-section="dependencies"] > summary').click();
  check((await page.locator('.node-item[data-node-id="dep"] .node-location').textContent()).includes("0.4.0") &&
    (await page.locator('.node-item[data-node-id="dep"] .node-type').textContent()) === "外部包",
    "依赖导航明确显示外部包与具体版本");
  await page.screenshot({ path: screenshots + "/navigation-dependencies-light.png", fullPage: true });
  await page.locator('.navigation-group[data-section="dependencies"] > summary').click();
  const noOverlap = () => page.evaluate(() => {
    const info = document.querySelector("#graph-info").getBoundingClientRect();
    const legend = document.querySelector(".graph-legend").getBoundingClientRect();
    const viewport = document.querySelector("#graph-viewport").getBoundingClientRect();
    return info.bottom <= legend.top + .5 && legend.bottom <= viewport.top + .5;
  });
  check(await noOverlap(), "图例和统计分行占位，完整位于画布上方而不遮挡文字");
  const resizePanel = async (name, delta) => {
    const box = await page.locator("#" + name + "-splitter").boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + Math.min(60, box.height / 2));
    await page.mouse.down(); await page.mouse.move(box.x + box.width / 2 + delta, box.y + Math.min(60, box.height / 2), { steps: 4 }); await page.mouse.up();
  };
  const nativeBeforeResize = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => ["select-node", "open-source"].includes(m.type)).length);
  await resizePanel("navigation", 70); await resizePanel("inspector", -80);
  check(Math.abs(Number(await page.locator("#navigation-splitter").getAttribute("aria-valuenow")) - 330) < 2 &&
    Math.abs(Number(await page.locator("#inspector-splitter").getAttribute("aria-valuenow")) - 460) < 2 &&
    await page.evaluate(() => document.querySelector("#graph-viewport").getBoundingClientRect().width >= 320),
    "左右分隔条分别调整面板，保留地图最小可读宽度");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => ["select-node", "open-source"].includes(m.type)).length) === nativeBeforeResize,
    "拖动面板边界不误触节点导航");
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  const preferredWidths = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view.panelWidths));
  await page.locator("#navigation-splitter").focus(); await page.keyboard.press("Home");
  await page.locator("#inspector-splitter").focus(); await page.keyboard.press("End");
  check(Number(await page.locator("#navigation-splitter").getAttribute("aria-valuenow")) === 220 &&
    Number(await page.locator("#inspector-splitter").getAttribute("aria-valuenow")) <= 720,
    "键盘Home/End调整宽度且不突破约定上下限");
  await page.locator("#restore-view").click();
  check(Number(await page.locator("#navigation-splitter").getAttribute("aria-valuenow")) === preferredWidths.navigation &&
    Number(await page.locator("#inspector-splitter").getAttribute("aria-valuenow")) === preferredWidths.inspector,
    "手动面板宽度随保存视图往返恢复");
  const splitter = await page.locator("#navigation-splitter").boundingBox();
  await page.mouse.move(splitter.x + 3, splitter.y + 50); await page.mouse.down(); await page.mouse.move(splitter.x + 50, splitter.y + 50);
  await page.keyboard.press("Escape"); await page.mouse.up();
  check(Number(await page.locator("#navigation-splitter").getAttribute("aria-valuenow")) === preferredWidths.navigation,
    "取消面板拖动恢复按下前宽度，释放后不会留下幽灵拖动");
  await page.setViewportSize({ width: 900, height: 900 });
  await page.waitForFunction(() => document.querySelector("#graph-viewport").getBoundingClientRect().width >= 319);
  check(await page.evaluate(() => document.querySelector("#graph-viewport").getBoundingClientRect().width >= 319),
    "收窄桌面窗口时临时收敛面板宽度并保留地图空间");
  await page.setViewportSize({ width: 390, height: 844 });
  check(await page.locator("#navigation-splitter").isHidden() && await page.locator("#inspector-splitter").isHidden(),
    "窄屏堆叠布局隐藏无效的横向调宽手柄");
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  check(await page.evaluate(previous => JSON.stringify(window.__ATLAS_TEST__.state.workspace.view.panelWidths) === JSON.stringify(previous), preferredWidths),
    "窄屏保存不覆盖桌面宽度偏好");
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.waitForFunction(widths => Number(document.querySelector("#navigation-splitter").getAttribute("aria-valuenow")) === widths.navigation && Number(document.querySelector("#inspector-splitter").getAttribute("aria-valuenow")) === widths.inspector, preferredWidths);
  check(Number(await page.locator("#navigation-splitter").getAttribute("aria-valuenow")) === preferredWidths.navigation &&
    Number(await page.locator("#inspector-splitter").getAttribute("aria-valuenow")) === preferredWidths.inspector,
    "扩大窗口恢复原先的左右宽度");
  await page.locator("#navigation-splitter").dblclick(); await page.locator("#inspector-splitter").dblclick();
  check(Number(await page.locator("#navigation-splitter").getAttribute("aria-valuenow")) === 260 &&
    Number(await page.locator("#inspector-splitter").getAttribute("aria-valuenow")) === 380,
    "双击分隔条可恢复左右默认宽度");
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    for (let n = 0; n < 24; n++) {
      graph.nodes.push({ id: "fixture-dep-" + n, name: "dependency_" + n, qualifiedName: "dependency_" + n,
        kind: "package", external: true, parentId: "root", packageId: "fixture-dep-package-" + n, source: null });
      graph.edges.push({ id: "fixture-dep-edge-" + n, from: "pkg", to: "fixture-dep-" + n,
        kind: "resolves-dependency", confidence: "confirmed", evidence: "合成依赖关系", conditions: [] });
    }
    graph.edges.push({ id: "external-call-fixture", from: "build", to: "dep-fn", kind: "calls",
      confidence: "candidate", evidence: "合成源码已观察到build调用emit，语义目标仍待确认", conditions: [] });
    graph.nodes.find(node => node.id === "write").source.path = "src/store.rs";
    graph.snapshotId = "snapshot-dependencies";
    for (const node of graph.nodes) if (node.source) node.source.snapshotId = graph.snapshotId;
    memory.pushState();
  });
  await page.locator("#zoom-fit").click();
  const dependencyLayout = await page.locator(".graph-node.external").evaluateAll(nodes => nodes.map(node => {
    const r = node.getBoundingClientRect(); return { x: r.x, y: r.y, right: r.right, bottom: r.bottom };
  }));
  check(new Set(dependencyLayout.map(box => Math.round(box.x))).size >= 4, "24个依赖在浏览器中排成多列网格");
  check(await page.locator(".graph-group.external").count() === 1 && await page.locator(".graph-group.workspace").count() === 1, "工作区与外部依赖具有清晰分区");
  const linesBefore = await page.locator(".graph-edge").count();
  await page.locator("#show-all-edges").check();
  check(await page.locator(".graph-edge").count() > linesBefore, "大型图按需收起连线，全部关系可明确恢复");
  await page.locator("#show-all-edges").uncheck();
  check(await page.locator('[data-edge-id="contains-dep"]').count() === 0, "旧缓存的项目根到外包虚contains不进入地图");
  await page.locator(".node-select").filter({ hasText: "index" }).click();
  const projected = page.locator('[data-edge-id="external-call-fixture"]');
  check(await projected.count() === 1 && (await projected.getAttribute("class")).includes("projected") &&
    (await projected.locator("title").textContent()).includes("atlas_ui_fixture::build → test_log::emit"),
    "折叠函数的外部调用展示在最近可见模块，并保留真实调用者与目标");
  await page.locator('[data-expand-node="index"]').click();
  await page.locator('[data-expand-node="store"]').click();
  const callEdge = page.locator('[data-edge-id="call"]');
  check(await page.locator(".graph-node").count() > 18 && await callEdge.count() === 1 &&
    !(await callEdge.getAttribute("class")).includes("selected-edge"),
    "两文件函数展开后即使选中文件，大图默认仍显示跨文件调用");
  const callGeometry = await callEdge.evaluate(path => {
    const box = id => {
      const group = document.querySelector('.graph-node[data-node-id="' + id + '"]');
      const matrix = group.transform.baseVal.consolidate().matrix;
      return { x: matrix.e, y: matrix.f, width: 220, height: 66 };
    };
    const onBoundary = (point, bounds) => point.x >= bounds.x - .1 && point.x <= bounds.x + bounds.width + .1 &&
      point.y >= bounds.y - .1 && point.y <= bounds.y + bounds.height + .1 &&
      Math.min(Math.abs(point.x - bounds.x), Math.abs(point.x - bounds.x - bounds.width),
        Math.abs(point.y - bounds.y), Math.abs(point.y - bounds.y - bounds.height)) < .2;
    const structure = document.querySelector('[data-edge-id="contains-build"]');
    return { directed: onBoundary(path.getPointAtLength(0), box("build")) &&
      onBoundary(path.getPointAtLength(path.getTotalLength()), box("write")),
      separateColor: getComputedStyle(path).stroke !== getComputedStyle(structure).stroke,
      candidate: getComputedStyle(path).strokeDasharray !== "none" };
  });
  check(callGeometry.directed && callGeometry.separateColor && callGeometry.candidate &&
    (await page.locator(".graph-legend").textContent()).includes("调用 → 被调"),
    "调用箭头从调用者到被调者，调用/结构颜色区分且候选线型保持");

  const graphNavigationBeforeEdge = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => ["select-node", "open-source"].includes(m.type)).length);
  const edgePoint = async id => page.evaluate(id => {
    const path = document.querySelector('[data-edge-hit="' + id + '"]'), bounds = document.querySelector("#graph-viewport").getBoundingClientRect();
    for (const factor of [.5, .35, .65, .2, .8]) {
      const point = path.getPointAtLength(path.getTotalLength() * factor), matrix = path.getScreenCTM();
      const screen = new DOMPoint(point.x, point.y).matrixTransform(matrix);
      for (const dy of [0, 3, -3]) {
        if (screen.x <= bounds.left + 8 || screen.x >= bounds.right - 8 || screen.y + dy <= bounds.top + 8 || screen.y + dy >= bounds.bottom - 8) continue;
        if (document.elementFromPoint(screen.x, screen.y + dy)?.closest("[data-edge-hit]")?.dataset.edgeHit === id)
          return { x: screen.x, y: screen.y + dy };
      }
    }
    return null;
  }, id);
  await page.locator("#zoom-fit").click();
  const callPoint = await edgePoint("call");
  check(Boolean(callPoint), "细调用连线提供宽点击带，缩小状态仍可命中");
  await page.mouse.click(callPoint.x, callPoint.y);
  check(await page.locator(".graph-node.edge-endpoint").evaluateAll(nodes => nodes.map(node => node.dataset.nodeId).sort().join(",") === "build,write") &&
    (await callEdge.getAttribute("class")).includes("edge-focused") &&
    (await page.locator("#edge-selection-text").textContent()).includes("build → write"),
    "点击调用连线同时点亮调用者与被调者，并明确显示方向");
  check((await page.locator("#edge-selection-text").textContent()).includes("候选") &&
    await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => ["select-node", "open-source"].includes(m.type)).length) === graphNavigationBeforeEdge,
    "选边保留候选性质且不打开编辑器或更改节点阅读选择");
  check(await noOverlap() && await page.evaluate(() => document.querySelector("#edge-selection").getBoundingClientRect().bottom <= document.querySelector("#graph-viewport").getBoundingClientRect().top),
    "选中关系说明占用独立行，图例/统计/端点文本均不遮挡");
  await page.screenshot({ path: screenshots + "/edge-endpoints-light.png", fullPage: true });
  await page.locator("#clear-edge-selection").click();
  await page.locator('[data-edge-hit="call"]').focus(); await page.keyboard.press("Enter");
  check(await page.locator(".graph-node.edge-endpoint").count() === 2, "关系线支持键盘聚焦和Enter激活");
  await page.locator("#show-candidates").uncheck();
  check(await page.locator(".graph-node.edge-endpoint").count() === 0 && await page.locator("#edge-selection").isHidden(),
    "筛选移除已选候选线后清除端点高亮和失效关系说明");
  await page.locator("#show-candidates").check();
  await page.locator('[data-edge-hit="call"]').focus(); await page.keyboard.press("Enter");
  const blankPoint = await page.locator("#graph-viewport").evaluate(el => {
    const r = el.getBoundingClientRect();
    for (const x of [r.left + 10, r.right - 10]) for (const y of [r.top + 10, r.bottom - 10]) {
      if (!document.elementFromPoint(x, y)?.closest(".graph-node,[data-edge-hit]")) return { x, y };
    }
    return null;
  });
  await page.mouse.click(blankPoint.x, blankPoint.y);
  check(await page.locator(".graph-node.edge-endpoint").count() === 0 && await page.locator("#edge-selection").isHidden(),
    "空白单击取消连线高亮");
  const edgeDragPoint = await edgePoint("call");
  await page.mouse.move(edgeDragPoint.x, edgeDragPoint.y); await page.mouse.down(); await page.mouse.move(edgeDragPoint.x + 35, edgeDragPoint.y + 25, { steps: 4 }); await page.mouse.up();
  check(await page.locator("#edge-selection").isHidden(), "从连线处拖动画布不会误触关系选择");
  await page.locator("#zoom-fit").click();
  await page.locator(".node-select").filter({ hasText: "build" }).click();
  check((await callEdge.getAttribute("class")).includes("selected-edge"), "选择函数突出实际上下游调用线");
  await page.locator(".node-select").filter({ hasText: "index" }).click();
  await page.screenshot({ path: screenshots + "/calls-and-dependencies-light.png", fullPage: true });
  await page.locator('[data-expand-node="index"]').click();
  await page.locator('[data-expand-node="store"]').click();
  await page.screenshot({ path: screenshots + "/dependencies-light.png", fullPage: true });

  const transform = () => page.locator("#graph-transform").evaluate(el => {
    const m = el.transform.baseVal.consolidate().matrix; return { zoom: m.a, x: m.e, y: m.f };
  });
  const panBefore = await transform();
  await page.locator("#graph-viewport").dispatchEvent("wheel", { deltaX: 64, deltaY: 96, deltaMode: 0, bubbles: true, cancelable: true });
  const panAfter = await transform();
  check(Math.abs(panAfter.zoom - panBefore.zoom) < .00001 &&
    Math.abs(panAfter.x - panBefore.x + 64) < .001 && Math.abs(panAfter.y - panBefore.y + 96) < .001,
    "普通触控板wheel同时平移X/Y而不缩放");
  await page.locator("#graph-viewport").dispatchEvent("wheel", { deltaY: -40, ctrlKey: true, deltaMode: 0, bubbles: true, cancelable: true });
  check((await transform()).zoom > panAfter.zoom, "ctrl-wheel捏合事件执行缩放");
  await page.locator("#graph-viewport").evaluate(el => {
    for (const [type, scale] of [["gesturestart", 1], ["gesturechange", 1.25]]) {
      const event = new Event(type, { bubbles: true, cancelable: true }); Object.defineProperty(event, "scale", { value: scale }); el.dispatchEvent(event);
    }
  });
  const gestureZoom = (await transform()).zoom;
  await page.locator("#graph-viewport").dispatchEvent("wheel", { deltaY: -40, ctrlKey: true, bubbles: true, cancelable: true });
  check(Math.abs((await transform()).zoom - gestureZoom) < .00001, "WebKit gesture与ctrl-wheel并发时不会重复缩放");
  await page.locator("#graph-viewport").dispatchEvent("gestureend", { bubbles: true, cancelable: true });
  await page.locator("#node-search").fill("build");
  await page.waitForFunction(() => document.querySelectorAll(".graph-node").length === 5);
  await page.locator(".node-select").filter({ hasText: "build" }).click();
  await includes(page, "source-code", "onerror=alert(1)");
  check(await page.locator("#source-code img").count() === 0, "源码HTML按纯文本显示");
  check(await page.evaluate(() => window.__ATLAS_TEST__.dialogs === 0), "源码未执行注入脚本");
  const navigationCounts = () => page.evaluate(() => ({
    select: window.__ATLAS_TEST__.messages.filter(message => message.type === "select-node").length,
    open: window.__ATLAS_TEST__.messages.filter(message => message.type === "open-source").length
  }));
  const nodePosition = id => page.locator('.graph-node[data-node-id="' + id + '"]').evaluate(node => {
    const matrix = node.transform.baseVal.consolidate().matrix;
    return { x: matrix.e, y: matrix.f };
  });
  const nodeCenter = async id => {
    const box = await page.locator('.graph-node[data-node-id="' + id + '"] .node-box').boundingBox();
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  };
  const beginPointer = async id => {
    await page.locator("#graph-viewport").evaluate(el => el.addEventListener("pointerdown",
      event => { window.__ATLAS_TEST__.pointerId = event.pointerId; }, { once: true }));
    const point = await nodeCenter(id);
    await page.mouse.move(point.x, point.y); await page.mouse.down();
    return point;
  };
  const listNavigation = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message =>
    ["select-node", "open-source"].includes(message.type) && message.payload.nodeId === "build").slice(-2));
  check(listNavigation.map(message => message.type).join(",") === "select-node,open-source" &&
    listNavigation.every(message => message.payload.projectId === "ui-test-project" &&
      message.payload.expectedSnapshotId === "snapshot-dependencies"), "节点列表单击同时选择并定位工作区源码，身份与快照一致");
  const beforeClick = await navigationCounts();
  await page.locator('.graph-node[data-node-id="build"] .node-box').click();
  const afterClick = await navigationCounts();
  check(afterClick.select === beforeClick.select + 1 && afterClick.open === beforeClick.open + 1,
    "图节点普通单击只触发一次选择与源码定位");
  const beforeDrag = await nodePosition("build"), dragView = await transform(), navBeforeDrag = await navigationCounts();
  const edgeBeforeDrag = await page.locator('[data-edge-id="contains-build"]').getAttribute("d");
  const dragPoint = await beginPointer("build");
  await page.mouse.move(dragPoint.x + 44, dragPoint.y - 26, { steps: 6 });
  const duringDrag = await nodePosition("build");
  check(Math.abs(duringDrag.x - beforeDrag.x - 44 / dragView.zoom) < .05 &&
    Math.abs(duringDrag.y - beforeDrag.y + 26 / dragView.zoom) < .05, "节点按当前zoom将屏幕拖动换算成图坐标");
  check((await page.locator('[data-edge-id="contains-build"]').getAttribute("d")) !== edgeBeforeDrag,
    "拖动过程中连线同步更新");
  await page.mouse.up();
  const afterDragNav = await navigationCounts(), afterDragView = await transform();
  check(afterDragNav.open === navBeforeDrag.open && afterDragNav.select === navBeforeDrag.select &&
    afterDragView.x === dragView.x && afterDragView.y === dragView.y, "节点拖动不触发单击导航，也不误平移画布");
  await page.locator("#zoom-out").click();
  const secondView = await transform(), secondBefore = await nodePosition("build");
  const secondPoint = await beginPointer("build");
  await page.mouse.move(secondPoint.x - 24, secondPoint.y - 12, { steps: 4 }); await page.mouse.up();
  const secondAfter = await nodePosition("build");
  check(Math.abs(secondAfter.x - secondBefore.x + 24 / secondView.zoom) < .05 &&
    Math.abs(secondAfter.y - secondBefore.y + 12 / secondView.zoom) < .05, "再次改变zoom后拖动仍使用当前缩放比例");
  const smallBefore = await nodePosition("build"), smallNav = await navigationCounts();
  const smallPoint = await beginPointer("build");
  await page.mouse.move(smallPoint.x + 2, smallPoint.y + 2); await page.mouse.up();
  const smallAfter = await nodePosition("build"), smallAfterNav = await navigationCounts();
  check(smallAfter.x === smallBefore.x && smallAfter.y === smallBefore.y &&
    smallAfterNav.open === smallNav.open + 1 && smallAfterNav.select === smallNav.select + 1,
    "轻微抖动仍视为单击，不生成手工位移");

  const canvasBefore = await transform(), nodeBeforePan = await nodePosition("build"), canvasNav = await navigationCounts();
  const viewportBox = await page.locator("#graph-viewport").boundingBox();
  await page.mouse.move(viewportBox.x + 5, viewportBox.y + 5); await page.mouse.down();
  await page.mouse.move(viewportBox.x + 35, viewportBox.y + 29, { steps: 4 }); await page.mouse.up();
  const canvasAfter = await transform(), nodeAfterPan = await nodePosition("build");
  check(Math.abs(canvasAfter.x - canvasBefore.x - 30) < .01 && Math.abs(canvasAfter.y - canvasBefore.y - 24) < .01 &&
    nodeAfterPan.x === nodeBeforePan.x && nodeAfterPan.y === nodeBeforePan.y && (await navigationCounts()).open === canvasNav.open,
    "空白拖动继续平移画布，不修改节点位置或触发导航");

  const cancelBefore = await nodePosition("build"), cancelNav = await navigationCounts();
  const cancelPoint = await beginPointer("build");
  await page.mouse.move(cancelPoint.x + 20, cancelPoint.y + 18, { steps: 4 });
  await page.locator("#graph-viewport").evaluate(el => el.dispatchEvent(new PointerEvent("pointercancel", {
    pointerId: window.__ATLAS_TEST__.pointerId, bubbles: true
  })));
  await page.mouse.up();
  const cancelAfter = await nodePosition("build");
  check(cancelAfter.x === cancelBefore.x && cancelAfter.y === cancelBefore.y &&
    (await navigationCounts()).open === cancelNav.open &&
    await page.locator("#graph-viewport").evaluate(el => !el.hasPointerCapture(window.__ATLAS_TEST__.pointerId) && !el.classList.contains("dragging")),
    "pointercancel恢复按下位置并释放捕获，不触发源码定位");

  const captureBefore = await nodePosition("build"), captureNav = await navigationCounts();
  const capturePoint = await beginPointer("build");
  await page.mouse.move(capturePoint.x - 18, capturePoint.y - 14, { steps: 4 });
  await page.locator("#graph-viewport").evaluate(el => el.releasePointerCapture(window.__ATLAS_TEST__.pointerId));
  await page.mouse.move(capturePoint.x - 17, capturePoint.y - 13); await page.mouse.up();
  const captureAfter = await nodePosition("build");
  check(captureAfter.x === captureBefore.x && captureAfter.y === captureBefore.y &&
    (await navigationCounts()).open === captureNav.open, "意外失去pointer capture取消拖动且不留幽灵交互");
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/node-drag-layout.png", fullPage: true });

  const expandNav = await navigationCounts();
  await page.locator('[data-expand-node="index"]').click();
  const expandAfter = await navigationCounts();
  check(expandAfter.open === expandNav.open && expandAfter.select === expandNav.select, "图内展开按钮不误触选择与源码导航");
  const noSourceNav = await navigationCounts();
  await page.locator('.graph-node[data-node-id="root"] .node-box').click();
  check((await navigationCounts()).open === noSourceNav.open && await page.locator("#open-source").isDisabled(),
    "无源码节点仅选中预览，不发送失败导航请求");
  await page.locator("#node-search").fill("test_log::emit");
  await page.locator(".node-select").filter({ hasText: "emit" }).waitFor();
  const externalNav = await navigationCounts();
  await page.locator(".node-select").filter({ hasText: "emit" }).click();
  await includes(page, "source-notice", "外部依赖");
  check((await navigationCounts()).open === externalNav.open && await page.locator("#open-source").isDisabled(),
    "外部受限节点保持Atlas预览并明确原生跳转边界");
  await page.locator("#node-search").fill("build");
  await page.locator(".node-select").filter({ hasText: "build" }).waitFor();
  await page.locator(".node-select").filter({ hasText: "build" }).click();

  const staleSelectionBefore = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.stalePreviewNext = true;
    return { snapshot: memory.state.graph.snapshotId, refresh: memory.messages.filter(m => m.type === "refresh").length,
      select: memory.messages.filter(m => m.type === "select-node").length };
  });
  await page.locator(".node-select").filter({ hasText: "build" }).click();
  await includes(page, "toast-region", "地图已更新");
  await page.locator("#source-notice").waitFor({ state: "hidden" });
  check(await page.evaluate(before => {
    const memory = window.__ATLAS_TEST__;
    return memory.state.graph.snapshotId === before.snapshot &&
      memory.messages.filter(m => m.type === "refresh").length === before.refresh + 1 &&
      memory.messages.filter(m => m.type === "select-node").length === before.select + 2;
  }, staleSelectionBefore), "同内容保存使地图脏时仅刷新一次，同snapshot仍重新读取当前源码预览");

  // 保留一个旧的历史预览响应，先完成同快照刷新与新预览，再倒序交付旧响应。
  await page.evaluate(() => { window.__ATLAS_TEST__.holdSelect = true; });
  await page.locator(".node-select").filter({ hasText: "build" }).click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.pendingSelect.at(-1).data.source.available = false;
    memory.pendingSelect.at(-1).data.source.historical = true;
    memory.holdSelect = false; memory.staleNext = "select-node";
  });
  await page.locator(".node-select").filter({ hasText: "build" }).click();
  await includes(page, "toast-region", "地图已更新");
  await page.locator("#source-notice").waitFor({ state: "hidden" });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, old = memory.pendingSelect.shift();
    memory.emit({ requestId: old.message.requestId, type: "select-node", ok: true, data: old.data });
  });
  check(await page.locator("#source-notice").isHidden() &&
    (await page.locator("#inspector-title").textContent()).includes("build"),
    "同snapshot恢复后忽略旧的同节点历史预览，晚到响应不会覆盖新源码");

  await page.locator("#graph-viewport").focus();
  const transformBefore = await page.locator("#graph-transform").getAttribute("transform");
  await page.keyboard.press("+");
  check((await page.locator("#graph-transform").getAttribute("transform")) !== transformBefore, "地图支持键盘缩放");
  await page.locator("#add-path").click();
  check((await page.locator("#path-count").textContent()) === "1", "节点可加入阅读路径");
  await page.locator("#path-target").fill("atlas_ui_fixture::write");
  await page.locator("#find-path").click();
  check((await page.locator("#path-count").textContent()) === "2", "依据候选证据查找有向路径");
  check((await page.locator("#reading-path").textContent()).includes("候选"), "候选路径明确标注");
  await page.locator("#show-candidates").uncheck();
  await page.locator("#find-path").click();
  await includes(page, "toast-region", "未找到");
  await page.locator("#show-candidates").check();

  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-title").fill("测试版本笔记");
  await page.locator("#note-body").fill("提交时的正文 <svg onload=alert(1)>");
  await page.evaluate(() => { window.__ATLAS_TEST__.holdNote = true; });
  await page.locator("#save-note").click();
  await page.locator("#note-body").fill("提交之后继续输入的草稿");
  await page.evaluate(() => window.__ATLAS_TEST__.completeNote());
  await includes(page, "note-dirty", "未保存");
  check((await page.locator("#note-body").inputValue()) === "提交之后继续输入的草稿", "晚到保存响应不覆盖新输入");
  await page.locator("#save-note").click();
  await includes(page, "note-dirty", "已保存");
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.notes[0].revisions.length) === 2, "正文编辑生成修订历史");
  await page.locator("#note-body").fill("失败后仍应保留的正文");
  await page.evaluate(() => { window.__ATLAS_TEST__.failNext = "save-note"; });
  await page.locator("#save-note").click();
  await includes(page, "banner", "FIXTURE_SAVE_FAILURE");
  check((await page.locator("#note-body").inputValue()) === "失败后仍应保留的正文", "错误响应保留未保存正文");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.snapshotId = "snapshot-test-2";
    const node = memory.state.graph.nodes.find(n => n.id === "build");
    node.source.snapshotId = "snapshot-test-2"; node.source.contentHash = "b".repeat(64);
    memory.pushState();
  });
  await page.locator("#migrate-note").waitFor({ state: "visible" });
  check(await page.locator("#save-note").isDisabled(), "源码变更后阻止无确认改绑");
  await page.locator("#migrate-note").click();
  check((await page.locator("#migration-from").textContent()).includes("aaaaaaaaaa") &&
    (await page.locator("#migration-to").textContent()).includes("bbbbbbbbbb"), "显式迁移对比完整来源与哈希");
  await page.locator("#confirm-migration").click();
  await page.locator("#migration-dialog").waitFor({ state: "hidden" });
  check(!(await page.locator("#save-note").isDisabled()), "确认新增绑定后才允许编辑当前版本");
  check((await page.locator("#note-body").inputValue()) === "失败后仍应保留的正文", "迁移不静默覆盖草稿");
  await page.locator("#save-note").click();
  await includes(page, "note-dirty", "已保存");

  await page.evaluate(() => {
    window.__ATLAS_TEST__.state.workspace.view = {
      selectedNode: "build", focusedNode: null, expanded: ["root", "pkg", "lib", "index", "store"],
      pinned: [], hidden: [], path: ["build", "write"], filters: ["kind:all"], query: "",
      zoom: 3, panX: 999999, panY: 999999, tab: "map"
    };
  });
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  await page.locator("#restore-view").click();
  await page.waitForFunction(() => Math.abs(document.querySelector("#graph-transform").transform.baseVal.consolidate().matrix.e) < 10000);
  check((await page.locator("#path-count").textContent()) === "2" &&
    (await page.locator("#inspector-title").textContent()).includes("build"), "旧布局失效坐标自动fit并保留选择与阅读路径");
  await page.locator("#save-view").click();
  await includes(page, "toast-region", "视图与阅读路径已保存");
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.view.filters.includes("layout:compact-v2")), "新布局视角保存兼容标记后可正常恢复");
  await page.locator("#reset-map").click();
  await page.locator("#restore-view").click();
  check((await page.locator("#path-count").textContent()) === "2", "阅读路径随视图保存恢复");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    Object.assign(memory.state.workspace.view, { nodePositions: {
      build: { x: -320, y: -180 }, write: { x: 700, y: 500 }, macro: { x: 950, y: -80 }, "dep-fn": { x: 1220, y: 700 }
    }, hidden: ["macro"], pinned: ["build"], filters: ["kind:function", "edge:all", "layout:compact-v2"] });
    memory.pushState();
  });
  const restoreNav = await navigationCounts();
  await page.locator("#restore-view").click();
  check((await navigationCounts()).open === restoreNav.open && (await nodePosition("build")).x === -320,
    "恢复保存的手工位置不触发后台源码导航");
  await page.locator("#zoom-fit").click();
  const negativeFit = await page.locator("#graph-viewport").evaluate(el => {
    const bounds = el.getBoundingClientRect();
    return [...el.querySelectorAll(".graph-node .node-box")].every(node => {
      const box = node.getBoundingClientRect();
      return box.left >= bounds.left && box.top >= bounds.top && box.right <= bounds.right && box.bottom <= bounds.bottom;
    });
  });
  check(negativeFit, "包含负坐标的手工布局可完整适应画布");
  await page.locator("#save-view").click();
  await includes(page, "toast-region", "视图与阅读路径已保存");
  const manualSaved = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view));
  check(manualSaved.nodePositions.build.x === -320 && manualSaved.nodePositions.macro.x === 950 &&
    await page.locator('.graph-node[data-node-id="macro"]').count() === 0,
    "保存视图保留被隐藏和过滤节点的位置");
  const navigationBeforeLoading = await navigationCounts();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.completeGraph = structuredClone(memory.state.graph);
    memory.state.graph = null; memory.state.status = "loading"; memory.pushState();
  });
  await page.waitForFunction(() => document.querySelectorAll(".graph-node").length === 0);
  check((await page.locator("#path-count").textContent()) === "2" &&
    (await navigationCounts()).open === navigationBeforeLoading.open,
    "loading暂时无图保留阅读路径，不对暂缺节点发送源码导航");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = structuredClone(memory.completeGraph);
    graph.nodes = graph.nodes.filter(node => node.id !== "dep-fn");
    graph.edges = graph.edges.filter(edge => edge.from !== "dep-fn" && edge.to !== "dep-fn");
    graph.snapshotId = "snapshot-main-only";
    for (const node of graph.nodes) if (node.source) node.source.snapshotId = graph.snapshotId;
    memory.state.graph = graph; memory.state.status = "partial"; memory.pushState();
  });
  await page.waitForFunction(() => document.querySelectorAll(".graph-node").length > 0);
  await page.locator("#save-view").click();
  await includes(page, "toast-region", "视图与阅读路径已保存");
  check(await page.evaluate(previous => {
    const current = window.__ATLAS_TEST__.state.workspace.view;
    return ["nodePositions", "selectedNode", "path", "pinned", "hidden", "expanded"].every(key =>
      JSON.stringify(current[key]) === JSON.stringify(previous[key]));
  }, manualSaved), "空图转部分主图后保存仍保留手工位置、选择、路径、隐藏和展开状态");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = structuredClone(memory.completeGraph);
    graph.snapshotId = "snapshot-lazy-return";
    for (const node of graph.nodes) if (node.source) node.source.snapshotId = graph.snapshotId;
    memory.state.graph = graph; memory.state.status = "ready"; memory.pushState();
  });
  await page.locator("#node-search").fill("test_log::emit");
  await page.locator('.graph-node[data-node-id="dep-fn"]').waitFor();
  check((await nodePosition("dep-fn")).x === 1220, "惰性外库节点再次出现时恢复原手工位置");
  await page.locator("#save-view").click();
  await includes(page, "toast-region", "视图与阅读路径已保存");
  await page.locator("#restore-view").click();
  check((await nodePosition("dep-fn")).y === 700, "惰性节点位置经过保存恢复后仍保持");
  await page.evaluate(previous => {
    window.__ATLAS_TEST__.state.workspace.view = previous; window.__ATLAS_TEST__.pushState();
  }, manualSaved);
  await page.locator("#restore-view").click();

  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-body").fill("格式化后仍需保留的未保存草稿");
  const beforeFormatNotes = await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes));
  const formatNav = await navigationCounts();
  await page.locator("#format-map").click();
  check((await page.locator("#note-body").inputValue()) === "格式化后仍需保留的未保存草稿" &&
    (await navigationCounts()).open === formatNav.open, "格式化保留未保存笔记，不触发源码定位");
  await page.locator("#save-view").click();
  await includes(page, "toast-region", "视图与阅读路径已保存");
  const formatted = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view));
  check(Object.keys(formatted.nodePositions).length === 0 &&
    ["selectedNode", "focusedNode", "expanded", "hidden", "pinned", "filters", "query", "path"].every(key =>
      JSON.stringify(formatted[key]) === JSON.stringify(manualSaved[key])) &&
    await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes)) === beforeFormatNotes,
    "格式化仅清空手工位置和更新视角，完整保留阅读上下文及已保存笔记");
  await page.locator("#restore-view").click();
  check((await nodePosition("build")).x !== -320 && (await page.locator("#path-count").textContent()) === "2",
    "格式化后的空位置可保存恢复，自动布局与阅读路径正常");


  await page.locator('[data-tab="records"]').click();
  await page.locator("#new-reading").click();
  await page.locator("#reading-title").fill("如何理解索引保存过程");
  await page.locator("#reading-question").fill("失败时会发生什么？");
  await page.locator("#reading-summary").fill("静态候选路径连接 build 与 write，仍需验证。");
  await page.locator("#reading-changes").fill("候选修改一\n候选修改二");
  await page.locator("#reading-constraints").fill("保持已有格式兼容");
  await page.locator("#reading-verification").fill("覆盖失败写入测试");
  await page.locator("#reading-questions").fill("动态派发尚未确认");
  await page.locator("#save-reading").click();
  await includes(page, "reading-dirty", "已保存");
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.readings[0].candidateChanges.length) === 2, "阅读摘要结构字段可保存");
  check(await page.locator("#reading-anchors .anchor-link").count() === 2, "阅读摘要保留两个完整版本引用");
  await page.screenshot({ path: screenshots + "/journal-light.png", fullPage: true });

  await page.locator('[data-tab="map"]').click();
  await page.locator('[data-inspector="analysis"]').click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, source = memory.state.graph.nodes.find(n => n.id === "build").source;
    const own = { id: "fixture-own-analysis", requestId: "fixture-request", kind: "explain", title: "正确来源解读",
      markdown: "仅应显示当前精确来源的解读。", anchors: [structuredClone(source)], graphSnapshotId: memory.state.graph.snapshotId,
      origin: "fixture", status: "saved", createdAt: "2026-12-10T00:00:00Z" };
    const fork = structuredClone(own); fork.id = "fixture-fork-analysis"; fork.title = "其它fork不得显示"; fork.anchors[0].package.source = "registry+https://different.invalid";
    const other = structuredClone(own); other.id = "fixture-project-analysis"; other.title = "其它项目不得显示"; other.anchors[0].projectId = "another-project";
    memory.state.workspace.analyses = [own, fork, other]; memory.pushState();
  });
  check((await page.locator("#analysis-list").textContent()).includes("正确来源解读") &&
    !(await page.locator("#analysis-list").textContent()).includes("不得显示"), "同路径同符号的不同项目或registry解读不会串读");
  await page.locator("#ai-send").click();
  check(await page.locator("#settings-dialog").isVisible(), "未指定提供方时请求引导显式配置");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(m => m.type === "ai-request").length) === 0, "配置缺失时不自动调用模型");
  check(await page.locator("#builtin-agent-providers option").evaluateAll(options =>
    options.map(option => option.value).join(",") === "claude,codex,deepseek-harness,opencode,hermes"),
    "宿主Agent提供已核实内置ID提示，同时保留自定义文本输入");
  await page.locator("#config-provider").fill("codex");
  await page.locator("#save-config").click();
  await page.locator("#settings-dialog").waitFor({ state: "hidden" });
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.providerId === "codex" &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")),
    "内置提供方ID可明确保存，保存配置不自动发送模型请求");
  await page.locator("#ai-question").fill("检查当前源码的设计，不自动改写文件");
  const staleAiBefore = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.staleNext = "ai-request";
    return { refresh: memory.messages.filter(m => m.type === "refresh").length,
      ai: memory.messages.filter(m => m.type === "ai-request").length,
      save: memory.messages.filter(m => ["save-note", "save-reading", "migrate-note"].includes(m.type)).length,
      notes: JSON.stringify(memory.state.workspace.notes) };
  });
  await page.locator("#ai-send").click();
  await includes(page, "toast-region", "请再次发起解读");
  await page.locator("#source-notice").waitFor({ state: "hidden" });
  await page.locator('[data-inspector="notes"]').click();
  const preservedStaleDraft = await page.locator("#note-body").inputValue();
  await page.locator('[data-inspector="analysis"]').click();
  check(preservedStaleDraft === "格式化后仍需保留的未保存草稿" &&
    await page.locator("#ai-question").inputValue() === "检查当前源码的设计，不自动改写文件" &&
    await page.evaluate(before => {
      const memory = window.__ATLAS_TEST__;
      return memory.messages.filter(m => m.type === "refresh").length === before.refresh + 1 &&
        memory.messages.filter(m => m.type === "ai-request").length === before.ai + 1 &&
        memory.messages.filter(m => ["save-note", "save-reading", "migrate-note"].includes(m.type)).length === before.save &&
        JSON.stringify(memory.state.workspace.notes) === before.notes && memory.state.workspace.requests.length === 0;
    }, staleAiBefore), "AI遇到STALE_SOURCE只更新地图和预览，不重放AI或保存，问题与笔记草稿保持原文");
  const themes = [
    { dark: false, vars: { "--openidea-bg": "#f6f8fb", "--openidea-bg-elevated": "#ffffff",
      "--openidea-bg-hover": "#e9eef6", "--openidea-fg": "#263347", "--openidea-fg-strong": "#15233b",
      "--openidea-fg-muted": "#52627a", "--openidea-accent": "#1d5fc2", "--openidea-fg-on-accent": "#ffffff" } },
    { dark: true, vars: { "--openidea-bg": "#141e2b", "--openidea-bg-elevated": "#1b293a",
      "--openidea-bg-hover": "#293c53", "--openidea-fg": "#dce6f5", "--openidea-fg-strong": "#f3f7ff",
      "--openidea-fg-muted": "#a6b8d1", "--openidea-accent": "#91c5ff", "--openidea-fg-on-accent": "#132b46" } }
  ];
  const readableButton = async id => page.locator("#" + id).evaluate(el => {
    const style = getComputedStyle(el), parse = color => (color.match(/[\d.]+/g) || []).map(Number);
    let bg = parse(style.backgroundColor), parent = el.parentElement;
    while ((!bg.length || bg[3] === 0) && parent) { bg = parse(getComputedStyle(parent).backgroundColor); parent = parent.parentElement; }
    const fg = parse(style.color), luminance = rgb => rgb.slice(0, 3).map(value => value / 255)
      .map(value => value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4)
      .reduce((sum, value, index) => sum + value * [.2126, .7152, .0722][index], 0);
    const a = luminance(fg), z = luminance(bg);
    return { ratio: (Math.max(a, z) + .05) / (Math.min(a, z) + .05),
      color: style.color, background: style.backgroundColor, opacity: Number(style.opacity),
      focus: el.matches(":focus-visible") && style.outlineStyle !== "none" && parseFloat(style.outlineWidth) > 0 };
  });
  for (const theme of themes) {
    await page.evaluate(theme => window.__ATLAS_TEST__.applyTheme(theme), theme);
    let hoverReadable = true, focusReadable = true, disabledReadable = true;
    for (const id of ["ai-send", "find-path", "save-view", "settings-open"]) {
      const control = page.locator("#" + id);
      await control.hover();
      const hovered = await readableButton(id);
      hoverReadable &&= hovered.ratio >= (id === "settings-open" ? 3 : 4.5);
      await control.focus(); await page.keyboard.press("Tab"); await page.keyboard.press("Shift+Tab");
      const focused = await readableButton(id);
      focusReadable &&= focused.focus && focused.ratio >= (id === "settings-open" ? 3 : 4.5);
      await control.evaluate(el => { el.disabled = true; });
      const disabled = await readableButton(id);
      disabledReadable &&= disabled.color !== disabled.background && disabled.opacity >= .4;
      await control.evaluate(el => { el.disabled = false; });
    }
    const themeName = theme.dark ? "深色" : "宿主蓝色浅色";
    check(hoverReadable, themeName + "主题主/普通/文字/图标按钮hover文字与背景保持可读对比");
    check(focusReadable, themeName + "主题键盘focus有可见焦点且文字不消失");
    check(disabledReadable, themeName + "主题disabled按钮保持区分且文字颜色未被背景覆盖");
    if (!theme.dark) { await page.locator("#ai-send").hover(); await page.screenshot({ path: screenshots + "/primary-hover-host-blue.png", fullPage: true }); }
    const sameHeights = await page.evaluate(() => {
      const ids = ["node-search", "kind-filter", "edge-filter", "save-view", "settings-open", "ai-send", "find-path"];
      const heights = ids.map(id => document.getElementById(id).getBoundingClientRect().height);
      return Math.max(...heights) - Math.min(...heights) < 1 && heights.every(height => height >= 32);
    });
    check(sameHeights, themeName + "输入框、下拉、文字/图标/主按钮与small按钮保持同一高度");
    await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
    await page.screenshot({ path: screenshots + (theme.dark ? "/refined-workbench-dark.png" : "/refined-workbench-host-blue.png"), fullPage: true });
    await page.locator("#settings-open").click();
    await page.locator(".analysis-config").evaluate(el => { el.open = true; });
    await page.locator("#config-provider").focus();
    await page.screenshot({ path: screenshots + (theme.dark ? "/refined-settings-dark.png" : "/refined-settings-host-blue.png"), fullPage: true });
    check(await page.evaluate(() => {
      const ids = ["config-mode", "config-provider", "config-max-files", "config-max-nodes", "save-config"];
      const heights = ids.map(id => document.getElementById(id).getBoundingClientRect().height);
      const checkbox = document.getElementById("config-metadata").getBoundingClientRect();
      return Math.max(...heights) - Math.min(...heights) < 1 && Math.abs(checkbox.height - 16) < .1;
    }), themeName + "设置表单控件高度一致，复选框与文字行对齐");
    await page.locator("#settings-dialog [data-close-dialog]").click();

  }
  await page.evaluate(keys => {
    for (const key of keys) document.documentElement.style.removeProperty(key);
    window.__ATLAS_TEST__.applyTheme({ dark: false, vars: {} });
  }, Object.keys(themes[0].vars));
  await page.locator("#ai-send").click();
  await includes(page, "ai-request-list", "已交给 IDE Agent");
  check(!(await page.locator("#ai-request-list").textContent()).includes("已回写"), "宿主预填不伪报完成");
  const cancelControl = page.locator("#ai-request-list").getByRole("button", { name: "停止接收" });
  await cancelControl.hover();
  check(await cancelControl.evaluate(el => getComputedStyle(el).color !== getComputedStyle(el).backgroundColor),
    "停止接收操作沿用可读文字按钮样式，不因hover消失");
  await cancelControl.click();
  await includes(page, "ai-request-list", "已停止接收");
  check(true, "AI取消只反映Atlas停止接收");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = { ...memory.state.workspace.requests[0], status: "streaming" };
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId, request, delta: "late" } });
  });
  check((await page.locator("#ai-request-list").textContent()).includes("已停止接收"), "取消后的晚到进度不回退状态");
  await page.evaluate(() => window.__ATLAS_TEST__.emit({ type: "progress", data: {
    projectId: window.__ATLAS_TEST__.state.projectId, snapshotId: window.__ATLAS_TEST__.state.graph.snapshotId,
    saved: false, message: "状态尚未写入项目（合成失败检查）"
  } }));
  await includes(page, "banner", "状态尚未写入项目");
  check(await page.locator("#banner").isVisible(), "saved:false持久显示保存失败而不被状态栏覆盖");
  await page.locator("#banner-dismiss").click();

  await verifyAgentResultFlow(page);

  await page.locator("#settings-open").click();
  await page.locator("#config-mode").selectOption("compatible-api");
  await page.locator("#config-endpoint").fill("https://example.invalid/v1/chat/completions");
  await page.locator("#config-model").fill("fixture-model");
  await page.locator("#save-config").click();
  await page.locator("#settings-dialog").waitFor({ state: "hidden" });
  await page.locator("#settings-open").click();
  await page.locator("#config-secret-value").fill("test-not-real-key");
  await page.locator("#set-secret").click();
  await includes(page, "settings-status", "密钥已存入");
  check((await page.locator("#config-secret-value").inputValue()) === "", "密钥成功提交后清空输入");
  check(await page.evaluate(() => !JSON.stringify(window.__ATLAS_TEST__.state.workspace.config).includes("test-not-real-key")), "密钥不进入项目配置");
  await page.locator("#settings-dialog [data-close-dialog]").click();
  await page.locator("#export").click();
  await page.waitForFunction(() => window.__ATLAS_TEST__.exports.length === 1);
  check(await page.evaluate(() => window.__ATLAS_TEST__.exports[0].name.endsWith(".json")), "导出调用正式saveFile桥");
  await page.locator("#import-open").click();
  await page.locator("#import-content").fill("{broken");
  await page.locator("#confirm-import").click();
  await includes(page, "import-status", "有效的 JSON");
  check(await page.evaluate(() => window.__ATLAS_TEST__.imported.length) === 0, "无效导入不发送写操作");
  await page.locator("#import-file").click();
  await page.locator("#confirm-import").click();
  await page.locator("#import-dialog").waitFor({ state: "hidden" });
  check(await page.evaluate(() => window.__ATLAS_TEST__.imported.length) === 1, "导入调用正式openFile并显式合并");
  await page.locator("#import-open").click();
  await page.evaluate(() => { window.__ATLAS_TEST__.importFileContent = JSON.stringify({ fixturePayload: "中文😀\\n".repeat(180000) }); });
  await page.locator("#import-file").click();
  check((await page.locator("#import-content").inputValue()).length < 5000, "大文件导入仅展示有界预览，避免文本域卡顿");
  await page.locator("#confirm-import").click();
  await page.locator("#import-dialog").waitFor({ state: "hidden" });
  check(await page.evaluate(() => window.__ATLAS_TEST__.imported.length === 2 && window.__ATLAS_TEST__.messages.some(m => m.type === "transport-chunk")), "超过1MiB的合法导入使用透明分片发送");

  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.locator('[data-inspector="source"]').click();
  await page.screenshot({ path: screenshots + "/map-dark.png", fullPage: true });
  check(await page.locator("html").getAttribute("data-theme") === "dark", "宿主主题变化无需重新加载");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/map-narrow.png", fullPage: true });
  check(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1), "390px窄宽度无页面横向溢出");
  check(await page.evaluate(() => {
    const tabs = document.querySelector(".workspace-tabs").getBoundingClientRect();
    const actions = document.querySelector(".navigation-actions").getBoundingClientRect();
    return tabs.bottom <= actions.top + .5 && [...document.querySelectorAll(".navigation-actions button")].every(button => {
      const box = button.getBoundingClientRect(); return box.left >= 0 && box.right <= window.innerWidth;
    });
  }), "390px导航与窗口操作分行显示且按钮不重叠");
  await page.locator("#toggle-node-list").click();
  check(await page.locator("#node-sidebar").isVisible(), "窄宽度可切换键盘等价列表");

  await page.setViewportSize({ width: 1360, height: 900 });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(n => n.id === "write");
    memory.emit({ requestId: null, type: "select-node", ok: true, data: { node,
      source: { text: node.source.excerpt, path: node.source.path, range: node.source.range, available: true }, notes: [], analyses: [] } });
  });
  await includes(page, "inspector-title", "write");
  check(true, "宿主focus-current主动选择命令可聚焦阅读栏");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.projectId = "second-fixture"; memory.state.workspace.config.projectId = "second-fixture";
    memory.state.graph.project.id = "second-fixture"; memory.state.projectRoot = "/test/second-fixture";
    memory.state.workspace.notes = []; memory.state.workspace.readings = []; memory.state.workspace.requests = [];
    for (const node of memory.state.graph.nodes) if (node.source) node.source.projectId = "second-fixture";
    memory.pushState();
  });
  await includes(page, "project-path", "/test/second-fixture");
  await page.locator('[data-inspector="notes"]').click();
  check((await page.locator("#note-body").inputValue()) === "", "主动项目切换被接受且不混入另一项目笔记草稿");

  // 可选的只读真实图视觉复核。仍使用隔离内存宿主，不打开IDE文件或运行项目源码。
  if (process.env.ATLAS_REAL_GRAPH) {
    const actualGraph = await Bun.file(process.env.ATLAS_REAL_GRAPH).json();
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.evaluate(graph => {
      const memory = window.__ATLAS_TEST__;
      memory.state.graph = graph; memory.state.projectId = graph.project.id; memory.state.projectRoot = graph.project.root;
      memory.state.workspace.config.projectId = graph.project.id; memory.state.workspace.config.analysis = graph.config;
      memory.state.workspace.notes = []; memory.state.workspace.readings = []; memory.state.workspace.analyses = []; memory.state.workspace.requests = [];
      memory.state.workspace.view = { selectedNode: null, focusedNode: null, expanded: [], pinned: [], hidden: [], path: [], filters: [], query: "",
        zoom: 0, panX: 0, panY: 0, tab: "map", nodePositions: {}, panelWidths: { navigation: 320, inspector: 380 } };
      memory.state.status = "partial"; memory.applyTheme({ dark: false, vars: {} }); memory.pushState();
    }, actualGraph);
    await includes(page, "project-name", actualGraph.project.name);
    await page.locator('[data-inspector="source"]').click();
    await page.evaluate(() => { document.querySelector("#path-target").value = ""; document.querySelector("#path-panel").open = false; });
    if (await page.locator("#banner-dismiss").isVisible()) await page.locator("#banner-dismiss").click();
    await page.locator("#zoom-fit").click();
    await page.screenshot({ path: screenshots + "/real-atlas-navigation.png", fullPage: true });
    await page.locator('.navigation-group[data-section="dependencies"] > summary').click();
    await page.locator('.navigation-group[data-section="dependencies"] > summary').scrollIntoViewIfNeeded();
    await page.screenshot({ path: screenshots + "/real-atlas-dependencies.png", fullPage: true });
    const file = actualGraph.nodes.find(node => node.kind === "file" && node.source?.path === "tests/analysis_engine.rs");
    if (file) {
      await page.evaluate(id => {
        const memory = window.__ATLAS_TEST__;
        memory.state.workspace.view.focusedNode = id; memory.state.workspace.view.expanded = [id];
        memory.state.workspace.view.selectedNode = id; memory.state.workspace.view.filters = ["layout:compact-v2"];
        memory.pushState();
      }, file.id);
      await page.locator("#restore-view").click();
      await page.locator("#node-list").evaluate(el => { el.scrollTop = 0; });
      await page.locator("#zoom-fit").click();
      check(await page.locator(".graph-edge.edge-call").count() > 0, "真实Atlas测试文件展开后可见函数调用连线");
      const callId = await page.locator(".graph-edge.edge-call").first().getAttribute("data-edge-id");
      await page.locator(".graph-edge-hit").evaluateAll((paths, id) => paths.find(path => path.dataset.edgeHit === id)?.focus(), callId);
      await page.keyboard.press("Enter");
      await page.screenshot({ path: screenshots + "/real-atlas-call-selected.png", fullPage: true });
      check(await page.locator(".graph-node.edge-endpoint").count() === 2 && await noOverlap(),
        "真实图连线选择同时点亮端点，关系状态无文字遮挡");
    }
  }
  }
  check(errors.length === 0, "浏览器没有未捕获JavaScript错误");
  console.log(JSON.stringify({ checks, errors, screenshots }, null, 2));
} finally {
  await browser.close();
  server.stop(true);
}
