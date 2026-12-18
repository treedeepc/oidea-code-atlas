/**
 * 隔离浏览器交互验证。使用明确标记的合成夹具与内存宿主，不安装插件、不调用模型。
 * 运行：ATLAS_PLAYWRIGHT_MODULE=<已有 playwright 入口> ATLAS_BROWSER_EXECUTABLE=<已有 Chrome> bun tests/ui-browser-smoke.mjs
 */
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { makeSearchFixture, verifySearch } from "./ui-search-smoke.mjs";
import { makeFixture } from "./ui-fixture.js";
import { makeAnalysisBudgetFixture, verifyAnalysisBudgets } from "./ui-budget-smoke.mjs";
import { makeReadingGuideFixture, verifyReadingGuide } from "./ui-reading-guide-smoke.mjs";
import { makeAnalysisLifecycleFixture, verifyAnalysisLifecycle, makeDemandCatalogFixture, verifyDemandCatalog } from "./ui-analysis-lifecycle-smoke.mjs";
import { verifyNoGraphRecovery } from "./ui-no-graph-smoke.mjs";
import { verifyCoverageBoundary } from "./ui-coverage-boundary-smoke.mjs";
import { verifyDirectoryTask } from "./ui-directory-task-smoke.mjs";
import { makeLanguageScopeFixture, verifyLanguageScope } from "./ui-language-scope-smoke.mjs";
import { verifyBannerNotices } from "./ui-banner-smoke.mjs";
import { verifyNodeActions } from "./ui-node-actions-smoke.mjs";
import { verifyArchiveStatus } from "./ui-archive-status-smoke.mjs";
import { makeHierarchyFixture, verifyHierarchy } from "./ui-hierarchy-smoke.mjs";
import { makeMultiSelectFixture, verifyMultiSelect } from "./ui-multiselect-smoke.mjs";
import { makeSettingsSaveFixture, verifySettingsSave } from "./ui-settings-save-smoke.mjs";
import { makeAiScopeFixture, verifyAiScope } from "./ui-ai-scope-smoke.mjs";

const { chromium } = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
const root = process.env.ATLAS_UI_ASSET_ROOT ? process.env.ATLAS_UI_ASSET_ROOT.replace(/\/?$/, "/") :
  fileURLToPath(new URL("../web/", import.meta.url));
const allowed = new Set(["index.html", "atlas.html", "atlas.js", "atlas-core.js", "atlas-languages.js", "atlas-transport.js", "atlas-markdown.js", "atlas-overview.js", "atlas-comments.js", "atlas-explore.js", "atlas-tools.js", "atlas-search.js", "atlas-search-ui.js", "atlas-trace.js", "atlas-tour.js", "atlas-novel.js", "atlas-novel-ai.js", "atlas-history.js", "atlas-lessons.js", "atlas-rust.js", "atlas-english.js", "atlas-chronology.js", "atlas-reading.js", "atlas-reading-guide.js", "atlas-reading.css", "atlas-budgets.js", "atlas-analysis-state.js", "atlas-archive-pages.js", "atlas-runtime-view.js", "atlas-settings.js", "atlas-ai-scope.js", "atlas-budgets.css", "atlas-overview.css", "vendor/marked.esm.js", "atlas.css", "icon.svg"]);
const server = createServer(async (request, response) => {
  const name = new URL(request.url, "http://127.0.0.1").pathname.slice(1) || process.env.ATLAS_UI_ENTRY || "index.html";
  if (!allowed.has(name)) { response.writeHead(404); response.end("Not found"); return; }
  try {
    const mime = name.endsWith(".html") ? "text/html" : name.endsWith(".css") ? "text/css" :
      name.endsWith(".svg") ? "image/svg+xml" : "text/javascript";
    const bytes = await readFile(root + name);
    response.writeHead(200, { "Content-Type": mime + "; charset=utf-8" });
    response.end(bytes);
  } catch { response.writeHead(404); response.end("Not found"); }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = "http://127.0.0.1:" + server.address().port + "/";
const browser = await chromium.launch({ headless: true, ...(process.env.ATLAS_UI_ONLY === "search" ? {ignoreDefaultArgs:["--hide-scrollbars"]} : {}), ...(process.env.ATLAS_BROWSER_EXECUTABLE ?
  { executablePath: process.env.ATLAS_BROWSER_EXECUTABLE } : {}) });
const errors = [], screenshots = process.env.ATLAS_UI_SCREENSHOTS || "/tmp/atlas-ui-qa";
await mkdir(screenshots, { recursive: true });
let checks = 0;
const check = (condition, description) => { assert.ok(condition, description); checks++; console.log("PASS " + description); };
const createPage = async (options = {}) => {
  const context = await browser.newContext({ viewport: { width: 1360, height: 900 }, ...options });
  const page = await context.newPage();
  page.on("pageerror", error => { errors.push(error.message); console.error("BROWSER_ERROR " + error.message); });
  page.on("console", message => { if (message.type() === "error") console.error(message.text()); });
  await page.route("**/*", route => route.request().url().startsWith(origin) ? route.continue() : route.abort());
  return page;
};
const includes = async (page, id, expected) => {
  await page.waitForFunction(([id, value]) => document.getElementById(id)?.textContent.includes(value), [id, expected], { timeout: 15000 });
  return true;
};

function makeNavigationIconsFixture() {
  const fixture = makeFixture();
  const target = fixture.graph.nodes.find(node => node.id === "lib");
  const file = { ...target, id: "nav-source-file", name: "main.rs", qualifiedName: "atlas_ui_fixture::main.rs",
    kind: "file", parentId: "lib", entryPoint: false };
  fixture.graph.nodes.push(file);
  fixture.graph.edges.push({ id: "contains-nav-source-file", from: "lib", to: file.id,
    kind: "contains", confidence: "confirmed", evidence: "文件层级", conditions: [] });
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map",
    expanded: ["root", "pkg", "lib", "index"], selectedNode: "build", filters: ["layout:compact-v2"] };
  return fixture;
}

/** 关系图例贴在画布右下角透明悬浮，不占头部空间，也不遮挡缩放和平移交互。 */
async function verifyGraphLegendOverlay(page) {
  await page.locator('[data-tab="map"]').click();
  const viewport = page.locator("#graph-viewport"), legend = viewport.locator(".graph-legend");
  for (const width of [1600, 960]) {
    await page.setViewportSize({ width, height: 920 });
    await legend.waitFor({ state: "visible" });
    const result = await legend.evaluate(node => {
      const viewport = node.closest("#graph-viewport"), canvas = viewport.querySelector("#graph");
      const box = node.getBoundingClientRect(), parent = viewport.getBoundingClientRect();
      const style = getComputedStyle(node);
      const hit = document.elementFromPoint(box.left + 3, box.top + Math.min(box.height / 2, 7));
      return { parent: node.parentElement === viewport, rightGap: parent.right - box.right,
        bottomGap: parent.bottom - box.bottom, transparent: style.backgroundColor === "rgba(0, 0, 0, 0)",
        roundedOutline: parseFloat(style.borderTopLeftRadius) === 6 && style.borderTopStyle === "solid" &&
          parseFloat(style.borderTopWidth) === 1 && style.boxShadow === "none",
        passThrough: style.pointerEvents === "none" && hit !== node && hit !== node.querySelector("span"),
        inside: box.left >= parent.left && box.top >= parent.top && box.right <= parent.right && box.bottom <= parent.bottom,
        canvas: Boolean(canvas && getComputedStyle(viewport).position === "relative") };
    });
    check(result.parent && result.inside && result.canvas && result.transparent && result.roundedOutline && result.passThrough &&
      result.rightGap >= 26 && result.rightGap <= 30 && result.bottomGap >= 26 && result.bottomGap <= 30,
      width + "px 图例透明小圆角细边框悬浮在画布右下角，不拦截节点操作：" + JSON.stringify(result));
  }
  await page.locator("#maximize-map").click();
  check(await legend.isVisible() && await legend.evaluate(node => {
    const box = node.getBoundingClientRect(), parent = node.parentElement.getBoundingClientRect();
    return parent.right - box.right >= 26 && parent.bottom - box.bottom >= 26;
  }), "最大化画布后图例仍贴右下角，不回到顶部工具栏");
}

async function verifyNavigationIcons(page) {
  const pinButton = page.locator("#pin-node");
  await page.locator('.node-item[data-node-id="build"] .node-select').click();
  check(await pinButton.textContent() === "保留节点" && await pinButton.getAttribute("aria-pressed") === "false",
    "节点保留按钮显示清晰的新名称");
  await pinButton.click();
  check(await pinButton.textContent() === "取消保留" && await pinButton.getAttribute("aria-pressed") === "true",
    "已保留节点后按钮切换为取消保留，保留功能不变");
  check(await page.locator('.node-item[data-node-id="build"]').evaluate(row => {
    const title = row.querySelector('.node-title'), pin = title.querySelector('.pin-indicator'),
      label = title.querySelector('.node-label'), entry = title.querySelector('.node-entry');
    return Boolean(pin && label.nextElementSibling === pin && pin.nextElementSibling === entry &&
      !row.querySelector(':scope > .pin-indicator') &&
      pin.getBoundingClientRect().left >= label.getBoundingClientRect().right - 1);
  }), "保留节点图钉紧跟名称并位于入口标记前，不再占右侧独立位置");
  await pinButton.click();
  check(await pinButton.textContent() === "保留节点" && await pinButton.getAttribute("aria-pressed") === "false",
    "再次点击能取消保留并恢复按钮名称");
  const scrollState = await page.locator("#node-list").evaluate(node => {
    const style = getComputedStyle(node);
    return { hiddenScrollbar: style.scrollbarWidth === "none", scrollable: ["auto", "scroll"].includes(style.overflowY),
      webkitHidden: getComputedStyle(node, "::-webkit-scrollbar").display === "none" };
  });
  check(!scrollState.hiddenScrollbar && scrollState.scrollable && !scrollState.webkitHidden,
    "源码导航显示滚动条，并保持滚轮与触控板滚动能力");
  for (const [id, kind] of [["lib", "target"], ["nav-source-file", "file"], ["index", "module"], ["build", "function"]]) {
    const row = page.locator('.node-item[data-node-id="' + id + '"]');
    await row.waitFor();
    check(await row.locator('.node-kind-icon.kind-' + ({ target: "target", file: "file", module: "module", function: "function" })[kind] + ' svg path').count() > 0,
      kind + " 导航节点使用专用矢量图标");
  }
  for (const id of ["lib", "build"]) {
    const row = page.locator('.node-item[data-node-id="' + id + '"]');
    check(await row.evaluate(node => {
      const title = node.querySelector('.node-title'), label = title.querySelector('.node-label'),
        entry = title.querySelector('.node-entry'), type = title.querySelector('.node-type');
      return Boolean(entry && label.nextElementSibling === entry && entry.nextElementSibling === type &&
        entry.getBoundingClientRect().left >= label.getBoundingClientRect().right - 1 &&
        entry.getBoundingClientRect().right <= type.getBoundingClientRect().left + 1 &&
        !node.querySelector(':scope > .node-entry'));
    }), "入口贴在名称后面，类型仍靠右：" + id);
  }
}

function makeNodeContextFixture() {
  const fixture = makeFixture(), prototype = fixture.graph.nodes.find(node => node.id === "build");
  const basePackage = fixture.graph.packages[0];
  const packages = [
    { ...basePackage, id: "alpha", name: "alpha_backend", version: "0.1.0", manifestPath: "crates/alpha/Cargo.toml" },
    { ...basePackage, id: "beta", name: "beta_service", version: "2.0.0", manifestPath: "crates/beta/Cargo.toml" },
    { ...basePackage, id: "long", name: "very_long_cargo_package_name_for_auditable_context", version: "3.1.0", manifestPath: "crates/long/Cargo.toml" }
  ];
  const root = { ...fixture.graph.nodes[0], packageId: null };
  const nodes = [root, ...packages.map(pkg => ({ ...prototype, id: "pkg-" + pkg.id, name: pkg.name,
    qualifiedName: pkg.name, kind: "package", parentId: root.id, packageId: pkg.id, source: null, entryPoint: false }))];
  const addFile = (id, pkg, path, name = "mod.rs") => {
    const node = { ...prototype, id, name, qualifiedName: pkg.name + "::" + path, kind: "file",
      parentId: "pkg-" + pkg.id, packageId: pkg.id, entryPoint: false,
      source: { ...prototype.source, path, kind: "file", package: { ...pkg }, symbol: path } };
    nodes.push(node); return node;
  };
  addFile("alpha-auth", packages[0], "crates/alpha/src/auth/mod.rs");
  addFile("alpha-orders", packages[0], "crates/alpha/src/orders/mod.rs");
  addFile("beta-auth", packages[1], "crates/beta/src/auth/mod.rs");
  const long = addFile("long-context", packages[2],
    "crates/long/src/modules/deeply/nested/business/workflows/agent/approval/mod.rs",
    "用于检验上下文与按钮边界的很长文件名.rs");
  const missing = addFile("missing-path", packages[0], "crates/alpha/src/unrecorded.rs", "unrecorded.rs");
  missing.source = null;
  for (let i = 0; i < 12; i++) nodes.push({ ...prototype, id: "long-child-" + i, name: "function_" + i,
    qualifiedName: "long::function_" + i, parentId: long.id, packageId: packages[2].id,
    source: { ...long.source, kind: "function", symbol: "function_" + i }, entryPoint: false });
  fixture.graph.nodes = nodes; fixture.graph.packages = packages;
  fixture.graph.edges = nodes.filter(node => node.parentId).map(node => ({
    id: "contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "合成节点上下文关系", conditions: []
  }));
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", expanded: [root.id, ...packages.map(pkg => "pkg-" + pkg.id)],
    pinned: [long.id], filters: ["layout:compact-v2"], zoom: 0 };
  return fixture;
}

function makeSourceCommentsFixture() {
  const fixture = makeNodeContextFixture(), find = id => fixture.graph.nodes.find(node => node.id === id);
  const file = { ...find("alpha-auth"), parentId: null,
    documentation: "认证模块：验证工作区请求并保留来源证据，支持明确的错误恢复和审计。\n\n" +
      Array.from({ length: 18 }, (_, n) => "说明 " + (n + 1) + "：仅依据源码中的声明验证输入，保留原始来源与失败原因。").join("\n\n") +
      '\n<img src="https://example.invalid/comment.png" onerror="globalThis.__ATLAS_COMMENT_EXECUTED__=true">\n<script>globalThis.__ATLAS_COMMENT_EXECUTED__=true</script>' };
  const plain = { ...find("alpha-orders"), parentId: null, documentation: "", summary: "阅读备注与AI摘要不能成为源码注释。" };
  const other = { ...find("beta-auth"), parentId: null, documentation: "另一个包中的认证入口，负责服务边界。" };
  const type = { ...file, id: "comment-type", kind: "struct", name: "RequestStore", qualifiedName: "alpha_backend::RequestStore",
    parentId: file.id, documentation: "# 请求状态容器\n维护验证结果。", source: { ...file.source, kind: "struct", symbol: "RequestStore" } };
  const method = { ...type, id: "comment-method", kind: "method", name: "validate", qualifiedName: "alpha_backend::RequestStore::validate",
    parentId: type.id, documentation: "验证请求并返回可核对的状态。", source: { ...file.source, kind: "method", symbol: "RequestStore::validate" } };
  const noComment = { ...method, id: "plain-method", name: "persist", qualifiedName: "alpha_backend::persist", parentId: plain.id,
    documentation: "", summary: "这里不是源码注释", source: { ...plain.source, kind: "method", symbol: "persist" } };
  fixture.graph.nodes = [file, plain, other, type, method, noComment];
  fixture.graph.edges = fixture.graph.nodes.filter(node => node.parentId).map(node => ({
    id: "contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "合成注释节点关系", conditions: []
  }));
  fixture.graph.edges.push({ id: "comment-call", from: method.id, to: noComment.id, kind: "calls",
    confidence: "confirmed", evidence: "合成方法调用", conditions: [] });
  fixture.workspace.view = { ...fixture.workspace.view, expanded: [file.id, plain.id, type.id], pinned: [], selectedNode: null };
  return fixture;
}

function makeModuleExpansionFixture() {
  const fixture = makeFixture(), prototype = fixture.graph.nodes.find(node => node.id === "build");
  const pkg = fixture.graph.packages[0], modules = ["adapters", "bootstrap", "foundation", "modules", "workers"];
  const node = (id, kind, parentId, path) => ({ ...prototype, id, kind, parentId, packageId: pkg.id,
    name: kind === "file" ? path.split("/").at(-1) : id, qualifiedName: "fixture::" + id,
    documentation: "", summary: "", entryPoint: false, external: false,
    source: { ...prototype.source, path, kind, symbol: id, package: { ...pkg } } });
  const nodes = [
    node("lib-file", "file", null, "src/lib.rs"), node("main-file", "file", null, "src/main.rs"),
    node("main-use", "function", "main-file", "src/main.rs"), node("main-unrelated", "function", "main-file", "src/main.rs"),
    ...modules.map(id => node(id, "module", "lib-file", "src/lib.rs")),
    ...modules.slice(0, 3).map(id => node(id + "-file", "file", id, "src/" + id + "/mod.rs")),
    node("adapter-work", "function", "adapters-file", "src/adapters/mod.rs"),
    node("adapter-impl", "impl", "adapters-file", "src/adapters/mod.rs"),
    node("adapter-method", "method", "adapter-impl", "src/adapters/mod.rs"),
    node("codec", "module", "adapters-file", "src/adapters/mod.rs"),
    node("codec-file", "file", "codec", "src/adapters/codec.rs"),
    node("codec-work", "function", "codec-file", "src/adapters/codec.rs"),
    node("unrelated-file", "file", null, "src/unrelated.rs"),
    node("unrelated-work", "function", "unrelated-file", "src/unrelated.rs")
  ];
  fixture.graph.nodes = nodes;
  fixture.graph.edges = nodes.filter(n => n.parentId).map(n => ({ id: "contains-" + n.id, from: n.parentId,
    to: n.id, kind: "contains", confidence: "confirmed", evidence: "合成模块的真实结构" }));
  fixture.graph.edges.push({ id: "main-uses-lib", from: "main-use", to: "lib-file", kind: "references",
    confidence: "confirmed", evidence: "main直接引用lib" },
    { id: "nested-call", from: "codec-work", to: "unrelated-work", kind: "calls",
      confidence: "confirmed", evidence: "子模块调用不自动扩张中心文件范围" });
  fixture.graph.coverage.truncated = false;
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "lib-file", focusedNode: "lib-file",
    expanded: ["lib-file"], hidden: [], pinned: [], path: [], query: "", nodePositions: {},
    filters: ["layout:compact-v2", "scope:file-relations"], zoom: 0 };
  return fixture;
}

async function verifyModuleExpansion(page) {
  const card = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  const expand = async id => {
    await card(id).locator(".node-expand").click({ timeout: 5000 });
    await page.locator("#zoom-fit").click();
  };
  const info = () => page.locator("#graph-info").textContent();
  await card("adapters").waitFor();
  check(await page.locator(".graph-node").count() === 7 && (await info()).includes("6 / 6 条连线"),
    "lib.rs文件范围初始保持7节点6边，与模块回归截图一致");
  check(await card("adapters").locator(".node-child-count").textContent() === "+1" &&
    await card("main-file").locator(".node-child-count").textContent() === "+1" &&
    !await card("modules").locator(".node-expand").count() && !await card("workers").locator(".node-expand").count(),
    "可展开数量与候选一致，使用者排除无关函数，缺少真实子节点的模块不伪造内容");
  const pin = page.locator("#inspector-pin"), pinIcon = pin.locator(".ui-icon");
  const unpinnedTransform = await pinIcon.evaluate(node => getComputedStyle(node).transform);
  await pin.click(); await page.mouse.move(0, 0);
  check(await pin.getAttribute("aria-pressed") === "true" && await pinIcon.evaluate(node => getComputedStyle(node).transform) === "none" &&
    await pin.evaluate(node => getComputedStyle(node).backgroundColor) === "rgba(0, 0, 0, 0)",
    "已固定图钉竖直且没有固定高亮背景");
  await pin.click(); await page.mouse.move(0, 0);
  check(unpinnedTransform !== "none" && await pinIcon.evaluate(node => getComputedStyle(node).transform) === unpinnedTransform &&
    await pin.getAttribute("aria-pressed") === "false" && await pin.getAttribute("title") === "固定阅读面板",
    "未固定图钉倾斜，aria与操作提示保持原语义");
  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/module-expansion-collapsed.png", fullPage: false });
  await expand("adapters");
  check(await card("adapters-file").count() === 1 && !await card("adapter-work").count() &&
    await page.locator(".graph-node").count() === 8,
    "展开lib.rs中的模块后出现跨文件mod.rs，未提前展开其符号");
  check(await card("adapters-file").locator(".node-child-count").textContent() === "+3" &&
    (await card("adapters-file").locator(".node-directory").textContent()) === "src/adapters",
    "跨文件卡片显示实际目录及下一层可展开数量");
  await expand("adapters-file");
  check(await card("adapter-work").count() === 1 && await card("adapter-impl").count() === 1 && await card("codec").count() === 1 &&
    !await card("adapter-method").count() && !await card("codec-file").count(),
    "继续展开文件只显示当前层，impl与嵌套模块仍按各自状态折叠");
  await expand("adapter-impl"); await expand("codec"); await expand("codec-file");
  check(await card("adapter-method").count() === 1 && await card("codec-work").count() === 1 &&
    !await card("unrelated-file").count() && !await card("unrelated-work").count(),
    "方法与更深跨文件模块可继续展开，不追随子树调用扩散至无关文件");
  check(await page.locator("#node-detail-dialog").isHidden() &&
    await card("lib-file").evaluate(node => node.classList.contains("selected")),
    "展开控件保持当前阅读选择且不会打开最大化节点详情");
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/module-expansion-open.png", fullPage: false });
  await expand("adapters");
  check(await page.locator(".graph-node").count() === 7 && (await info()).includes("6 / 6 条连线") && !await card("codec-file").count(),
    "折叠祖先恢复7节点6边，子文件与深层内容一并收起");
  await expand("adapters");
  check(await card("codec-work").count() === 1, "重新展开祖先保留用户此前逐层展开状态");
  await expand("main-file");
  check(await card("main-use").count() === 1 && !await card("main-unrelated").count(),
    "一跳使用者展开只显示真实端点，不带入同文件无关函数");
  await page.locator("#downstream").click();
  check(!await card("main-file").count() && await card("codec-work").count() === 1,
    "下游过滤不删除显式中心结构，但继续排除纯上游使用者");
  await page.locator("#downstream").click(); await page.locator("#maximize-map").click();
  await page.locator("#show-external-users").uncheck();
  check(!await card("main-file").count() && await card("codec-work").count() === 1 &&
    await page.locator("#external-user-count").textContent() === "1",
    "关闭范围外使用者保持显式模块结构及准确来源计数");
  await page.locator("#show-external-users").check(); await page.locator("#maximize-map").click();
  await expand("adapters"); await expand("main-file"); await page.locator("#zoom-fit").click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.coverage.truncated = true;
    memory.pushState();
  });
  check((await info()).includes("部分覆盖：源码分析已截断") && !(await info()).includes("画布显示前") &&
    await page.locator("#graph-info").isVisible() &&
    await page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized")),
    "最大化状态明确提示后端部分覆盖，未混称画布显示上限");
  await page.screenshot({ path: screenshots + "/module-expansion-partial.png", fullPage: false });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    graph.coverage.truncated = false;
    const file = graph.nodes.find(node => node.id === "lib-file");
    for (let i = 0; i < 225; i++) {
      const id = "display-limit-" + i;
      graph.nodes.push({ ...file, id, name: id, qualifiedName: id, parentId: file.id, kind: "function",
        source: { ...file.source, kind: "function", symbol: id } });
      graph.edges.push({ id: "contains-" + id, from: file.id, to: id, kind: "contains", confidence: "confirmed" });
    }
    memory.pushState();
  });
  check((await info()).includes("画布显示前 220") && !(await info()).includes("源码分析已截断"),
    "仅画布节点预算达到上限时使用独立显示提示");
  await page.evaluate(() => { window.__ATLAS_TEST__.state.graph.coverage.truncated = true; window.__ATLAS_TEST__.pushState(); });
  check((await info()).includes("画布显示前 220") && (await info()).includes("部分覆盖：源码分析已截断"),
    "分析截断与画布上限同时发生时分别呈现两种状态");
}

async function verifyNodeContext(page) {
  const card = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  await card("alpha-auth").waitFor();
  await page.locator("#maximize-map").click(); await page.locator("#format-map").click();
  check(await card("alpha-auth").locator(".node-name").textContent() === "mod.rs" &&
    (await card("alpha-auth").locator(".node-meta").textContent()).includes("alpha_backend@0.1.0") &&
    (await card("beta-auth").locator(".node-meta").textContent()).includes("beta_service@2.0.0"),
    "同名mod.rs卡片直接显示各自真实Cargo包和版本，保留原文件名");
  check(await card("alpha-auth").locator(".node-directory").textContent() === "src/auth" &&
    await card("alpha-orders").locator(".node-directory").textContent() === "src/orders",
    "同一个crate下同名mod.rs用包内目录直接区分");
  const long = card("long-context"), directory = await long.locator(".node-directory").textContent();
  check(directory.startsWith("…") && directory.endsWith("agent/approval") &&
    (await long.locator(".node-meta").textContent()).endsWith("…") &&
    (await long.locator(".node-name").textContent()).endsWith("…"),
    "长文件名和包名末尾省略，长目录保留接近文件的末段");
  const fullName = "very_long_cargo_package_name_for_auditable_context@3.1.0";
  check((await long.locator(":scope > title").textContent()).includes(fullName) &&
    (await long.getAttribute("aria-label")).includes(fullName) &&
    (await long.getAttribute("aria-label")).includes("src/modules/deeply/nested/business/workflows/agent/approval"),
    "省略后的完整包名与目录仍可通过tooltip和无障碍标签读取");
  check((await card("missing-path").locator(".node-meta").textContent()).includes("alpha_backend@0.1.0") &&
    await card("missing-path").locator(".node-directory").textContent() === "路径未记录",
    "无源码锚点时仅使用已有packageId回退，不编造目录");
  const geometry = () => page.evaluate(() => {
    const overlap = (a, b) => a.left < b.right - .1 && b.left < a.right - .1 &&
      a.top < b.bottom - .1 && b.top < a.bottom - .1;
    const nodes = [...document.querySelectorAll(".graph-node")];
    const failures = [];
    for (const group of nodes) {
      const box = group.querySelector(".node-box").getBoundingClientRect();
      const labels = [...group.querySelectorAll(".node-name,.node-meta,.node-directory")];
      const controls = [...group.querySelectorAll(".node-expand,.node-pin,.node-child-count")];
      for (const node of labels) {
        const bounds = node.getBoundingClientRect();
        const collisions = controls.filter(control => overlap(bounds, control.getBoundingClientRect())).map(control => control.getAttribute("class"));
        if (bounds.left < box.left - .1 || bounds.right > box.right + .1 || bounds.top < box.top - .1 ||
          bounds.bottom > box.bottom + .1 || collisions.length) failures.push({ id: group.dataset.nodeId,
          label: node.getAttribute("class"), text: node.textContent, collisions, bounds: bounds.toJSON(), box: box.toJSON() });
      }
      if (group.dataset.nodeKind === "file" && Number(group.querySelector(".node-box").getAttribute("height")) !== 84)
        failures.push({ id: group.dataset.nodeId, error: "file height" });
    }
    return failures;
  });
  const initialGeometry = await geometry();
  check(!initialGeometry.length, "三行文件卡片内文字有界，标题/目录不与展开、固定标记和+N重叠：" + JSON.stringify(initialGeometry));
  check(await long.locator(".node-child-count").textContent() === "+12", "文件折叠数量保持完整可读");
  await long.locator(".node-expand").click();
  check(await long.locator(".node-expand").getAttribute("aria-expanded") === "true" &&
    await card("long-child-0").count() === 1, "新增包目录行不影响真实展开按钮");
  await long.locator(".node-expand").click(); await page.locator("#zoom-fit").click();
  for (const dark of [false, true]) {
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    check(!(await geometry()).length, (dark ? "深色" : "浅色") + "主题保持节点文字与控件边界");
    await page.screenshot({ path: screenshots + "/node-context-" + (dark ? "dark" : "light") + ".png", fullPage: true });
  }
}

async function verifySourceComments(page) {
  const card = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  const tooltip = page.locator("#source-comment-tooltip"), body = tooltip.locator(".source-comment-body");
  const dialog = page.locator("#node-detail-dialog");
  const hover = async id => { await page.mouse.move(2, 2); await card(id).hover(); await tooltip.waitFor({ timeout: 5000 }); };
  const maximized = () => page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized"));
  await card("comment-method").waitFor();
  check(await card("alpha-auth").locator(".node-comment").textContent().then(value => value.startsWith("源码注释 · ") && value.endsWith("…")) &&
    (await card("alpha-auth").getAttribute("aria-label")).includes("支持明确的错误恢复和审计"),
    "注释摘要按真实像素省略，无障碍名称保留首个有意义文本行");
  check(await card("comment-type").locator(".node-comment").textContent() === "源码注释 · 请求状态容器" &&
    await card("comment-method").locator(".node-comment").count() === 1,
    "类型与方法的源码注释也直接显示一行摘要");
  check(!await card("alpha-orders").locator(".node-comment").count() && !await card("plain-method").locator(".node-comment").count() &&
    await card("alpha-orders").locator(".node-box").getAttribute("height") === "84" &&
    await card("plain-method").locator(".node-box").getAttribute("height") === "66",
    "没有documentation的文件和方法不增空行，不采用summary或阅读备注");
  check(await card("alpha-auth").locator(".node-box").getAttribute("height") === "102" &&
    await card("comment-type").locator(".node-box").getAttribute("height") === "84",
    "有注释卡片真实高度同步到文件与类型节点");
  check(await page.locator(".graph-node").evaluateAll(nodes => nodes.every(node => {
    const box = node.querySelector(".node-box").getBoundingClientRect();
    return [...node.querySelectorAll(".node-name,.node-meta,.node-directory,.node-comment")].every(text => {
      const bounds = text.getBoundingClientRect();
      return bounds.left >= box.left - .1 && bounds.right <= box.right + .1 && bounds.top >= box.top - .1 && bounds.bottom <= box.bottom + .1;
    });
  })), "新增注释行与包、目录、标题全部保持在卡片边界内");

  await card("alpha-auth").locator(".node-box").dblclick();
  check(!await dialog.isVisible() && await page.locator("#inspector").isVisible(),
    "普通模式双击保留阅读栏且不弹最大化详情");
  if (await page.locator("#focus-back").isEnabled()) await page.locator("#focus-back").click();
  // 普通模式首击展开侧栏会改变画布宽度，先明确选择本用例的笔记来源。
  await card("alpha-auth").locator(".node-box").click();
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-body").fill("这是一条独立阅读备注，不能进入源码注释浮层。");
  await hover("alpha-auth");
  check(await tooltip.locator(".source-comment-context").evaluate(node => {
    const style = getComputedStyle(node);
    return node.title === node.textContent && node.getAttribute("aria-label") === node.textContent &&
      style.webkitLineClamp === "5" && parseFloat(style.maxHeight) >= 70 &&
      style.overflow === "hidden";
  }), "来源信息显示更多行，超长部分自动省略且悬停提示保留完整原文");
  check((await tooltip.textContent()).includes("源码注释") && (await tooltip.textContent()).includes("只读预览") &&
    (await body.textContent()).includes("认证模块：") && !(await tooltip.textContent()).includes("这是一条独立阅读备注") &&
    !(await tooltip.textContent()).includes("阅读备注与AI摘要"),
    "悬浮内容明确是只读源码注释预览，与笔记及AI摘要隔离");
  check(await tooltip.locator("img,script,a,iframe").count() === 0 &&
    (await body.textContent()).includes("<script>") && await page.evaluate(() => globalThis.__ATLAS_COMMENT_EXECUTED__ === undefined),
    "注释中的HTML、脚本与外部图片仅作为安全文本，不生成执行节点或链接");
  const graphTransform = await page.locator("#graph-transform").getAttribute("transform");
  await card("alpha-auth").focus();
  const textBounds = await body.boundingBox();
  await page.mouse.move(textBounds.x + 8, textBounds.y + 10);
  await page.mouse.down();
  await page.mouse.move(textBounds.x + Math.min(210, textBounds.width - 12), textBounds.y + 34, { steps: 4 });
  await page.mouse.up();
  check(await tooltip.isVisible() && await page.evaluate(() => getSelection().toString().length > 0),
    "节点已聚焦时仍可在只读浮层内选择文字，不因焦点离开而关闭");
  await body.hover(); await page.mouse.wheel(0, 420);
  await page.waitForFunction(() => document.querySelector(".source-comment-body").scrollTop > 0);
  check(await tooltip.isVisible() && await page.locator("#graph-transform").getAttribute("transform") === graphTransform,
    "鼠标移入长注释可独立滚动，不缩放或平移底层画布");
  await card("alpha-auth").focus(); await page.keyboard.press("End");
  const endScroll = await body.evaluate(node => node.scrollTop);
  await page.keyboard.press("PageUp");
  check(endScroll > 0 && await body.evaluate(node => node.scrollTop) < endScroll &&
    await card("alpha-auth").getAttribute("aria-describedby") === "source-comment-tooltip",
    "聚焦节点可用键盘滚动长注释，并关联可读的无障碍说明");
  await page.keyboard.press("Escape");
  check(!await tooltip.isVisible() && !await dialog.isVisible(), "Escape只关闭当前源码注释预览");
  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click();
  await card("alpha-auth").locator(".node-box").click();
  check(await maximized() && !await dialog.isVisible(), "有注释节点在最大化画布中单击仍只选中");
  await card("alpha-auth").locator(".node-expand").dblclick();
  check(!await dialog.isVisible(), "节点内展开控件双击不会误打开详情");
  if (!await card("comment-type").count()) await card("alpha-auth").locator(".node-expand").click();

  await hover("alpha-auth");
  const nodeBox = await card("alpha-auth").locator(".node-box").boundingBox();
  await page.mouse.move(nodeBox.x + nodeBox.width / 2, nodeBox.y + nodeBox.height / 2); await page.mouse.down();
  check(!await tooltip.isVisible(), "拖动手势按下即关闭注释浮层");
  await page.mouse.move(nodeBox.x + nodeBox.width / 2 + 32, nodeBox.y + nodeBox.height / 2 + 20, { steps: 4 });
  await page.mouse.up();
  check(!await dialog.isVisible(), "拖动节点不会触发双击详情");
  await page.waitForTimeout(720);
  check(!await tooltip.isVisible(), "拖动节点放下后即使光标停在节点上也不会出现悬浮注释");
  await page.mouse.move(2, 2);
  await card("alpha-auth").hover();
  await page.waitForTimeout(220);
  check(!await tooltip.isVisible(), "再次移动到节点上先保持悬浮延时，不立即显示");
  await tooltip.waitFor({ timeout: 1800 });
  check(await tooltip.isVisible(), "保持悬浮达到延时才显示源码注释");
  await card("alpha-auth").locator(".node-box").click();
  check(!await dialog.isVisible(), "拖动结束后的第一次单击不会被误判为双击");
  await card("alpha-auth").locator(".node-box").dblclick(); await dialog.waitFor({ timeout: 5000 });
  const detailState = { tooltipVisible: await tooltip.isVisible(), body: await page.locator("#note-body").inputValue(),
    node: await page.locator("#inspector-title").textContent(), selected: await page.locator(".graph-node.selected").getAttribute("data-node-id") };
  const draftRetained = !detailState.tooltipVisible && detailState.body === "这是一条独立阅读备注，不能进入源码注释浮层。";
  check(draftRetained, "最大化双击关闭注释浮层并打开原阅读栏，独立笔记草稿保持" + (draftRetained ? "" : JSON.stringify(detailState)));
  await page.locator("#close-node-detail").click();
  check(!await tooltip.isVisible() && await maximized(), "详情关闭归还焦点时不自动重开注释浮层");
  await card("comment-type").locator(".node-expand").focus(); await page.keyboard.press("Tab");
  check(await card("comment-method").evaluate(node => document.activeElement === node) && await tooltip.isVisible() &&
    !await dialog.isVisible(), "Tab聚焦注释节点只显示预览，不打开详情");
  await page.keyboard.press("Enter"); await dialog.waitFor({ timeout: 5000 });
  check(!await tooltip.isVisible(), "Enter显式打开最大化节点详情并关闭注释预览");
  await page.keyboard.press("Escape");
  check(!await dialog.isVisible() && !await tooltip.isVisible() && await maximized(), "Escape关闭详情后不自动浮出注释");
  await page.keyboard.press("Escape"); check(!await maximized(), "关闭详情后的下一次Escape仍直接退出最大化");

  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click(); await hover("alpha-auth");
  for (const dark of [false, true]) {
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    await page.screenshot({ path: screenshots + "/source-comments-" + (dark ? "dark" : "light") + ".png", fullPage: false });
  }
  await page.setViewportSize({ width: 540, height: 760 }); await page.locator("#zoom-fit").click();
  await hover("alpha-auth");
  check(await tooltip.evaluate(node => {
    const box = node.getBoundingClientRect(), body = node.querySelector(".source-comment-body");
    return box.left >= 12 && box.right <= innerWidth - 12 && box.top >= 12 && box.bottom <= innerHeight - 12 &&
      body.scrollHeight > body.clientHeight && getComputedStyle(body).overflowY === "auto";
  }), "窄视口内长注释浮层保持边界并保留可滚动正文");
  await page.screenshot({ path: screenshots + "/source-comments-narrow.png", fullPage: false });
  await card("alpha-auth").click({ button: "right" }); await page.locator("#node-context-menu").waitFor();
  check(!await tooltip.isVisible(), "节点右键菜单打开时关闭旧注释预览");
  await page.keyboard.press("Escape"); await hover("alpha-auth");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, state = memory.state;
    state.projectId = "comment-other-project"; state.projectRoot = "/test/comment-other";
    state.workspace.config.projectId = state.projectId; state.graph.project.id = state.projectId; state.graph.project.root = state.projectRoot;
    for (const node of state.graph.nodes) if (node.source) node.source.projectId = state.projectId;
    memory.pushState();
  });
  check(!await tooltip.isVisible(), "项目切换会清理旧节点的源码注释预览");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.every(message =>
    !["save-note", "save-reading", "ai-request", "open-source"].includes(message.type))),
    "悬浮阅读和详情切换不保存笔记、不调用AI或自动跳转宿主源码");
}

async function verifyCanvasNodeDetail(page) {
  const dialog = page.locator("#node-detail-dialog"), inspector = page.locator("#inspector");
  const card = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  const maximized = () => page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized"));
  const noteSaves = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "save-note").length);
  await card("alpha-auth").waitFor();
  await card("alpha-auth").locator(".node-box").click(); await includes(page, "inspector-title", "mod.rs");
  await page.locator('[data-inspector="analysis"]').click();
  await page.locator("#ai-question").fill("保留这条尚未发送的AI问题");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-title").fill("最大化详情中的笔记");
  await page.locator("#note-body").fill("移动阅读栏不能丢失原草稿。");
  await page.locator("#inspector-pin").click();
  const before = await page.evaluate(() => {
    window.__ATLAS_TEST__.inspectorElement = document.getElementById("inspector");
    return { pin: document.getElementById("inspector-pin").getAttribute("aria-pressed"),
      width: document.querySelector(".map-workspace").style.getPropertyValue("--inspector-width") };
  });
  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click();
  check(await maximized() && !await dialog.isVisible() && !await inspector.isVisible(),
    "进入画布最大化先保留画布，既有阅读栏不自动弹出");
  await card("alpha-auth").locator(".node-box").click();
  check(await card("alpha-auth").evaluate(node => node.classList.contains("selected")) && !await dialog.isVisible(),
    "最大化单击只选中节点与关联高亮，不打开详情");
  await card("alpha-auth").evaluate(node => node.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 })));
  check(!await dialog.isVisible(), "无指针click同样仅选中，不绕过双击开窗条件");
  await card("beta-auth").locator(".node-box").click();
  check(!await dialog.isVisible() && await card("beta-auth").evaluate(node => node.classList.contains("selected")),
    "最大化切换到另一个节点的首次单击不打开详情");
  await card("alpha-auth").locator(".node-box").click();
  check(!await dialog.isVisible(), "切回此前节点的单击仍不打开详情");
  await card("alpha-auth").locator(".node-box").dblclick(); await dialog.waitFor();
  check(await maximized() && await inspector.isVisible() &&
    await page.evaluate(() => document.getElementById("inspector") === window.__ATLAS_TEST__.inspectorElement &&
      document.getElementById("node-detail-host").contains(document.getElementById("inspector"))) &&
    await page.locator("#note-body").inputValue() === "移动阅读栏不能丢失原草稿。",
    "最大化双击节点以modal承载同一个阅读栏DOM，当前tab和笔记草稿保留");
  await page.locator('[data-inspector="source"]').click();
  check(await page.locator("#source-panel").isVisible() && (await page.locator("#source-code").textContent()).includes("合成测试源码"),
    "弹窗源码tab继续读取原有已绑定来源的预览");
  await page.screenshot({ path: screenshots + "/canvas-node-detail-source.png", fullPage: true });
  await page.locator('[data-inspector="analysis"]').click();
  check(await page.locator("#ai-question").inputValue() === "保留这条尚未发送的AI问题",
    "弹窗解读tab保留原AI问题输入而不自动发送");
  await page.locator("#ai-settings").click(); await page.locator("#settings-dialog").waitFor();
  const savesBeforeSettings = await noteSaves();
  await page.keyboard.press("ControlOrMeta+s");
  check(await noteSaves() === savesBeforeSettings && await dialog.evaluate(node => node.open),
    "嵌套设置弹窗顶层时快捷键不保存底层笔记");
  await page.keyboard.press("Escape");
  check(!await page.locator("#settings-dialog").isVisible() && await dialog.isVisible() && await maximized(),
    "Escape先关闭嵌套设置并返回节点详情，不退出最大化");
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-body").focus(); await page.keyboard.press("Meta+s");
  await page.waitForFunction(() => window.__ATLAS_TEST__.state.workspace.notes.length === 1);
  check(await noteSaves() === savesBeforeSettings + 1 && await dialog.isVisible(), "详情弹窗内Cmd+S保存原笔记修订");
  await page.locator("#note-body").fill("第二次修订仍绑定原文件。");
  await page.keyboard.press("Control+s");
  await page.waitForFunction(() => window.__ATLAS_TEST__.state.workspace.notes[0].revisions.length === 2);
  check(await noteSaves() === savesBeforeSettings + 2, "详情弹窗内Ctrl+S同样保存，不重复创建笔记");
  await page.locator("#save-note").focus(); await page.keyboard.press("Tab");
  check(await dialog.evaluate(node => node.contains(document.activeElement)), "Tab焦点保持在节点详情弹窗内");
  await page.locator("#note-body").fill("关闭弹窗后仍应保留的新草稿。");
  await page.locator("#close-node-detail").click();
  check(!await dialog.isVisible() && await maximized() &&
    await inspector.evaluate(node => node.parentElement.classList.contains("map-workspace")),
    "关闭详情保持最大化并同步归还原阅读栏");
  await card("alpha-auth").locator(".node-box").click();
  check(!await dialog.isVisible(), "关闭详情后的再次单击不复用旧双击记录");
  await card("alpha-auth").focus(); await page.keyboard.press("Enter"); await dialog.waitFor();
  check(await page.locator("#note-body").inputValue() === "关闭弹窗后仍应保留的新草稿。",
    "关闭后键盘重新选择同一节点可再次打开，未保存草稿仍在");
  await page.setViewportSize({ width: 540, height: 760 });
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const narrowLayout = await dialog.evaluate(node => {
    const box = node.getBoundingClientRect(), body = node.querySelector(".inspector-content");
    return { viewport: { width: innerWidth, height: innerHeight }, documentHeight: document.scrollingElement.scrollHeight,
      dialog: { box: box.toJSON(), clientHeight: node.clientHeight, scrollHeight: node.scrollHeight },
      content: { clientHeight: body.clientHeight, scrollHeight: body.scrollHeight, scrollTop: body.scrollTop,
        overflowY: getComputedStyle(body).overflowY } };
  });
  check(narrowLayout.dialog.box.left >= 0 && narrowLayout.dialog.box.right <= narrowLayout.viewport.width &&
    narrowLayout.dialog.box.top >= 0 && narrowLayout.dialog.box.bottom <= narrowLayout.viewport.height &&
    narrowLayout.documentHeight <= narrowLayout.viewport.height &&
    narrowLayout.dialog.scrollHeight === narrowLayout.dialog.clientHeight &&
    narrowLayout.content.clientHeight > 0 && narrowLayout.content.overflowY === "auto",
    "窄窗口详情保持视口内，页面与弹窗不产生额外竖向溢出");
  await page.screenshot({ path: screenshots + "/canvas-node-detail-notes-narrow.png", fullPage: false });
  await dialog.locator(".inspector-content").evaluate(node => { node.scrollTop = node.scrollHeight; });
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const narrowScrolled = await dialog.evaluate(node => {
    const body = node.querySelector(".inspector-content"), bounds = body.getBoundingClientRect();
    const save = node.querySelector("#save-note"), box = save.getBoundingClientRect();
    return { content: { scrollTop: body.scrollTop, clientHeight: body.clientHeight, scrollHeight: body.scrollHeight },
      save: { box: box.toJSON(), enabled: !save.disabled, visible: box.top >= bounds.top && box.bottom <= bounds.bottom },
      dialogScrollTop: node.scrollTop, documentScrollTop: document.scrollingElement.scrollTop };
  });
  check(narrowScrolled.content.scrollTop > 0 && narrowScrolled.save.visible && narrowScrolled.save.enabled &&
    !narrowScrolled.dialogScrollTop && !narrowScrolled.documentScrollTop,
    "窄窗口仅滚动阅读正文即可完整触达保存修订按钮，标题和tab保持原位");
  await writeFile(screenshots + "/canvas-node-detail-narrow-layout.json", JSON.stringify({ narrowLayout, narrowScrolled }, null, 2));
  await page.screenshot({ path: screenshots + "/canvas-node-detail-notes-narrow-save.png", fullPage: false });
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.keyboard.press("Escape");
  check(!await dialog.isVisible() && await maximized(), "第一次Escape只关闭节点详情");
  await page.keyboard.press("Escape");
  check(!await maximized() && await inspector.isVisible() &&
    await page.locator("#inspector-pin").getAttribute("aria-pressed") === before.pin &&
    await page.evaluate(() => document.querySelector(".map-workspace").style.getPropertyValue("--inspector-width")) === before.width,
    "第二次Escape退出最大化，原侧栏固定状态和宽度恢复");
  await page.locator("#inspector-pin").click();
  await page.locator("#graph-viewport").click({ position: { x: 6, y: 6 } });
  check(!await inspector.isVisible(), "普通模式取消固定后点击空白仍按原行为收起侧栏");
  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click();
  await card("beta-auth").locator(".node-box").dblclick(); await dialog.waitFor();
  await page.locator("#close-node-detail").click();
  await page.locator("#graph-viewport").click({ position: { x: 6, y: 6 } });
  check(await maximized() && !await dialog.isVisible(), "最大化点击空白不退出最大化或额外打开详情");
  await page.keyboard.press("Escape");
  check(!await maximized() && !await inspector.isVisible() &&
    await page.locator("#inspector-pin").getAttribute("aria-pressed") === "false",
    "最大化内选节点不会改变进入前未固定且已收起的侧栏状态");
  await page.locator("#maximize-map").click(); await page.locator("#zoom-fit").click();
  await card("alpha-auth").focus(); await page.keyboard.press("Enter"); await dialog.waitFor();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, state = memory.state;
    state.projectId = "detail-other-project"; state.projectRoot = "/test/detail-other";
    state.workspace.config.projectId = state.projectId; state.graph.project.id = state.projectId; state.graph.project.root = state.projectRoot;
    state.workspace.view.selectedNode = null; state.workspace.view.pinned = [];
    state.workspace.notes = []; state.workspace.requests = []; state.workspace.analyses = [];
    for (const node of state.graph.nodes) if (node.source) node.source.projectId = state.projectId;
    memory.pushState();
  });
  check(!await dialog.isVisible() && !await maximized() &&
    await inspector.evaluate(node => node.parentElement.classList.contains("map-workspace")),
    "异步切换项目同步关闭详情并归位DOM，不把旧弹窗留在新项目");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.every(message => !["open-source", "ai-request"].includes(message.type))),
    "打开详情、切tab和关闭全程不自动跳转宿主Source或发送AI请求");
}

async function nodeMenu(page, surface, id) {
  const selector = surface === "graph" ? '.graph-node[data-node-id="' + id + '"]' :
    '.node-item[data-node-id="' + id + '"] .node-select';
  await page.locator(selector).focus();
  await page.keyboard.press("Shift+F10");
  await page.locator("#node-context-menu").waitFor({ state: "visible" });
  return page.locator("#node-context-source");
}

/** Source 导航的延迟回执由内存宿主控制；不会打开本机编辑器或自动扫描项目。 */
async function verifySourceNavigation(page) {
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const messages = type => page.evaluate(type => window.__ATLAS_TEST__.messages.filter(message => message.type === type), type);
  const counts = () => page.evaluate(() => {
    const messages = window.__ATLAS_TEST__.messages;
    return Object.fromEntries(["ready", "refresh", "analyze-project", "analyze-scope", "analyze-current", "open-source", "save-note", "save-reading", "ai-request"]
      .map(type => [type, messages.filter(message => message.type === type).length]));
  });
  const row = id => page.locator('.node-item[data-node-id="' + id + '"] .node-select');
  const respond = (request, error = null) => page.evaluate(({ request, error }) => window.__ATLAS_TEST__.emit({
    requestId: request.requestId, type: request.type, ok: !error,
    data: error ? null : { opened: true, projectId: request.payload.projectId }, error
  }), { request, error });
  const stale = (request, reason) => respond(request, { code: "STALE_SOURCE", message: reason });
  const open = async id => {
    const before = (await messages("open-source")).length;
    await (await nodeMenu(page, "navigation", id)).click();
    await page.waitForFunction(before => window.__ATLAS_TEST__.messages.filter(message => message.type === "open-source").length > before, before);
    const requests = await messages("open-source");
    check(requests.length === before + 1, "明确 Source 操作只发送一次导航");
    return requests.at(-1);
  };
  const advanceGraph = (snapshotId, push = true, changed = false) => page.evaluate(({ snapshotId, push, changed }) => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph = structuredClone(memory.state.graph);
    memory.state.graph.snapshotId = snapshotId;
    for (const node of memory.state.graph.nodes) if (node.source) {
      node.source.snapshotId = snapshotId;
      if (changed && node.source.path === "src/center.rs") {
        node.source.contentHash = "source-navigation-current-file-hash";
        node.source.excerpt = "// 当前文件已重新读取\npub fn center_current() {}\n";
      }
    }
    memory.state.workspace.revision++;
    if (push) memory.pushState();
  }, { snapshotId, push, changed });

  await row("center").click(); await includes(page, "inspector-title", "center.rs"); await settle();
  const displayed = await page.evaluate(() => ({ projectId: window.__ATLAS_TEST__.state.workspace.config.projectId,
    projectRoot: window.__ATLAS_TEST__.state.projectRoot, snapshotId: window.__ATLAS_TEST__.state.graph.snapshotId,
    source: structuredClone(window.__ATLAS_TEST__.state.graph.nodes.find(node => node.id === "center").source) }));
  await page.evaluate(() => {
    const original = window.openidea.postMessage;
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw);
      if (["open-source", "analyze-current"].includes(message.type)) {
        window.__ATLAS_TEST__.messages.push(message); return;
      }
      original(raw);
    };
  });
  const baseline = await counts();
  await advanceGraph("source-navigation-background-batch", false);
  const originalIntent = await open("center");
  assert.deepEqual(originalIntent.payload.expectedSource, displayed.source);
  check(originalIntent.payload.projectId === displayed.projectId && originalIntent.payload.projectRoot === displayed.projectRoot &&
    originalIntent.payload.expectedSnapshotId === displayed.snapshotId &&
    originalIntent.payload.expectedSource.snapshotId === displayed.snapshotId,
    "后台图先更新时，Source 仍携带用户所见完整源码锚点及原点击快照，不改写原意图");
  await respond(originalIntent); await includes(page, "toast-region", "已请求在宿主编辑器中打开源码");
  check((await counts())["open-source"] === baseline["open-source"] + 1 &&
    (await counts())["ready"] === baseline.ready && (await counts())["analyze-project"] === baseline["analyze-project"],
    "后台仅推进地图时导航成功回执不重发 Source、不刷新目录、不启动全项目分析");
  await page.evaluate(() => window.__ATLAS_TEST__.pushState()); await settle();

  const failed = await open("center"), beforeFailure = await counts();
  const reason = "src/center.rs 的内容指纹已变化，原声明位置不可使用。";
  await stale(failed, reason); await includes(page, "banner-text", reason);
  check((await page.locator("#banner-text").textContent()).includes("再次选择") &&
    (await page.locator("#banner-text").textContent()).includes("解析当前"),
    "真正过期保留后端具体原因，并提供重新读取当前文件的可执行指引");
  assert.deepEqual(await counts(), beforeFailure);
  check(true, "Source 失败反馈本身不读取、分析、保存、调用 AI 或重放导航");
  await page.screenshot({ path: screenshots + "/source-navigation-stale.png", fullPage: true });
  await stale(failed, "重复过期回执不得触发恢复"); await settle();
  assert.deepEqual(await counts(), beforeFailure);
  check((await page.locator("#banner-text").textContent()).includes(reason),
    "重复的已完成 Source 回执不覆盖原因，也不落入通用自动恢复");

  await row("center").press("Enter");
  let current = (await messages("analyze-current")).at(-1);
  check((await messages("analyze-current")).length === beforeFailure["analyze-current"] + 1 && current.payload.nodeId === "center" &&
    current.payload.expectedSnapshotId === "source-navigation-background-batch",
    "已有预览时再次明确选择同一节点也会重读当前文件，不再陷入无请求的重试循环");
  await respond(current, { code: "FILE_READ_FAILED", message: "当前文件暂时不可读取，稍后可再次选择。" });
  await includes(page, "banner-text", "当前文件暂时不可读取");
  const afterReadFailure = await counts(); await settle();
  assert.deepEqual(await counts(), afterReadFailure);
  await row("center").press("Enter");
  current = (await messages("analyze-current")).at(-1);
  check((await messages("analyze-current")).length === beforeFailure["analyze-current"] + 2,
    "当前文件重读失败保持可重试，只有下一次用户选择才重新发送");
  const sameSnapshotSelects = (await messages("select-node")).length;
  await page.evaluate(request => {
    const memory = window.__ATLAS_TEST__;
    memory.emit({ requestId: request.requestId, type: request.type, ok: true, data: structuredClone(memory.state) });
  }, current);
  await page.waitForFunction(before => window.__ATLAS_TEST__.messages.filter(message => message.type === "select-node").length > before, sameSnapshotSelects);
  await includes(page, "source-code", "合成文件关系夹具");
  check((await messages("select-node")).at(-1).payload.expectedSnapshotId === "source-navigation-background-batch" &&
    (await counts())["open-source"] === beforeFailure["open-source"],
    "当前文件重读返回相同快照也会重新取得预览，不残留读取状态或自动导航");
  const changedTarget = await open("center");
  await stale(changedTarget, reason); await includes(page, "banner-text", reason);
  await row("center").press("Enter");
  current = (await messages("analyze-current")).at(-1);
  await advanceGraph("source-navigation-file-reread", false, true);
  await page.evaluate(request => {
    const memory = window.__ATLAS_TEST__;
    memory.emit({ requestId: request.requestId, type: request.type, ok: true, data: structuredClone(memory.state) });
  }, current);
  await includes(page, "source-code", "当前文件已重新读取");
  const afterRead = await counts();
  check(afterRead["open-source"] === beforeFailure["open-source"] + 1 && afterRead.ready === baseline.ready &&
    afterRead["analyze-project"] === baseline["analyze-project"] && afterRead["analyze-scope"] === baseline["analyze-scope"] &&
    afterRead["save-note"] === baseline["save-note"] && afterRead["save-reading"] === baseline["save-reading"] && afterRead["ai-request"] === baseline["ai-request"],
    "恢复仅重读用户选择的当前文件，完成后不自动跳转或执行其它写入与分析");
  const retried = await open("center");
  const refreshedSource = await page.evaluate(() => window.__ATLAS_TEST__.state.graph.nodes.find(node => node.id === "center").source);
  assert.deepEqual(retried.payload.expectedSource, refreshedSource);
  check(retried.payload.expectedSnapshotId === "source-navigation-file-reread" &&
    retried.payload.expectedSource.contentHash === "source-navigation-current-file-hash",
    "再次明确跳转使用重新读取后的完整锚点和快照");
  await respond(retried); await settle();
  check(await page.locator("#banner").isHidden(), "当前跳转成功清除本次过期提示");

  const recoveryIntent = await open("callee");
  await stale(recoveryIntent, "callee.rs 需要重新读取。"); await includes(page, "banner-text", "callee.rs 需要重新读取");
  await row("callee").press("Enter");
  const oldRecovery = (await messages("analyze-current")).at(-1);
  await row("center").press("Enter"); await includes(page, "inspector-title", "center.rs");
  const recoveryCounts = await counts(), recoveryBanner = await page.locator("#banner-text").textContent();
  await respond(oldRecovery, { code: "STALE_SOURCE", message: "旧文件恢复的迟到失败" }); await settle();
  check(await page.locator("#banner-text").textContent() === recoveryBanner,
    "用户改读其它节点后，Source 恢复子请求的迟到失败也不污染新上下文");
  assert.deepEqual(await counts(), recoveryCounts);

  const olderIntent = await open("center"), newerIntent = await open("caller");
  await stale(newerIntent, "caller.rs 是最新选择，当前文件需要重新读取。");
  await includes(page, "banner-text", "caller.rs 是最新选择");
  const newestBanner = await page.locator("#banner-text").textContent(), beforeLate = await counts();
  await stale(olderIntent, "旧 center 跳转的迟到失败"); await settle();
  check(await page.locator("#banner-text").textContent() === newestBanner,
    "同一快照里较早 Source 失败不能覆盖后一次 Source 的有效失败反馈");
  assert.deepEqual(await counts(), beforeLate);
  await page.locator("#banner-dismiss").click();

  const beforeSelection = await open("center");
  await row("callee").press("Enter"); await includes(page, "inspector-title", "callee.rs");
  const selectionCounts = await counts();
  await stale(beforeSelection, "切换阅读节点后的旧 Source 失败"); await settle();
  check(await page.locator("#banner").isHidden(), "用户已选择其它阅读节点时，不再展示旧 Source 的失败");
  assert.deepEqual(await counts(), selectionCounts);

  const missingOldTarget = await open("center");
  await row("center").press("Enter"); await includes(page, "inspector-title", "center.rs");
  const missingCounts = await counts();
  await respond(missingOldTarget, { code: "NODE_NOT_FOUND", message: "上一窗口的旧节点已被归档" }); await settle();
  check(await page.locator("#banner").isHidden(), "迟到的非STALE导航错误也不能污染新的阅读选择");
  assert.deepEqual(await counts(), missingCounts);

  const beforeSnapshot = await open("callee");
  await advanceGraph("source-navigation-new-visible-map"); await settle();
  const newMapBanner = await page.locator("#banner-text").textContent(), snapshotCounts = await counts();
  await stale(beforeSnapshot, "已经显示新地图之后的旧 Source 失败"); await settle();
  check(await page.locator("#banner-text").textContent() === newMapBanner,
    "新地图到达后，旧快照 Source 失败不污染当前地图或启动恢复");
  assert.deepEqual(await counts(), snapshotCounts);

  const beforeProject = await open("callee");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, projectId = "source-navigation-other-project";
    memory.state.projectId = projectId; memory.state.projectRoot = "/fixture/source-navigation-other";
    Object.assign(memory.state.graph.project, { id: projectId, name: "source-nav-other", root: memory.state.projectRoot });
    memory.state.workspace.config.projectId = projectId; memory.state.workspace.revision++;
    memory.state.graph.snapshotId = "source-navigation-other-snapshot";
    for (const node of memory.state.graph.nodes) if (node.source) {
      node.source.projectId = projectId; node.source.snapshotId = memory.state.graph.snapshotId;
    }
    memory.state.workspace.view = { ...memory.state.workspace.view, tab: "map", selectedNode: "center-entry",
      focusedNode: null, expanded: ["root", "pkg", "lib", "center"], path: ["center-entry", "center-work"] };
    memory.pushState();
  });
  await includes(page, "project-name", "source-nav-other"); await settle();
  const newProjectBanner = await page.locator("#banner-text").textContent(), projectCounts = await counts();
  await stale(beforeProject, "上一项目的迟到 Source 失败"); await settle();
  check(await page.locator("#banner-text").textContent() === newProjectBanner,
    "切换项目后旧 Source 回执不覆盖新项目提示、不启动任何旧项目恢复");
  assert.deepEqual(await counts(), projectCounts);
  await page.locator("#flow-open-source").click();
  const guide = (await messages("open-source")).at(-1);
  const guideSource = await page.evaluate(() => window.__ATLAS_TEST__.state.graph.nodes.find(node => node.id === "center-entry").source);
  assert.deepEqual(guide.payload.expectedSource, guideSource);
  check(guide.payload.nodeId === "center-entry" && guide.payload.projectId === "source-navigation-other-project" &&
    guide.payload.expectedSnapshotId === "source-navigation-other-snapshot",
    "阅读向导使用同一完整锚点协议，来源保持当前项目与当前步骤");
  await respond(guide); await settle();
  await page.screenshot({ path: screenshots + "/source-navigation-current.png", fullPage: true });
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
  check((await page.locator("#breadcrumbs").textContent()).includes("center_entry"), "普通图节点双击进入聚焦范围");
  await page.locator("#focus-back").click(); await settle();
  await page.locator('.graph-node[data-node-id="center-work"]').focus(); await page.keyboard.press("Enter");
  await page.locator('.graph-node[data-node-id="center-entry"]').dispatchEvent("click", { detail: 0, bubbles: true });
  check((await selected()) === "center-entry" && (await opens()).length === 0,
    "图节点单击、双击聚焦、Enter 和辅助技术 click 都不发送源码跳转");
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
  check(await page.locator("#node-context-source").isDisabled() &&
    await page.locator("#node-context-analyze").isEnabled(),
    "没有源码锚点的项目不能跳转，但可以按层解析当前目录");
  await page.keyboard.press("Escape");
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
  await nodeMenu(page, "navigation", "center-work");
  check(await page.locator("#node-context-analyze").isEnabled(),
    "源码节点可用右键「解析当前」，不要求先分析全项目");
  const beforeCurrent = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.locator("#node-context-analyze").click();
  check(await page.evaluate(before => {
    const messages = window.__ATLAS_TEST__.messages.slice(before);
    return messages.filter(m => m.type === "analyze-current").length === 1 &&
      messages.find(m => m.type === "analyze-current")?.payload.nodeId === "center-work" &&
      !messages.some(m => m.type === "analyze-project");
  }, beforeCurrent), "解析当前仅发送绑定 nodeId 的明确请求，不启动隐式全项目分析");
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

/** 验证真正绘制的线端、marker 载体及全路线转弯，避免只看末端直线掩盖尖端露线。 */
async function verifyEdgeAlignment(page) {
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const measure = () => page.evaluate(() => {
    const graph = window.__ATLAS_TEST__.state.graph;
    return [...document.querySelectorAll(".graph-edge")].map(line => {
      const edge = graph.edges.find(edge => edge.id === line.dataset.edgeId);
      const arrow = document.querySelector('[data-edge-arrow="' + edge.id + '"]'), hit = document.querySelector('[data-edge-hit="' + edge.id + '"]');
      const length = arrow.getTotalLength(), end = arrow.getPointAtLength(length), p16 = arrow.getPointAtLength(length - 16),
        p31 = arrow.getPointAtLength(length - 31), strokeEnd = line.getPointAtLength(line.getTotalLength());
      const node = document.querySelector('.graph-node[data-node-id="' + edge.to + '"]'), m = node.transform.baseVal.consolidate().matrix;
      const box = node.querySelector(".node-box"), width = +box.getAttribute("width"), height = +box.getAttribute("height");
      const gap = Math.min(Math.abs(end.x - m.e), Math.abs(end.x - m.e - width), Math.abs(end.y - m.f), Math.abs(end.y - m.f - height));
      const marker = document.querySelector(arrow.getAttribute("marker-end").slice(4, -1));
      const style = getComputedStyle(line), arrowStyle = getComputedStyle(arrow);
      const ux = (end.x - p16.x) / 16, uy = (end.y - p16.y) / 16;
      const retreat = (end.x - strokeEnd.x) * ux + (end.y - strokeEnd.y) * uy;
      const side = Math.abs((end.x - strokeEnd.x) * uy - (end.y - strokeEnd.y) * ux);
      let maxTurn = 0, previous = null;
      for (let distance = 2; distance < length; distance += 2) {
        const p = arrow.getPointAtLength(distance - 2), q = arrow.getPointAtLength(distance);
        const vx = q.x - p.x, vy = q.y - p.y, norm = Math.hypot(vx, vy);
        if (norm < .1) continue;
        if (previous) maxTurn = Math.max(maxTurn, Math.acos(Math.max(-1, Math.min(1, (vx * previous.x + vy * previous.y) / norm))) * 180 / Math.PI);
        previous = { x: vx / norm, y: vy / norm };
      }
      return { id: edge.id, gap, retreat, side, maxTurn, ux, uy,
        straight: (Math.abs(end.x - p31.x) < .03 || Math.abs(end.y - p31.y) < .03),
        fullHit: hit.getAttribute("d") === arrow.getAttribute("d"),
        markerWidth: +marker.getAttribute("markerWidth"), markerHeight: +marker.getAttribute("markerHeight"),
        units: marker.getAttribute("markerUnits") || "strokeWidth", refX: +marker.getAttribute("refX"), refY: +marker.getAttribute("refY"),
        markerFill: getComputedStyle(marker.querySelector("path")).fill, arrowStroke: arrowStyle.stroke,
        stroke: parseFloat(style.strokeWidth), arrowWidth: parseFloat(arrowStyle.strokeWidth), dash: style.strokeDasharray,
        lineOpacity: +style.opacity, arrowOpacity: +arrowStyle.opacity, groupOpacity: +getComputedStyle(line.parentElement).opacity,
        noOutline: getComputedStyle(hit).outlineStyle === "none" };
    });
  });
  const validTip = row => row.straight && Math.abs(row.gap - 3) < .08 && Math.abs(row.retreat - 6) < .08 && row.side < .05 &&
    row.retreat > row.stroke * 1.5 && row.arrowStroke === "none" && row.arrowWidth === row.stroke &&
    row.markerWidth === 7 && row.markerHeight === 7 && row.units === "strokeWidth" && row.refX === 7 && row.refY === 3.5 &&
    row.markerFill !== "none" && row.markerFill !== "rgba(0, 0, 0, 0)" && row.fullHit && row.lineOpacity === 1 && row.arrowOpacity === 1;
  const focusEdge = async id => { await page.locator('[data-edge-hit="' + id + '"]').focus(); await page.keyboard.press("Enter"); };
  const tipShot = async (id, name) => {
    // 放大锚点保持在同一屏幕位置，再拍真实 SVG，不靠小缩放把露线藏掉。
    for (let i = 0; i < 8; i++) {
      const data = await page.locator('[data-edge-arrow="' + id + '"]').evaluate(path => {
        const point = path.getPointAtLength(path.getTotalLength()), matrix = path.getScreenCTM();
        const tip = new DOMPoint(point.x, point.y).matrixTransform(matrix);
        return { x: tip.x, y: tip.y, zoom: Math.hypot(matrix.a, matrix.b) };
      });
      if (data.zoom >= 1.5) break;
      await page.locator("#graph-viewport").evaluate((node, point) => node.dispatchEvent(new WheelEvent("wheel", {
        deltaY: -120, ctrlKey: true, clientX: point.x, clientY: point.y, bubbles: true, cancelable: true
      })), data);
    }
    const tip = await page.locator('[data-edge-arrow="' + id + '"]').evaluate(path => {
      const p = path.getPointAtLength(path.getTotalLength()), q = new DOMPoint(p.x, p.y).matrixTransform(path.getScreenCTM());
      return { x: q.x, y: q.y };
    });
    await page.screenshot({ path: screenshots + "/" + name + ".png",
      clip: { x: Math.max(0, Math.min(1120, tip.x - 120)), y: Math.max(0, Math.min(660, tip.y - 120)), width: 240, height: 240 } });
    await page.locator("#zoom-fit").click(); await settle();
  };
  const results = [];
  await page.locator("#zoom-fit").click(); await settle();
  for (const dark of [false, true]) {
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    if (await page.locator("#clear-edge-selection").isVisible()) await page.locator("#clear-edge-selection").click();
    const plain = await measure();
    check(plain.length === 4 && plain.every(row => validTip(row) && row.groupOpacity === .65),
      (dark ? "深色" : "浅色") + "可见线在箭身内结束，载体仅绘marker，原尺寸/线宽/组透明度保留");
    await focusEdge("axis-long");
    const focused = await measure(), arrow = focused.find(row => row.id === "axis-long");
    check(validTip(arrow) && arrow.stroke === 3.5 && arrow.groupOpacity === 1 && arrow.dash !== "none" &&
      arrow.noOutline && await page.locator(".graph-node.edge-endpoint").count() === 2,
      (dark ? "深色" : "浅色") + "焦点候选线不露尖、不过度叠色，完整点击带和端点高亮保持");
    await page.screenshot({ path: screenshots + "/edge-tip-" + (dark ? "dark" : "light") + "-scene.png", fullPage: true });
    await tipShot("axis-long", "edge-tip-" + (dark ? "dark" : "light") + "-focused");
    results.push({ name: dark ? "dark-overview" : "light-overview", plain, focused });
  }

  const cases = [
    { name: "up", from: { x: 70, y: 250 }, to: { x: 1470, y: 124 }, ux: 0, uy: -1, dark: false },
    { name: "down", from: { x: 1470, y: 124 }, to: { x: 70, y: 250 }, ux: 0, uy: 1, dark: true },
    { name: "right", from: { x: 70, y: 124 }, to: { x: 650, y: 124 }, ux: 1, uy: 0, dark: false },
    { name: "left", from: { x: 650, y: 124 }, to: { x: 70, y: 124 }, ux: -1, uy: 0, dark: true }
  ];
  for (const scenario of cases) {
    await page.evaluate(scenario => {
      const memory = window.__ATLAS_TEST__, source = memory.state.graph.nodes.find(node => node.id === "caller-entry"),
        target = memory.state.graph.nodes.find(node => node.id === "center-work");
      memory.state.graph.nodes = [source, target];
      memory.state.graph.edges = [{ id: "axis-user", from: source.id, to: target.id, kind: "calls",
        confidence: "confirmed", evidence: "长横跨度、短竖向过渡的真实用户形状合成复现", conditions: [] }];
      memory.state.workspace.view = { ...memory.state.workspace.view, selectedNode: null, focusedNode: null, path: [],
        nodePositions: { [source.id]: scenario.from, [target.id]: scenario.to } };
      memory.applyTheme({ dark: scenario.dark, vars: {} }); memory.pushState();
    }, scenario);
    await page.locator("#restore-view").click(); await page.locator("#zoom-fit").click(); await settle();
    if (await page.locator("#clear-edge-selection").isVisible()) await page.locator("#clear-edge-selection").click();
    const plain = (await measure())[0];
    check(validTip(plain) && Math.abs(plain.ux - scenario.ux) < .02 && Math.abs(plain.uy - scenario.uy) < .02 &&
      plain.maxTurn < 25 && plain.dash === "none",
      scenario.name + " 方向实线原箭尖不动、线端收进箭身；全路线每2单位转角<25°，无集中尖折");
    await page.screenshot({ path: screenshots + "/edge-user-" + scenario.name + "-curve.png", fullPage: true });
    const point = await page.locator('[data-edge-hit="axis-user"]').evaluate(path => {
      const p = path.getPointAtLength(path.getTotalLength() / 2), q = new DOMPoint(p.x, p.y).matrixTransform(path.getScreenCTM());
      return { x: q.x, y: q.y };
    });
    await page.mouse.click(point.x, point.y);
    const selected = (await measure())[0];
    check(validTip(selected) && selected.stroke === 3.3 && await page.locator(".graph-node.edge-endpoint").count() === 2,
      scenario.name + " 方向真实鼠标选边保持3.3线宽和两端高亮，箭尖没有伸出描边");
    await focusEdge("axis-user");
    await tipShot("axis-user", "edge-user-" + scenario.name + "-solid-tip");
    await page.evaluate(() => { window.__ATLAS_TEST__.state.graph.edges[0].confidence = "candidate"; window.__ATLAS_TEST__.pushState(); });
    await focusEdge("axis-user");
    const candidate = (await measure())[0];
    check(validTip(candidate) && candidate.stroke === 3.5 && candidate.dash !== "none" && candidate.maxTurn < 25,
      scenario.name + " 方向键盘焦点虚线保持原3.5粗细，尖端/完整转弯均通过");
    await tipShot("axis-user", "edge-user-" + scenario.name + "-candidate-tip");
    results.push({ name: scenario.name, plain, selected, candidate });
  }
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message => message.type === "open-source")),
    "箭头检查与选边从未打开编辑器");
  await writeFile(screenshots + "/edge-tip-measurements.json", JSON.stringify(results, null, 2));
}

/** 本轮仅验证 Agent 交接接收、错误保留与地址配置；可用同一夹具单独运行。 */
function makeAgentResultFixture() {
  const fixture = makeSettingsSaveFixture();
  fixture.workspace.config.ai.providerId = "fixture-agent";
  return fixture;
}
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
  check(await card(first.id).isHidden() && await card(second.id).isVisible(), "只展示最新请求，较早的待接收任务默认折叠");
  await page.locator("#ai-request-list details summary").click();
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
  check(await card(first.id).count() === 0 && await card(second.id).isVisible(),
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
  check(await page.locator("#ai-request-list .request-card").count() === 1 &&
    (await card(second.id).textContent()).includes("已回写") &&
    await page.evaluate(id => window.__ATLAS_TEST__.messages.some(item => item.type === "ai-check-result" &&
      item.payload.requestId === id && !Object.hasOwn(item.payload, "expectedSnapshotId")), second.id),
    "检查结果使用正式项目绑定命令，成功state更新任务和解读列表");
  await page.screenshot({ path: screenshots + "/agent-results-accepted.png", fullPage: true });
  await page.locator("#settings-open").click();
  await page.locator("#config-mode").selectOption("compatible-api");
  await page.locator("#config-endpoint").fill("https://example.invalid/v1/responses");
  await page.locator("#config-model").fill("fixture-responses-model");
  check(await page.locator("#api-config").isVisible() && await page.locator("#host-config").isHidden() &&
    (await page.locator("#api-config").textContent()).includes("API 地址（基础地址或完整端点）") &&
    await page.locator("#config-endpoint").inputValue() === "https://example.invalid/v1/responses",
    "独立 API 模式可编辑完整 Responses 端点");
  await page.screenshot({ path: screenshots + "/responses-api-settings.png", fullPage: true });
  await page.locator("#save-config").click();
  await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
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
  fixture.capabilities = { ...fixture.capabilities, apiSecretSet: true };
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






/** 总览走与真实UI相同的桥接入口；响应均为合成结构，禁止真实模型和密钥。 */
async function verifyProjectOverview(page, cachedOnly = false, configOnly = false) {
  const root = page.locator("#architecture-overview");
  const action = name => root.locator('[data-overview-action="' + name + '"]');
  const countRequests = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "overview-request").length);
  await action("generate").waitFor();
  if (!cachedOnly) {
    check(await action("generate").isDisabled() && await root.locator("[data-overview-configuration]").isVisible() &&
      (await root.textContent()).includes("Atlas") && await action("configure").textContent() === "配置模型" &&
      await action("configure-empty").textContent() === "配置模型" && await countRequests() === 0,
      "缺独立API时总览显示配置模型，不调用IDE Agent或自动生成");
    await action("configure").click();
    check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden() &&
      await page.locator("#config-mode").inputValue() === "host-agent" &&
      await page.locator("#config-provider").inputValue() === "fixture-agent" &&
      await page.locator("#config-secret-name").count() === 0,
      "总览打开设置时遵循当前模式，仅显示宿主 Agent，保留原提供方");
    await page.locator("#config-mode").selectOption("compatible-api");
    check(await page.locator("#set-secret").count() === 0 && await page.locator("#api-endpoint-help").count() === 0 &&
      await page.locator("#api-config").isVisible() && await page.locator("#host-config").isHidden(),
      "独立 API 模式显示对应字段，已移除长说明和额外密钥保存按钮");
    await page.locator("#config-endpoint").fill("ftp://fixture.invalid");
    await page.locator("#config-model").fill("fixture-overview-model");
    await page.locator("#save-config").click();
    check((await page.locator("#settings-status").textContent()).includes("HTTPS") &&
      await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message => ["save-config", "save-ai-config"].includes(message.type))),
      "总览设置切到独立 API 后严格校验地址");
    await page.locator("#config-endpoint").fill("https://fixture.invalid/v1/responses");
    await page.locator("#config-mode").selectOption("host-agent");
    await page.locator("#save-config").click(); await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
    check(await action("generate").isDisabled() && await action("generate").textContent() === "生成架构图" &&
      await root.locator("[data-overview-configuration]").isVisible() &&
      await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.mode === "host-agent") &&
      await countRequests() === 0 && await page.evaluate(() => window.__ATLAS_TEST__.messages
        .filter(message => message.type === "save-config").at(-1).payload.config.ai.secretName === "atlas-model-key"),
      "保存独立API自动使用默认密钥名，节点模式不变且保存不启动模型");
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__;
      memory.state.workspace.config.ai.secretName = ""; memory.pushState();
    });
    await action("configure").click();
    await page.locator("#config-mode").selectOption("compatible-api");
    await page.locator("#config-secret-value").fill("fixture-not-a-real-secret");
    await page.locator("#config-mode").selectOption("host-agent");
    await page.locator("#save-config").click(); await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
    check(await page.evaluate(() => window.__ATLAS_TEST__.secretSet &&
      window.__ATLAS_TEST__.state.workspace.config.ai.mode === "host-agent") &&
      await page.locator("#config-secret-value").inputValue() === "" && await action("generate").isEnabled() &&
      await root.locator("[data-overview-configuration]").count() === 0 &&
      await action("configure").count() === 0 && await action("configure-empty").count() === 0,
      "旧空密钥名可直接保存密钥，配置就绪后隐藏配置入口，host-agent保持不变");
    await page.screenshot({ path: screenshots + "/overview-configured-empty-light.png", fullPage: true });
    if (configOnly) {
      await page.locator("#settings-open").click();
      check(await page.locator("#host-config").isVisible() && await page.locator("#api-config").isHidden() &&
        await page.locator("#config-mode").inputValue() === "host-agent" &&
        await page.locator("#config-mode").evaluate(node => node.closest("label").querySelector("span").textContent) === "模型后端",
        "配置入口隐藏后，普通设置按模式显示字段，API 已保存值仍保留");
      await page.screenshot({ path: screenshots + "/overview-model-settings.png", fullPage: true });
      await page.locator("#config-mode").selectOption("compatible-api");
      await page.locator("#config-model").fill("fixture-overview-updated");
      await page.locator("#config-mode").selectOption("host-agent");
      await page.locator("#save-config").click(); await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
      check(await page.evaluate(() => {
        const ai = window.__ATLAS_TEST__.state.workspace.config.ai;
        return ai.mode === "host-agent" && ai.providerId === "fixture-agent" &&
          ai.model === "fixture-overview-updated" && ai.secretName === "atlas-model-key";
      }) && await action("configure").count() === 0 && await countRequests() === 0,
      "普通设置可修改总览模型且不切换IDE Agent或自动调用模型");
      check(await root.locator(".architecture-empty p").evaluate(node => {
        const range = document.createRange(); range.selectNodeContents(node);
        return range.getClientRects().length === 1 && getComputedStyle(node).whiteSpace === "nowrap" &&
          document.documentElement.scrollWidth <= innerWidth + 1;
      }), "总览空态说明保持单行，页面不横向溢出");
      await page.setViewportSize({ width: 540, height: 820 });
      check(await root.locator(".architecture-empty p").evaluate(node => {
        const range = document.createRange(); range.selectNodeContents(node);
        return range.getClientRects().length === 1 && getComputedStyle(node).overflowX === "auto" &&
          node.clientWidth <= innerWidth && document.documentElement.scrollWidth <= innerWidth + 1;
      }), "窄窗口说明仍为单行，仅正文自身可以横滚");
      await page.screenshot({ path: screenshots + "/overview-configured-empty-narrow.png", fullPage: true });
      await page.setViewportSize({ width: 1440, height: 1000 });
      await page.locator("#settings-open").click();
      await page.locator("#config-mode").selectOption("compatible-api");
      await page.locator("#config-endpoint").fill(""); await page.locator("#config-model").fill("");
      await page.locator("#config-mode").selectOption("host-agent");
      await page.locator("#save-config").click(); await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
      check(await action("configure").textContent() === "配置模型" && await action("generate").isDisabled() &&
        await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.mode === "host-agent"),
        "host-agent可清空可选总览API，配置入口随状态恢复");
      await action("configure").click();
      await page.locator("#config-mode").selectOption("compatible-api");
      await page.locator("#config-endpoint").fill("ftp://fixture.invalid");
      await page.locator("#config-model").fill("fixture-draft-model");
      await page.locator("#settings-dialog [data-close-dialog]").click();
      await page.locator("#settings-open").click();
      check(await page.locator("#api-config").isVisible() &&
        await page.locator("#config-model").inputValue() === "fixture-draft-model",
        "未保存的总览模型草稿重新进入普通设置仍可见");
      await page.locator("#save-config").click();
      check((await page.locator("#settings-status").textContent()).includes("HTTPS") &&
        await page.locator("#settings-dialog").isVisible(),
        "普通设置重新打开后仍严格校验独立 API 草稿");
      await page.locator("#config-endpoint").fill("invalid url");
      await page.locator("#config-mode").selectOption("disabled");
      await page.locator("#save-config").click(); await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
      check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.mode === "disabled"),
        "关闭模型后端时隐藏的URL字段不阻碍保存");
      return;
    }
    await page.evaluate(() => { window.__ATLAS_TEST__.requireApiAuthorization = true; });
    await action("generate").click();
    check(await root.locator("[data-overview-request]").isVisible() && (await root.textContent()).includes("等待网络授权") &&
      await countRequests() === 1 &&
      await page.evaluate(() => {
        const m = window.__ATLAS_TEST__.messages.find(message => message.type === "overview-request");
        return m.payload.projectId === window.__ATLAS_TEST__.state.projectId &&
          m.payload.expectedSnapshotId === window.__ATLAS_TEST__.state.graph.snapshotId &&
          !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request");
      }), "明确点击才创建总览任务，项目/快照随请求绑定，等待授权不转给IDE Agent");
    await action("authorize").click();
    await action("resend-authorization").click();
    check(await page.evaluate(() => window.__ATLAS_TEST__.notificationCenterRequests === 1 &&
      window.__ATLAS_TEST__.permissionNotices === 1 && window.__ATLAS_TEST__.authorizationActionRequests === 0),
      "总览等待授权沿用通知中心与重发通知，不打开空Actions或伪装原生继续命令");
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
      request.status = "streaming"; request.apiAuthorization = null; request.error = null;
      memory.emit({ type: "progress", data: { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
        request: structuredClone(request), delta: '{"title":"总览生成","modules":[' } });
    });
    check((await root.textContent()).includes("已流式接收") &&
      (await root.locator("[data-overview-stream-text]").textContent()).includes('{"title"') &&
      await root.locator("[data-overview-diagram]").count() === 0,
      "结构未完成时实时显示增量文本，但不执行或提前绘制模型JSON");
    const cached = makeOverviewFixture(true).workspace.analyses[0];
    await page.evaluate(template => {
      const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
      const analysis = { ...template, id: "overview-generated", requestId: request.id };
      request.status = "completed"; request.resultId = analysis.id;
      memory.state.workspace.analyses.push(analysis); memory.state.overview.analysisId = analysis.id;
      memory.emit({ type: "progress", data: { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
        request: structuredClone(request), analysis, overview: structuredClone(memory.state.overview) } });
    }, cached);
    check(await root.locator("[data-architecture-module]").count() === 3 &&
      await root.locator(".architecture-connection").count() === 2 &&
      (await root.locator("[data-overview-cache]").textContent()).includes("合成项目架构") &&
      (await root.locator("[data-overview-coverage]").textContent()).includes("4 / 5") &&
      await action("generate").textContent() === "刷新架构图",
      "完成后展示有标题/时间/覆盖率的模块职责依赖图，并切换为刷新入口");
    await page.locator('[data-tab="map"]').click(); await page.locator('[data-inspector="analysis"]').click();
    check(await page.locator("#analysis-count").textContent() === "0" &&
      await page.locator("#analysis-list .analysis-item").count() === 0 &&
      await page.locator("#ai-request-list .request-card").count() === 0,
      "项目架构记录不混入节点解读计数、请求卡或添加到笔记");
    await page.locator('[data-tab="overview"]').click();
    await page.evaluate(() => { window.__ATLAS_TEST__.requireApiAuthorization = false; });
    await action("generate").click();
    const cachedId = await root.locator("[data-overview-cache]").getAttribute("data-overview-cache");
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
      request.status = "failed"; request.error = "合成刷新失败，旧缓存保留";
      memory.emit({ type: "progress", data: { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
        request: structuredClone(request), overview: structuredClone(memory.state.overview) } });
    });
    check(await root.locator("[data-overview-cache]").getAttribute("data-overview-cache") === cachedId &&
      (await root.locator("[data-overview-failure]").textContent()).includes("上次保存") &&
      await root.locator("[data-architecture-module]").count() === 3 && await action("generate").isEnabled(),
      "刷新失败仍保留原缓存图与来源，可明确再次刷新");
    await action("generate").click(); await action("cancel").click();
    check((await root.locator("[data-overview-failure]").textContent()).includes("已取消") &&
      await root.locator("[data-overview-cache]").getAttribute("data-overview-cache") === cachedId,
      "取消刷新保留已存架构图，不自动创建下一任务");
  } else {
    check((await page.locator("#tour-architecture").textContent()).includes("收集参数并发起索引构建"), "项目导读复用当前快照的架构职责");
    check(await root.locator("[data-architecture-module]").count() === 3 &&
      await countRequests() === 0 && await action("generate").textContent() === "刷新架构图" &&
      await action("configure").count() === 0 && await action("configure-empty").count() === 0,
      "首次ready恢复架构缓存并隐藏已完成的配置入口，host-agent下不自动调用模型");
  }

  check(await root.locator("[data-overview-diagram] svg").evaluate(svg => {
    const frame = svg.viewBox.baseVal;
    return [...svg.querySelectorAll(".architecture-edge")].every(edge => {
      const box = edge.getBBox();
      return box.x >= frame.x - .1 && box.y >= frame.y - .1 &&
        box.x + box.width <= frame.x + frame.width + .1 && box.y + box.height <= frame.y + frame.height + .1;
    });
  }), "总览依赖路径实际边界完整纳入SVG，顶部绕行不会被viewBox裁掉");
  // 真鼠标/键盘选择模块展示证据，来源按钮只能预览Atlas。
  await root.locator('[data-architecture-module="entry"]').focus(); await page.keyboard.press("Enter");
  await root.locator('[data-overview-evidence="entry"] .architecture-source > summary').click();
  check((await root.locator(".architecture-source-excerpt").textContent()).includes("合成测试源码") &&
    (await root.locator("[data-overview-evidence]").textContent()).includes("入口层"),
    "模块支持键盘选择，并显示原路径、原哈希与源码摘录");
  await action("source").click(); await page.locator("#map-panel").waitFor({ state: "visible" });
  check(await page.locator("#inspector-title").textContent() === "build" &&
    await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message => message.type === "open-source")),
    "当前版本证据点击只进入Atlas对应源码预览，不隐式打开编辑器");
  await page.locator('[data-tab="overview"]').click();

  if (cachedOnly) {
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, record = memory.state.workspace.analyses.find(item => item.id === memory.state.overview.analysisId);
      record.overview.diagram.modules[1].name = "这是一个用于检查架构模块卡片边界的非常长中文名称";
      record.overview.diagram.modules[1].responsibility = "负责项目生命周期与代码关系证据的统一管理并且需要在长中文职责说明下保持卡片布局不溢出";
      memory.pushState();
    });
    check(await root.locator(".architecture-module").evaluateAll(groups => groups.every(group =>
      [...group.querySelectorAll("text")].every(text => {
        const box = text.getBBox();
        return box.x >= 12 && box.x + box.width <= 236 && box.y >= 5 && box.y + box.height <= 84;
      }))), "长中文名称与职责的实际字体边界落在模块卡片内，完整内容保留在详情");
  }
  await page.locator("#toast-region .toast").waitFor({ state: "hidden", timeout: 8000 });
  for (const [width, dark, name] of [[1920, false, "wide-light"], [920, true, "narrow-dark"]]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.evaluate(dark => window.__ATLAS_TEST__.applyTheme({ dark, vars: {} }), dark);
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    check(await page.evaluate(() => {
      const root = document.getElementById("architecture-overview"), view = root.querySelector("[data-overview-diagram]");
      return document.documentElement.scrollWidth <= innerWidth + 1 && root.getBoundingClientRect().width > 300 &&
        view.clientWidth > 250 && root.querySelectorAll("[data-architecture-module]").length === 3;
    }), name + " 架构图保持局部可滚动且无页面横向溢出");
    await page.evaluate(() => { document.getElementById("overview-panel").scrollTop = 0; document.querySelector(".workspace").scrollTop = 0; });
    await page.screenshot({ path: screenshots + "/overview-cache-" + name + ".png", fullPage: true });
  }
  const catalogRequestCount = await countRequests();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.beforeCatalog = structuredClone(memory.state);
    memory.state.analysisMode = "on-demand"; memory.state.status = "catalog";
    memory.state.graph.snapshotId = "directory-only-unverified"; memory.pushState();
  });
  check(await page.locator("#tour-architecture").isHidden() &&
    (await root.locator("[data-overview-stale]").textContent()).includes("当前仅载入目录，尚未核对源码") &&
    await action("source").isDisabled() &&
    (await action("source").getAttribute("title")).includes("尚未加载匹配的源码版本") &&
    await countRequests() === catalogRequestCount,
    "按需目录未核对源码时保留旧架构，准确标为待核对且禁定位，不自动AI或全量");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.state = memory.beforeCatalog; delete memory.beforeCatalog; memory.pushState();
  });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, record = memory.state.workspace.analyses.find(item => item.id === memory.state.overview.analysisId);
    record.overview.diagram.modules[0].responsibility = '<img src=x onerror=alert(1)> 是待核对文本';
    memory.state.graph.nodes.find(node => node.id === "build").source.contentHash = "d".repeat(64);
    memory.state.graph.nodes.find(node => node.id === "build").source.excerpt = "新版源码，不能替代历史证据";
    memory.state.graph.snapshotId = "overview-new-source-snapshot";
    memory.state.overview.staleReasons = ["source"];
    memory.pushState();
  });
  await root.locator('[data-architecture-module="entry"]').click();
  await root.locator('[data-overview-evidence="entry"] .architecture-source > summary').click();
  const beforeSource = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "select-node").length);
  check(await action("source").isDisabled() && await root.locator("[data-overview-stale]").isVisible() &&
    (await root.locator(".architecture-source-excerpt").textContent()).includes("合成测试源码") &&
    !(await root.locator(".architecture-source-excerpt").textContent()).includes("新版源码") &&
    await root.locator("img,script").count() === 0 &&
    await page.evaluate(() => window.__ATLAS_TEST__.dialogs === 0),
    "同nodeId源码变更后保留旧摘录并禁用定位；AI文本作为文本呈现，不执行HTML");
  await action("source").dispatchEvent("click");
  check(await page.locator("#overview-panel").isVisible() &&
    await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "select-node").length) === beforeSource,
    "旧来源即使收到合成click也被最终版本校验拦截，不落到新版代码");
  await page.screenshot({ path: screenshots + "/overview-stale-evidence-dark.png", fullPage: true });
  const requestCount = await countRequests();
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  check(await countRequests() === requestCount, "重复state与失效缓存只提示刷新，不自动消费模型");
  if (cachedOnly) {
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__;
      memory.state.workspace.config.ai.mode = "disabled"; memory.state.overview.configReady = false;
      memory.state.overview.configurationMessage = "本项目 AI 已关闭，请明确启用后生成。"; memory.pushState();
      window.dispatchEvent(new Event("focus")); // 与宿主一致，重新读取全局模型状态。
    });
    await action("configure").click();
    check(await page.locator("#config-mode").inputValue() === "disabled" &&
      (await page.locator("#settings-status").textContent()).includes("明确") && await action("generate").isDisabled() &&
      await countRequests() === requestCount,
      "总览配置入口不悄悄启用disabled模式，明确提示用户自行选择启用");
    await page.locator("#settings-dialog [data-close-dialog]").click();
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__;
      memory.state.projectId = "overview-other-project"; memory.state.graph.project.id = memory.state.projectId;
      memory.state.workspace.config.projectId = memory.state.projectId; memory.state.projectRoot = "/fixture/overview-other";
      memory.pushState();
    });
    check(await root.locator("[data-overview-cache]").count() === 0 && await root.locator("[data-overview-diagram]").count() === 0 &&
      await countRequests() === requestCount, "切换项目不会复用上一项目架构图，即使旧记录仍残留在输入state中");
  }
}


function makeOverviewProgressFixture() {
  const fixture = makeOverviewFixture(true), diagram = fixture.workspace.analyses[0].overview.diagram;
  for (let layer = 0; layer < 3; layer++) for (let row = 1; row <= 3; row++) {
    diagram.modules.push({ id: "extra-" + layer + "-" + row, name: "合成模块 " + layer + "-" + row,
      responsibility: "用于验证旧图刷新期间的局部阅读状态", layer, sourceIds: ["overview-source-build"] });
  }
  return fixture;
}

/** 唯一补充场景：刷新进度不能每250ms把旧图滚动和证据阅读状态重置。 */
async function verifyOverviewProgressState(page) {
  const root = page.locator("#architecture-overview"), viewport = root.locator("[data-overview-diagram]");
  await root.locator("[data-overview-cache]").waitFor();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, record = memory.state.workspace.analyses[0];
    const request = { id: "overview-progress-fixture", projectId: memory.state.projectId, kind: "project-architecture",
      status: "streaming", graphSnapshotId: memory.state.graph.snapshotId, anchors: structuredClone(record.anchors),
      createdAt: "2026-12-11T00:03:00Z", resultId: null, error: null, apiAuthorization: null };
    memory.state.workspace.requests.push(request); memory.state.overview.requestId = request.id;
    memory.pushState();
  });
  await root.locator('[data-architecture-module="storage"]').focus(); await page.keyboard.press("Enter");
  const details = root.locator('[data-overview-evidence="storage"] .architecture-source');
  await details.locator("summary").click();
  const before = await viewport.evaluate(view => {
    view.scrollLeft = 180; view.scrollTop = 64;
    return { left: view.scrollLeft, top: view.scrollTop };
  });
  assert.ok(before.left > 0 && before.top > 0, "合成夹具必须真实产生两个方向的局部滚动");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
    memory.emit({ type: "progress", data: { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
      request: structuredClone(request), delta: '{"title":"新的架构正在生成",' } });
  });
  check(await root.locator("[data-overview-stream]").isVisible() &&
    (await root.locator("[data-overview-stream-text]").textContent()).includes("新的架构正在生成") &&
    (await root.locator("[data-overview-stream]").textContent()).includes("Agent 实时输出"),
    "流式架构生成在页面实时显示收到的安全文本，旧缓存仍可阅读");
  const after = await viewport.evaluate(view => ({ left: view.scrollLeft, top: view.scrollTop }));
  check(Math.abs(after.left - before.left) < 1 && Math.abs(after.top - before.top) < 1 &&
    await details.evaluate(node => node.open) &&
    await root.locator('[data-architecture-module="storage"]').getAttribute("aria-pressed") === "true" &&
    await root.locator("[data-overview-cache]").getAttribute("data-overview-cache") === "overview-restored",
    "同缓存刷新progress保留图的双向滚动、当前模块与已展开原证据，不打断阅读旧图");
  const progress = () => page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
    memory.emit({ type: "progress", data: { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
      request: structuredClone(request), delta: " " } });
  });
  for (const selector of ['[data-overview-action="cancel"]', '[data-architecture-module="storage"]',
    '[data-overview-evidence="storage"] .architecture-source > summary']) {
    const control = root.locator(selector);
    await control.focus(); await progress();
    check(await control.evaluate(node => document.activeElement === node),
      "刷新进度保留同一控件键盘焦点：" + selector);
  }
  const outside = page.locator('[data-tab="map"]');
  await outside.focus(); await progress();
  check(await outside.evaluate(node => document.activeElement === node), "总览刷新不抢走面板之外的键盘焦点");
  await root.locator('[data-overview-action="cancel"]').focus();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
    request.status = "failed"; request.error = "AI_LIMIT: 模型响应超过2MiB限制";
    memory.emit({ type: "progress", data: { projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
      request: structuredClone(request) } });
  });
  check(await root.locator('[data-overview-action="cancel"]').count() === 0 &&
    await page.evaluate(() => document.activeElement === document.body),
    "生成终止后不把已消失的取消按钮焦点转移到其它操作");
  const failure = root.locator("[data-overview-failure]");
  check(await failure.locator("strong").textContent() === "上次生成失败" &&
    await failure.locator("time").getAttribute("datetime") === "2026-12-11T00:03:00.000Z" &&
    (await failure.locator("time").textContent()).includes("2026") &&
    (await failure.textContent()).includes("AI_LIMIT: 模型响应超过2MiB限制") &&
    await failure.locator("[data-overview-failure-historical]").count() === 0,
    "失败提示标明上次生成和真实请求时间，保留原错误，同图请求不误标为此前源码图");
  const dismiss = root.getByRole("button", { name: "关闭架构生成错误提示" });
  const closeOnRight = await dismiss.evaluate(button => {
    const notice = button.closest("[data-overview-failure]"), copy = notice.querySelector("p");
    const box = button.getBoundingClientRect(), text = copy.getBoundingClientRect();
    return box.left >= text.right && box.right <= notice.getBoundingClientRect().right && box.width >= 24;
  });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.overviewDismissRecords = JSON.stringify({ requests: memory.state.workspace.requests, analyses: memory.state.workspace.analyses });
    memory.overviewDismissDiagram = document.querySelector("[data-overview-diagram] svg");
  });
  await page.screenshot({ path: screenshots + "/overview-error-dismiss.png", fullPage: false });
  await dismiss.focus(); await page.keyboard.press("Enter");
  check(closeOnRight && await failure.count() === 0 && await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    return document.activeElement?.dataset.overviewAction === "generate" &&
      memory.overviewDismissDiagram === document.querySelector("[data-overview-diagram] svg") &&
      memory.overviewDismissRecords === JSON.stringify({ requests: memory.state.workspace.requests, analyses: memory.state.workspace.analyses });
  }), "错误提示右侧可键盘关闭，焦点回到刷新入口，原图DOM与持久请求/成果保持原值");
  await page.evaluate(() => { window.__ATLAS_TEST__.pushState(); window.__ATLAS_TEST__.pushState(); });
  await page.locator('[data-tab="map"]').click(); await page.locator('[data-tab="overview"]').click();
  check(await failure.count() === 0 &&
    await root.locator("[data-overview-cache]").getAttribute("data-overview-cache") === "overview-restored",
    "重复state与切换页签不会让同一条已关闭的旧AI_LIMIT重新出现");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.workspace.requests.at(-1).error = "AI_NETWORK: 合成的新网络错误"; memory.pushState();
  });
  const changedErrorVisible = (await failure.textContent()).includes("AI_NETWORK");
  await dismiss.click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = structuredClone(memory.state.workspace.requests.at(-1));
    request.id = "overview-next-failed"; request.error = "AI_LIMIT: 模型响应超过2MiB限制";
    memory.state.workspace.requests.push(request); memory.state.overview.requestId = request.id; memory.pushState();
  });
  check(changedErrorVisible && (await failure.textContent()).includes("AI_LIMIT") &&
    await root.locator("[data-overview-cache]").getAttribute("data-overview-cache") === "overview-restored",
    "同任务的新错误和新任务的同文错误仍提示，保留上次成功架构图");
  await dismiss.click();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.overviewDismissProjectState = structuredClone(memory.state);
    const request = structuredClone(memory.state.workspace.requests.at(-1));
    request.projectId = "overview-dismiss-other";
    memory.state.projectId = memory.state.workspace.config.projectId = memory.state.graph.project.id = request.projectId;
    memory.state.projectRoot = "/fixture/overview-dismiss-other";
    memory.state.workspace.requests.push(request); memory.pushState();
  });
  const otherProjectVisible = await failure.isVisible();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state = memory.overviewDismissProjectState; delete memory.overviewDismissProjectState; memory.pushState();
  });
  check(otherProjectVisible && await failure.count() === 0 &&
    await root.locator("[data-overview-cache]").getAttribute("data-overview-cache") === "overview-restored",
    "相同任务ID/错误在另一项目独立显示，返回原项目仍记住本页面的关闭状态");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = structuredClone(memory.state.workspace.requests.at(-1));
    request.id = "overview-progress-empty"; request.status = "streaming"; request.error = null;
    memory.state.workspace.analyses = []; memory.state.workspace.requests.push(request);
    memory.state.overview.analysisId = null; memory.state.overview.requestId = request.id; memory.pushState();
  });
  const emptyCancel = root.locator('[data-overview-action="cancel"]');
  await emptyCancel.focus(); await progress();
  check(await root.locator("[data-overview-empty]").isVisible() &&
    await emptyCancel.evaluate(node => document.activeElement === node), "首次生成尚无缓存时也保留取消按钮焦点");
  const beforeRetry = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "overview-request").length);
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
    request.status = "failed"; request.error = "AI_LIMIT: 模型响应超过 2 MiB 限制";
    request.createdAt = String(Date.parse("2026-12-10T07:08:09Z"));
    memory.state.graph.snapshotId = "overview-source-after-failure"; memory.pushState();
  });
  check(await failure.locator("strong").textContent() === "上次生成失败" &&
    await failure.locator("time").getAttribute("datetime") === "2026-12-10T07:08:09.000Z" &&
    (await failure.locator("[data-overview-failure-historical]").textContent()).includes("此前源码图") &&
    (await failure.textContent()).includes("AI_LIMIT: 模型响应超过 2 MiB 限制") &&
    await root.locator("[data-overview-empty]").isVisible() &&
    await root.locator('[data-overview-action="generate"]').isEnabled() &&
    await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "overview-request").length) === beforeRetry,
    "无成功缓存也显示历史失败的真实时间与旧图归属，保留重试入口且不自动请求模型");
  await page.screenshot({ path: screenshots + "/overview-historical-failure-empty.png", fullPage: false });
  await root.locator('[data-overview-action="generate"]').click();
  check(await failure.count() === 0 && await root.locator("[data-overview-request]").isVisible() &&
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, message = memory.messages.filter(item => item.type === "overview-request").at(-1);
      return message.payload.expectedSnapshotId === "overview-source-after-failure" &&
        memory.state.workspace.requests.at(-1).id !== "overview-progress-empty";
    }) && await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "overview-request").length) === beforeRetry + 1,
    "用户明确重试才为当前源码图新建生成任务，历史错误提示随新任务状态替换");
}

function makeOverviewFixture(withCache = false) {
  const fixture = makeFixture();
  fixture.workspace.view.tab = "overview";
  fixture.workspace.view.selectedNode = "build";
  fixture.workspace.config.ai.providerId = "fixture-agent";
  fixture.overview = { analysisId: null, requestId: null, configReady: false,
    configurationMessage: "请配置 Atlas 独立 API，以生成项目架构图。", staleReasons: [] };
  if (withCache) {
    fixture.workspace.config.ai.endpoint = "https://fixture.invalid/v1/responses";
    fixture.workspace.config.ai.model = "fixture-overview-model";
    fixture.capabilities.apiSecretSet = true;
    fixture.overview.configReady = true;
    fixture.overview.configurationMessage = "";
    const sources = ["build", "write", "model"].map(id => fixture.graph.nodes.find(node => node.id === id));
    const record = {
      id: "overview-restored", requestId: "overview-restored-request", kind: "project-architecture",
      title: "合成项目架构", markdown: "项目结构合成说明，不是模型输出。",
      graphSnapshotId: fixture.graph.snapshotId, status: "saved", origin: "compatible-api", createdAt: "2026-12-11T00:01:00Z",
      anchors: sources.map(node => structuredClone(node.source)),
      overview: { schemaVersion: 1, projectId: fixture.projectId, graphSnapshotId: fixture.graph.snapshotId,
        configFingerprint: "fixture-overview-config", generatedAt: "2026-12-11T00:01:00Z",
        coverage: { filesAnalyzed: 4, filesDiscovered: 5, sourceFiles: 3, evidenceFiles: 1,
          sampled: true, truncated: false, priorityScope: null, limitations: ["这是合成局部证据，不代表完整系统。"] },
        evidence: sources.map((node, anchorIndex) => ({ sourceId: "overview-source-" + node.id, nodeId: node.id, anchorIndex })),
        diagram: {
          modules: [
            { id: "entry", name: "入口层", responsibility: "收集参数并发起索引构建", layer: 0, sourceIds: ["overview-source-build"] },
            { id: "domain", name: "领域层", responsibility: "组织阅读记录与源码版本", layer: 1, sourceIds: ["overview-source-model"] },
            { id: "storage", name: "持久化层", responsibility: "写入版本绑定的记录", layer: 2, sourceIds: ["overview-source-write"] }
          ],
          dependencies: [
            { from: "entry", to: "domain", label: "构建阅读记录", sourceIds: ["overview-source-build"] },
            { from: "domain", to: "storage", label: "保存记录", sourceIds: ["overview-source-write"] }
          ]
        }
      }
    };
    fixture.workspace.analyses.push(record); fixture.overview.analysisId = record.id;
  }
  return fixture;
}

function makeExternalUsersFixture() {
  const fixture = makeFileFocusFixture();
  for (const node of fixture.graph.nodes.filter(node => ["center", "center-entry", "center-work"].includes(node.id))) {
    node.source.path = "src/feature/center.rs";
  }
  fixture.graph.edges.push({ id: "dual-role-upstream", from: "callee-run", to: "center-entry",
    kind: "references", confidence: "confirmed", evidence: "双重上下游角色", conditions: [] });
  fixture.pendingFileFocus = { commandId: "external-users-initial", nodeId: "center", focusMode: "file-relations",
    projectId: fixture.projectId, snapshotId: fixture.graph.snapshotId };
  return fixture;
}

/** 外部使用者是范围外源码调用方，与第三方依赖是两个独立概念。 */
async function verifyExternalUsers(page) {
  const ids = () => page.locator(".graph-node").evaluateAll(nodes => nodes.map(node => node.dataset.nodeId));
  const edgeIds = () => page.locator(".graph-edge").evaluateAll(edges => edges.map(edge => edge.dataset.edgeId));
  const row = id => page.locator('.node-item[data-node-id="' + id + '"] .node-select');
  const toggle = page.locator("#show-external-users");
  await includes(page, "breadcrumbs", "文件关系");
  check(await toggle.isChecked() && await toggle.isEnabled() &&
    (await ids()).includes("caller") && (await ids()).includes("callee") &&
    await page.locator("#external-user-count").textContent() === "2",
    "文件范围默认显示范围外使用者，按真实来源文件计数，双重角色只计一次");
  await row("caller").click(); await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-title").fill("调用方草稿"); await page.locator("#note-body").fill("切换显示不能丢失");
  await toggle.uncheck();
  check(!(await ids()).includes("caller") && (await ids()).includes("callee") && (await ids()).includes("dep") &&
    !(await edgeIds()).includes("file-upstream") && !(await edgeIds()).includes("dual-role-upstream") &&
    (await edgeIds()).includes("file-downstream") && (await edgeIds()).includes("file-external") &&
    await page.locator(".graph-node.selected").getAttribute("data-node-id") === "center" &&
    await page.locator("#external-user-count").textContent() === "2",
    "关闭仅收起范围外入边与纯上游；双重角色的下游关系和第三方依赖仍显示，选中项回中心");
  await page.locator("#show-candidates").uncheck(); await page.locator("#show-candidates").check();
  await page.locator("#save-view").click(); await includes(page, "toast-region", "当前视图与阅读路径已保存");
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.view.filters.includes("hide-external-users")),
    "其它筛选不吞掉外部使用者偏好，保存视图持久化独立开关token");
  await toggle.check(); await row("caller").click();
  check(await page.locator("#note-title").inputValue() === "调用方草稿" &&
    await page.locator("#note-body").inputValue() === "切换显示不能丢失",
    "重新显示上游后恢复其独立笔记草稿");
  await page.locator("#restore-view").click();
  check(!(await toggle.isChecked()) && !(await ids()).includes("caller"), "恢复视图还原关闭状态及对应范围");
  await page.locator("#format-map").click();
  check(!(await toggle.isChecked()) && !(await ids()).includes("caller") && (await ids()).includes("dep"),
    "格式化仅还原布局，保持外部使用者筛选和第三方依赖");
  await page.screenshot({ path: screenshots + "/external-users-file-light.png", fullPage: true });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(node => node.id === "center");
    const pending = { commandId: "external-users-directory", nodeId: node.id, focusMode: "path-relations",
      analysisScope: { kind: "directory", path: "src/feature", label: "feature" },
      projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId };
    memory.state.pendingFileFocus = pending;
    memory.emit({ requestId: null, type: "select-node", ok: true, data: { ...pending, node: structuredClone(node) } });
    memory.pushState();
  });
  await includes(page, "breadcrumbs", "目录关系");
  check(await toggle.isEnabled() && !(await toggle.isChecked()) &&
    !(await ids()).includes("caller") && (await ids()).includes("callee") &&
    await page.locator("#external-user-count").textContent() === "2",
    "目录范围复用同一开关，以目录外的已分析源码为使用者");
  await toggle.check();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(node => node.id === "center");
    const pending = { commandId: "external-users-package", nodeId: node.id, focusMode: "path-relations",
      analysisScope: { kind: "package", path: "src/feature", label: "feature-package" },
      projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId };
    memory.state.pendingFileFocus = pending;
    memory.emit({ requestId: null, type: "select-node", ok: true, data: { ...pending, node: structuredClone(node) } });
    memory.pushState();
  });
  await includes(page, "breadcrumbs", "包关系"); await toggle.uncheck();
  check(await toggle.isEnabled() && !(await ids()).includes("caller") && (await ids()).includes("dep"),
    "包范围可收起外部使用者，保持向外依赖");
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/external-users-package-dark.png", fullPage: true });
  await page.locator("#reset-map").click();
  check(await toggle.isDisabled() && (await ids()).includes("caller") &&
    (await page.locator("#external-users-filter").getAttribute("title")).includes("分析范围"),
    "全图没有范围边界，开关禁用并说明用途，不误隐藏全项目源码");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["open-source", "save-note", "migrate-note", "ai-request"].includes(message.type))),
    "筛选只改变阅读视图，不自动保存笔记或打开编辑器");
}

function makeAnalysisNoteFixture() {
  const fixture = makeApiPermissionFixture(), source = id => structuredClone(fixture.graph.nodes.find(node => node.id === id).source);
  fixture.workspace.requests = [];
  fixture.workspace.view.expanded = ["root", "pkg", "lib", "index", "store", "dep"];
  fixture.workspace.view.filters = ["layout:compact-v2"];
  const old = { ...source("build"), snapshotId: "old-note-snapshot", contentHash: "b".repeat(64) };
  const record = (id, anchors, title, graphSnapshotId = fixture.graph.snapshotId) => ({
    id, requestId: "request-" + id, kind: "explain", anchors, title, graphSnapshotId,
    markdown: "## " + title + "\n\n保留**源码事实**与原始引用。", status: "unverified", origin: "compatible-api", createdAt: "2026-12-11T00:00:00Z"
  });
  fixture.workspace.analyses = [
    record("analysis-current", [source("write"), source("build")], "当前解读"),
    record("analysis-history", [old], "历史解读", old.snapshotId),
    record("analysis-ambiguous", [old, { ...old, contentHash: "c".repeat(64) }], "歧义来源解读", old.snapshotId),
    record("analysis-library", [source("dep-fn")], "库源码解读")
  ];
  return fixture;
}

/** 分析草稿与普通草稿隔离；宿主模拟只从已存分析取版本，绝不接受网页锚点。 */
async function verifyAnalysisNotes(page, libraryOnly = false) {
  await includes(page, "inspector-title", "build");
  const analysisButton = id => page.locator('.analysis-item[data-analysis-id="' + id + '"]')
    .getByRole("button", { name: "添加到笔记", exact: true });
  const toAnalysis = () => page.locator('[data-inspector="analysis"]').click();
  const go = async id => {
    await toAnalysis(); await analysisButton(id).click();
    await page.locator("#notes-panel").waitFor({ state: "visible" });
  };
  if (!libraryOnly) {
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-title").fill("独立手写草稿"); await page.locator("#note-body").fill("手写内容不能被覆盖");
  await go("analysis-current");
  check(await page.locator("#note-title").inputValue() === "当前解读" &&
    (await page.locator("#note-body").inputValue()).includes("**源码事实**") &&
    (await page.locator("#note-analysis-context").textContent()).includes("来源 2") &&
    await page.locator("#note-status").isDisabled(),
    "添加正式解读到独立草稿，精确匹配第二个锚点且初始状态为草稿");
  await page.locator("#note-title").fill("当前解读编辑稿"); await page.locator("#note-body").fill("用户编辑后的 AI 草稿");
  await page.locator("#new-note").click();
  check(await page.locator("#note-title").inputValue() === "独立手写草稿" &&
    await page.locator("#note-body").inputValue() === "手写内容不能被覆盖",
    "返回新笔记仍是原手写草稿，AI复制不覆盖普通草稿");
  await go("analysis-history");
  check((await page.locator("#note-state").textContent()).includes("历史版本草稿") &&
    (await page.locator("#note-state").textContent()).includes("bbbbbbbb") &&
    await page.locator("#migrate-note").isHidden() && await page.locator("#save-note").isEnabled(),
    "历史解读草稿标明原哈希，首次保存不要求改绑当前源码");
  await page.locator("#note-body").fill("历史版本独立修改");
  await go("analysis-current");
  check(await page.locator("#note-title").inputValue() === "当前解读编辑稿" &&
    await page.locator("#note-body").inputValue() === "用户编辑后的 AI 草稿",
    "重复添加同一解读复用已有草稿，另一解读草稿互不覆盖");
  await page.evaluate(() => { window.__ATLAS_TEST__.failNext = "save-analysis-note"; });
  await page.locator("#save-note").click(); await includes(page, "banner", "FIXTURE_SAVE_FAILURE");
  check(await page.locator("#note-body").inputValue() === "用户编辑后的 AI 草稿" &&
    (await page.locator("#note-dirty").textContent()).includes("未保存"),
    "保存失败保留分析来源与编辑正文，不生成假保存状态");
  await page.locator("#banner-dismiss").click();
  await page.evaluate(() => { window.__ATLAS_TEST__.holdNote = true; });
  await page.locator("#save-note").click(); await page.locator("#new-note").click();
  await page.evaluate(() => window.__ATLAS_TEST__.completeNote());
  check(await page.locator("#note-title").inputValue() === "独立手写草稿" &&
    await page.locator("#note-body").inputValue() === "手写内容不能被覆盖",
    "保存回执晚到时不切走用户正在编辑的手写草稿");
  const save = await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "save-analysis-note").at(-1));
  check(save.payload.analysisId === "analysis-current" && save.payload.sourceIndex === 1 &&
    save.payload.status === "draft" && !["nodeId", "noteId", "anchor", "anchors", "expectedSnapshotId"].some(key => key in save.payload) &&
    await page.evaluate(() => {
      const note = window.__ATLAS_TEST__.state.workspace.notes[0];
      return note.revisions[0].origin === "ai-analysis:analysis-current" &&
        note.bindings[0].anchor.symbol.endsWith("::build") && note.bindings[0].anchor.contentHash === "a".repeat(64);
    }),
    "首次保存只发送analysisId/sourceIndex，宿主取正确原版本且记录AI来源");
  await go("analysis-current");
  check(await page.locator("#note-title").inputValue() === "当前解读编辑稿" &&
    await page.locator("#note-dirty").textContent() === "已保存" &&
    await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.notes.length === 1),
    "再次添加已保存的同一来源复用现有笔记，不重复创建");
  await page.locator("#note-body").fill("保存后的普通修订");
  await page.locator("#save-note").click(); await includes(page, "toast-region", "笔记修订已保存");
  check(await page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message => message.type === "save-note").length === 1),
    "首次保存后编辑恢复普通笔记保存与版本规则");
  await go("analysis-history");
  check(await page.locator("#note-body").inputValue() === "历史版本独立修改",
    "历史分析草稿在其它笔记保存后仍完整保留");
  await page.locator("#note-analysis-context > summary").click();
  await page.screenshot({ path: screenshots + "/analysis-note-history-light.png", fullPage: true });
  await page.locator("#save-note").click(); await includes(page, "toast-region", "笔记修订已保存");
  check(await page.evaluate(() => {
    const note = window.__ATLAS_TEST__.state.workspace.notes.find(note => note.title === "历史解读");
    return note.bindings.length === 1 && note.bindings[0].anchor.snapshotId === "old-note-snapshot" &&
      note.bindings[0].anchor.contentHash === "b".repeat(64) && note.revisions[0].body === "历史版本独立修改";
  }) && await page.locator("#migrate-note").isVisible() && await page.locator("#save-note").isDisabled(),
    "历史解读首次保存仍绑定旧版本；保存后按普通规则要求显式关联当前版本");
  await toAnalysis();
  check(await analysisButton("analysis-ambiguous").isDisabled(),
    "多个同源历史锚点无法唯一判定时禁用转笔记，不默认取第一项");
  }
  await page.locator('.navigation-group[data-section="dependencies"] > summary').click();
  await page.locator('.node-item[data-node-id="dep"] .node-select').click();
  await page.locator('.node-item[data-node-id="dep-fn"] .node-select').click();
  await go("analysis-library");
  check(await page.locator("#note-scope").inputValue() === "library-source" &&
    await page.locator("#note-scope").isDisabled(),
    "第三方库解读草稿保留library来源范围，不由当前项目改写");
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  await page.screenshot({ path: screenshots + "/analysis-note-library-dark.png", fullPage: true });
  await page.locator("#save-note").click(); await includes(page, "toast-region", "笔记修订已保存");
  check(await page.evaluate(() => {
    const note = window.__ATLAS_TEST__.state.workspace.notes.find(note => note.title === "库源码解读");
    return note.scope === "library-source" && note.bindings[0].anchor.package.source.startsWith("registry+") &&
      note.bindings[0].anchor.package.version === "0.4.0" && note.bindings[0].anchor.package.checksum === "c".repeat(64);
  }), "库笔记保存保留包版本、来源和checksum");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["ai-request", "migrate-note", "open-source"].includes(message.type))),
    "添加笔记不自动调用模型、迁移来源或打开编辑器");
}

function makeStreamingFixture() {
  const fixture = makeApiPermissionFixture();
  fixture.workspace.analyses = [];
  fixture.workspace.requests = [{
    ...fixture.workspace.requests[0], id: "stream-incomplete", status: "streaming",
    apiAuthorization: null, error: null, question: "流式正文合成测试"
  }];
  return fixture;
}

/** 逐批模拟真实 progress.delta，验证预览生命周期，不调用模型。 */

/** 已处于终态时，相同终态回放也可能携带重复delta；只能更新状态，不能重复正文。 */
async function verifyTerminalStreamReplay(page) {
  await includes(page, "inspector-title", "build");
  await page.locator('[data-inspector="analysis"]').click();
  const card = page.locator('.request-card[data-request-id="stream-incomplete"] .analysis-markdown');
  const emit = async (status, delta) => page.evaluate(({ status, delta }) => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests[0];
    request.status = status;
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
      request: structuredClone(request), delta } });
  }, { status, delta });
  await emit("streaming", JSON.stringify({ title: "原正文", markdown: "已接收正文" }).slice(0, -2));
  await emit("failed", "");
  const before = await card.textContent();
  await emit("failed", "重复失败分片");
  check(await card.textContent() === before, "failed→failed重复回放携带delta时，不重复追加已保留正文");
  // 使用新请求ID，不把同一个失败请求当成重试。
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    const request = { ...memory.state.workspace.requests[0], id: "stream-cancelled-replay", status: "streaming" };
    memory.state.workspace.requests.push(request);
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
      request, delta: JSON.stringify({ title: "取消前正文", markdown: "已接收取消前内容" }).slice(0, -2) } });
  });
  const cancelled = page.locator('.request-card[data-request-id="stream-cancelled-replay"]');
  await cancelled.getByRole("button", { name: "停止接收", exact: true }).click();
  const beforeCancel = await cancelled.locator(".analysis-markdown").textContent();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.at(-1);
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
      request: structuredClone(request), delta: "重复取消分片" } });
  });
  check(await cancelled.locator(".analysis-markdown").textContent() === beforeCancel,
    "cancelled→cancelled回放携带delta时保留原正文，不追加迟到内容");
}

async function verifyStreamingPreview(page) {
  await includes(page, "inspector-title", "build");
  await page.locator('[data-inspector="analysis"]').click();
  const card = id => page.locator('.request-card[data-request-id="' + id + '"]');
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.stream = (id, delta = "", status = "streaming", analysis = null) => {
      let request = memory.state.workspace.requests.find(item => item.id === id);
      if (!request) {
        request = { ...structuredClone(memory.state.workspace.requests[0]), id, resultId: null, status,
          error: null, apiAuthorization: null };
        memory.state.workspace.requests.push(request);
      }
      request.status = status;
      if (analysis) { request.resultId = analysis.id; memory.state.workspace.analyses.push(analysis); }
      memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
        request: structuredClone(request), delta, analysis } });
    };
  });
  check((await card("stream-incomplete").textContent()).includes("已连接模型，等待正文") &&
    await card("stream-incomplete").locator(".analysis-markdown").count() === 0,
    "首个正文分片到达前显示等待状态，不展示协议或伪造输出");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, tick = String.fromCharCode(96);
    const raw = JSON.stringify({ title: "逐批解读", markdown: "## 第一节\n\n这是**逐批正文**，" + tick + "value" + tick +
      "。\n\n<img src=x onerror=alert(1)>\n\n- 已接收条目" });
    const split = raw.indexOf("\\n") + 1;
    memory.nextStreamChunk = raw.slice(split, -2);
    memory.stream("stream-incomplete", raw.slice(0, split));
  });
  check(!(await card("stream-incomplete").textContent()).includes('{"title"') &&
    await card("stream-incomplete").getByRole("button", { name: "添加到笔记" }).count() === 0 &&
    await page.locator("#analysis-count").textContent() === "0",
    "未闭合JSON可预览已接收字段，仍不计作已完成解读或可转笔记");
  await page.evaluate(() => window.__ATLAS_TEST__.stream("stream-incomplete", window.__ATLAS_TEST__.nextStreamChunk));
  check(await card("stream-incomplete").locator("h2").textContent() === "第一节" &&
    await card("stream-incomplete").locator(".analysis-markdown strong").textContent() === "逐批正文" &&
    await card("stream-incomplete").locator(".analysis-markdown code").textContent() === "value" &&
    await card("stream-incomplete").locator("img,script").count() === 0 &&
    await page.evaluate(() => window.__ATLAS_TEST__.dialogs === 0),
    "跨批转义恢复为Markdown标题/强调/代码，HTML保持文本且不执行");
  await card("stream-incomplete").scrollIntoViewIfNeeded();
  await page.screenshot({ path: screenshots + "/stream-live-light.png", fullPage: true });
  const beforeCancel = await card("stream-incomplete").locator(".analysis-markdown").textContent();
  await card("stream-incomplete").getByRole("button", { name: "停止接收", exact: true }).click();
  check((await card("stream-incomplete").textContent()).includes("未完成") &&
    await card("stream-incomplete").locator(".analysis-markdown").textContent() === beforeCancel &&
    await page.locator("#analysis-count").textContent() === "0",
    "取消保留本页未完成正文，不生成正式解读");
  await page.evaluate(() => window.__ATLAS_TEST__.stream("stream-incomplete", "迟到内容", "streaming"));
  check(await card("stream-incomplete").locator(".analysis-markdown").textContent() === beforeCancel,
    "取消后的迟到分片不能改变保留正文或复活请求");

  await page.evaluate(() => window.__ATLAS_TEST__.stream("stream-complete",
    JSON.stringify({ title: "完成前标题", markdown: "### 生成中\n\n已收到第一段" }).slice(0, -2)));
  check((await card("stream-complete").textContent()).includes("已收到第一段") &&
    await page.locator("#analysis-list .analysis-item").count() === 0,
    "新请求在完成事件前持续预览，状态未被提前完成");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, request = memory.state.workspace.requests.find(item => item.id === "stream-complete");
    memory.stream("stream-complete", "", "completed", {
      id: "stream-final-analysis", requestId: request.id, kind: request.kind, title: "最终解读",
      markdown: "### 最终正文\n\n**完整输出**仅显示一次。", anchors: structuredClone(request.anchors),
      graphSnapshotId: request.graphSnapshotId, status: "saved", origin: "compatible-api", createdAt: request.createdAt
    });
  });
  check(await card("stream-complete").locator(".stream-preview").count() === 0 &&
    await page.locator("#analysis-list .analysis-item").count() === 1 &&
    await page.locator("#analysis-list strong").filter({ hasText: "完整输出" }).count() === 1,
    "完成后正式Markdown替换流式预览，不重复显示两份正文");
  await page.evaluate(() => window.__ATLAS_TEST__.stream("stream-complete", "迟到完成前分片", "streaming"));
  check(await card("stream-complete").locator(".stream-preview").count() === 0 &&
    (await card("stream-complete").textContent()).includes("已回写"), "完成后的迟到streaming事件被拒绝");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.stream("stream-failed", JSON.stringify({ title: "失败前片段", markdown: "已收到的失败前正文" }).slice(0, -2));
    memory.stream("stream-failed", "", "failed");
  });
  check((await card("stream-failed").textContent()).includes("未完成") &&
    (await card("stream-failed").textContent()).includes("已收到的失败前正文"),
    "失败保留已接收内容并明确未完成，不混入保存结果");
  await page.evaluate(() => window.__ATLAS_TEST__.stream("stream-large",
    '{"title":"长输出","markdown":"保留JSON头' + "甲".repeat(524288)));
  check((await card("stream-large").locator(".analysis-markdown").textContent()).startsWith("保留JSON头") &&
    (await card("stream-large").locator(".analysis-markdown").textContent()).length < 524288,
    "流缓冲保留前512Ki字符，长正文截断不丢JSON头或展示原始协议");
  await page.evaluate(() => window.__ATLAS_TEST__.applyTheme({ dark: true, vars: {} }));
  check(await card("stream-failed").count() === 0, "新请求替代已结束的旧请求卡片");
  await card("stream-large").scrollIntoViewIfNeeded();
  await page.screenshot({ path: screenshots + "/stream-incomplete-dark.png", fullPage: true });
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.previousStreamProject = structuredClone(memory.state);
    memory.state = structuredClone(memory.state);
    memory.state.projectId = "stream-other-project"; memory.state.graph.project.id = memory.state.projectId;
    memory.state.workspace.config.projectId = memory.state.projectId;
    memory.state.projectRoot = "/fixture/other-stream-project";
    memory.state.workspace.requests = []; memory.state.workspace.analyses = [];
    memory.pushState();
    const request = memory.previousStreamProject.workspace.requests.find(item => item.id === "stream-large");
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId,
      request, delta: "旧项目迟到内容" } });
  });
  check(await page.locator("#ai-request-list .request-card").count() === 0 &&
    !(await page.locator("#ai-request-list").textContent()).includes("旧项目迟到内容"),
    "项目切换清除临时正文，旧项目的后续分片不能进入当前面板");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["ai-request", "save-note", "save-analysis-note", "continue-api-request"].includes(message.type))),
    "预览/取消/切换不触发模型、笔记保存或后台自动重试");
}

/** 只验证权限交接 UI：所有宿主动作与进度均为内存模拟，不发网络或模型请求。 */
async function verifyApiPermissions(page) {
  await includes(page, "inspector-title", "build");
  await page.locator('[data-inspector="analysis"]').click();
  const restored = page.locator('.request-card[data-request-id="fixture-restored-permission"]');
  check((await restored.textContent()).includes("等待网络授权") && (await restored.textContent()).includes("尚未发送到模型") &&
    (await restored.textContent()).includes("api.deepseek.com") &&
    !(await restored.textContent()).includes("fixture-permission-fingerprint") &&
    await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
      ["ai-request", "open-plugin-permissions", "show-api-authorization-notice", "open-authorization-actions", "open-notification-center", "continue-api-request", "authorize-api-request"].includes(message.type))),
    "首次 ready 恢复等待授权卡片时明确尚未发送，不展示指纹，也不自动授权或重发");
  await page.locator("#ai-settings").click();
  check(await page.locator("#api-config").isVisible() &&
    (await page.locator("#api-config").textContent()).includes("API 地址（基础地址或完整端点）") &&
    await page.locator("#config-endpoint").getAttribute("placeholder") === "https://api.deepseek.com" &&
    await page.locator("#api-endpoint-help").count() === 0,
    "API 设置保留地址字段与示例，移除冗长连接说明");
  await page.locator("#plugin-permissions").click();
  check(await page.evaluate(() => window.__ATLAS_TEST__.permissionOpens === 1 &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")) &&
    await page.locator("#settings-dialog").isVisible(), "设置的插件权限按钮仅请求打开权限页，不保存配置或发模型请求");
  await page.locator("#config-endpoint").fill("https://api.deepseek.com");
  await page.locator("#save-config").click(); await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.endpoint === "https://api.deepseek.com"),
    "基础地址可原样提交配置，由后端统一规范化端点");
  check((await restored.locator(".authorization-help").textContent()).includes("Atlas：授权并继续 AI 解读"),
    "等待卡始终提供 IDE 动作搜索命令名，不依赖原生通知是否可见");
  check((await restored.getByRole("button").allTextContents()).join(",") === "通知中心,重新发送通知,插件权限,取消请求" &&
    (await restored.textContent()).includes("IDE 底部状态栏的“Atlas：授权并继续”"),
    "授权卡片明确指向 IDE 状态栏，保留通知与插件权限入口");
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
  await restored.getByRole("button", { name: "重新发送通知", exact: true }).click();
  await includes(page, "toast-region", "通知请求已提交");
  check(await page.evaluate(() => window.__ATLAS_TEST__.permissionNotices === 1 &&
    window.__ATLAS_TEST__.notificationCenterRequests === 2 && window.__ATLAS_TEST__.authorizationActionRequests === 0) &&
    !(await page.locator("#toast-region").textContent()).includes("已显示"),
    "重新发送只提交绑定请求的授权通知，不保证弹出，也不自动开关通知中心");
  await restored.getByRole("button", { name: "插件权限", exact: true }).click();
  check(await page.evaluate(() => window.__ATLAS_TEST__.authorizationActionRequests === 0 && window.__ATLAS_TEST__.permissionNotices === 1 && window.__ATLAS_TEST__.permissionOpens === 2 &&
    window.__ATLAS_TEST__.state.workspace.requests[0].status === "pending" &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")) &&
    (await restored.textContent()).includes("尚未发送到模型"),
    "通知中心、通知重发和权限页入口均不代替用户授权，不启动模型任务");
  await restored.getByRole("button", { name: "取消请求", exact: true }).click();
  await includes(page, "toast-region", "已取消尚未发送的 API 请求");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.pushState();
    const request = { ...structuredClone(memory.state.workspace.requests[0]), status: "pending",
      apiAuthorization: { configFingerprint: "late-permission-fingerprint" } };
    memory.emit({ type: "progress", data: { projectId: request.projectId, snapshotId: request.graphSnapshotId, request } });
  });
  check((await restored.textContent()).includes("已停止接收") &&
    await restored.getByRole("button", { name: "重新发送通知", exact: true }).count() === 0 &&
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
      request: structuredClone(request), delta: JSON.stringify({ title: "合成进度", markdown: "合成进度：正在解释源码。" }) } });
  }, request.id);
  check((await card.textContent()).includes("正在生成") &&
    (await card.textContent()).includes("合成进度") &&
    await card.getByRole("button", { name: "重新发送通知", exact: true }).count() === 0,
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
    await card.getByRole("button", { name: "重新发送通知", exact: true }).count() === 0,
    "同一授权请求的完成状态和 Markdown 预览继续正常显示");
  check(await page.evaluate(() => {
    const messages = window.__ATLAS_TEST__.messages;
    return messages.filter(message => message.type === "ai-request").length === 1 &&
      !messages.some(message => ["continue-api-request", "authorize-api-request", "open-authorization-actions", "execute-command"].includes(message.type));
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
  const markdown = "## 草稿预览\n\n**未保存** 的 `run_loop`\n\n- 证据\n\n<img src=x onerror=alert(1)>";
  const noteBody = page.locator("#note-body"), preview = page.locator("#note-preview-body");
  await noteBody.fill(markdown);
  await noteBody.evaluate(el => el.setSelectionRange(3, 7));
  const beforePreview = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  await page.locator("#note-preview").click();
  check(await noteBody.isHidden() && await preview.isVisible() &&
    await preview.locator("h2").textContent() === "草稿预览" &&
    await preview.locator("strong").textContent() === "未保存" &&
    await preview.locator("code").textContent() === "run_loop" &&
    await preview.locator("li").count() === 1 && await preview.locator("img").count() === 0,
    "预览未保存的笔记标题、强调、代码和列表，不执行原始 HTML");
  const initialSize = page.viewportSize();
  await page.setViewportSize({ width: 2280, height: 1050 }); await settle();
  const divider = page.locator("#inspector-splitter");
  const start = await divider.boundingBox();
  await page.mouse.move(start.x + 3, start.y + 45);
  await page.mouse.down(); await page.mouse.move(600, start.y + 45, { steps: 5 }); await page.mouse.up();
  await settle();
  const wide = await page.locator("#inspector").boundingBox();
  check(wide.width > 1600 && (await page.locator("#graph-viewport").boundingBox()).width >= 319,
    "宽屏阅读栏可拖到窗口左侧约四分之一处，保留关系图空间");
  const maximizeReading = page.locator("#maximize-inspector");
  await maximizeReading.click(); await settle();
  check((await page.locator("#inspector").boundingBox()).width > 2250 && await preview.isVisible() &&
    await divider.isHidden() && await page.locator("#graph-viewport").isHidden(), "最大化阅读栏保留草稿预览并占满工作区");
  await page.keyboard.press("Escape"); await settle();
  check(Math.abs((await page.locator("#inspector").boundingBox()).width - wide.width) < 1 && await preview.isVisible(),
    "Esc 还原阅读栏宽度和预览状态");
  await divider.dblclick();
  await page.setViewportSize(initialSize); await settle();
  await page.locator("#note-edit").click();
  check(await noteBody.inputValue() === markdown && await preview.isHidden() &&
    await noteBody.evaluate(el => el.selectionStart === 3 && el.selectionEnd === 7) &&
    await page.evaluate(start => !window.__ATLAS_TEST__.messages.slice(start).some(m => m.type === "save-note"), beforePreview),
    "返回编辑保留笔记原文和选区，预览不会保存修订");
  await page.locator("#note-body").fill("最大化、固定、空白关闭不能丢失这段未保存正文。");
  const savedNotes = await page.evaluate(() => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes));
  await page.locator("#inspector-splitter").focus(); await page.keyboard.press("ArrowLeft"); await settle();
  const originalWidth = await page.locator("#inspector").evaluate(node => node.getBoundingClientRect().width);
  const originalGraphWidth = await page.locator("#graph-viewport").evaluate(node => node.getBoundingClientRect().width);
  const graphTransform = () => page.locator("#graph-transform").getAttribute("transform");
  const originalTransform = await graphTransform();
  await blankClick();
  check(await graphTransform() === originalTransform, "收起阅读栏保持关系图位置和缩放");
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
  const findEdgePoint = () => page.evaluate(() => {
    const bounds = document.getElementById("graph-viewport").getBoundingClientRect();
    for (const path of document.querySelectorAll(".graph-edge-hit")) for (const factor of [.5, .35, .65]) {
      const point = path.getPointAtLength(path.getTotalLength() * factor);
      const screen = new DOMPoint(point.x, point.y).matrixTransform(path.getScreenCTM());
      if (screen.x > bounds.left + 4 && screen.x < bounds.right - 4 && screen.y > bounds.top + 4 && screen.y < bounds.bottom - 4 &&
        document.elementFromPoint(screen.x, screen.y)?.closest(".graph-edge-hit")) return { x: screen.x, y: screen.y, id: path.dataset.edgeHit };
    }
    return null;
  });
  const edgePoint = await findEdgePoint();
  assert.ok(edgePoint, "合成图须有可点击关系线");
  await page.mouse.click(edgePoint.x, edgePoint.y);
  const selectedRelation = await page.evaluate(id => {
    const edge = window.__ATLAS_TEST__.state.graph.edges.find(e => e.id === id);
    return edge && {from:edge.from,to:edge.to,kind:edge.kind,evidence:edge.evidence};
  }, edgePoint.id);
  check(await page.locator("#inspector").isVisible() && await page.locator(".graph-node.edge-endpoint").count() === 2 &&
    await page.locator("#relation-panel").isVisible() && await page.locator(".relation-endpoint").count() === 2 &&
    (await page.locator("#relation-content").textContent()).includes(selectedRelation.evidence) &&
    (await page.locator("#relation-content").textContent()).includes("方向：") &&
    await page.locator(".inspector-tabs").isHidden() &&
    await page.locator("#note-title").inputValue() === "面板开合测试草稿",
    "单击关系线在右侧显示两端、方向、关系类型、证据，保留未保存的笔记草稿");
  await page.screenshot({ path: screenshots + "/edge-relation-inspector.png", fullPage: true });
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
      const maxEdge = await findEdgePoint(); assert.ok(maxEdge, "最大化地图仍有可命中的关系线");
      await page.mouse.dblclick(maxEdge.x, maxEdge.y, { delay: 70 }); await settle();
      check(await page.locator("#node-detail-dialog").isVisible() &&
        await page.locator("#node-detail-title").textContent() === "关系详情" &&
        await page.locator("#relation-panel").isVisible() &&
        await page.locator(".relation-endpoint").count() === 2 &&
        await page.locator(".inspector-tabs").isHidden(),
        "最大化画布双击关系线弹出完整关系详情，复用阅读栏而不覆盖节点草稿");
      await page.screenshot({ path: screenshots + "/edge-relation-dialog.png", fullPage: true });
      await page.locator("#close-node-detail").click(); await settle();
      check(await page.locator("#node-detail-dialog").isHidden() &&
        await page.locator(".app-shell").evaluate(node => node.classList.contains("canvas-maximized")),
        "关闭关系详情仍保持最大化地图");
      await page.locator('[data-edge-hit="' + maxEdge.id + '"]').focus();
      await page.keyboard.press("Enter"); await settle();
      check(await page.locator("#node-detail-dialog").isVisible() &&
        await page.locator("#node-detail-title").textContent() === "关系详情",
        "键盘已选中连线后 Enter 同样可打开关系详情");
      await page.keyboard.press("Escape"); await settle();
      check(await page.locator("#node-detail-dialog").isHidden(), "关系弹窗支持 Escape 关闭");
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
  const originalEdges = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, graph = memory.state.graph;
    const original = structuredClone(graph.edges), edge = graph.edges.find(item => item.id === "file-external");
    edge.kind = "renders"; edge.evidence = "合成组件渲染来源";
    graph.edges.push({ ...structuredClone(edge), id: "file-external-peer", from: "center-entry", evidence: "另一个合成组件渲染来源" });
    memory.pushState();
    return original;
  });
  await settle();
  const selectRenderEdge = async () => {
    await page.locator('[data-edge-hit="file-external"]').focus();
    await page.keyboard.press("Enter"); await settle();
  };
  await selectRenderEdge();
  check((await page.locator("#relation-content").textContent()).includes("组件渲染") &&
    (await page.locator("#relation-content").textContent()).includes("候选关系") &&
    (await page.locator(".relation-summary").textContent()).includes("汇总 2 条") &&
    (await page.locator("#inspector-title").textContent()).includes("center.rs"),
    "候选渲染关系保留中文标签，并显示折叠文件的两条真实来源");
  await page.locator('[data-legend-edge="candidate"]').click(); await settle();
  check((await page.locator('[data-relation-id="file-external"]').getAttribute("class")).includes("legend-matched") &&
    (await page.locator('[data-edge-id="file-external"]').getAttribute("class")).includes("edge-candidate") &&
    await page.locator("#relation-panel").isVisible(),
    "候选图例突出渲染边，同时保留当前关系详情");
  await page.locator("#show-candidates").uncheck(); await settle();
  check(await page.locator("#relation-panel").isHidden() &&
    await page.locator(".graph-node.edge-endpoint").count() === 0 &&
    (await page.locator("#inspector-title").textContent()).includes("unrelated_fn") &&
    await page.locator("#note-title").inputValue() === "面板开合测试草稿" &&
    await page.locator("#note-body").inputValue() === "最大化、固定、空白关闭不能丢失这段未保存正文。",
    "关闭候选过滤会清除所选候选边和详情，恢复原节点及未保存草稿");
  await page.locator("#show-candidates").check();
  await page.locator('[data-legend-edge="candidate"]').click(); await settle();
  await selectRenderEdge();
  await page.locator('#node-list .node-item[data-node-id="center"] .expand-button').click(); await settle();
  check(await page.locator('[data-edge-hit="file-external"]').count() === 1 &&
    (await page.locator("#inspector-title").textContent()).includes("center_work") &&
    (await page.locator(".relation-summary").textContent()).includes("汇总 1 条") &&
    await page.locator(".relation-original-item").count() === 1 &&
    (await page.locator("#relation-content").textContent()).includes("合成组件渲染来源"),
    "展开投影文件保留所选边 ID，立即更新真实端点和汇总来源数量");
  await page.screenshot({ path: screenshots + "/edge-relation-projection.png", fullPage: true });
  await page.evaluate(edges => { window.__ATLAS_TEST__.state.graph.edges = edges; window.__ATLAS_TEST__.pushState(); }, originalEdges);
  await settle();
  check(await page.locator("#note-title").inputValue() === "面板开合测试草稿" &&
    await page.evaluate(saved => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes) === saved &&
      !window.__ATLAS_TEST__.messages.some(message => message.type === "save-note"), savedNotes),
    "关系筛选、图例和投影刷新均不提交或覆盖节点笔记");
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
  const rootPackageBefore = { ids: await ids(), view: await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view)) };
  check(rootPackageBefore.view.focusedNode === "pkg" && JSON.stringify(rootPackageBefore.view.expanded) === JSON.stringify(["pkg"]) &&
    rootPackageBefore.view.filters.includes("scope-path:") && ["pkg", "lib", "unrelated"].every(id => rootPackageBefore.ids.includes(id)) &&
    !rootPackageBefore.ids.includes("peer"),
    "项目根包空路径保存真实包根并先展开直属 target；保留阅读路径不会使其他文件越层平铺");
  await command("path-file-compatible", null, "file-relations");
  check((await ids()).includes("center-entry") && !(await ids()).includes("peer") &&
    (await page.locator("#breadcrumbs").textContent()).includes("文件关系"), "旧文件命令继续只聚焦该文件并展开符号");
  await page.locator("#focus-back").click();
  assert.deepEqual((await ids()).slice().sort(), rootPackageBefore.ids.slice().sort(), "返回必须恢复包范围原有可见集合，不能重置或平铺");
  await page.locator("#save-view").click(); await includes(page, "toast-region", "视图与阅读路径已保存");
  const restoredPackage = await page.evaluate(() => structuredClone(window.__ATLAS_TEST__.state.workspace.view));
  assert.deepEqual(restoredPackage.expanded, rootPackageBefore.view.expanded);
  assert.deepEqual(restoredPackage.path, rootPackageBefore.view.path);
  check((await page.locator("#breadcrumbs").textContent()).includes("包关系") &&
    restoredPackage.focusedNode === rootPackageBefore.view.focusedNode && restoredPackage.selectedNode === rootPackageBefore.view.selectedNode &&
    ["scope:path-relations", "scope-kind:package", "scope-path:"].every(filter => restoredPackage.filters.includes(filter)),
    "从文件聚焦返回恢复相同包根、范围、折叠层级、阅读节点与路径");
  await page.locator('[data-expand-node="lib"]').click();
  const expandedPackage = await ids();
  check(["center", "peer", "package-only", "unrelated"].every(id => expandedPackage.includes(id)) &&
    !expandedPackage.includes("center-entry") && !expandedPackage.includes("center-work") &&
    (await page.locator("#breadcrumbs").textContent()).includes("包关系"),
    "恢复包范围后明确展开 target 才显示其文件，文件符号仍保持下一层折叠");
  await page.locator('[data-expand-node="lib"]').click();
  assert.deepEqual((await ids()).slice().sort(), rootPackageBefore.ids.slice().sort());
  await page.locator('.graph-node[data-node-id="caller"] .node-box').click();
  await includes(page, "inspector-title", "caller.rs");
  await page.locator('[data-inspector="notes"]').click();
  check(await page.locator("#note-body").inputValue() === "目录范围内保留 B 的未保存理解。" &&
    await page.evaluate(saved => JSON.stringify(window.__ATLAS_TEST__.state.workspace.notes) === saved &&
      !window.__ATLAS_TEST__.messages.some(message => ["save-note", "migrate-note"].includes(message.type)), savedNotes),
    "包层级展开、折叠和文件聚焦往返均保留邻居草稿及原保存绑定");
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
  check(await page.locator("#guide-recommended-tab").getAttribute("aria-selected") === "true" &&
    (await page.locator("#guide-start-label").textContent()).includes("center.rs"),
    "合并底栏以当前文件打开代码阅读向导，默认提供推荐路线");
  await page.locator(".guide-route-card").first().click();
  const guidedPath = await page.locator("#reading-path .path-step").evaluateAll(nodes => nodes.map(node => node.dataset.nodeId));
  check(guidedPath.length >= 2 && !guidedPath.includes("center") &&
    guidedPath.some(id => ["center-entry", "center-work"].includes(id)),
    "文件推荐选取真实函数调用步骤，不把文件包含关系作为调用路线");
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
      const payload = message.payload, fromAnalysis = message.type === "save-analysis-note";
      const node = memory.state.graph.nodes.find(n => n.id === payload.nodeId);
      const analysis = fromAnalysis ? memory.state.workspace.analyses.find(item => item.id === payload.analysisId) : null;
      if (fromAnalysis && (["nodeId", "noteId", "anchor", "anchors"].some(key => Object.hasOwn(payload, key)) ||
        payload.status !== "draft" || !Number.isInteger(payload.sourceIndex) || !analysis?.anchors[payload.sourceIndex])) {
        throw new Error("save-analysis-note 必须只按解读索引取原锚点");
      }
      const anchor = fromAnalysis ? analysis.anchors[payload.sourceIndex] : node.source;
      let note = memory.state.workspace.notes.find(n => n.id === payload.noteId);
      if (!note) {
        note = { id: "fixture-note-" + memory.state.workspace.notes.length, title: "", author: "", scope: payload.scope,
          status: "", tags: [], revisions: [], bindings: [], createdAt: payload.createdAt, updatedAt: payload.createdAt };
        memory.state.workspace.notes.push(note);
      }
      note.title = payload.title; note.author = payload.author; note.status = payload.status; note.tags = payload.tags;
      note.updatedAt = payload.createdAt;
      const rev = { id: "fixture-rev-" + note.revisions.length, body: payload.body, createdAt: payload.createdAt, origin: fromAnalysis ? "ai-analysis:" + analysis.id : "manual" };
      note.revisions.push(rev);
      note.bindings.push({ id: "fixture-binding-" + note.bindings.length, anchor: copy(anchor), revisionId: rev.id,
        migratedFrom: null, confirmedAt: payload.createdAt });
      memory.state.workspace.revision++;
      if (fromAnalysis) {
        const savedState = { ...memory.state, createdNoteId: note.id };
        emit({ requestId: null, type: "state", ok: true, data: copy(savedState) });
        respond(message, savedState);
      } else stateResponse(message);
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
        const sourceBound = new Set(["select-node", "search-source", "open-source", "semantic", "expand-dependency", "save-note", "migrate-note", "save-reading", "save-view", "ai-request", "overview-request"]);
        if (!["ready", "get-ai-config", "save-ai-config"].includes(message.type) && payload.projectId !== memory.state.workspace.config.projectId ||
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
          case "ready":
            if (payload.projectId && memory.state.status === "stale") memory.state.status = "partial";
            stateResponse(message); break;
          case "file-focus-applied":
            if (memory.state.pendingFileFocus?.commandId === payload.commandId) memory.state.pendingFileFocus = null;
            respond(message, { projectId: payload.projectId, status: "acknowledged" }); break;
          case "refresh":
            if (memory.state.status === "stale") memory.state.status = "partial";
            stateResponse(message); break;
          case "search-source":
            respond(message,{ read:payload.ids.length, skipped:0, hits:payload.ids.includes("file1") ?
              [{id:"file1",line:87,snippet:"fn only_deep() {}"}] : [] });
            break;
          case "select-node": {
            const node = memory.state.graph.nodes.find(n => n.id === payload.nodeId);
            const data = { node, source: { text: node?.source?.excerpt || "", path: node?.source?.path || "",
              range: node?.source?.range, available: Boolean(node?.source), historical: false },
              notes: memory.state.workspace.notes, analyses: memory.state.workspace.analyses };
            if (node?.id === "file1" && node.source?.path === "backend/src/modules/agent/application/access.rs")
              data.source.text = "\n".repeat(86)+"fn only_deep() {}";
            if (memory.stalePreviewNext) {
              memory.stalePreviewNext = false; memory.state.status = "stale"; memory.pushState();
              data.source.available = false; data.source.historical = true;
            }
            if (memory.holdSelect) memory.pendingSelect.push({ message, data });
            else respond(message, data);
            break;
          }
          case "save-note":
          case "save-analysis-note":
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
          case "get-ai-config":
          case "save-ai-config": {
            const saving = message.type === "save-ai-config";
            if (saving) {
              memory.globalConfig = copy(payload.ai);
              memory.state.workspace.config.ai = copy(payload.ai);
              if (payload.secretValue) memory.secretSet = true;
            }
            const ai = copy(memory.globalConfig || memory.state.workspace.config.ai);
            const apiSecretSet = memory.secretSet || memory.state.capabilities.apiSecretSet === true;
            memory.state.capabilities.backend = ai.mode;
            memory.state.capabilities.apiSecretSet = apiSecretSet;
            const configReady = ai.mode !== "disabled" && Boolean(ai.endpoint && ai.model && apiSecretSet);
            const overviewConfig = { configReady, configurationMessage: configReady ? "" : "请配置 Atlas 独立 API 并保存密钥。" };
            if (memory.state.overview) Object.assign(memory.state.overview, overviewConfig);
            respond(message, { globalAiUpdate: { scope: "global", config: ai, configurationSaved: true,
              secretUpdated: saving && Boolean(payload.secretValue), apiSecretSet, overviewConfig },
              capabilities: copy(memory.state.capabilities) });
            break;
          }
          case "save-config":
            memory.state.workspace.config = copy(payload.config); memory.state.workspace.revision++;
            if (payload.analysisOnly !== true) memory.globalConfig = copy(payload.config.ai);
            if (payload.secretValue) memory.secretSet = true;
            memory.state.capabilities.backend = payload.config.ai.mode;
            memory.state.capabilities.apiSecretSet = memory.secretSet || memory.state.capabilities.apiSecretSet === true;
            if (memory.state.overview) {
              const ai = payload.config.ai;
              memory.state.overview.configReady = ai.mode !== "disabled" && Boolean(ai.endpoint && ai.model && memory.secretSet);
              memory.state.overview.configurationMessage = memory.state.overview.configReady ? "" : "请配置 Atlas 独立 API 并保存密钥。";
            }
            respond(message, { ...memory.state,
              globalAiUpdate: { scope: "global", config: copy(memory.globalConfig || payload.config.ai), configurationSaved: true,
                secretUpdated: Boolean(payload.secretValue), apiSecretSet: memory.state.capabilities.apiSecretSet,
                overviewConfig: memory.state.overview ? { configReady: memory.state.overview.configReady,
                  configurationMessage: memory.state.overview.configurationMessage } : {} },
              settingsSave: { configurationSaved: true, analysisSaved: true, globalModelSaved: true,
                secretUpdated: Boolean(payload.secretValue), refreshCompleted: true } }); break;
          case "set-secret":
            memory.secretSet = true;
            if (memory.state.overview) {
              const ai = memory.state.workspace.config.ai;
              memory.state.overview.configReady = ai.mode !== "disabled" && Boolean(ai.endpoint && ai.model);
              memory.state.overview.configurationMessage = memory.state.overview.configReady ? "" : "请配置 Atlas 独立 API。";
            }
            respond(message, { stored: true, ...(memory.state.overview ? { overview: memory.state.overview } : {}) }); break;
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
          case "overview-request": {
            const request = { id: "overview-fixture-" + memory.state.workspace.requests.length,
              projectId: memory.state.projectId, kind: "project-architecture", question: "生成项目架构图",
              graphSnapshotId: memory.state.graph.snapshotId, createdAt: payload.createdAt, resultId: null,
              anchors: memory.state.graph.nodes.filter(node => ["build", "write", "model"].includes(node.id)).map(node => copy(node.source)),
              status: memory.requireApiAuthorization ? "pending" : "streaming", error: null, apiAuthorization: null };
            if (memory.requireApiAuthorization) {
              request.apiAuthorization = { configFingerprint: "fixture-overview-config" };
              request.error = "需要为独立 API 域名授权。";
            }
            memory.state.workspace.requests.push(request);
            memory.state.overview = { ...memory.state.overview, requestId: request.id };
            respond(message, { projectId: memory.state.projectId, request, overview: memory.state.overview,
              delivery: memory.requireApiAuthorization ? "permission-required" : "streaming" });
            break;
          }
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
    process.env.ATLAS_UI_ONLY === "module-expansion" ? makeModuleExpansionFixture() :
    process.env.ATLAS_UI_ONLY === "language-scope" ? makeLanguageScopeFixture() :
    process.env.ATLAS_UI_ONLY === "hierarchy" ? makeHierarchyFixture() :
    process.env.ATLAS_UI_ONLY === "multi-select" ? makeMultiSelectFixture() :
    process.env.ATLAS_UI_ONLY === "settings-save" ? makeSettingsSaveFixture() :
    process.env.ATLAS_UI_ONLY === "agent-results" ? makeAgentResultFixture() :
    process.env.ATLAS_UI_ONLY === "ai-scope" ? makeAiScopeFixture() :
    process.env.ATLAS_UI_ONLY === "demand-catalog" ? makeDemandCatalogFixture() :
    ["analysis-lifecycle", "no-graph-recovery", "directory-task", "banner-notices", "archive-status"].includes(process.env.ATLAS_UI_ONLY) ? makeAnalysisLifecycleFixture() :
    process.env.ATLAS_UI_ONLY === "search" ? makeSearchFixture() :
    process.env.ATLAS_UI_ONLY === "analysis-budgets" ? makeAnalysisBudgetFixture() :
    ["reading-guide", "project-tour", "explore", "reading-history"].includes(process.env.ATLAS_UI_ONLY) ? makeReadingGuideFixture() :
    ["source-comments","label-fit"].includes(process.env.ATLAS_UI_ONLY) ? makeSourceCommentsFixture() :
    process.env.ATLAS_UI_ONLY === "nav-icons" ? makeNavigationIconsFixture() :
    ["node-context", "canvas-detail"].includes(process.env.ATLAS_UI_ONLY) ? makeNodeContextFixture() :
    process.env.ATLAS_UI_ONLY === "api-permissions" ? makeApiPermissionFixture() :
    ["stream-preview", "stream-terminal"].includes(process.env.ATLAS_UI_ONLY) ? makeStreamingFixture() :
    ["analysis-notes", "analysis-notes-library"].includes(process.env.ATLAS_UI_ONLY) ? makeAnalysisNoteFixture() :
    process.env.ATLAS_UI_ONLY === "external-users" ? makeExternalUsersFixture() :
    ["overview", "overview-config"].includes(process.env.ATLAS_UI_ONLY) ? makeOverviewFixture() :
    ["overview-cached", "coverage-boundary"].includes(process.env.ATLAS_UI_ONLY) ? makeOverviewFixture(true) :
    process.env.ATLAS_UI_ONLY === "overview-progress" ? makeOverviewProgressFixture() :
    process.env.ATLAS_UI_ONLY === "path-focus" ? makePathFocusFixture() :
    ["focus-notes", "canvas-panel"].includes(process.env.ATLAS_UI_ONLY) ? makeFocusNotesFixture() :
    process.env.ATLAS_UI_ONLY === "file-command" ? makeFileCommandFixture() :
    ["file-focus", "node-menu", "node-actions", "source-nav"].includes(process.env.ATLAS_UI_ONLY) ? makeFileFocusFixture() : makeFixture());
  await page.goto(origin);
  if (["real-entry", "demand-catalog"].includes(process.env.ATLAS_UI_ONLY)) {
    await page.waitForFunction(() => document.getElementById("project-name").textContent === window.__ATLAS_TEST__.state.graph.project.name);
  } else await includes(page, "project-name", "atlas-ui-fixture");
  if (process.env.ATLAS_UI_ONLY === "real-entry") {
    await verifyRealEntry(page);
  } else if (process.env.ATLAS_UI_ONLY === "edge-alignment") {
    await verifyEdgeAlignment(page);
  } else if (process.env.ATLAS_UI_ONLY === "node-actions") {
    await verifyNodeActions(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "source-nav") {
    await verifySourceNavigation(page);
  } else if (process.env.ATLAS_UI_ONLY === "hierarchy") {
    await verifyHierarchy(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "multi-select") {
    await verifyMultiSelect(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "settings-save") {
    await verifySettingsSave(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "agent-results") {
    await verifyAgentResultFlow(page);
  } else if (process.env.ATLAS_UI_ONLY === "ai-scope") {
    await verifyAiScope(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "node-menu") {
    await verifyNodeMenu(page);
  } else if (process.env.ATLAS_UI_ONLY === "node-context") {
    await verifyNodeContext(page);
  } else if (process.env.ATLAS_UI_ONLY === "nav-icons") {
    await verifyNavigationIcons(page);
  } else if (process.env.ATLAS_UI_ONLY === "legend-overlay") {
    await verifyGraphLegendOverlay(page);
  } else if (process.env.ATLAS_UI_ONLY === "canvas-detail") {
    await verifyCanvasNodeDetail(page);
  } else if (process.env.ATLAS_UI_ONLY === "label-fit") {
    page.setDefaultTimeout(4500);
    const card = page.locator('.graph-node[data-node-id="alpha-auth"]');
    const comment = card.locator(".node-comment");
    const fits = () => card.evaluate(group => {
      const line = group.querySelector(".node-comment"), box = group.querySelector(".node-box");
      return line.textContent.endsWith("…") && line.getComputedTextLength() > 0 &&
        line.getComputedTextLength() <= box.width.baseVal.value - 28 &&
        group.getAttribute("aria-label").includes("支持明确的错误恢复和审计");
    });
    check(await fits(),"初次显示时长注释省略，完整内容可读取");
    await page.selectOption("#search-layout","tree");
    await page.locator("#directory-map").waitFor();
    await page.selectOption("#search-layout","graph");
    await comment.waitFor();
    check(await fits(),"目录聚合切回关系图，无需点击就按卡片宽度省略注释");
    const before = await comment.textContent();
    await card.screenshot({path:screenshots+"/atlas-label-before-click.png"});
    await card.locator(".node-box").click();
    check(await comment.textContent()===before,"点击节点前后省略一致");
    await page.selectOption("#explore-mode","impact");
    await page.locator("#explore-close").click();
    check(await fits(),"关闭阅读工具后首次绘制无需点击");
    await page.evaluate(()=>{ document.querySelector(".map-workspace").style.display="none"; });
    await page.selectOption("#node-density","compact");
    await page.selectOption("#node-density","original");
    await page.evaluate(()=>{ document.querySelector(".map-workspace").style.display=""; });
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    check(await fits(),"工作区由隐藏转为可见后重新测量");
    await page.evaluate(()=>window.__ATLAS_TEST__.applyTheme({dark:true,vars:{"--openidea-font-ui":"monospace"}}));
    check(await fits(),"宿主切换字体后省略宽度仍然正确");
    await card.screenshot({path:screenshots+"/atlas-label-fit.png"});
  } else if (process.env.ATLAS_UI_ONLY === "source-comments") {
    await verifySourceComments(page);
  } else if (process.env.ATLAS_UI_ONLY === "module-expansion") {
    await verifyModuleExpansion(page);
  } else if (process.env.ATLAS_UI_ONLY === "language-scope") {
    await verifyLanguageScope(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "demand-catalog") {
    await verifyDemandCatalog(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "no-graph-recovery") {
    await verifyNoGraphRecovery(page, check);
  } else if (process.env.ATLAS_UI_ONLY === "directory-task") {
    await verifyDirectoryTask(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "archive-status") {
    await verifyArchiveStatus(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "banner-notices") {
    await verifyBannerNotices(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "analysis-lifecycle") {
    await verifyAnalysisLifecycle(page, check);
  } else if (process.env.ATLAS_UI_ONLY === "analysis-budgets") {
    await verifyAnalysisBudgets(page, { check, includes, screenshots });
  } else if (process.env.ATLAS_UI_ONLY === "search") {
    await verifySearch(page,check,screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "reading-history") {
    page.setDefaultTimeout(4500);
    const id = key => page.locator("#" + key), tab = key => page.locator('[data-tab="' + key + '"]');
    const entry = page.locator('.graph-node[data-node-id="guide-entry"]');
    const title = () => id("inspector-title").textContent();
    const contextHandled = locator => locator.evaluate(el =>
      !el.dispatchEvent(new MouseEvent("contextmenu", { bubbles:true, cancelable:true, button:2, clientX:80, clientY:70 })));
    const initial = await page.evaluate(() => [location.href,history.length]);
    check(await contextHandled(tab("map")) && await id("reading-prev").isDisabled() &&
      await id("reading-next").isDisabled(), "标签栏右键拦截 WebView 菜单，没有阅读历史时禁用返回与前进");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Alt+ArrowLeft");
    check(await id("reading-menu").isHidden() && await id("map-panel").isVisible(), "历史起点后退保留当前画面");
    await entry.dispatchEvent("click", { detail:0 });
    check(await title() === "handle_order", "点击节点新增阅读历史");
    await tab("map").click({button:"right"});
    await id("reading-prev").click();
    check(await title() === "create_order" && await id("reading-menu").isHidden(), "右键返回显示上一个节点的源码");
    await page.keyboard.press("Alt+ArrowRight");
    check(await title() === "handle_order", "Alt+右键前进到下一节点");
    await tab("records").click();
    await tab("overview").click();
    await page.keyboard.press("Alt+ArrowLeft");
    check(await id("records-panel").isVisible(), "跨页签返回阅读记录");
    const sideClick = button => page.evaluate(button => ["mousedown","mouseup","auxclick"].every(type =>
      !document.body.dispatchEvent(new MouseEvent(type, { button, bubbles:true, cancelable:true }))), button);
    check(await sideClick(3) && await id("map-panel").isVisible() && await title() === "handle_order",
      "鼠标后退侧键只执行一次并保留源码节点");
    check(await sideClick(4) && await id("records-panel").isVisible(), "鼠标前进侧键恢复页签");
    await tab("map").click();
    check(await id("history-next").isDisabled(), "新阅读分支清除前进历史");
    check(await contextHandled(entry) && await id("node-context-menu").isVisible() && await id("reading-menu").isHidden(),
      "节点保留专用右键菜单");
    await page.keyboard.press("Escape");
    check(!await contextHandled(id("node-search")), "输入框保留原生编辑菜单");
    const after = await page.evaluate(() => [location.href,history.length]);
    check(initial.join() === after.join(), "阅读历史不会导航 WebView 或增加浏览器历史");
    for (const width of [1360, 840, 480]) {
      await page.setViewportSize({width,height:900});
      await id("explore-mode").selectOption("batch");
      const fits = await page.evaluate(() => {
        const canvas = document.createElement("canvas").getContext("2d");
        return [...document.querySelectorAll(".map-subbar-actions select,#reset-map,#focus-back")].every(el => {
          const box = el.getBoundingClientRect(), style = getComputedStyle(el);
          if (box.left < 0 || box.right > innerWidth || !box.width) return false;
          if (el.tagName !== "SELECT") return true;
          canvas.font = style.font;
          const available = el.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
          return parseFloat(style.paddingRight) >= 30 &&
            [...el.options].every(option => canvas.measureText(option.text).width <= available + 1);
        });
      });
      check(fits, width + "px 宽度下所有下拉选项与箭头互不遮挡，返回与重置视角可见");
      await id("explore-mode").selectOption("trace");
      await page.locator(".map-subbar").screenshot({path:screenshots+"/reading-toolbar-"+width+".png"});
    }
  } else if (process.env.ATLAS_UI_ONLY === "explore") {
    page.setDefaultTimeout(4500);
    const id = key => page.locator("#" + key), mode = name => id("explore-mode").selectOption(name);
    const graphNode = name => page.locator('.graph-node[data-node-id="guide-' + name + '"]');
    const board = id("explore-board");
    await page.evaluate(() => {
      const m = window.__ATLAS_TEST__;
      m.state.workspace.config.ai.mode = "host-agent"; m.state.workspace.config.ai.providerId = "mock";
      m.state.graph.nodes.find(n=>n.id==="guide-service").source.excerpt = "fn create_order(input: Order) { let data = input; save(data); }";
      m.pushState(); window.dispatchEvent(new Event("focus"));
    });
    await mode("focus");
    check(await page.locator(".graph-node.reading-dim").count() > 0, "专注阅读淡化无关节点");
    await id("focus-hide").check();
    check(await page.locator(".graph-node").count() === 4, "专注模式仅保留一层静态关系");
    await mode("impact");
    check((await board.textContent()).includes("handle_order"), "修改影响定位调用者");
    await board.locator('[data-explore-node="guide-entry"]').click();
    await id("history-prev").click();
    check(await id("inspector-title").textContent() === "create_order", "历史后退恢复源码");
    await id("history-next").click();
    check(await id("inspector-title").textContent() === "handle_order", "历史前进恢复源码");
    await mode("flow"); await board.locator("button").first().click();
    check(await board.locator(".flow-main").count() === 4 && await board.locator(".flow-branches").count() > 0,
      "独立流程画布展示主干与真实旁支");
    await board.locator('[data-explore-node="guide-service"]').click();
    await board.locator(".flow-branches summary").first().click();
    await page.screenshot({path:screenshots+"/reading-flow.png"});
    await mode("trace"); await id("trace-field").fill("input"); await id("trace-field").press("Enter");
    check((await board.textContent()).includes("input → data"), "追踪局部赋值");
    await mode("ask"); await id("project-question").fill("订单保存在哪里"); await id("project-question").press("Enter");
    check((await board.textContent()).includes("repository.rs"), "中文业务问题找到匹配源码");
    await id("explore-close").click();
    await id("node-density").selectOption("auto"); await id("zoom-fit").click();
    await board.waitFor({state:"visible"});
    check((await board.textContent()).includes("语义缩放"), "缩小后按层次聚合");
    await id("node-density").selectOption("original");
    await graphNode("entry").dispatchEvent("click",{ctrlKey:true,detail:0});
    await mode("groups"); await id("group-name").fill("订单业务"); await id("group-add").click();
    await id("group-list").getByText("折叠").click();
    check(await page.locator(".folded-member").count() === 1, "彩色分组折叠");
    await id("save-view").click();
    check(await page.evaluate(()=>window.__ATLAS_TEST__.state.workspace.view.filters.some(s=>s.startsWith("atlas-groups-v1:"))), "分组写入项目视图");
    await id("group-list").getByText("解散").click();
    await id("restore-view").click(); await mode("groups");
    check(await page.locator(".folded-member").count() === 1, "恢复视图还原分组和折叠状态");
    await id("group-list").getByText("展开").click(); await id("group-list").getByText(/订单业务/).click();
    await mode("batch");
    check((await id("batch-count").textContent()).includes("2 个"), "整组选择进入批量解读");
    await id("batch-submit").click();
    await page.waitForFunction(()=>window.__ATLAS_TEST__.state.workspace.requests.some(r=>r.question.startsWith("[Atlas 节点职责")));
    await page.evaluate(()=>{
      const m=window.__ATLAS_TEST__, r=m.state.workspace.requests.at(-1);
      r.status="completed"; r.resultId="batch-demo";
      m.state.workspace.analyses.push({id:r.resultId,requestId:r.id,kind:r.kind,title:"订单流程",graphSnapshotId:r.graphSnapshotId,
        status:"saved",anchors:r.anchors,markdown:"@1 提交订单\n@2 接收请求\n@atlas flow 2,1",createdAt:r.createdAt});
      m.pushState();
    });
    await page.waitForFunction(()=>document.getElementById("batch-count").textContent.includes("已缓存 2"));
    check(await id("batch-submit").isDisabled() && await page.locator(".ai-flow .explore-card").count() === 2,
      "解读缓存命中且模型指定的阅读卡片可见");
    await page.locator(".ai-flow").scrollIntoViewIfNeeded();
    await page.screenshot({path:screenshots+"/reading-ai.png"});
  } else if (process.env.ATLAS_UI_ONLY === "project-tour") {
    await page.locator('[data-tab="overview"]').click();
    const entry = page.locator('#tour-starts [data-node-id="guide-entry"]');
    check(await entry.isVisible() && await page.locator("#tour-modules button").count() > 0, "导读提供真实模块和源码入口");
    check((await page.locator("#tour-intro").textContent()).includes("订单"), "导读给出标注推测的项目主题");
    await page.locator('[data-overview-action="local"]').click();
    check((await page.locator(".architecture-local").textContent()).includes("repository.rs"), "无模型时可按源码证据查看本地跨文件依赖");
    await page.screenshot({ path: screenshots + "/project-tour.png" });
    const initialViewport = page.viewportSize();
    await page.setViewportSize({ width: 480, height: 780 });
    check(await page.locator(".project-tour").evaluate(node => node.scrollWidth <= node.clientWidth + 1),
      "窄窗口导读自动换列");
    await page.setViewportSize(initialViewport);
    await entry.click();
    const route = page.locator("#business-routes button").first();
    check((await route.textContent()).includes("sqlx"), "订单入口的主分支追踪到外部调用");
    await route.click();
    check(await page.locator("#reading-path .path-step").count() === 4, "入口、服务、存储和外部调用按实际边串联");
    await page.locator("#flow-next").click();
    check((await page.locator("#guide-step-role").textContent()).includes("create_order") &&
      (await page.locator("#guide-step-evidence").textContent()).includes("repository::save"), "逐步阅读展示签名和相邻证据");
    check(await page.locator("#node-density").inputValue() === "semantic" &&
      parseInt(await page.locator("#zoom-label").textContent(), 10) >= 85, "业务分支使用可读缩放并显示职责");
    await page.screenshot({ path: screenshots + "/business-route.png" });
    const service = page.locator('.graph-node[data-node-id="guide-service"]');
    for (const mode of ["semantic", "detail", "compact", "original"]) {
      await page.locator("#node-density").selectOption(mode);
      check(await service.locator(".node-role").count() === Number(["semantic", "detail"].includes(mode)) &&
        await service.getAttribute("aria-pressed") === "true", "切换节点信息保留选区 · " + mode);
      if (mode === "detail") check((await service.locator("title").textContent()).includes("pub fn create_order"), "详细模式显示完整函数签名");
    }
    check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(m => ["ai-request", "overview-request", "analyze-project"].includes(m.type))), "导读与流程不隐式请求模型或全项目分析");
  } else if (process.env.ATLAS_UI_ONLY === "reading-guide") {
    await verifyReadingGuide(page, check);
  } else if (process.env.ATLAS_UI_ONLY === "markdown") {
    await verifyMarkdownPreview(page);
  } else if (process.env.ATLAS_UI_ONLY === "coverage-boundary") {
    await verifyCoverageBoundary(page, check, screenshots);
  } else if (process.env.ATLAS_UI_ONLY === "overview-progress") {
    await verifyOverviewProgressState(page);
  } else if (["overview", "overview-cached", "overview-config"].includes(process.env.ATLAS_UI_ONLY)) {
    await verifyProjectOverview(page, process.env.ATLAS_UI_ONLY === "overview-cached", process.env.ATLAS_UI_ONLY === "overview-config");
  } else if (process.env.ATLAS_UI_ONLY === "external-users") {
    await verifyExternalUsers(page);
  } else if (["analysis-notes", "analysis-notes-library"].includes(process.env.ATLAS_UI_ONLY)) {
    await verifyAnalysisNotes(page, process.env.ATLAS_UI_ONLY === "analysis-notes-library");
  } else if (process.env.ATLAS_UI_ONLY === "stream-terminal") {
    await verifyTerminalStreamReplay(page);
  } else if (process.env.ATLAS_UI_ONLY === "stream-preview") {
    await verifyStreamingPreview(page);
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
  // 前续用例可能修改 viewport；拖动分栏只在桌面网格布局下验证。
  await page.setViewportSize({ width: 1360, height: 900 });
  const noOverlap = () => page.evaluate(() => {
    const info = document.querySelector("#graph-info").getBoundingClientRect();
    const legend = document.querySelector(".graph-legend").getBoundingClientRect();
    const viewport = document.querySelector("#graph-viewport").getBoundingClientRect();
    return info.bottom <= legend.top + .5 && legend.bottom <= viewport.top + .5;
  });
  check(await noOverlap(), "图例和统计分行占位，完整位于画布上方而不遮挡文字");
  const resizePanel = async (name, delta) => {
    const box = await page.locator("#" + name + "-splitter").boundingBox();
    check(Boolean(box), name + "分栏仅在其实际显示时允许拖动");
    await page.mouse.move(box.x + box.width / 2, box.y + Math.min(60, box.height / 2));
    await page.mouse.down(); await page.mouse.move(box.x + box.width / 2 + delta, box.y + Math.min(60, box.height / 2), { steps: 4 }); await page.mouse.up();
  };
  // 初始无选中节点时阅读栏会收起；先选中节点再验证阅读栏宽度。
  await page.locator('.node-item[data-node-id="index"] .node-select').click();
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
    await page.locator("#inspector-splitter").getAttribute("aria-valuenow") ===
      await page.locator("#inspector-splitter").getAttribute("aria-valuemax"),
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
    const arrow = document.querySelector('[data-edge-arrow="call"]');
    return { directed: onBoundary(path.getPointAtLength(0), box("build")) &&
      onBoundary(arrow.getPointAtLength(arrow.getTotalLength()), box("write")),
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
    return { snapshot: memory.state.graph.snapshotId, ready: memory.messages.filter(m => m.type === "ready").length,
      full: memory.messages.filter(m => m.type === "analyze-project").length,
      select: memory.messages.filter(m => m.type === "select-node").length };
  });
  await page.locator(".node-select").filter({ hasText: "build" }).click();
  await includes(page, "toast-region", "地图已更新");
  await page.locator("#source-notice").waitFor({ state: "hidden" });
  check(await page.evaluate(before => {
    const memory = window.__ATLAS_TEST__;
    return memory.state.graph.snapshotId === before.snapshot &&
      memory.messages.filter(m => m.type === "ready").length === before.ready + 1 &&
      memory.messages.filter(m => m.type === "analyze-project").length === before.full &&
      memory.messages.filter(m => m.type === "select-node").length === before.select + 2;
  }, staleSelectionBefore), "同内容保存使地图脏时仅重新取得当前范围，不全量分析，同snapshot仍重新读取预览");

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
  check(await page.locator("#guide-recommended-tab").getAttribute("aria-selected") === "true" &&
    (await page.locator("#path-count").textContent()) === "0",
    "节点打开推荐向导，尚未选路线时不隐式追加步骤");
  await page.locator("#guide-custom-tab").click();
  await page.locator("#path-source").fill("build");
  await page.locator('#path-source-results [data-node-id="build"]').click();
  await page.locator("#path-target").fill("atlas_ui_fixture::write");
  await page.locator('#path-target-results [data-node-id="write"]').click();
  await page.locator("#find-path").click();
  check((await page.locator("#path-count").textContent()) === "2", "明确选择起终点后依据候选证据生成有向调用路线");
  check((await page.locator("#reading-path").textContent()).includes("候选"), "候选路径明确标注");
  await page.locator("#show-candidates").uncheck();
  await page.locator("#find-path").click();
  await includes(page, "guide-status", "未找到");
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
  await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
  check(await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.providerId === "codex" &&
    !window.__ATLAS_TEST__.messages.some(message => message.type === "ai-request")),
    "内置提供方ID可明确保存，保存配置不自动发送模型请求");
  await page.locator("#ai-question").fill("检查当前源码的设计，不自动改写文件");
  const staleAiBefore = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__; memory.staleNext = "ai-request";
    return { ready: memory.messages.filter(m => m.type === "ready").length,
      full: memory.messages.filter(m => m.type === "analyze-project").length,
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
      return memory.messages.filter(m => m.type === "ready").length === before.ready + 1 &&
        memory.messages.filter(m => m.type === "analyze-project").length === before.full &&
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
  // 路线生成属于自定义模式；先显示真实控件，再检查主题与统一尺寸。
  if (!await page.locator("#path-panel").evaluate(panel => panel.open)) await page.locator("#path-panel > summary").click();
  await page.locator("#guide-custom-tab").click();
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
  await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
  await page.locator("#settings-open").click();
  await page.locator("#config-secret-value").fill("test-not-real-key");
  await page.locator("#save-config").click();
  await page.waitForFunction(() => document.getElementById("settings-status").dataset.state === "success"); await page.locator("#settings-dialog [data-close-dialog]").click();
  check((await page.locator("#config-secret-value").inputValue()) === "", "密钥成功提交后清空输入");
  check(await page.evaluate(() => !JSON.stringify(window.__ATLAS_TEST__.state.workspace.config).includes("test-not-real-key")), "密钥不进入项目配置");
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
    const actualGraph = JSON.parse(await readFile(process.env.ATLAS_REAL_GRAPH, "utf8"));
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
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
}
