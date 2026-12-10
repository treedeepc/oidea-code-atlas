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
const allowed = new Set(["index.html", "atlas.js", "atlas-core.js", "atlas-transport.js", "atlas.css", "icon.svg"]);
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
      failNext: null, exports: [], imported: [], secretSet: false, dialogs: 0, transfers: new Map()
    };
    const copy = value => structuredClone(value);
    const emit = message => memory.callbacks.forEach(callback => callback(JSON.stringify(message)));
    const respond = (message, data, type = message.type) => queueMicrotask(() => emit({
      requestId: message.requestId, type, ok: true, data: copy(data)
    }));
    const stateResponse = message => respond(message, memory.state);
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
        if (memory.failNext === message.type) {
          memory.failNext = null;
          queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: false,
            error: { code: "FIXTURE_SAVE_FAILURE", message: "测试失败：保存未完成，输入保留。" } }));
          return;
        }
        switch (message.type) {
          case "ready": case "refresh": stateResponse(message); break;
          case "select-node": {
            const node = memory.state.graph.nodes.find(n => n.id === payload.nodeId);
            const data = { node, source: { text: node?.source?.excerpt || "", path: node?.source?.path || "",
              range: node?.source?.range, available: Boolean(node?.source), historical: false },
              notes: memory.state.workspace.notes, analyses: memory.state.workspace.analyses };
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
          case "ai-request": {
            const request = { id: "fixture-ai-" + memory.state.workspace.requests.length, projectId: memory.state.workspace.config.projectId,
              kind: payload.kind, question: payload.question, graphSnapshotId: memory.state.graph.snapshotId,
              anchors: payload.nodeIds.map(id => memory.state.graph.nodes.find(n => n.id === id).source),
              status: "handed-off", createdAt: payload.createdAt, resultId: null, error: null };
            memory.state.workspace.requests.push(request);
            respond(message, { request, projectId: request.projectId, snapshotId: request.graphSnapshotId, delivery: "host-prefill" });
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
  check(await page.locator("#overview-content").isVisible(), "真实state契约渲染总览与部分覆盖");
  check((await page.locator("#coverage-detail").textContent()).includes("4 / 5"), "覆盖范围如实显示");
  await page.screenshot({ path: screenshots + "/overview-light.png", fullPage: true });

  await page.locator('[data-tab="map"]').click();
  check(await page.locator('.node-select').filter({ hasText: "emit" }).count() === 0, "外部依赖初始折叠");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    for (let n = 0; n < 24; n++) {
      graph.nodes.push({ id: "fixture-dep-" + n, name: "dependency_" + n, qualifiedName: "dependency_" + n,
        kind: "package", external: true, parentId: "root", packageId: "fixture-dep-package-" + n, source: null });
      graph.edges.push({ id: "fixture-dep-edge-" + n, from: "pkg", to: "fixture-dep-" + n,
        kind: "resolves-dependency", confidence: "confirmed", evidence: "合成依赖关系", conditions: [] });
    }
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
  await page.locator("#config-provider").fill("fixture-provider");
  await page.locator("#save-config").click();
  await page.locator("#settings-dialog").waitFor({ state: "hidden" });
  await page.locator("#ai-send").click();
  await includes(page, "ai-request-list", "等待回写");
  check(!(await page.locator("#ai-request-list").textContent()).includes("已回写"), "宿主预填不伪报完成");
  await page.locator("#ai-request-list").getByRole("button", { name: "停止接收" }).click();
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
  await page.screenshot({ path: screenshots + "/map-narrow.png", fullPage: true });
  check(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1), "390px窄宽度无页面横向溢出");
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
  check(errors.length === 0, "浏览器没有未捕获JavaScript错误");
  console.log(JSON.stringify({ checks, errors, screenshots }, null, 2));
} finally {
  await browser.close();
  server.stop(true);
}
