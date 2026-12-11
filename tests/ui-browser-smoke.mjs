/**
 * 隔离浏览器交互验证。使用明确标记的合成夹具与内存宿主，不安装插件、不调用模型。
 * 运行：ATLAS_PLAYWRIGHT_MODULE=<已有 playwright 入口> ATLAS_BROWSER_EXECUTABLE=<已有 Chrome> bun tests/ui-browser-smoke.mjs
 */
import assert from "node:assert/strict";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { makeFixture } from "./ui-fixture.js";

const { chromium } = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
const root = process.env.ATLAS_UI_ASSET_ROOT ? process.env.ATLAS_UI_ASSET_ROOT.replace(/\/?$/, "/") :
  fileURLToPath(new URL("../web/", import.meta.url));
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

async function nodeMenu(page, surface, id) {
  const selector = surface === "graph" ? '.graph-node[data-node-id="' + id + '"]' :
    '.node-item[data-node-id="' + id + '"] .node-select';
  await page.locator(selector).focus();
  await page.keyboard.press("Shift+F10");
  await page.locator("#node-context-menu").waitFor({ state: "visible" });
  return page.locator("#node-context-source");
}

/** 实际鼠标/键盘事件只使用合成源码；导航发送由内存宿主记录，不操作本机编辑器。 */
async function verifyNodeMenu(page) {
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const opens = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "open-source"));
  const selected = () => page.locator(".graph-node.selected").getAttribute("data-node-id");
  const row = id => page.locator('.node-item[data-node-id="' + id + '"] .node-select');
  const box = id => page.locator('.graph-node[data-node-id="' + id + '"] .node-box');
  const position = id => page.locator('.graph-node[data-node-id="' + id + '"]').evaluate(node => {
    const m = node.transform.baseVal.consolidate().matrix; return { x: m.e, y: m.f };
  });
  await page.locator("#format-map").click(); await settle();
  await page.evaluate(() => {
    // 追加到产品监听器之后；原生事件可在捕获监听器之间清空微任务，不能提前读取 defaultPrevented。
    for (const id of ["graph-viewport", "node-list"]) document.getElementById(id).addEventListener("contextmenu", event => {
      window.__ATLAS_TEST__.contextPrevented = event.defaultPrevented;
    });
  });
  check(await page.locator("#open-source").count() === 0 &&
    (await page.locator(".sidebar-footer").textContent()).includes("单击预览 · 右键跳转 Source"),
    "源码跳转仅保留节点菜单入口，导航提示区分预览与跳转");

  await row("center").click(); await includes(page, "inspector-title", "center.rs");
  check(await page.locator("#inspector").isVisible() && (await opens()).length === 0,
    "左侧源码导航单击仅选中并显示 Atlas 阅读面板");
  await page.locator('.node-item[data-node-id="center"] .expand-button').click(); await settle();
  check(await page.locator('.graph-node[data-node-id="center-entry"]').count() === 1 && (await opens()).length === 0,
    "源码导航展开箭头不打开编辑器或目录");
  await row("center-work").dblclick(); await includes(page, "inspector-title", "center_work");
  await row("center-entry").focus(); await page.keyboard.press("Enter");
  await includes(page, "inspector-title", "center_entry");
  check((await opens()).length === 0, "源码导航双击和 Enter 只预览，不发送源码跳转");

  await page.locator("#zoom-fit").click(); await box("center-work").click();
  await includes(page, "inspector-title", "center_work");
  await box("center-entry").dblclick(); await includes(page, "inspector-title", "center_entry");
  await page.locator('.graph-node[data-node-id="center-work"]').focus(); await page.keyboard.press("Enter");
  await page.locator('.graph-node[data-node-id="center-entry"]').dispatchEvent("click", { detail: 0, bubbles: true });
  check((await selected()) === "center-entry" && (await opens()).length === 0,
    "图节点单击、双击、Enter 和辅助技术 click 均只选中预览");
  await page.locator('[data-expand-node="center"]').click(); await settle();
  await page.locator('[data-expand-node="center"]').click(); await settle();
  check((await opens()).length === 0, "图节点展开与折叠不打开源码");

  await page.locator("#zoom-fit").click(); await settle();
  const beforeDrag = await position("center-work"), bounds = await box("center-work").boundingBox();
  const start = { x: bounds.x + bounds.width / 2, y: bounds.y + bounds.height / 2 };
  await page.mouse.move(start.x, start.y); await page.mouse.down();
  await page.mouse.move(start.x + 25, start.y + 18, { steps: 5 }); await page.mouse.up();
  const afterDrag = await position("center-work");
  check(Math.hypot(afterDrag.x - beforeDrag.x, afterDrag.y - beforeDrag.y) > 10 && (await opens()).length === 0,
    "节点实际拖动改变位置，但不发送源码跳转");
  await page.locator("#zoom-fit").click(); await settle();

  const selectedBeforeMenu = await selected();
  await row("caller").click({ button: "right" });
  await page.locator("#node-context-menu").waitFor({ state: "visible" });
  check(await page.evaluate(() => window.__ATLAS_TEST__.contextPrevented) &&
    await selected() === selectedBeforeMenu && await page.locator("#inspector").isVisible() &&
    (await opens()).length === 0,
    "列表右键阻止浏览器默认菜单，不更改当前阅读选择，也不提前跳转");
  await page.locator("#node-context-source").click();
  const first = await opens();
  check(first.length === 1 && first[0].payload.nodeId === "caller" &&
    await page.evaluate(payload => payload.projectId === window.__ATLAS_TEST__.state.graph.project.id &&
      payload.expectedSnapshotId === window.__ATLAS_TEST__.state.graph.snapshotId, first[0].payload) &&
    await selected() === selectedBeforeMenu && await page.locator("#node-context-menu").isHidden(),
    "列表菜单点击跳转只发送一次，并绑定右键目标、项目和源码快照");

  await box("callee").click({ button: "right" }); await page.locator("#node-context-menu").waitFor({ state: "visible" });
  check((await opens()).length === 1 && await page.locator("#graph-viewport").evaluate(node =>
    !node.classList.contains("dragging") && !node.classList.contains("node-dragging")),
    "图节点右键不启动拖动，也不隐式打开源码");
  await page.locator("#node-context-source").dblclick();
  check((await opens()).length === 2 && (await opens()).at(-1).payload.nodeId === "callee" &&
    await page.locator("#inspector").isVisible() && await selected() === selectedBeforeMenu,
    "图节点菜单双击只发送一次跳转，第二下不穿透画布或收起阅读面板");

  await nodeMenu(page, "navigation", "center-work");
  await page.keyboard.press("ArrowDown"); await page.keyboard.press("ArrowUp");
  check(await page.locator("#node-context-source").evaluate(node => document.activeElement === node),
    "列表 Shift+F10 打开菜单后，方向键保持可操作的菜单焦点");
  await page.keyboard.press("Enter");
  check((await opens()).length === 3 && (await opens()).at(-1).payload.nodeId === "center-work",
    "键盘 Enter 执行菜单项，只跳转右键菜单绑定的节点");
  await nodeMenu(page, "graph", "center-entry"); await page.keyboard.press("Tab");
  check(await page.locator("#node-context-menu").isHidden() && (await opens()).length === 3,
    "Tab 离开菜单关闭浮层，不触发源码跳转");

  await nodeMenu(page, "graph", "root");
  check(await page.locator("#node-context-source").isDisabled(), "没有源码锚点的项目节点显示禁用的跳转项");
  await page.keyboard.press("Enter"); await page.keyboard.press("Escape");
  await nodeMenu(page, "graph", "dep");
  check(await page.locator("#node-context-source").isDisabled() && (await opens()).length === 3,
    "外部依赖不会绕过现有源码定位边界");
  await page.keyboard.press("Escape");
  await nodeMenu(page, "graph", "center");
  await page.locator("#zoom-fit").click();
  check(await page.locator("#node-context-menu").isHidden() && (await opens()).length === 3,
    "菜单外点击正常关闭，地图工具不会变成隐式跳转");

  const ctrlPoint = await box("center").boundingBox();
  await page.locator('.graph-node[data-node-id="center"]').dispatchEvent("pointerdown", {
    pointerId: 17, button: 0, ctrlKey: true, isPrimary: true, clientX: ctrlPoint.x + 20, clientY: ctrlPoint.y + 20,
    bubbles: true, cancelable: true
  });
  await page.locator('.graph-node[data-node-id="center"]').evaluate((node, point) => {
    node.dispatchEvent(new MouseEvent("contextmenu", {
      button: 0, ctrlKey: true, clientX: point.x + 20, clientY: point.y + 20, bubbles: true, cancelable: true
    }));
  }, ctrlPoint);
  await page.locator("#graph-viewport").dispatchEvent("pointerup", { pointerId: 17, button: 0, ctrlKey: true, bubbles: true });
  check(await page.locator("#node-context-menu").isVisible() && await selected() === selectedBeforeMenu &&
    (await opens()).length === 3 && await page.locator("#graph-viewport").evaluate(node => !node.classList.contains("dragging")),
    "macOS Ctrl+单击菜单不会残留拖动，也不会在 pointerup 重选或跳转");
  await page.keyboard.press("Escape");

  await page.locator("#maximize-map").click(); await settle(); await page.locator("#zoom-fit").click();
  await nodeMenu(page, "graph", "center"); await page.keyboard.press("Escape");
  check(await page.locator("#maximize-map").getAttribute("aria-pressed") === "true" &&
    await page.locator("#node-context-menu").isHidden() && (await opens()).length === 3,
    "最大化时 Escape 仅关闭节点菜单，不同时退出最大化");
  await page.keyboard.press("Escape");

  for (const [width, dark] of [[1360, false], [600, true]]) {
    await page.setViewportSize({ width, height: 900 });
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    await page.locator("#zoom-fit").click(); await settle();
    const viewport = await page.locator("#graph-viewport").boundingBox();
    await page.locator('.graph-node[data-node-id="center"]').evaluate((node, viewport) => {
      node.dispatchEvent(new MouseEvent("contextmenu", {
        clientX: viewport.x + viewport.width - 1, clientY: viewport.y + viewport.height - 1,
        button: 2, bubbles: true, cancelable: true
      }));
    }, viewport);
    const menuBox = await page.locator("#node-context-menu").boundingBox();
    check(menuBox.x >= viewport.x && menuBox.y >= viewport.y &&
      menuBox.x + menuBox.width <= viewport.x + viewport.width &&
      menuBox.y + menuBox.height <= viewport.y + viewport.height &&
      Math.abs(menuBox.x + menuBox.width - (viewport.x + viewport.width - 6)) <= 1 &&
      Math.abs(menuBox.y + menuBox.height - (viewport.y + viewport.height - 6)) <= 1 &&
      await page.locator("#node-context-source").evaluate(node => {
        const style = getComputedStyle(node); return parseFloat(style.minHeight) >= 32 && style.color !== style.backgroundColor;
      }),
      width + "px " + (dark ? "深色" : "浅色") + "菜单不溢出画布，操作高度与主题文字可读");
    await page.screenshot({ path: screenshots + "/node-menu-" + width + "-" + (dark ? "dark" : "light") + ".png", fullPage: true });
    await page.keyboard.press("Escape");
  }
  await page.setViewportSize({ width: 1360, height: 900 }); await settle(); await page.locator("#zoom-fit").click();
  await nodeMenu(page, "graph", "center");
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  check(await page.locator("#node-context-menu").isHidden() && (await opens()).length === 3,
    "图状态重绘关闭旧菜单，旧目标不会延后发送导航");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["execute-command", "open-directory", "open-file", "set-window-mode"].includes(message.type))),
    "全部节点交互没有旁路命令、目录打开或宿主窗口副作用");
}

function makeEdgeAlignmentFixture() {
  const fixture = makeFileFocusFixture();
  const ids = new Set(["caller-entry", "center-entry", "center-work", "callee-run"]);
  fixture.graph.nodes = fixture.graph.nodes.filter(node => ids.has(node.id)).map(node => ({ ...node, parentId: null }));
  fixture.graph.edges = [
    { id: "axis-short", from: "caller-entry", to: "center-entry", kind: "calls", confidence: "confirmed" },
    { id: "axis-long", from: "caller-entry", to: "center-work", kind: "calls", confidence: "candidate" },
    { id: "axis-horizontal", from: "center-work", to: "callee-run", kind: "references", confidence: "confirmed" },
    { id: "axis-self", from: "callee-run", to: "callee-run", kind: "calls", confidence: "candidate" }
  ].map(edge => ({ ...edge, evidence: "箭头轴心合成夹具", conditions: [] }));
  fixture.workspace.view = { ...fixture.workspace.view, selectedNode: null, focusedNode: null, expanded: [],
    filters: ["kind:all", "edge:all", "all-edges", "layout:compact-v2"], path: [],
    nodePositions: { "caller-entry": { x: 70, y: 70 }, "center-entry": { x: 325, y: 70 },
      "center-work": { x: 580, y: 330 }, "callee-run": { x: 70, y: 330 } } };
  return fixture;
}

/** 检查真实 SVG 末段与 marker 轴心；箭头大小、单位和选中后的粗细沿用既有设置。 */
async function verifyEdgeAlignment(page) {
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await page.locator("#zoom-fit").click(); await settle();
  const measure = () => page.evaluate(() => {
    const graph = window.__ATLAS_TEST__.state.graph;
    const positions = new Map([...document.querySelectorAll(".graph-node")].map(node => {
      const m = node.transform.baseVal.consolidate().matrix, box = node.querySelector(".node-box");
      return [node.dataset.nodeId, { x: m.e, y: m.f, width: +box.getAttribute("width"), height: +box.getAttribute("height") }];
    }));
    return [...document.querySelectorAll(".graph-edge")].map(path => {
      const edge = graph.edges.find(edge => edge.id === path.dataset.edgeId), box = positions.get(edge.to);
      const length = path.getTotalLength(), end = path.getPointAtLength(length), p16 = path.getPointAtLength(length - 16),
        p31 = path.getPointAtLength(length - 31);
      const vertical = Math.abs(end.x - p31.x) < .03, horizontal = Math.abs(end.y - p31.y) < .03;
      const straight = vertical && Math.abs(end.x - p16.x) < .03 || horizontal && Math.abs(end.y - p16.y) < .03;
      const gap = Math.min(Math.abs(end.x - box.x), Math.abs(end.x - box.x - box.width),
        Math.abs(end.y - box.y), Math.abs(end.y - box.y - box.height));
      const outside = end.x < box.x || end.x > box.x + box.width || end.y < box.y || end.y > box.y + box.height;
      const marker = document.querySelector(path.getAttribute("marker-end").slice(4, -1));
      return { id: edge.id, straight, outside, gap, lastLength: Math.hypot(end.x - p31.x, end.y - p31.y),
        width: +marker.getAttribute("markerWidth"), height: +marker.getAttribute("markerHeight"),
        units: marker.getAttribute("markerUnits") || "strokeWidth", refX: +marker.getAttribute("refX"), refY: +marker.getAttribute("refY"),
        stroke: +getComputedStyle(path).strokeWidth.replace("px", ""), dash: getComputedStyle(path).strokeDasharray };
    });
  });
  const results = [];
  for (const dark of [false, true]) {
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    if (await page.locator("#clear-edge-selection").isVisible()) await page.locator("#clear-edge-selection").click();
    await page.locator("#zoom-fit").click(); await settle();
    const plain = await measure();
    check(plain.length === 4 && plain.every(row => row.straight && row.outside && Math.abs(row.gap - 3) < .05 &&
      Math.abs(row.lastLength - 31) < .05), (dark ? "深色" : "浅色") + "短距离、长斜线、横线和自环末段沿边法线直入，端点停在边框外");
    check(plain.every(row => row.width === 7 && row.height === 7 && row.units === "strokeWidth" && row.refX === 7 && row.refY === 3.5),
      (dark ? "深色" : "浅色") + "marker保持原7×7与strokeWidth单位，轴心和尖端引用点准确");
    await page.screenshot({ path: screenshots + "/edge-axis-" + (dark ? "dark" : "light") + "-unselected.png", fullPage: true });
    await page.locator('[data-edge-hit="axis-long"]').focus(); await page.keyboard.press("Enter");
    const focused = await measure(), arrow = focused.find(row => row.id === "axis-long");
    check(arrow.straight && arrow.stroke === 3.5 && arrow.stroke * arrow.width < 31 && arrow.dash !== "none" &&
      await page.locator(".graph-node.edge-endpoint").count() === 2 &&
      await page.locator('[data-edge-hit="axis-long"]').evaluate(node => getComputedStyle(node).outlineStyle === "none"),
      (dark ? "深色" : "浅色") + "键盘选边保留加粗、虚线和端点高亮，尾部中心直入且没有外接矩形");
    await page.screenshot({ path: screenshots + "/edge-axis-" + (dark ? "dark" : "light") + "-selected.png", fullPage: true });
    const tip = await page.locator('[data-edge-id="axis-long"]').evaluate(path => {
      const p = path.getPointAtLength(path.getTotalLength()), point = new DOMPoint(p.x, p.y).matrixTransform(path.getScreenCTM());
      return { x: point.x, y: point.y };
    });
    await page.screenshot({ path: screenshots + "/edge-axis-" + (dark ? "dark" : "light") + "-tip.png",
      clip: { x: Math.max(0, Math.min(1160, tip.x - 100)), y: Math.max(0, Math.min(660, tip.y - 180)), width: 200, height: 240 } });
    results.push({ dark, plain, focused });
  }
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message => message.type === "open-source")),
    "选边高亮和箭头检查没有触发编辑器跳转");
  await writeFile(screenshots + "/edge-axis-measurements.json", JSON.stringify(results, null, 2));
}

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

/** 文件关系定向夹具：调用者 → 当前文件 → 被调用者 / 外部包；无关文件只存在于项目结构。 */
function makeFileFocusFixture() {
  const fixture = makeFixture(), graph = fixture.graph, pkg = graph.packages[0], dep = graph.packages[1];
  const base = graph.nodes.find(node => node.id === "build");
  const source = (id, path, kind, external = false) => ({
    ...structuredClone(base.source), package: structuredClone(external ? dep : pkg), path, kind,
    symbol: (external ? "test_log::" : "file_fixture::") + id.replaceAll("-", "_"),
    excerpt: "// 合成文件关系夹具\npub fn " + id.replaceAll("-", "_") + "() {}\n"
  });
  const node = (id, name, kind, parentId, path, external = false) => ({
    ...structuredClone(base), id, name, kind, parentId,
    signature: kind === "function" ? "pub fn " + name + "()" : "",
    packageId: external ? dep.id : pkg.id, external, entryPoint: false,
    qualifiedName: (external ? "test_log::" : "file_fixture::") + name,
    source: ["project", "package", "target"].includes(kind) ? null : source(id, path, kind, external)
  });
  graph.nodes = [
    node("root", "atlas-ui-fixture", "project", null),
    node("pkg", "file_fixture", "package", "root"),
    node("lib", "lib", "target", "pkg"),
    node("center", "center.rs", "file", "lib", "src/center.rs"),
    node("center-entry", "center_entry", "function", "center", "src/center.rs"),
    node("center-work", "center_work", "function", "center", "src/center.rs"),
    node("caller", "caller.rs", "file", "lib", "src/caller.rs"),
    node("caller-entry", "caller_entry", "function", "caller", "src/caller.rs"),
    node("callee", "callee.rs", "file", "lib", "src/callee.rs"),
    node("callee-run", "callee_run", "function", "callee", "src/callee.rs"),
    node("unrelated", "unrelated.rs", "file", "lib", "src/unrelated.rs"),
    node("unrelated-fn", "unrelated_fn", "function", "unrelated", "src/unrelated.rs"),
    node("dep", "test_log", "package", null, "", true),
    node("dep-fn", "emit", "function", "dep", "/test/cache/test_log/src/lib.rs", true)
  ];
  graph.edges = graph.nodes.filter(node => node.parentId).map(node => ({
    id: "contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "合成语法结构", conditions: []
  }));
  const call = (id, from, to, confidence = "candidate") => ({
    id, from, to, kind: "calls", confidence, evidence: "文件关系测试：" + id, conditions: []
  });
  graph.edges.push(call("file-upstream", "caller-entry", "center-entry"),
    call("file-internal", "center-entry", "center-work"),
    call("file-downstream", "center-work", "callee-run"),
    call("file-external", "center-work", "dep-fn"),
    { id: "package-dependency", from: "pkg", to: "dep", kind: "resolves-dependency",
      confidence: "confirmed", evidence: "包声明不是文件调用关系", conditions: [] });
  graph.coverage.filesDiscovered = 4; graph.coverage.filesAnalyzed = 4;
  fixture.workspace.view = { ...fixture.workspace.view, selectedNode: "unrelated-fn", tab: "map",
    expanded: ["root", "pkg", "lib", "unrelated"], filters: ["kind:all", "edge:all", "layout:compact-v2"],
    nodePositions: { center: { x: 2750, y: 1850 }, caller: { x: -600, y: 120 } } };
  return fixture;
}

/** A/B 笔记使用不同源码锚点；B 还保留历史绑定，避免只验证编辑框文案。 */
function makeFocusNotesFixture() {
  const fixture = makeFileFocusFixture(), createdAt = "2026-12-10T20:07:00Z";
  const first = fixture.graph.nodes.find(node => node.id === "unrelated-fn");
  const neighbor = fixture.graph.nodes.find(node => node.id === "caller");
  neighbor.source.contentHash = "b".repeat(64);
  const note = (id, node, title, body) => ({ id, title, author: "fixture", scope: "project-usage", status: "verified", tags: [],
    createdAt, updatedAt: createdAt,
    revisions: [{ id: id + "-revision", body, createdAt, origin: "manual" }],
    bindings: [{ id: id + "-binding", anchor: structuredClone(node.source), revisionId: id + "-revision",
      migratedFrom: null, confirmedAt: createdAt }] });
  const a = note("focus-note-a", first, "A 的已有笔记", "A 的已保存理解，绑定 unrelated.rs。");
  const b = note("focus-note-b", neighbor, "B 的已有笔记", "B 的已保存理解，绑定 caller.rs。");
  b.revisions.unshift({ id: "focus-note-b-old-revision", body: "B 的历史正文", createdAt, origin: "manual" });
  b.bindings.unshift({ id: "focus-note-b-old-binding", anchor: { ...structuredClone(neighbor.source),
    contentHash: "f".repeat(64), snapshotId: "older-notes-snapshot" }, revisionId: "focus-note-b-old-revision",
    migratedFrom: null, confirmedAt: createdAt });
  b.bindings[1].migratedFrom = "focus-note-b-old-binding";
  fixture.workspace.notes = [a, b];
  fixture.workspace.view.path = [first.id, neighbor.id];
  return fixture;
}

function makeApiPermissionFixture() {
  const fixture = makeFixture(), source = fixture.graph.nodes.find(node => node.id === "build").source;
  fixture.workspace.view.tab = "map"; fixture.workspace.view.selectedNode = "build";
  fixture.workspace.config.ai = { ...fixture.workspace.config.ai, mode: "compatible-api",
    endpoint: "https://api.deepseek.com", model: "fixture-model", secretName: "fixture-key" };
  fixture.workspace.requests = [{
    id: "fixture-restored-permission", projectId: fixture.projectId, kind: "explain",
    question: "已保存的等待授权问题", graphSnapshotId: fixture.graph.snapshotId,
    anchors: [structuredClone(source)], status: "pending", createdAt: "2026-12-11T00:00:00Z", resultId: null,
    apiAuthorization: { configFingerprint: "fixture-permission-fingerprint" },
    error: "需要为此 API 域名授权。"
  }];
  return fixture;
}

/** 只验证权限交接 UI：所有宿主动作与进度均为内存模拟，不发网络或模型请求。 */
async function verifyApiPermissions(page) {
  await includes(page, "inspector-title", "build");
  await page.locator('[data-inspector="analysis"]').click();
  const restored = page.locator('.request-card[data-request-id="fixture-restored-permission"]');
  check((await restored.textContent()).includes("等待网络授权") && (await restored.textContent()).includes("尚未发送到模型") &&
    !(await restored.textContent()).includes("fixture-permission-fingerprint") &&
    await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
      ["ai-request", "open-plugin-permissions", "show-api-authorization-notice", "open-authorization-actions", "open-notification-center", "continue-api-request", "authorize-api-request"].includes(message.type))),
    "首次 ready 恢复等待授权卡片时明确尚未发送，不展示指纹，也不自动授权或重发");
  await page.locator("#ai-settings").click();
  check((await page.locator("#api-config").textContent()).includes("API 地址（基础地址或完整端点）") &&
    (await page.locator("#api-endpoint-help").textContent()).includes("https://api.deepseek.com") &&
    (await page.locator("#api-endpoint-help").textContent()).includes("/v1/chat/completions") &&
    (await page.locator("#api-endpoint-help").textContent()).includes("/v1/responses"),
    "API 设置说明基础地址默认 Chat Completions，完整端点明确区分两种协议");
  await page.locator("#plugin-permissions").click();
  check(await page.evaluate(() => window.__ATLAS_TEST__.permissionOpens === 1 &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")) &&
    await page.locator("#settings-dialog").isVisible(), "设置的插件权限按钮仅请求打开权限页，不保存配置或发模型请求");
  await page.locator("#config-endpoint").fill("https://api.deepseek.com");
  await page.locator("#save-config").click(); await page.locator("#settings-dialog").waitFor({ state: "hidden" });
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.endpoint === "https://api.deepseek.com"),
    "基础地址可原样提交配置，由后端统一规范化端点");
  check((await restored.locator(".authorization-help").textContent()).includes("Atlas：授权并继续 AI 解读"),
    "等待卡始终提供 IDE 动作搜索命令名，不依赖原生通知是否可见");
  check(await restored.getByRole("button").count() === 4 &&
    await restored.getByRole("button", { name: "显示授权通知", exact: true }).count() === 0,
    "打开授权入口替换旧通知按钮，卡片保持四个明确动作");
  await restored.getByRole("button", { name: "打开授权入口", exact: true }).click();
  await includes(page, "toast-region", "已请求打开 IDE 动作搜索");
  check(await page.evaluate(() => window.__ATLAS_TEST__.authorizationActionRequests === 1 &&
    window.__ATLAS_TEST__.messages.some(message => message.type === "open-authorization-actions" &&
      message.payload.requestId === "fixture-restored-permission" && message.payload.projectId === "ui-test-project")) &&
    (await page.locator("#toast-region").textContent()).includes("Atlas：授权并继续 AI 解读"),
    "授权入口发送绑定本项目等待请求的界面操作，回执只说明已请求");
  await page.evaluate(() => { window.__ATLAS_TEST__.authorizationActionsError = true; });
  await restored.getByRole("button", { name: "打开授权入口", exact: true }).click();
  await includes(page, "banner", "AUTHORIZATION_ACTIONS_UNAVAILABLE");
  check((await restored.locator(".authorization-help").textContent()).includes("Atlas：授权并继续 AI 解读") &&
    await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.requests[0].status === "pending") &&
    await restored.getByRole("button", { name: "打开授权入口", exact: true }).isEnabled(),
    "原生入口失败保留完整手动指引和等待状态，可重试而不发送模型");
  await page.locator("#banner-dismiss").click();
  await restored.getByRole("button", { name: "通知中心", exact: true }).click();
  await includes(page, "toast-region", "已请求切换 IDE 通知中心");
  check(await page.evaluate(() => window.__ATLAS_TEST__.notificationCenterRequests === 1 &&
    window.__ATLAS_TEST__.state.workspace.requests[0].status === "pending" &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")),
    "通知中心按钮只请求界面切换，不宣告已打开，也不续发模型请求");
  await page.evaluate(() => { window.__ATLAS_TEST__.notificationCenterError = true; });
  await restored.getByRole("button", { name: "通知中心", exact: true }).click();
  await includes(page, "banner", "NOTIFICATION_CENTER_UNAVAILABLE");
  check((await restored.locator(".authorization-help").textContent()).includes("Atlas：授权并继续 AI 解读") &&
    (await restored.textContent()).includes("等待网络授权") &&
    await restored.getByRole("button", { name: "通知中心", exact: true }).isEnabled(),
    "通知中心失败不隐藏动作搜索指引、不改变等待请求，也不锁死重试入口");
  await page.screenshot({ path: screenshots + "/api-notification-fallback-light.png", fullPage: true });
  await page.locator("#banner-dismiss").click();
  await restored.getByRole("button", { name: "插件权限", exact: true }).click();
  check(await page.evaluate(() => window.__ATLAS_TEST__.authorizationActionRequests === 2 && window.__ATLAS_TEST__.permissionNotices === 0 && window.__ATLAS_TEST__.permissionOpens === 2 &&
    window.__ATLAS_TEST__.state.workspace.requests[0].status === "pending" &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")) &&
    (await restored.textContent()).includes("尚未发送到模型"),
    "等待卡片只打开原生授权入口或权限页，点击这些按钮不启动任务");
  await restored.getByRole("button", { name: "取消请求", exact: true }).click();
  await includes(page, "toast-region", "已取消尚未发送的 API 请求");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.pushState();
    const request = { ...structuredClone(memory.state.workspace.requests[0]), status: "pending",
      apiAuthorization: { configFingerprint: "late-permission-fingerprint" } };
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId, request } });
  });
  check((await restored.textContent()).includes("已停止接收") &&
    await restored.getByRole("button", { name: "打开授权入口", exact: true }).count() === 0 &&
    !(await restored.textContent()).includes("尚未发送到模型"),
    "取消等待授权请求后恢复状态或迟到进度都不复活授权入口");
  await page.evaluate(() => { window.__ATLAS_TEST__.requireApiAuthorization = true; });
  await page.locator("#ai-question").fill("新的权限等待问题，必须由原生通知继续。");
  await page.locator("#ai-send").click();
  await includes(page, "toast-region", "等待网络授权，尚未发送模型请求");
  const request = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.requests.at(-1)));
  const card = page.locator('.request-card[data-request-id="' + request.id + '"]');
  check(request.status === "pending" && Boolean(request.apiAuthorization) &&
    (await card.textContent()).includes("等待网络授权") &&
    !(await page.locator("#toast-region").textContent()).includes("AI 请求已提交") &&
    await page.locator("#ai-question").inputValue() === "新的权限等待问题，必须由原生通知继续。",
    "permission-required 回复保留问题并显示尚未发送，不能误称请求已提交");
  const beforeReplay = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.length) === beforeReplay,
    "等待授权的重复 state 只更新显示，不自动再弹通知或重发 AI");
  await page.screenshot({ path: screenshots + "/api-permission-light.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/api-permission-dark.png", fullPage: true });
  await page.evaluate(id => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.find(request => request.id === id);
    // 模拟用户在原生通知授权后的宿主进度，页面没有可直接续发的命令。
    request.status = "streaming"; request.apiAuthorization = null; request.error = null;
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
      request: structuredClone(request), delta: "合成进度：正在解释源码。" } });
  }, request.id);
  check((await card.textContent()).includes("正在生成") &&
    (await card.textContent()).includes("合成进度") &&
    await card.getByRole("button", { name: "打开授权入口", exact: true }).count() === 0,
    "原生授权后的宿主 streaming 更新沿用同一请求，移除等待授权入口");
  await page.evaluate(id => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.find(request => request.id === id);
    const analysis = { id: "fixture-authorized-result", requestId: id, kind: request.kind,
      title: "授权后的合成解读", markdown: "### 源码事实\n\n这是一份**合成结果**。",
      anchors: structuredClone(request.anchors), graphSnapshotId: request.graphSnapshotId,
      status: "saved", origin: "compatible-api", createdAt: "2026-12-11T00:01:00Z" };
    request.status = "completed"; request.resultId = analysis.id;
    memory.state.workspace.analyses.push(analysis);
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
      request: structuredClone(request), analysis } });
  }, request.id);
  check((await card.textContent()).includes("已回写") &&
    await page.locator("#analysis-list strong").filter({ hasText: "合成结果" }).count() === 1 &&
    await card.getByRole("button", { name: "打开授权入口", exact: true }).count() === 0,
    "同一授权请求的完成状态和 Markdown 预览继续正常显示");
  check(await page.evaluate(() => {
    const messages = window.__ATLAS_TEST__.messages;
    return messages.filter(message => message.type === "ai-request").length === 1 &&
      !messages.some(message => ["continue-api-request", "authorize-api-request", "execute-command"].includes(message.type));
  }), "前端只发送一次明确发起的 AI 请求，从不伪装原生通知继续命令");
}

/** 最大化与阅读栏只使用合成节点和内存草稿，不触发宿主窗口模式或原生全屏。 */
async function verifyCanvasPanel(page) {
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const blank = () => page.locator("#graph-viewport").evaluate(viewport => {
    const r = viewport.getBoundingClientRect();
    for (const x of [r.left + 12, r.right - 12, r.left + r.width / 2]) {
      for (const y of [r.top + 12, r.bottom - 12, r.top + r.height / 2]) {
        const hit = document.elementFromPoint(x, y);
        if (hit?.closest("#graph-viewport") && !hit.closest(".graph-node,.graph-edge-hit,button")) return { x, y };
      }
    }
    return null;
  });
  const blankClick = async () => {
    const point = await blank(); assert.ok(point, "合成地图须存在可点空白");
    await page.mouse.click(point.x, point.y); await settle();
  };
  const selectA = async () => {
    await page.locator("#zoom-fit").click();
    await page.locator('.graph-node[data-node-id="unrelated-fn"] .node-box').click();
    await includes(page, "inspector-title", "unrelated_fn"); await settle();
  };
  await includes(page, "inspector-title", "unrelated_fn");
  await page.locator("#format-map").click(); await settle();
  check(await page.locator("#inspector-pin").getAttribute("aria-pressed") === "false" &&
    await page.locator(".inspector-header #open-source").count() === 0 &&
    await page.locator(".source-toolbar #open-source").count() === 0,
    "阅读栏默认未固定，头部使用固定图标，源码跳转集中到节点菜单");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#related-notes .related-note").filter({ hasText: "A 的已有笔记" }).click();
  await page.locator("#note-title").fill("面板开合测试草稿");
  await page.locator("#note-body").fill("最大化、固定、空白关闭不能丢失这段未保存正文。");
  const savedNotes = await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes));
  await page.locator("#inspector-splitter").focus(); await page.keyboard.press("ArrowLeft"); await settle();
  const originalWidth = await page.locator("#inspector").evaluate(node => node.getBoundingClientRect().width);
  const originalGraphWidth = await page.locator("#graph-viewport").evaluate(node => node.getBoundingClientRect().width);
  await blankClick();
  check(await page.locator("#inspector").isHidden() && await page.locator("#inspector-splitter").isHidden() &&
    await page.locator('.graph-node[data-node-id="unrelated-fn"]').getAttribute("class").then(value => value.includes("selected")) &&
    await page.locator("#graph-viewport").evaluate(node => node.getBoundingClientRect().width) > originalGraphWidth + originalWidth - 2,
    "未固定阅读栏仅在画布空白点击后收起，选中节点保留且释放整栏宽度");
  await selectA();
  check(await page.locator("#inspector").isVisible() &&
    Math.abs(await page.locator("#inspector").evaluate(node => node.getBoundingClientRect().width) - originalWidth) < 1 &&
    await page.locator("#note-title").inputValue() === "面板开合测试草稿" &&
    await page.locator("#note-body").inputValue() === "最大化、固定、空白关闭不能丢失这段未保存正文。",
    "再次点同一图节点重新展开阅读栏，宽度、笔记选择和未保存草稿保持");
  const pan = await blank(); assert.ok(pan);
  await page.mouse.move(pan.x, pan.y); await page.mouse.down();
  await page.mouse.move(pan.x + 28, pan.y + 22, { steps: 4 }); await page.mouse.up();
  check(await page.locator("#inspector").isVisible(), "拖动画布平移不误关阅读栏");
  await page.locator("#zoom-fit").click();
  const box = await page.locator('.graph-node[data-node-id="unrelated-fn"] .node-box').boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2); await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 + 18, box.y + box.height / 2 + 15, { steps: 4 }); await page.mouse.up();
  check(await page.locator("#inspector").isVisible(), "拖动节点不误关阅读栏或切换笔记");
  await page.locator("#zoom-fit").click();
  const edgePoint = await page.evaluate(() => {
    const bounds = document.getElementById("graph-viewport").getBoundingClientRect();
    for (const path of document.querySelectorAll(".graph-edge-hit")) for (const factor of [.5, .35, .65]) {
      const point = path.getPointAtLength(path.getTotalLength() * factor);
      const screen = new DOMPoint(point.x, point.y).matrixTransform(path.getScreenCTM());
      if (screen.x > bounds.left + 4 && screen.x < bounds.right - 4 && screen.y > bounds.top + 4 && screen.y < bounds.bottom - 4 &&
        document.elementFromPoint(screen.x, screen.y)?.closest(".graph-edge-hit")) return { x: screen.x, y: screen.y };
    }
    return null;
  });
  assert.ok(edgePoint, "合成图须有可点击关系线");
  await page.mouse.click(edgePoint.x, edgePoint.y);
  check(await page.locator("#inspector").isVisible() && await page.locator(".graph-node.edge-endpoint").count() === 2 &&
    await page.locator("#note-title").inputValue() === "面板开合测试草稿",
    "点击关系线仅点亮两端，阅读栏和当前草稿保留");
  await page.locator("#inspector-pin").click(); await blankClick();
  check(await page.locator("#inspector").isVisible() &&
    await page.locator("#inspector-pin").getAttribute("aria-pressed") === "true",
    "固定后的阅读栏在空白点击时常开");
  await page.locator("#inspector-pin").click();
  check(await page.locator("#inspector").isVisible(), "取消固定不立即打断当前阅读");
  await blankClick(); check(await page.locator("#inspector").isHidden(), "取消固定后下一次空白点击再收起");
  await selectA(); await page.locator("#inspector-pin").click();
  await page.locator("#show-candidates").uncheck(); await page.locator("#show-candidates").check();
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  const savedView = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view));
  check(savedView.filters.includes("inspector:pinned") &&
    !savedView.filters.some(value => /inspector:(?:open|closed)|maximized/.test(value)),
    "筛选更新保留阅读栏固定偏好，保存不写入临时开合或最大化状态");
  await page.locator("#inspector-pin").click(); await blankClick(); await page.locator("#restore-view").click();
  check(await page.locator("#inspector").isVisible() &&
    await page.locator("#inspector-pin").getAttribute("aria-pressed") === "true" &&
    await page.locator("#note-title").inputValue() === "面板开合测试草稿",
    "恢复视图恢复固定偏好，同时保留原笔记草稿");

  const measurements = [];
  for (const [width, height, dark] of [[1360, 900, false], [1360, 900, true], [600, 900, false], [600, 900, true]]) {
    await page.setViewportSize({ width, height });
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark); await settle();
    const before = await page.locator("#graph-viewport").evaluate(node => {
      const r = node.getBoundingClientRect(); return { width: r.width, height: r.height };
    });
    await page.locator("#maximize-map").click(); await settle();
    const after = await page.evaluate(() => {
      const r = document.getElementById("graph-viewport").getBoundingClientRect();
      const exit = document.getElementById("maximize-map").getBoundingClientRect();
      return { width: r.width, height: r.height, x: r.x, y: r.y, bottom: r.bottom,
        exit: { x: exit.x, right: exit.right, y: exit.y, bottom: exit.bottom },
        overflow: document.documentElement.scrollWidth > innerWidth, fullscreen: !!document.fullscreenElement };
    });
    check(after.width >= width - 2 && after.height > before.height + 50 && !after.overflow && !after.fullscreen &&
      await page.locator(".app-header").isHidden() && await page.locator(".navigation-row").isHidden() &&
      await page.locator("#node-sidebar").isHidden() && await page.locator("#inspector").isHidden() &&
      after.exit.x >= 0 && after.exit.right <= width + 1 && after.exit.bottom < after.bottom &&
      (await page.locator("#maximize-map").textContent()).includes("退出最大化"),
      width + (dark ? " 深色" : " 浅色") + "画布最大化占满 Atlas 宽度并增加高度，保留清晰退出且无水平溢出");
    if (width === 1360 && !dark) {
      await page.keyboard.press("ControlOrMeta+s");
      await includes(page, "toast-region", "视图与阅读路径已保存");
      check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message => message.type === "save-note")),
        "最大化隐藏笔记后保存快捷键只保存地图，不提交隐藏的笔记草稿");
    }
    await page.locator("#zoom-fit").click();
    check(await page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized")) &&
      await page.locator("#zoom-fit").getAttribute("aria-label") === "适应地图大小",
      width + (dark ? " 深色" : " 浅色") + "适应地图与最大化分别工作，适应按钮不退出最大化");
    await page.screenshot({ path: screenshots + "/canvas-max-" + width + (dark ? "-dark" : "-light") + ".png", fullPage: true });
    if (dark) {
      await page.locator("#graph-viewport").focus(); await page.keyboard.press("Escape");
    } else await page.locator("#maximize-map").click();
    await settle();
    check(await page.locator(".app-header").isVisible() && await page.locator("#inspector").isVisible() &&
      await page.locator("#inspector-pin").getAttribute("aria-pressed") === "true" &&
      await page.locator("#note-title").inputValue() === "面板开合测试草稿" &&
      !await page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized")),
      width + (dark ? " 深色 Escape" : " 浅色按钮") + "退出恢复侧栏、固定状态与未保存草稿");
    measurements.push({ width, height, dark, before, after });
  }
  await page.setViewportSize({ width: 1360, height: 900 }); await settle();
  check(Math.abs(await page.locator("#inspector").evaluate(node => node.getBoundingClientRect().width) - originalWidth) < 1 &&
    await page.evaluate(saved => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes) === saved &&
      !window.__ATLAS_TEST__.messages.some(message => ["save-note", "migrate-note", "set-window-mode"].includes(message.type)), savedNotes),
    "最大化、窄屏和恢复不修改面板宽度偏好、笔记绑定，也不请求宿主窗口模式");
  await writeFile(screenshots + "/canvas-panel-measurements.json", JSON.stringify(measurements, null, 2));
  await page.screenshot({ path: screenshots + "/inspector-pinned-dark.png", fullPage: true });
}

/** 目录包含两个互不调用的文件，另有同名前缀目录及包内其他文件，用于区分范围语义。 */
function makePathFocusFixture() {
  const fixture = makeFocusNotesFixture(), graph = fixture.graph;
  const paths = { center: "backend/src/domain/center.rs", "center-entry": "backend/src/domain/center.rs",
    "center-work": "backend/src/domain/center.rs", caller: "tools/caller.rs", "caller-entry": "tools/caller.rs",
    callee: "shared/callee.rs", "callee-run": "shared/callee.rs", unrelated: "backend-extra/unrelated.rs",
    "unrelated-fn": "backend-extra/unrelated.rs" };
  for (const node of graph.nodes) if (paths[node.id]) node.source.path = paths[node.id];
  for (const note of fixture.workspace.notes) for (const binding of note.bindings) {
    binding.anchor.path = note.id === "focus-note-a" ? paths["unrelated-fn"] : paths.caller;
  }
  for (const [id, path] of [["peer", "backend/src/domain/peer.rs"], ["package-only", "backend/src/other.rs"]]) {
    const file = structuredClone(graph.nodes.find(node => node.id === "center"));
    file.id = id; file.name = path.split("/").at(-1); file.qualifiedName = "file_fixture::" + path;
    file.source.path = path; file.source.symbol = file.qualifiedName; graph.nodes.push(file);
    graph.edges.push({ id: "contains-" + id, from: "lib", to: id, kind: "contains", confidence: "confirmed",
      evidence: "合成目录包含", conditions: [] });
  }
  fixture.workspace.view.nodePositions = {};
  fixture.pendingFileFocus = { commandId: "path-first-ready", nodeId: "center", focusMode: "path-relations",
    projectId: fixture.projectId, snapshotId: graph.snapshotId,
    analysisScope: { kind: "directory", path: "backend/src/domain", label: "domain" } };
  return fixture;
}

/** 与真实宿主一样分别覆盖 ready 回放和匿名 select-node → state；不注入过滤后的图。 */
async function verifyPathFocus(page) {
  const ids = () => page.locator(".graph-node").evaluateAll(nodes => nodes.map(node => node.dataset.nodeId));
  const ackCount = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "file-focus-applied").length);
  const command = (id, scope, focusMode = "path-relations") => page.evaluate(({ id, scope, focusMode }) => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(node => node.id === "center");
    const pending = { commandId: id, nodeId: node.id, focusMode, projectId: memory.state.projectId,
      snapshotId: memory.state.graph.snapshotId, ...(scope ? { analysisScope: scope } : {}) };
    memory.state.pendingFileFocus = pending; memory.state.fileAnalysisError = null;
    const packet = structuredClone(memory.state);
    memory.emit({ requestId: null, type: "select-node", ok: true, data: { ...pending, node: structuredClone(node) } });
    memory.emit({ requestId: null, type: "state", ok: true, data: packet });
  }, { id, scope, focusMode });
  const directory = { kind: "directory", path: "backend/src/domain", label: "domain" };
  await includes(page, "breadcrumbs", "domain · 目录关系");
  check(await ackCount() === 1 &&
    await ids().then(visible => ["center", "peer", "caller", "callee", "dep"].every(id => visible.includes(id)) &&
      !["center-entry", "center-work", "unrelated", "unrelated-fn", "package-only", "dep-fn"].some(id => visible.includes(id))) &&
    (await page.locator("#graph-groups").textContent()).includes("当前目录"),
    "首次 ready 的目录命令显示所有目录内文件及实际上下游，默认折叠符号并排除同名前缀目录");
  check(await page.evaluate(() => {
    const matrix = id => document.querySelector('.graph-node[data-node-id="' + id + '"]').transform.baseVal.consolidate().matrix;
    const a = matrix("center"), b = matrix("peer"); return Math.abs(a.f - b.f) < 1 && a.e !== b.e;
  }), "目录内同层文件并排布局，不用代表文件的独占顶行遮住关系线");
  await page.locator('.graph-node[data-node-id="caller"] .node-box').click();
  await includes(page, "inspector-title", "caller.rs");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#related-notes .related-note").filter({ hasText: "B 的已有笔记" }).click();
  await page.locator("#note-body").fill("目录范围内保留 B 的未保存理解。");
  const savedNotes = await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes));
  await page.locator("#upstream").click();
  check(await ids().then(visible => ["center", "peer", "caller"].every(id => visible.includes(id)) &&
    !["callee", "dep"].some(id => visible.includes(id))) && (await page.locator("#breadcrumbs").textContent()).includes("domain · 目录关系 · 上游"),
    "点击邻居后的上游筛选继续围绕整个目录，不缩为所选邻居或代表文件");
  await page.locator("#upstream").click(); await page.locator("#downstream").click();
  check(await ids().then(visible => ["center", "peer", "callee", "dep"].every(id => visible.includes(id)) && !visible.includes("caller")),
    "目录下游保留所有中心文件，仅显示被调用和依赖端");
  await page.locator("#focus-back").click(); await page.locator("#format-map").click();
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  const saved = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view));
  check(saved.focusedNode === "center" && saved.filters.includes("scope:path-relations") &&
    saved.filters.includes("scope-kind:directory") && saved.filters.includes("scope-path:backend%2Fsrc%2Fdomain"),
    "目录范围以已有 filters 保存路径段及类型，代表文件不替代目录身份");
  await page.locator("#reset-map").click(); check((await ids()).includes("unrelated"), "重置目录范围回到项目地图");
  await page.locator("#restore-view").click(); await includes(page, "breadcrumbs", "目录关系");
  check((await ids()).includes("peer") && !(await ids()).includes("unrelated") &&
    await page.locator("#note-body").inputValue() === "目录范围内保留 B 的未保存理解。",
    "恢复保存视图重建完整目录中心并保留邻居笔记草稿");
  await command("path-live-package", { kind: "package", path: "backend", label: "backend" });
  check(await ackCount() === 2 && (await page.locator("#breadcrumbs").textContent()).includes("backend · 包关系") &&
    (await ids()).includes("package-only") && !(await ids()).includes("unrelated") &&
    (await page.locator("#graph-groups").textContent()).includes("当前包"),
    "实时 select-node → state 的包命令只确认一次，包范围包含其他源文件而不含同名前缀目录");
  await page.locator('.graph-node[data-node-id="caller"] .node-box').click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.pendingFileFocus = { commandId: "path-live-package", nodeId: "center", focusMode: "path-relations",
      analysisScope: { kind: "package", path: "backend", label: "backend" }, projectId: memory.state.projectId,
      snapshotId: memory.state.graph.snapshotId };
    memory.pushState();
  });
  check(await ackCount() === 2 && (await page.locator("#inspector-title").textContent()).includes("caller.rs"),
    "重复包命令状态不覆盖用户后来阅读的邻居，也不重复确认");
  await command("path-root-package", { kind: "package", path: "", label: "工作区包" });
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  check((await ids()).includes("unrelated") && await page.evaluate(() =>
    window.__ATLAS_TEST__.state.workspace.view.filters.includes("scope-path:")),
    "项目根包使用空相对路径仍可表达和保存，覆盖真实工作区源文件");
  await command("path-file-compatible", null, "file-relations");
  check((await ids()).includes("center-entry") && !(await ids()).includes("peer") &&
    (await page.locator("#breadcrumbs").textContent()).includes("文件关系"), "旧文件命令继续只聚焦该文件并展开符号");
  await page.locator("#focus-back").click();
  check((await page.locator("#breadcrumbs").textContent()).includes("包关系") && (await ids()).includes("peer"),
    "从文件聚焦返回可恢复先前包范围");
  const beforeFailure = { ids: await ids(), title: await page.locator("#inspector-title").textContent(), acks: await ackCount() };
  const beforeRequests = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.fileAnalysisError = { code: "STALE_SOURCE", message: "合成目录分析失败，保留原地图。" };
    memory.emit({ requestId: null, type: "analyze-current", ok: false, error: memory.state.fileAnalysisError }); memory.pushState();
  });
  check((await page.locator("#banner").textContent()).includes("合成目录分析失败") &&
    JSON.stringify(await ids()) === JSON.stringify(beforeFailure.ids) &&
    await page.locator("#inspector-title").textContent() === beforeFailure.title && await ackCount() === beforeFailure.acks &&
    await page.evaluate(() => window.__ATLAS_TEST__.messages.length) === beforeRequests,
    "analyze-current 失败直接显示且不重发、不确认、不改变当前范围");
  await command("path-success-clear-error", directory);
  check(await page.locator("#banner").isHidden(), "新的成功目录请求清除旧范围错误");
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/path-relations-light.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/path-relations-dark.png", fullPage: true });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, removed = new Set(["center", "center-entry", "center-work"]);
    memory.state.graph.nodes = memory.state.graph.nodes.filter(node => !removed.has(node.id));
    memory.state.graph.edges = memory.state.graph.edges.filter(edge => !removed.has(edge.from) && !removed.has(edge.to));
    memory.state.graph.snapshotId = "path-snapshot-without-representative"; memory.pushState();
  });
  check((await ids()).includes("peer") && !(await ids()).includes("unrelated") &&
    (await page.locator("#breadcrumbs").textContent()).includes("目录关系") && !(await page.locator("#upstream").isDisabled()),
    "新快照丢失原代表文件时仍保留路径范围并可切换方向，不退回全图");
  await page.locator("#upstream").click(); check((await ids()).includes("peer"), "替代代表文件继续支持整个范围的方向筛选");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.nodes = memory.state.graph.nodes.filter(node => node.id !== "peer");
    memory.state.graph.edges = memory.state.graph.edges.filter(edge => edge.from !== "peer" && edge.to !== "peer");
    memory.state.graph.snapshotId = "path-snapshot-empty-scope"; memory.pushState();
  });
  check((await ids()).length === 0 && (await page.locator("#breadcrumbs").textContent()).includes("目录关系") &&
    await page.locator("#graph-empty").isVisible(), "目录在新快照中为空时明确显示空范围，不误显示整个项目");
  check(await page.evaluate(saved => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes) === saved &&
    !window.__ATLAS_TEST__.messages.some(message => ["save-note", "migrate-note"].includes(message.type)), savedNotes),
    "目录、包和文件范围切换全过程不修改笔记来源版本");
}

/** 可选读取后端临时导出的真实状态；浏览器仍只连接内存宿主，不写真实项目。 */
async function verifyRealEntry(page) {
  const initial = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.initialFileFocus));
  assert.ok(initial?.nodeId, "真实状态需要保留 pendingFileFocus");
  await page.waitForFunction(id => document.querySelector('.graph-node.selected[data-node-id="' + id + '"]'), initial.nodeId);
  const report = await page.evaluate(initial => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    const visibleNodes = [...document.querySelectorAll(".graph-node")].map(node => node.dataset.nodeId);
    const edges = [...document.querySelectorAll(".graph-edge")].map(edge => ({
      id: edge.dataset.edgeId, call: edge.classList.contains("edge-call"), projected: edge.classList.contains("projected")
    }));
    const nodeIds = new Set(graph.nodes.map(node => node.id)), edgeIds = new Set(graph.edges.map(edge => edge.id));
    return { file: graph.nodes.find(node => node.id === initial.nodeId)?.source?.path,
      totalNodes: graph.nodes.length, totalEdges: graph.edges.length, visibleNodes: visibleNodes.length,
      visibleEdges: edges.length, visibleCalls: edges.filter(edge => edge.call).length,
      firstCall: edges.find(edge => edge.call)?.id,
      allNodesReal: visibleNodes.every(id => nodeIds.has(id)),
      allEdgesReal: edges.every(edge => edgeIds.has(edge.id)),
      exactSelected: document.querySelector(".graph-node.selected")?.dataset.nodeId === initial.nodeId,
      ackCount: memory.messages.filter(message => message.type === "file-focus-applied" && message.payload.commandId === initial.commandId).length,
      pendingCleared: memory.state.pendingFileFocus === null,
      breadcrumbs: document.getElementById("breadcrumbs").textContent };
  }, initial);
  check(report.allNodesReal && report.allEdgesReal && report.exactSelected && report.ackCount === 1 && report.pendingCleared &&
    report.visibleNodes < report.totalNodes && report.breadcrumbs.includes("关系"),
    "真实源码状态经 ready 回放显示所选起点的局部关系，节点与边均能追溯到后端完整图");
  check(report.visibleCalls > 0, "真实源码局部图实际绘出函数调用边，不只有文件包含关系");
  const sourceAction = await nodeMenu(page, "graph", initial.nodeId);
  check(await sourceAction.isEnabled(), "真实独立 crate 的项目内文件允许从节点菜单请求编辑器定位");
  await sourceAction.click();
  check(await page.evaluate(initial => window.__ATLAS_TEST__.messages.some(message => message.type === "open-source" &&
    message.payload.nodeId === initial.nodeId && message.payload.projectId === initial.projectId &&
    message.payload.expectedSnapshotId === initial.snapshotId), initial),
    "打开源码请求绑定真实节点、项目和快照；内存宿主不冒充原生编辑器已打开");
  await page.locator('[data-edge-hit="' + report.firstCall + '"]').focus(); await page.keyboard.press("Enter");
  const endpoints = await page.evaluate(id => {
    const graph = window.__ATLAS_TEST__.state.graph, edge = graph.edges.find(edge => edge.id === id);
    const parents = new Map(graph.nodes.filter(node => node.parentId).map(node => [node.id, node.parentId]));
    for (const entry of graph.edges) if (entry.kind === "contains" && !parents.has(entry.to)) parents.set(entry.to, entry.from);
    const family = id => {
      const result = new Set();
      while (id && !result.has(id)) { result.add(id); id = parents.get(id); }
      return result;
    };
    const from = family(edge.from), to = family(edge.to);
    const visible = [...document.querySelectorAll(".graph-node.edge-endpoint")].map(node => node.dataset.nodeId);
    return { visible, from: edge.from, to: edge.to,
      correct: visible.length === 2 && visible.some(id => from.has(id)) && visible.some(id => to.has(id)) };
  }, report.firstCall);
  check(endpoints.correct, "真实调用边选中后点亮其源/目标或对应折叠祖先，不连到伪造节点");
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/real-entry-light.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/real-entry-max-dark.png", fullPage: true });
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["refresh", "save-note", "migrate-note", "save-view", "ai-request"].includes(message.type))),
    "真实源码浏览器验证仅消费临时状态，不重新分析、不保存项目或调用模型");
  await writeFile(screenshots + "/real-entry-result.json", JSON.stringify({ ...report, endpoints }, null, 2));
}

/** 只回归一次跨焦点笔记恢复；不写入笔记、不改版本绑定，也不执行其他浏览器套件。 */
async function verifyFocusNotes(page) {
  await includes(page, "inspector-title", "unrelated_fn");
  const savedNotes = await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes));
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#related-notes .related-note").filter({ hasText: "A 的已有笔记" }).click();
  check(await page.locator("#note-body").inputValue() === "A 的已保存理解，绑定 unrelated.rs。" &&
    await page.locator("#migrate-note").isHidden(), "进入文件聚焦前，A 显示自己的已有笔记和当前版本绑定");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(node => node.id === "center");
    memory.emit({ type: "select-node", requestId: null, ok: true, data: {
      commandId: "focus-notes-command", focusMode: "file-relations", node: structuredClone(node),
      projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
      source: { text: node.source.excerpt, path: node.source.path, range: node.source.range, available: true, historical: false },
      notes: [], analyses: []
    } });
  });
  await page.waitForFunction(() => document.querySelector("#breadcrumbs").textContent.includes("center.rs") &&
    document.querySelector('.graph-node[data-node-id="caller"]'));
  await page.locator('.graph-node[data-node-id="caller"] .node-box').click();
  await includes(page, "inspector-title", "caller.rs");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#related-notes .related-note").filter({ hasText: "B 的已有笔记" }).click();
  await page.locator("#note-title").fill("B 的未保存标题");
  await page.locator("#note-body").fill("B 的未保存草稿，仍应绑定 caller.rs，不能出现在 A。");
  check((await page.locator("#note-dirty").textContent()) === "未保存的修改" &&
    (await page.locator("#flow-position").textContent()).startsWith("2 / 2"), "邻居 B 的笔记进入未保存状态，阅读步骤定位到 B");
  await page.locator("#focus-back").click();
  await includes(page, "inspector-title", "unrelated_fn");
  const restored = { title: await page.locator("#note-title").inputValue(), body: await page.locator("#note-body").inputValue(),
    selectedNote: (await page.locator("#related-notes .related-note.active").allTextContents()).join(" "),
    flow: await page.locator("#flow-position").textContent() };
  await page.screenshot({ path: screenshots + "/focus-back-note-a.png", fullPage: true });
  const restoredA = restored.title === "A 的已有笔记" && restored.body === "A 的已保存理解，绑定 unrelated.rs。" &&
    restored.selectedNote.includes("A 的已有笔记") && restored.flow.startsWith("1 / 2");
  if (!restoredA) console.error("返回时笔记上下文", restored);
  check(restoredA && await page.locator("#migrate-note").isHidden(),
    "返回 A 同时恢复 A 的笔记选择和阅读步骤，不把 B 的正文或绑定放入 A 编辑区");
  await page.locator('#node-list [data-node-id="caller"] .node-select').click();
  await includes(page, "inspector-title", "caller.rs");
  check(await page.locator("#note-title").inputValue() === "B 的未保存标题" &&
    await page.locator("#note-body").inputValue() === "B 的未保存草稿，仍应绑定 caller.rs，不能出现在 A。" &&
    (await page.locator("#note-dirty").textContent()) === "未保存的修改" &&
    (await page.locator("#related-notes .related-note.active").textContent()).includes("B 的已有笔记") &&
    await page.locator("#migrate-note").isHidden(), "重新选择 B 自动恢复原笔记及未保存草稿，仍匹配 B 的源码版本");
  check(await page.evaluate(saved => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes) === saved &&
    !window.__ATLAS_TEST__.messages.some(message => ["save-note", "migrate-note"].includes(message.type)), savedNotes),
    "焦点往返未提交笔记，A/B 原始修订、完整锚点与历史绑定保持不变");
  await page.screenshot({ path: screenshots + "/focus-back-note-b-draft.png", fullPage: true });
}

/** 文件命令必须能等待新图；旧图刻意不含中心文件，复用已有 A/B 笔记夹具检查草稿。 */
function makeFileCommandFixture() {
  const fixture = makeFocusNotesFixture(), removed = new Set(["center", "center-entry", "center-work"]);
  fixture.graph.nodes = fixture.graph.nodes.filter(node => !removed.has(node.id));
  fixture.graph.edges = fixture.graph.edges.filter(edge => !removed.has(edge.from) && !removed.has(edge.to));
  fixture.graph.coverage.filesDiscovered = 4; fixture.graph.coverage.filesAnalyzed = 3;
  fixture.fileAnalysisError = null;
  return fixture;
}

/** 仅验证宿主文件命令的真实消息顺序与失败回放，不执行旧的文件地图交互套件。 */
async function verifyFileCommandFlow(page) {
  const nextGraph = makeFocusNotesFixture().graph;
  nextGraph.snapshotId = "file-command-snapshot-b";
  const ackCount = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message =>
    message.type === "file-focus-applied").length);
  const visibleState = () => page.evaluate(() => ({
    nodes: [...document.querySelectorAll(".graph-node")].map(node => node.dataset.nodeId),
    title: document.getElementById("inspector-title").textContent,
    breadcrumbs: document.getElementById("breadcrumbs").textContent,
    noteTitle: document.getElementById("note-title").value,
    noteBody: document.getElementById("note-body").value,
    dirty: document.getElementById("note-dirty").textContent
  }));
  const focus = async commandId => page.evaluate(commandId => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    const node = graph.nodes.find(node => node.id === "center");
    const pending = { commandId, nodeId: node.id, focusMode: "file-relations",
      projectId: memory.state.projectId, snapshotId: graph.snapshotId };
    memory.state.fileAnalysisError = null; memory.state.pendingFileFocus = pending;
    // 在收到前端 ACK 之前，真实宿主已构造随后发送的 state；必须保留同一 pending。
    const statePacket = structuredClone(memory.state);
    memory.emit({ requestId: null, type: "select-node", ok: true, data: {
      ...pending, node: structuredClone(node), notes: [], analyses: [],
      source: { text: node.source.excerpt, path: node.source.path, range: node.source.range,
        available: true, historical: false }
    } });
    memory.emit({ requestId: null, type: "state", ok: true, data: statePacket });
  }, commandId);
  const waitFocused = () => page.waitForFunction(() =>
    document.getElementById("breadcrumbs").textContent.includes("center.rs") &&
    document.getElementById("inspector-title").textContent.includes("center.rs") &&
    !!document.querySelector('.graph-node[data-node-id="center-entry"]'));

  await includes(page, "inspector-title", "unrelated_fn");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#related-notes .related-note").filter({ hasText: "A 的已有笔记" }).click();
  await page.locator("#note-title").fill("文件命令前的 A 草稿");
  await page.locator("#note-body").fill("A 的未保存正文，文件分析失败或切换不能丢失。");
  const savedNotes = await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes));
  const beforeDeferred = await visibleState();
  await page.evaluate(graph => {
    const memory = window.__ATLAS_TEST__, node = graph.nodes.find(node => node.id === "center");
    memory.nextFileGraph = graph;
    memory.state.pendingFileFocus = { commandId: "file-command-deferred", nodeId: node.id,
      focusMode: "file-relations", projectId: memory.state.projectId, snapshotId: graph.snapshotId };
    memory.emit({ requestId: null, type: "select-node", ok: true, data: {
      ...memory.state.pendingFileFocus, node: structuredClone(node), notes: [], analyses: [],
      source: { text: node.source.excerpt, path: node.source.path, range: node.source.range,
        available: true, historical: false }
    } });
  }, nextGraph);
  check(JSON.stringify(await visibleState()) === JSON.stringify(beforeDeferred) && await ackCount() === 0,
    "新快照的文件通知先到时等待对应图，不误选旧节点、不改草稿，也不提前确认");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph = memory.nextFileGraph; memory.pushState();
  });
  await waitFocused();
  check(await ackCount() === 1 && await page.locator('.graph-node[data-node-id="unrelated"]').count() === 0 &&
    await page.locator('.graph-node[data-node-id="caller"]').count() === 1 &&
    await page.locator('.graph-node[data-node-id="callee"]').count() === 1,
    "后续新图 state 到达才应用文件起点及上下游，只确认一次");
  await page.locator("#focus-back").click();
  await includes(page, "inspector-title", "unrelated_fn");
  await page.locator('[data-inspector="notes"]').click();
  check(await page.locator("#note-title").inputValue() === "文件命令前的 A 草稿" &&
    await page.locator("#note-body").inputValue() === "A 的未保存正文，文件分析失败或切换不能丢失。",
    "新快照文件聚焦返回后仍保留原节点的未保存草稿");

  await focus("file-command-live");
  await waitFocused();
  check(await ackCount() === 2, "已打开页面收到 select-node 紧接 state 时，同一文件命令只确认一次");
  await page.locator('.graph-node[data-node-id="caller"] .node-box').click();
  await includes(page, "inspector-title", "caller.rs");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#related-notes .related-note").filter({ hasText: "B 的已有笔记" }).click();
  await page.locator("#note-title").fill("失败前的 B 草稿");
  await page.locator("#note-body").fill("B 的未保存正文，仍绑定 caller.rs。");
  const beforeFailure = await visibleState();
  const requestsBeforeFailure = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    const error = { code: "NODE_NOT_FOUND", message: "所选文件未进入分析图，请检查文件排除规则和分析上限。" };
    memory.state.fileAnalysisError = error;
    memory.emit({ requestId: null, type: "analyze-file", ok: false, data: null, error });
    memory.pushState();
  });
  await includes(page, "banner-text", "[NODE_NOT_FOUND]");
  check(await page.locator("#banner").isVisible() &&
    JSON.stringify(await visibleState()) === JSON.stringify(beforeFailure) && await ackCount() === 2 &&
    await page.evaluate(() => window.__ATLAS_TEST__.messages.length) === requestsBeforeFailure,
    "匿名文件命令失败直接显示原因，随后 state 保持提示，不改范围、选中节点或未保存草稿");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    const error = { code: "STALE_SOURCE", message: "本次文件分析期间源码再次变化，请手动重新分析该文件。" };
    memory.state.fileAnalysisError = error;
    memory.emit({ requestId: null, type: "analyze-editor-file", ok: false, data: null, error });
  });
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const staleFileVisible = (await page.locator("#banner-text").textContent()).includes("[STALE_SOURCE]");
  if (!staleFileVisible) await page.screenshot({ path: screenshots + "/file-command-stale-red.png", fullPage: true });
  check(staleFileVisible && JSON.stringify(await visibleState()) === JSON.stringify(beforeFailure) &&
    await page.evaluate(() => window.__ATLAS_TEST__.messages.length) === requestsBeforeFailure,
    "正文文件命令的 STALE_SOURCE 保留失败原因，不自动重发分析或形成恢复循环");
  await page.screenshot({ path: screenshots + "/file-command-error.png", fullPage: true });

  await focus("file-command-recovered");
  await waitFocused();
  check(await page.locator("#banner").isHidden() && await ackCount() === 3,
    "新的文件分析成功后，清除本文件分析错误并应用新的起点");
  await page.locator('.graph-node[data-node-id="caller"] .node-box').click();
  await includes(page, "inspector-title", "caller.rs");
  await page.locator('[data-inspector="notes"]').click();
  check(await page.locator("#note-title").inputValue() === "失败前的 B 草稿" &&
    await page.locator("#note-body").inputValue() === "B 的未保存正文，仍绑定 caller.rs。" &&
    await page.evaluate(saved => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes) === saved &&
      !window.__ATLAS_TEST__.messages.some(message => ["save-note", "migrate-note"].includes(message.type)), savedNotes),
    "命令失败与重试均不提交笔记，已保存版本绑定和未保存草稿保持不变");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.emit({ requestId: null, type: "open-source", ok: false, data: null,
      error: { code: "SOURCE_OPEN_FAILED", message: "其它操作失败，请保留此提示。" } });
    memory.state.fileAnalysisError = null; memory.pushState();
  });
  check(await page.locator("#banner").isVisible() &&
    (await page.locator("#banner-text").textContent()).includes("[SOURCE_OPEN_FAILED]"),
    "fileAnalysisError 为空时仅清自己的提示，不抹除其它操作错误");
  await verifyFileCommandReadyError();
  await verifySourceScroll(page);
  await verifyNodeTypeColors(page);
}

/** 类型色随这轮浅深截图检查；图形、中文标签和导航图标应保持同一种语义颜色。 */
async function verifyNodeTypeColors(page) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    const names = { module: "events", struct: "EventRecord", enum: "EventKind", trait: "EventHandler",
      impl: "impl_EventHandler", method: "dispatch_event", macro: "emit_event", constant: "MAX_EVENTS" };
    const base = graph.nodes.find(node => node.id === "center-work");
    for (const [kind, name] of Object.entries(names)) {
      const node = { ...structuredClone(base), id: "color-" + kind, name, kind, parentId: "center",
        qualifiedName: "file_fixture::" + name, signature: "", documentation: "", summary: "" };
      node.source.kind = kind; node.source.symbol = node.qualifiedName; node.source.excerpt = "// 合成类型配色夹具\n";
      graph.nodes.push(node);
      graph.edges.push({ id: "contains-" + node.id, from: "center", to: node.id, kind: "contains",
        confidence: "confirmed", evidence: "合成类型声明", conditions: [] });
    }
    graph.snapshotId = "node-type-color-snapshot";
    const node = graph.nodes.find(node => node.id === "center");
    const focus = { commandId: "color-file-command", nodeId: node.id, focusMode: "file-relations",
      projectId: memory.state.projectId, snapshotId: graph.snapshotId };
    memory.state.pendingFileFocus = focus; memory.state.fileAnalysisError = null;
    const packet = structuredClone(memory.state);
    memory.emit({ requestId: null, type: "select-node", ok: true, data: { ...focus, node: structuredClone(node) } });
    memory.emit({ requestId: null, type: "state", ok: true, data: packet });
  });
  await page.locator('.graph-node[data-node-id="color-enum"]').waitFor();
  const results = [];
  for (const dark of [false, true]) {
    const theme = dark ? "dark" : "light";
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    await page.locator("#zoom-fit").click();
    const colors = await page.evaluate(() => {
      const ids = ["center", "center-entry", "color-module", "color-struct", "color-enum", "color-trait",
        "color-impl", "color-method", "color-macro", "color-constant"];
      const rgb = value => value.match(/[\d.]+/g).slice(0, 3).map(Number);
      const luminance = value => rgb(value).map(v => v / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4)
        .reduce((sum, value, i) => sum + value * [.2126, .7152, .0722][i], 0);
      const contrast = (a, b) => (Math.max(luminance(a), luminance(b)) + .05) / (Math.min(luminance(a), luminance(b)) + .05);
      return ids.map(id => {
        const graph = document.querySelector('.graph-node[data-node-id="' + id + '"]');
        const row = document.querySelector('.node-item[data-node-id="' + id + '"]');
        const fill = getComputedStyle(graph.querySelector(".node-type")).fill;
        const background = getComputedStyle(graph.querySelector(".node-box")).fill;
        return { id, kind: graph.dataset.nodeKind, label: graph.querySelector(".node-type").textContent,
          fill, navigation: getComputedStyle(row.querySelector(".node-type")).color,
          icon: getComputedStyle(row.querySelector(".node-kind-icon")).color, background,
          accent: getComputedStyle(graph.querySelector(".node-accent")).fill, contrast: contrast(fill, background) };
      });
    });
    results.push({ theme, colors });
    check(colors.every(item => item.label && item.fill === item.navigation && item.fill === item.icon &&
      item.fill === item.accent && item.contrast >= 4.5) &&
      new Set(colors.slice(0, 7).map(item => item.fill)).size === 7,
      theme + " 图节点类型、导航标签与图标配色一致，主要类型可区分并保留选中对比");
    await page.screenshot({ path: screenshots + "/node-type-colors-" + theme + ".png", fullPage: true });
  }
  await writeFile(screenshots + "/node-type-colors.json", JSON.stringify(results, null, 2));
}

/** 长短源码混排后实际横滚，检查行号遮挡、整行底色以及折行；不只比较 CSS 字符串。 */
async function verifySourceScroll(page) {
  await page.locator("#banner-dismiss").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(node => node.id === "caller");
    const lines = Array.from({ length: 90 }, (_, i) => "// 合成源码行 " + (i + 1));
    lines[25] = 'const LONG_REFERENCE: &str = "' + "very_long_dependency_path::".repeat(32) + '";';
    lines[48] = '    let selected_event = format!("' + "event_payload_".repeat(38) + '");';
    lines[49] = "    dispatch_event();";
    lines[50] = "";
    lines[71] = "}";
    const range = { start: { line: 48, character: 0 }, end: { line: 71, character: 1 } };
    memory.emit({ requestId: null, type: "select-node", ok: true, data: {
      projectId: memory.state.projectId, node: structuredClone(node), notes: [], analyses: [],
      source: { text: lines.join("\n"), path: node.source.path, range, available: true, historical: false }
    } });
  });
  await page.locator("#source-code .code-line.active").first().waitFor();
  const measure = () => page.locator("#source-code").evaluate(scroller => {
    const active = scroller.querySelector(".code-line.active"), gutter = active.querySelector(".line-number");
    const rows = [...scroller.querySelectorAll(".code-line")], box = scroller.getBoundingClientRect();
    const rowBox = active.getBoundingClientRect(), gutterBox = gutter.getBoundingClientRect();
    const color = value => {
      const canvas = document.createElement("canvas"); canvas.width = canvas.height = 1;
      const ctx = canvas.getContext("2d"); ctx.fillStyle = value; ctx.fillRect(0, 0, 1, 1);
      return [...ctx.getImageData(0, 0, 1, 1).data];
    };
    const gs = getComputedStyle(gutter), as = getComputedStyle(active);
    return { clientWidth: scroller.clientWidth, scrollWidth: scroller.scrollWidth, scrollLeft: scroller.scrollLeft,
      rowWidths: rows.map(row => row.getBoundingClientRect().width),
      activeRows: rows.filter(row => row.classList.contains("active")).length,
      lineHeight: Number.parseFloat(getComputedStyle(scroller).lineHeight), activeHeight: rowBox.height,
      gutterOffset: gutterBox.left - box.left, opacity: Number(gs.opacity), position: gs.position, zIndex: gs.zIndex,
      gutterBackground: color(gs.backgroundColor), activeBackground: color(as.backgroundColor), gutterColor: color(gs.color),
      gutterHit: document.elementFromPoint(gutterBox.left + 6, Math.max(box.top + 10, gutterBox.top + 10)) === gutter,
      pageOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1 };
  });
  const measurements = [];
  for (const dark of [false, true]) {
    const theme = dark ? "dark" : "light";
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    if (await page.locator("#source-wrap").getAttribute("aria-pressed") === "true") await page.locator("#source-wrap").click();
    await page.locator("#source-code").evaluate(scroller => {
      const active = scroller.querySelector(".code-line.active");
      scroller.scrollTop += active.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 8;
      scroller.scrollLeft = 320;
    });
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const nowrap = await measure(); measurements.push({ theme, mode: "nowrap", ...nowrap });
    await page.locator("#source-code").screenshot({ path: screenshots + "/source-scroll-" + theme + ".png" });
    check(nowrap.scrollLeft > 250 && nowrap.scrollWidth > nowrap.clientWidth * 2 && nowrap.opacity === 1 &&
      nowrap.position === "sticky" && Number(nowrap.zIndex) >= 1 && nowrap.gutterBackground[3] === 255 &&
      nowrap.gutterOffset >= 0 && nowrap.gutterOffset <= 2 && nowrap.gutterHit,
      theme + " 横滚后行号保持贴左，使用不透明背景遮挡下方源码");
    check(nowrap.rowWidths.every(width => Math.abs(width - nowrap.scrollWidth) <= 2) &&
      nowrap.activeRows === 24 && nowrap.activeBackground[3] === 255 && !nowrap.pageOverflow,
      theme + " 长行、短行和空白选中行共用完整内容宽度，滚动后底色不截断");

    await page.locator("#source-wrap").click();
    await page.locator("#source-code").evaluate(scroller => {
      const active = scroller.querySelector(".code-line.active");
      scroller.scrollTop += active.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 8;
    });
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const wrapped = await measure(); measurements.push({ theme, mode: "wrap", ...wrapped });
    check(wrapped.scrollWidth <= wrapped.clientWidth + 1 &&
      wrapped.rowWidths.every(width => Math.abs(width - wrapped.clientWidth) <= 2) &&
      wrapped.activeHeight > wrapped.lineHeight * 2 && !wrapped.pageOverflow,
      theme + " 开启换行后长行在预览宽度内折行，整行底色和行号仍完整");
    await page.locator("#source-code").screenshot({ path: screenshots + "/source-wrap-" + theme + ".png" });
  }
  await writeFile(screenshots + "/source-scroll-measurements.json", JSON.stringify(measurements, null, 2));
}

/** 首次 ready 必须重放命令错误；不依赖 iframe 创建前可能已经丢失的即时通知。 */
async function verifyFileCommandReadyError() {
  const fixture = makeFileCommandFixture();
  fixture.fileAnalysisError = { code: "FILE_ANALYSIS_LIMIT", message: "所选文件超过分析上限，尚未生成该文件关系图。" };
  const page = await createPage();
  await page.addInitScript(fixture => {
    const memory = { state: fixture, messages: [], callbacks: [] };
    const emit = message => memory.callbacks.forEach(callback => callback(JSON.stringify(message)));
    memory.pushState = () => emit({ requestId: null, type: "state", ok: true, data: structuredClone(memory.state) });
    window.__ATLAS_FILE_ERROR__ = memory;
    window.openidea = {
      theme: { dark: false, vars: {} }, onThemeChange() {}, onMessage(callback) { memory.callbacks.push(callback); },
      postMessage(raw) {
        const message = JSON.parse(raw); memory.messages.push(message);
        let data = {};
        if (["ready", "refresh"].includes(message.type)) data = structuredClone(memory.state);
        else if (message.type === "select-node") {
          const node = memory.state.graph.nodes.find(node => node.id === message.payload.nodeId);
          data = { node, projectId: fixture.projectId, notes: memory.state.workspace.notes, analyses: [],
            source: { text: node.source?.excerpt || "", path: node.source?.path || "",
              range: node.source?.range, available: Boolean(node.source), historical: false } };
        }
        queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: true, data }));
      }
    };
  }, fixture);
  await page.goto(origin);
  await includes(page, "inspector-title", "unrelated_fn");
  check(await page.locator("#banner").isVisible() &&
    (await page.locator("#banner-text").textContent()).includes("[FILE_ANALYSIS_LIMIT]") &&
    !(await page.locator("#breadcrumbs").textContent()).includes("center.rs") &&
    await page.evaluate(() => !window.__ATLAS_FILE_ERROR__.messages.some(message =>
      ["file-focus-applied", "open-source", "refresh"].includes(message.type))),
    "首次 ready 回放文件失败原因，通用就绪清理不能吞掉错误，也不伪造文件聚焦成功");
  await page.screenshot({ path: screenshots + "/file-command-ready-error.png", fullPage: true });
  await page.evaluate(() => {
    window.__ATLAS_FILE_ERROR__.state.fileAnalysisError = null;
    window.__ATLAS_FILE_ERROR__.pushState();
  });
  check(await page.locator("#banner").isHidden(), "后续状态显式清空文件错误时移除该错误提示");
  await page.close();
}

/** 紧凑布局使用同一文件关系夹具，并保留真实阅读中会出现的完整来源信息。 */
function makeCompactLayoutFixture() {
  const fixture = makeFileFocusFixture(), node = fixture.graph.nodes.find(node => node.id === "center");
  node.qualifiedName = "atlas_ui_fixture::backend/src/modules/agent/approval/execution/access/center.rs";
  Object.assign(node.source, { path: "backend/src/modules/agent/approval/execution/access/center.rs",
    symbol: node.qualifiedName, gitCommit: "b".repeat(40), unsaved: true });
  Object.assign(node.source.package, { source: "path+file:///test/atlas-ui-fixture/backend", features: ["serde", "offline"] });
  // 文件归属按来源身份解析，长路径夹具必须同步本文件全部函数，不能制造跨版本/跨文件假关系。
  for (const child of fixture.graph.nodes.filter(item => item.parentId === node.id)) {
    child.qualifiedName = node.qualifiedName + "::" + child.name;
    Object.assign(child.source, { path: node.source.path, symbol: child.qualifiedName,
      package: structuredClone(node.source.package), gitCommit: node.source.gitCommit, unsaved: true });
  }
  const tick = String.fromCharCode(96), fence = tick.repeat(3);
  fixture.workspace.analyses = [{ id: "compact-markdown", requestId: "compact-request", kind: "explain",
    title: "文件入口与调用关系", markdown: ["### 源码事实", "",
      "从 **中心文件** 沿调用关系阅读，保留 " + tick + "Result<T, Error>" + tick + " 与版本证据。", "",
      "- 上游是调用当前文件的入口", "- 下游是当前文件调用的能力", "",
      fence + "rust", "pub fn read() -> Result<(), Error> {", "    read_source()?;", "    Ok(())", "}",
      "// " + "source_identifier_".repeat(35), fence, "",
      "| 来源 | 版本 | 证据 |", "| --- | --- | --- |",
      "| " + ["workspace", "snapshot", "source"].map(value => tick + value.repeat(18) + tick).join(" | ") + " |"
    ].join("\n"), anchors: [structuredClone(node.source)], graphSnapshotId: fixture.graph.snapshotId,
    origin: "fixture", status: "saved", createdAt: "2026-12-10T20:07:00Z" }];
  fixture.pendingFileFocus = { commandId: "compact-layout-file", nodeId: "center", focusMode: "file-relations",
    projectId: fixture.projectId, snapshotId: fixture.graph.snapshotId };
  return fixture;
}

/** 等字体及连续三帧的盒尺寸稳定后测量，避免把响应式重排中的瞬时值当成结果。 */
async function settleLayout(page) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    let previous = "", stable = 0;
    for (let frame = 0; frame < 40 && stable < 3; frame++) {
      await new Promise(requestAnimationFrame);
      const current = [".app-header", ".navigation-row", "#graph-viewport", ".graph-footer", "#inspector"]
        .map(selector => {
          const rect = document.querySelector(selector)?.getBoundingClientRect();
          return rect && [rect.x, rect.y, rect.width, rect.height].map(value => Math.round(value * 10));
        });
      const signature = JSON.stringify(current);
      stable = signature === previous ? stable + 1 : 0; previous = signature;
    }
    if (stable < 3) throw new Error("布局在连续帧内未稳定");
  });
}

async function compactLayoutMetrics(page) {
  return page.evaluate(() => {
    const rect = selector => {
      const element = document.querySelector(selector), value = element?.getBoundingClientRect();
      return value && { x: value.x, y: value.y, width: value.width, height: value.height, right: value.right, bottom: value.bottom };
    };
    const controls = ["#refresh", "#settings-open", "#save-view", ".workspace-tab", ".search-field", "#kind-filter", "#edge-filter",
      ".compact-check", "#focus-node", "#upstream", "#downstream", "#add-path", "#zoom-in", "#zoom-out", "#zoom-fit", "[data-inspector]", "#source-wrap"]
      .flatMap(selector => [...document.querySelectorAll(selector)].filter(element => element.getClientRects().length)
        .map(element => ({ selector: element.id || selector, height: element.getBoundingClientRect().height })));
    const viewport = rect("#graph-viewport"), footer = rect(".graph-footer");
    return { width: innerWidth, height: innerHeight, horizontalOverflow: document.documentElement.scrollWidth - innerWidth,
      shell: rect(".app-shell"), header: rect(".app-header"), navigation: rect(".navigation-row"),
      filters: rect(".map-commandbar"), mapToolbar: rect(".map-subbar"), graphStatus: rect(".graph-statusbar"),
      viewport, graphHeightRatio: viewport.height / innerHeight, footer,
      legacyGraphNavigation: rect(".graph-navigation"), selection: rect("#selection-actions"), path: rect("#path-panel"),
      inspectorHeader: rect(".inspector-header"), sourceAnchor: rect("#source-anchor"), inspectorContent: rect(".inspector-content"),
      sourceFontSize: parseFloat(getComputedStyle(document.querySelector("#source-code code")).fontSize), controls };
  });
}

async function graphFitsViewport(page) {
  return page.evaluate(() => {
    const frame = document.querySelector("#graph-viewport").getBoundingClientRect();
    return [...document.querySelectorAll(".graph-node > .node-box, .graph-group > rect")].every(element => {
      const box = element.getBoundingClientRect();
      return box.left >= frame.left + 14 && box.top >= frame.top + 14 &&
        box.right <= frame.right - 14 && box.bottom <= frame.bottom - 14;
    });
  });
}

async function verifyCompactLayout(page, baselineOnly = false) {
  try {
    await page.waitForFunction(() => document.querySelector("#breadcrumbs").textContent.includes("center.rs") &&
      document.querySelector('.graph-node[data-node-id="center-entry"]'), null, { timeout: 10000 });
  } catch (error) {
    console.error("紧凑夹具初始化失败", await page.evaluate(() => ({
      breadcrumbs: document.querySelector("#breadcrumbs").textContent,
      nodes: [...document.querySelectorAll(".graph-node")].map(node => node.dataset.nodeId),
      pending: window.__ATLAS_TEST__.state.pendingFileFocus, messages: window.__ATLAS_TEST__.messages.map(message => message.type)
    })), errors);
    throw error;
  }
  let baseline = [];
  if (!baselineOnly) {
    try { baseline = JSON.parse(await readFile("/tmp/atlas-layout-before.json", "utf8")); }
    catch (error) { if (error.code !== "ENOENT") throw error; }
  }
  const metrics = [];
  const sizes = [{ width: 1920, height: 1080 }, { width: 1360, height: 900 }, { width: 920, height: 900 }];
  for (const size of sizes) {
    await page.setViewportSize(size);
    await page.locator('[data-inspector="source"]').click();
    await settleLayout(page);
    // 改变窗口尺寸会有意保留用户视角；截图和 fit 检查明确点击适应，不假定 resize 自动重置。
    await page.locator("#zoom-fit").click();
    await settleLayout(page);
    const measured = await compactLayoutMetrics(page);
    metrics.push(measured);
    if (baselineOnly) continue;
    const prefix = size.width + "px：";
    const before = baseline.find(item => item.width === size.width && item.height === size.height);
    check(measured.viewport.width >= 319 && measured.viewport.height >= 500 &&
      (!before || measured.viewport.height >= before.viewport.height + 32),
      prefix + "图视口保留阅读空间" + (before ? "，比改前增加至少32px（" + Math.round(before.viewport.height) + "→" + Math.round(measured.viewport.height) + "）" : ""));
    check(measured.horizontalOverflow <= 1 && measured.shell.height <= size.height + 1 &&
      measured.viewport.right <= size.width + 1, prefix + "页面无水平溢出，主工作区留在窗口内");
    check(await graphFitsViewport(page), prefix + "适应地图后真实节点与分区边界都在画布内并保留边距");
    check(!before || measured.inspectorContent.height >= before.inspectorContent.height + 60,
      prefix + "源码和解读的共享正文区至少增加60px，不靠缩小字号换空间");
    check(measured.controls.every(control => Math.abs(control.height - 32) < .6),
      prefix + "按钮、下拉、搜索框、复选行与阅读标签统一32px：" +
      measured.controls.filter(control => Math.abs(control.height - 32) >= .6).map(control => control.selector + "=" + control.height).join(","));
    check(measured.footer && measured.viewport.bottom <= measured.footer.y + 1 &&
      measured.footer.bottom <= measured.path.y + 1 && measured.footer.height <= 104,
      prefix + "选择动作与缩放共用正常布局底栏，窄图换行不覆盖画布或阅读路径");
    check(await page.locator(".graph-footer").evaluate(footer => {
      const frame = footer.getBoundingClientRect(), controls = [...footer.querySelectorAll("button")]
        .filter(button => button.getClientRects().length);
      return controls.every((button, index) => {
        const box = button.getBoundingClientRect(), hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return box.left >= frame.left - 1 && box.right <= frame.right + 1 && box.top >= frame.top - 1 && box.bottom <= frame.bottom + 1 &&
          (button === hit || button.contains(hit)) && controls.slice(index + 1).every(other => {
            const next = other.getBoundingClientRect();
            return Math.min(box.right, next.right) - Math.max(box.left, next.left) <= .5 ||
              Math.min(box.bottom, next.bottom) - Math.max(box.top, next.top) <= .5;
          });
      });
    }), prefix + "底栏每个按钮均可命中且互不遮挡");
    check(await page.evaluate(() => {
      const title = document.querySelector("#inspector-title"), details = document.querySelector("#source-anchor").closest("details");
      return title.textContent === "center.rs" && details && !details.open &&
        document.querySelector(".inspector-header").getBoundingClientRect().height <= 68;
    }), prefix + "阅读栏显示短文件名，来源版本默认收起");
    const sourceDetails = page.locator("#source-anchor").locator("xpath=ancestor::details[1]");
    await sourceDetails.locator(":scope > summary").click();
    check(await sourceDetails.evaluate(details => {
      const full = details.textContent + "\n" + [...details.querySelectorAll("[title]")].map(item => item.title).join("\n");
      return details.open && ["0.1.0", "a".repeat(64), "b".repeat(40), "serde", "offline", "未保存", "snapshot-test-1",
        "backend/src/modules/agent/approval/execution/access/center.rs"].every(value => full.includes(value));
    }), prefix + "展开来源保留完整路径、包版本、哈希、提交、features、快照及未保存状态");
    await sourceDetails.locator(":scope > summary").click();
    await page.screenshot({ path: screenshots + "/compact-" + size.width + "-source.png", fullPage: true });

    await page.locator('[data-inspector="analysis"]').click();
    await includes(page, "analysis-list", "文件入口与调用关系");
    await settleLayout(page);
    const markdown = await page.locator("#analysis-list .analysis-markdown").evaluate(preview => {
      const pre = preview.querySelector("pre"), table = preview.querySelector(".markdown-table"), panel = document.querySelector("#analysis-panel");
      return { heading: preview.querySelector("h3")?.textContent, emphasis: preview.querySelector("strong")?.textContent,
        font: parseFloat(getComputedStyle(preview).fontSize), source: pre.textContent,
        isolatedLongLines: pre.scrollWidth > pre.clientWidth && table.scrollWidth > table.clientWidth,
        bounded: preview.getBoundingClientRect().right <= panel.getBoundingClientRect().right + 1 &&
          document.documentElement.scrollWidth <= innerWidth + 1 };
    });
    measured.markdownFontSize = markdown.font;
    check(markdown.heading === "源码事实" && markdown.emphasis === "中心文件" && markdown.source.includes("    read_source()?;") &&
      markdown.font >= 12 && measured.sourceFontSize >= 12 && markdown.isolatedLongLines && markdown.bounded,
      prefix + "Markdown正文和源码不缩小，标题/强调正常，长代码和表格仅在自身滚动");
    const formHeights = await page.locator("#ai-kind, #ai-send, #ai-use-path").evaluateAll(controls => controls.map(control => ({
      height: (control.type === "checkbox" ? control.closest("label") : control).getBoundingClientRect().height })));
    check(formHeights.every(control => Math.abs(control.height - 32) < .6), prefix + "解读面板的下拉、主按钮与复选行使用同一控件尺寸");
  }
  await writeFile(baselineOnly ? "/tmp/atlas-layout-before.json" : screenshots + "/layout-measurements.json", JSON.stringify(metrics, null, 2) + "\n");
  if (baselineOnly) { console.log("BASELINE " + JSON.stringify(metrics.map(item => ({ width: item.width, graphHeight: item.viewport.height, inspectorContentHeight: item.inspectorContent.height })))); return; }

  await page.setViewportSize({ width: 1360, height: 900 });
  await page.locator('[data-inspector="source"]').click();
  await settleLayout(page);
  const groups = await page.locator("#graph-groups").textContent();
  check(["上游", "当前文件", "下游"].every(label => groups.includes(label)) &&
    await page.locator('[data-edge-id="file-upstream"]').count() === 1 &&
    await page.locator('[data-edge-id="file-downstream"]').count() === 1 &&
    await page.locator('.graph-node[data-node-id="unrelated"]').count() === 0,
    "紧凑工作区仍展示当前文件的三分区和实际关系，不带入无关文件");
  const zoom = Number.parseInt(await page.locator("#zoom-label").textContent());
  await page.locator("#zoom-in").click();
  check(Number.parseInt(await page.locator("#zoom-label").textContent()) > zoom, "合并底栏中的缩放按钮仍有效");
  await page.locator("#zoom-fit").click();
  const center = page.locator('.graph-node[data-node-id="center"] .node-box');
  const box = await center.boundingBox();
  const geometry = await page.locator('.graph-node[data-node-id="center"]').evaluate(node => {
    const local = node.transform.baseVal.consolidate().matrix, scale = node.getCTM().a;
    return { x: local.e, y: local.f, scale };
  });
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 - (geometry.x + 60) * geometry.scale,
    box.y + box.height / 2 - (geometry.y + 30) * geometry.scale, { steps: 5 });
  await page.mouse.up();
  const negative = await page.locator('.graph-node[data-node-id="center"]').evaluate(node => {
    const transform = node.transform.baseVal.consolidate().matrix;
    return transform.e < 0 && transform.f < 0;
  });
  await page.locator("#zoom-fit").click();
  await settleLayout(page);
  check(negative && await graphFitsViewport(page), "负坐标拖动后适应地图覆盖实际节点和分区边界");
  await page.locator("#format-map").click();
  await page.locator("#upstream").click();
  check(await page.locator('.graph-node[data-node-id="caller"]').count() === 1 &&
    await page.locator('.graph-node[data-node-id="callee"]').count() === 0, "合并底栏的上游动作仍围绕当前文件筛选");
  await page.locator("#upstream").click();
  await page.locator("#add-path").click();
  check((await page.locator("#path-count").textContent()) === "1" && await page.locator("#reading-path").textContent().then(text => text.includes("center.rs")),
    "合并底栏可把当前文件加入阅读路径");
  await page.locator("#clear-path").click();
  await page.locator("#path-panel > summary").click();
  await page.evaluate(() => { window.__ATLAS_TEST__.failNext = "select-node"; });
  await page.locator('.graph-node[data-node-id="center-entry"] .node-box').click();
  await includes(page, "source-notice", "测试失败");
  check(await page.locator("#source-notice").isVisible() && await page.locator("#banner").isVisible() &&
    await page.evaluate(() => !document.querySelector("#source-anchor").closest("details").open &&
      !document.querySelector("#source-description").open && !document.querySelector("#source-description").contains(document.querySelector("#source-notice"))),
    "来源与签名折叠不隐藏源码读取错误或全局错误提示");
  await page.locator("#source-description > summary").click();
  await page.locator('[data-inspector="analysis"]').click();
  await page.locator('[data-inspector="source"]').click();
  check(await page.locator("#source-description").evaluate(details => details.open) &&
    (await page.locator("#source-signature").textContent()).includes("center_entry"),
    "签名按需展开，同节点切换标签后仍保留展开状态");
  await page.screenshot({ path: screenshots + "/compact-source-error.png", fullPage: true });
  await page.locator("#banner-dismiss").click();
  await page.locator('.graph-node[data-node-id="center"] .node-box').click();
  check(await page.locator("#source-description").isHidden() &&
    await page.evaluate(() => !document.querySelector("#source-anchor-details").open),
    "换到无签名文档的文件节点后隐藏空折叠块，来源详情恢复收起");
  await page.locator('[data-inspector="analysis"]').click();
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.locator("#analysis-list .analysis-markdown").scrollIntoViewIfNeeded();
  await settleLayout(page);
  await page.screenshot({ path: screenshots + "/compact-1360-markdown-dark.png", fullPage: true });
}

async function verifyFileFocus(page) {
  const ids = () => page.locator(".graph-node").evaluateAll(nodes => nodes.map(node => node.dataset.nodeId));
  const position = id => page.locator('.graph-node[data-node-id="' + id + '"]').evaluate(node => {
    const matrix = node.transform.baseVal.consolidate().matrix;
    return { x: matrix.e, y: matrix.f };
  });
  const select = async id => {
    await page.locator('.graph-node[data-node-id="' + id + '"] .node-box').click();
  };
  const emitFileFocus = async commandId => page.evaluate(commandId => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    const node = graph.nodes.find(node => node.id === "center");
    const focus = { commandId, nodeId: node.id, projectId: memory.state.projectId,
      snapshotId: graph.snapshotId, focusMode: "file-relations" };
    memory.state.pendingFileFocus = focus;
    memory.emit({ type: "select-node", requestId: null, ok: true, data: {
      ...focus, node: structuredClone(node),
      source: { text: node.source.excerpt, path: node.source.path, range: node.source.range, available: true, historical: false },
      notes: [], analyses: []
    } });
  }, commandId);
  const waitFocused = () => page.waitForFunction(() =>
    document.getElementById("breadcrumbs").textContent.includes("center.rs") &&
    document.querySelector('.graph-node[data-node-id="center-entry"]') &&
    !document.querySelector('.graph-node[data-node-id="unrelated"]'));

  await page.locator('[data-tab="map"]').click();
  await includes(page, "inspector-title", "unrelated_fn");
  const originalCenter = await position("center");
  await emitFileFocus("fixture-file-command-1");
  await waitFocused();
  check(await page.locator("#map-panel").isVisible() &&
    (await page.locator("#inspector-title").textContent()).includes("center.rs") &&
    (await page.locator("#breadcrumbs").textContent()).includes("center.rs"),
    "宿主右键命令切入所选文件的关系地图，不沿用原来的活动编辑器节点");
  const visible = await ids();
  check(["center", "center-entry", "center-work", "caller", "callee", "dep"].every(id => visible.includes(id)) &&
    !["root", "pkg", "lib", "unrelated", "unrelated-fn", "dep-fn"].some(id => visible.includes(id)),
    "文件关系只包含当前文件、实际上下游和折叠外部包，不经目录包含蔓延至无关文件");
  const groups = await page.locator("#graph-groups").textContent();
  const callerPosition = await position("caller"), centerPosition = await position("center"), calleePosition = await position("callee");
  check(groups.includes("上游") && groups.includes("当前文件") && groups.includes("下游") &&
    callerPosition.y < centerPosition.y && centerPosition.y < calleePosition.y &&
    centerPosition.x !== originalCenter.x,
    "上游、中心文件、下游按方向分区排布，进入文件模式不沿用全局手工坐标");
  check(await page.locator('[data-edge-id="file-upstream"]').getAttribute("class").then(value => value.includes("projected")) &&
    await page.locator('[data-edge-id="file-downstream"]').getAttribute("class").then(value => value.includes("projected")) &&
    (await page.locator('[data-edge-id="file-upstream"] title').textContent()).includes("caller_entry") &&
    (await page.locator('[data-edge-id="file-downstream"] title').textContent()).includes("callee_run"),
    "折叠邻居文件时保留真实函数来源的投影连线");

  await page.locator('[data-expand-node="center"]').click();
  await page.waitForFunction(() => !document.querySelector('.graph-node[data-node-id="center-entry"]'));
  check(await page.locator('[data-edge-id="file-upstream"]').count() === 1 &&
    await page.locator('[data-edge-id="file-downstream"]').count() === 1 &&
    await page.locator('[data-edge-id="file-external"]').count() === 1,
    "折叠中心文件仍显示其内部函数形成的上下游和外部依赖关系");
  await page.locator('[data-expand-node="center"]').click();
  await page.locator('[data-expand-node="caller"]').click();
  await page.locator('.graph-node[data-node-id="caller-entry"]').waitFor();
  check(!(await page.locator('[data-edge-id="file-upstream"]').getAttribute("class")).includes("projected"),
    "展开调用者与中心文件后恢复函数到函数的真实端点");
  await select("caller-entry");
  await includes(page, "inspector-title", "caller_entry");
  check((await page.locator("#breadcrumbs").textContent()).includes("center.rs") &&
    (await ids()).includes("center") && !(await ids()).includes("unrelated"),
    "点击上游函数阅读源码时保留原文件中心与关系范围");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.pendingFileFocus = { commandId: "fixture-file-command-1", nodeId: "center",
      projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId, focusMode: "file-relations" };
    memory.pushState();
  });
  check((await page.locator("#inspector-title").textContent()).includes("caller_entry"),
    "重复state中的同一文件命令不会覆盖用户后续选中的邻居");
  await page.locator("#focus-back").click();
  check(!(await page.locator("#breadcrumbs").textContent()).includes("center.rs") &&
    (await ids()).includes("unrelated") && JSON.stringify(await position("center")) === JSON.stringify(originalCenter),
    "返回恢复进入文件模式之前的项目范围与手工坐标");

  await emitFileFocus("fixture-file-command-2");
  await waitFocused();
  await select("caller");
  await page.locator("#upstream").click();
  check((await ids()).includes("caller") && !(await ids()).includes("callee") &&
    (await page.locator("#breadcrumbs").textContent()).includes("center.rs"),
    "已选上游邻居时方向筛选仍围绕原文件中心，只显示实际引用调用方");
  await page.locator("#focus-back").click();
  await select("callee");
  await page.locator("#downstream").click();
  check((await ids()).includes("callee") && (await ids()).includes("dep") && !(await ids()).includes("caller"),
    "文件下游筛选显示被调用者和依赖，不带入上游文件");
  await page.locator("#focus-back").click();
  await page.locator("#format-map").click();
  const beforeDrag = await position("center"), box = await page.locator('.graph-node[data-node-id="center"] .node-box').boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down(); await page.mouse.move(box.x + box.width / 2 + 24, box.y + box.height / 2 + 18, { steps: 5 }); await page.mouse.up();
  const moved = await position("center");
  await page.locator("#save-view").click();
  await includes(page, "toast-region", "视图与阅读路径已保存");
  const saved = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view));
  check(saved.focusedNode === "center" && saved.filters.includes("scope:file-relations") &&
    saved.nodePositions.center && Math.abs(moved.x - beforeDrag.x) > 1,
    "文件中心模式和局部手工位置通过已有视图格式保存");
  await page.locator("#format-map").click();
  const formatted = await position("center");
  check(Math.abs(formatted.x - beforeDrag.x) < .05 && Math.abs(formatted.y - beforeDrag.y) < .05 &&
    (await page.locator("#breadcrumbs").textContent()).includes("center.rs"),
    "格式化恢复文件上下游自动布局，保留中心与阅读模式");
  await page.locator("#breadcrumbs button").click();
  await page.locator("#restore-view").click();
  await waitFocused();
  check(JSON.stringify(await position("center")) === JSON.stringify(moved) &&
    (await page.locator("#graph-groups").textContent()).includes("上游") &&
    !(await ids()).includes("unrelated"),
    "恢复保存视图时重建文件关系模式及其局部坐标");
  await page.locator("#format-map").click();
  await page.screenshot({ path: screenshots + "/file-relations-light.png", fullPage: true });
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.waitForFunction(() => document.documentElement.dataset.theme === "dark");
  await page.screenshot({ path: screenshots + "/file-relations-dark.png", fullPage: true });
  await verifyInitialFileFocus();
}

/** 新 iframe 只收到 ready state 时，也须消费 pendingFileFocus 并确认，不能依赖此前丢失的通知。 */
async function verifyInitialFileFocus() {
  const fixture = makeFileFocusFixture();
  fixture.pendingFileFocus = { commandId: "fixture-first-ready", nodeId: "center", focusMode: "file-relations",
    projectId: fixture.projectId, snapshotId: fixture.graph.snapshotId };
  const page = await createPage();
  await page.addInitScript(fixture => {
    const memory = { state: fixture, messages: [], callbacks: [] }, copy = value => structuredClone(value);
    const emit = message => memory.callbacks.forEach(callback => callback(JSON.stringify(message)));
    window.__ATLAS_FILE_FIRST__ = memory;
    memory.pushState = () => emit({ type: "state", requestId: null, ok: true, data: copy(memory.state) });
    window.openidea = {
      theme: { dark: false, vars: {} }, onThemeChange() {}, onMessage(callback) { memory.callbacks.push(callback); },
      postMessage(raw) {
        const message = JSON.parse(raw), payload = message.payload; memory.messages.push(message);
        let data = {};
        if (message.type === "ready" || message.type === "refresh") data = copy(memory.state);
        else if (message.type === "file-focus-applied") {
          if (memory.state.pendingFileFocus?.commandId === payload.commandId) memory.state.pendingFileFocus = null;
          data = { projectId: fixture.projectId, status: "acknowledged" };
        } else if (message.type === "select-node") {
          const node = memory.state.graph.nodes.find(node => node.id === payload.nodeId);
          data = { projectId: fixture.projectId, node,
            source: { text: node.source?.excerpt || "", path: node.source?.path || "",
              range: node.source?.range, available: Boolean(node.source), historical: false }, notes: [], analyses: [] };
        }
        queueMicrotask(() => emit({ requestId: message.requestId, type: message.type, ok: true, data }));
      }
    };
  }, fixture);
  await page.goto(origin);
  await page.waitForFunction(() => document.getElementById("breadcrumbs").textContent.includes("center.rs") &&
    document.querySelector('.graph-node[data-node-id="caller"]'));
  check(await page.locator("#map-panel").isVisible() &&
    await page.evaluate(() => window.__ATLAS_FILE_FIRST__.messages.some(message => message.type === "file-focus-applied" &&
      message.payload.commandId === "fixture-first-ready" && message.payload.projectId === "ui-test-project")),
    "首次打开只收到ready中的待应用文件命令也能进入地图，并发送项目绑定确认");
  await page.locator('.graph-node[data-node-id="callee"] .node-box').click();
  await includes(page, "inspector-title", "callee.rs");
  await page.evaluate(() => window.__ATLAS_FILE_FIRST__.pushState());
  check((await page.locator("#inspector-title").textContent()).includes("callee.rs") &&
    (await page.locator("#breadcrumbs").textContent()).includes("center.rs") &&
    await page.evaluate(() => window.__ATLAS_FILE_FIRST__.state.pendingFileFocus === null),
    "已确认的首次命令不会在后续状态刷新中反复覆盖用户选择");
  await page.close();
}

try {
  const empty = await createPage();
  await empty.goto(origin);
  await includes(empty, "banner", "未连接");
  check(await empty.locator(".graph-node").count() === 0, "静态页面不生成演示结果");
  check(await empty.locator("#empty-analyze").isDisabled(), "无宿主时分析按钮准确禁用");
  await empty.screenshot({ path: screenshots + "/empty.png", fullPage: true });
  await empty.close();

  const page = await createPage(process.env.ATLAS_UI_ONLY === "edge-alignment" ? { deviceScaleFactor: 2 } : {});
  await page.addInitScript(fixture => {
    const memory = {
      state: fixture, initialFileFocus: structuredClone(fixture.pendingFileFocus || null), permissionOpens: 0, permissionNotices: 0, notificationCenterRequests: 0, notificationCenterError: false, authorizationActionRequests: 0, authorizationActionsError: false, messages: [], callbacks: [], holdNote: false, holdSelect: false, pendingNotes: [], pendingSelect: [],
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
          case "file-focus-applied":
            if (memory.state.pendingFileFocus?.commandId === payload.commandId) memory.state.pendingFileFocus = null;
            respond(message, { projectId: payload.projectId, status: "acknowledged" }); break;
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
          case "open-plugin-permissions": memory.permissionOpens++; respond(message, { status: "requested" }); break;
          case "show-api-authorization-notice":
            memory.permissionNotices++;
            respond(message, { status: "submitted", visibility: "unknown", requestId: payload.requestId,
              projectId: payload.projectId, authorizationCommand: "Atlas：授权并继续 AI 解读" }); break;
          case "open-authorization-actions":
            memory.authorizationActionRequests++;
            if (memory.authorizationActionsError) queueMicrotask(() => emit({ requestId: message.requestId,
              type: message.type, ok: false, error: { code: "AUTHORIZATION_ACTIONS_UNAVAILABLE",
                message: "无法打开 IDE 动作搜索；请手动运行“Atlas：授权并继续 AI 解读”。" } }));
            else respond(message, { status: "requested", authorizationCommand: "Atlas：授权并继续 AI 解读",
              requestId: payload.requestId, projectId: payload.projectId });
            break;
          case "open-notification-center":
            memory.notificationCenterRequests++;
            if (memory.notificationCenterError) queueMicrotask(() => emit({ requestId: message.requestId,
              type: message.type, ok: false, error: { code: "NOTIFICATION_CENTER_UNAVAILABLE", message: "当前宿主没有提供通知中心入口。" } }));
            else respond(message, { status: "requested", mayToggle: true, projectId: payload.projectId });
            break;
          case "ai-request": {
            const request = { id: "fixture-ai-" + memory.state.workspace.requests.length, projectId: memory.state.workspace.config.projectId,
              kind: payload.kind, question: payload.question, graphSnapshotId: memory.state.graph.snapshotId,
              anchors: payload.nodeIds.map(id => memory.state.graph.nodes.find(n => n.id === id).source),
              status: "handed-off", createdAt: payload.createdAt, resultId: null, error: null };
            if (memory.requireApiAuthorization) {
              request.status = "pending"; request.apiAuthorization = { configFingerprint: "fixture-new-permission-fingerprint" };
              request.error = "需要为此 API 域名授权。";
            }
            memory.state.workspace.requests.push(request);
            respond(message, { request, projectId: request.projectId, snapshotId: request.graphSnapshotId,
              delivery: memory.requireApiAuthorization ? "permission-required" : "host-prefill" });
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
            request.status = "cancelled"; request.apiAuthorization = null; request.error = null; respond(message, { request }); break;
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
  }, process.env.ATLAS_UI_ONLY === "real-entry" ? JSON.parse(await readFile(process.env.ATLAS_UI_STATE, "utf8")) :
    process.env.ATLAS_UI_ONLY?.startsWith("compact-") ? makeCompactLayoutFixture() :
    process.env.ATLAS_UI_ONLY === "edge-alignment" ? makeEdgeAlignmentFixture() :
    process.env.ATLAS_UI_ONLY === "api-permissions" ? makeApiPermissionFixture() :
    process.env.ATLAS_UI_ONLY === "path-focus" ? makePathFocusFixture() :
    ["focus-notes", "canvas-panel"].includes(process.env.ATLAS_UI_ONLY) ? makeFocusNotesFixture() :
    process.env.ATLAS_UI_ONLY === "file-command" ? makeFileCommandFixture() :
    ["file-focus", "node-menu"].includes(process.env.ATLAS_UI_ONLY) ? makeFileFocusFixture() : makeFixture());
  await page.goto(origin);
  if (process.env.ATLAS_UI_ONLY === "real-entry") {
    await page.waitForFunction(() => document.getElementById("project-name").textContent === window.__ATLAS_TEST__.state.graph.project.name);
  } else await includes(page, "project-name", "atlas-ui-fixture");
  if (process.env.ATLAS_UI_ONLY === "real-entry") {
    await verifyRealEntry(page);
  } else if (process.env.ATLAS_UI_ONLY === "edge-alignment") {
    await verifyEdgeAlignment(page);
  } else if (process.env.ATLAS_UI_ONLY === "node-menu") {
    await verifyNodeMenu(page);
  } else if (process.env.ATLAS_UI_ONLY === "markdown") {
    await verifyMarkdownPreview(page);
  } else if (process.env.ATLAS_UI_ONLY === "api-permissions") {
    await verifyApiPermissions(page);
  } else if (process.env.ATLAS_UI_ONLY === "canvas-panel") {
    await verifyCanvasPanel(page);
  } else if (process.env.ATLAS_UI_ONLY === "path-focus") {
    await verifyPathFocus(page);
  } else if (process.env.ATLAS_UI_ONLY === "focus-notes") {
    await verifyFocusNotes(page);
  } else if (process.env.ATLAS_UI_ONLY === "file-command") {
    await verifyFileCommandFlow(page);
  } else if (process.env.ATLAS_UI_ONLY === "file-focus") {
    await verifyFileFocus(page);
  } else if (process.env.ATLAS_UI_ONLY === "compact-layout" || process.env.ATLAS_UI_ONLY === "compact-baseline") {
    await verifyCompactLayout(page, process.env.ATLAS_UI_ONLY === "compact-baseline");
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
    const onBoundary = (point, bounds) => {
      const horizontal = point.y >= bounds.y && point.y <= bounds.y + bounds.height &&
        Math.min(Math.abs(point.x - bounds.x + 3), Math.abs(point.x - bounds.x - bounds.width - 3)) < .2;
      const vertical = point.x >= bounds.x && point.x <= bounds.x + bounds.width &&
        Math.min(Math.abs(point.y - bounds.y + 3), Math.abs(point.y - bounds.y - bounds.height - 3)) < .2;
      return horizontal || vertical;
    };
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
    ["select-node", "open-source"].includes(message.type) && message.payload.nodeId === "build").slice(-1));
  check(listNavigation.map(message => message.type).join(",") === "select-node" &&
    listNavigation.every(message => message.payload.projectId === "ui-test-project" &&
      message.payload.expectedSnapshotId === "snapshot-dependencies"), "节点列表单击只读取工作区源码预览，身份与快照一致");
  const beforeClick = await navigationCounts();
  await page.locator('.graph-node[data-node-id="build"] .node-box').click();
  const afterClick = await navigationCounts();
  check(afterClick.select <= beforeClick.select + 1 && afterClick.open === beforeClick.open,
    "图节点普通单击只选择和读取预览，不触发源码跳转");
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
    smallAfterNav.open === smallNav.open && smallAfterNav.select <= smallNav.select + 1,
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
  const missingSourceAction = await nodeMenu(page, "graph", "root");
  check((await navigationCounts()).open === noSourceNav.open && await missingSourceAction.isDisabled(),
    "无源码节点仅选中预览，不发送失败导航请求");
  await page.keyboard.press("Escape");
  await page.locator("#node-search").fill("test_log::emit");
  await page.locator(".node-select").filter({ hasText: "emit" }).waitFor();
  const externalNav = await navigationCounts();
  await page.locator(".node-select").filter({ hasText: "emit" }).click();
  await includes(page, "source-notice", "外部依赖");
  const externalSourceAction = await nodeMenu(page, "navigation", "dep-fn");
  check((await navigationCounts()).open === externalNav.open && await externalSourceAction.isDisabled(),
    "外部受限节点保持Atlas预览并明确原生跳转边界");
  await page.keyboard.press("Escape");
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
