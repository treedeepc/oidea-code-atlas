import { makeFixture } from "./ui-fixture.js";

/** 合成目录/源码状态；不读取、写入或修改用户正在运行的 IDE。 */
export function makeLanguageScopeFixture() {
  const fixture = makeFixture(), prototype = fixture.graph.nodes.find(node => node.id === "build");
  const source = (path, kind = "file", symbol = path) => ({ ...prototype.source, path, kind, symbol });
  const node = (id, name, kind, parentId, path, loaded = false, external = false) => ({
    ...prototype, id, name, kind, parentId, qualifiedName: path, external, entryPoint: false,
    signature: "", documentation: "", summary: "合成语言范围回归夹具",
    packageId: external ? fixture.graph.packages[1].id : fixture.graph.packages[0].id,
    source: loaded ? source(path, kind, name) : null,
    pendingSource: !loaded && ["directory", "file"].includes(kind) ? { path, kind } : null
  });
  const nodes = [
    node("root", fixture.graph.project.name, "project", null, ""),
    node("language-src", "src", "directory", "root", "src"),
    node("language-main-rs", "main.rs", "file", "language-src", "src/main.rs"),
    node("language-model-rs", "model.rs", "file", "language-src", "src/model.rs"),
    node("language-web", "web", "directory", "root", "web"),
    node("language-main-js", "main.js", "file", "language-web", "web/main.js", true),
    node("language-main-fn", "startApp", "function", "language-main-js", "web/main.js", true),
    node("language-helper-js", "helper.mjs", "file", "language-web", "web/helper.mjs", true),
    node("language-tools", "tools", "directory", "root", "tools"),
    node("language-caller-ts", "caller.ts", "file", "language-tools", "tools/caller.ts", true),
    node("language-caller-fn", "launch", "function", "language-caller-ts", "tools/caller.ts", true),
    node("language-dep", "external-theme", "package", "root", "", false, true),
    node("language-external-css", "theme.css", "file", "language-dep", "/test/cache/external-theme/theme.css", true, true)
  ];
  // 已完成本层目录发现时宿主会清除 pendingSource；qualifiedName 仍可用于范围判断。
  nodes.find(node => node.id === "language-web").pendingSource = null;
  fixture.graph.nodes = nodes;
  fixture.graph.edges = nodes.filter(node => node.parentId).map(node => ({
    id: "language-contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "合成语言测试的目录包含", conditions: []
  }));
  fixture.graph.edges.push({
    id: "language-upstream", from: "language-caller-fn", to: "language-main-fn", kind: "calls",
    confidence: "confirmed", evidence: "范围外 TypeScript 调用方引用 web 中的 JavaScript", conditions: []
  });
  fixture.graph.coverage = { filesDiscovered: 5, filesAnalyzed: 3, truncated: false, errors: [],
    limitations: ["合成 UI 测试：src 文件只有目录记录，源码尚未载入。"] };
  fixture.analysisMode = "on-demand";
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: null, focusedNode: null,
    expanded: ["root", "language-src", "language-web", "language-tools", "language-dep"],
    filters: ["layout:compact-v2"], pinned: [], hidden: [], path: [], nodePositions: {} };
  return fixture;
}

export async function verifyLanguageScope(page, check, screenshots) {
  const badge = page.locator("#brand-language");
  const expectBadge = async (caption, fragments, description) => {
    try {
      await page.waitForFunction(({ caption, fragments }) => {
        const badge = document.getElementById("brand-language");
        return badge?.textContent === caption && fragments.every(value => badge.title.includes(value));
      }, { caption, fragments }, { timeout: 7000 });
    } catch (error) {
      await page.screenshot({ path: screenshots + "/language-scope-failure.png", fullPage: true });
      const actual = await badge.evaluate(node => ({ caption: node.textContent, tooltip: node.title }));
      throw new Error(description + "；实际：" + JSON.stringify(actual), { cause: error });
    }
    check(true, description);
  };
  const project = () => expectBadge("JavaScript · Rust",
    ["项目已发现源码", "已载入 3 个 · 待解析 2 个", "JavaScript：2 个", "Rust：2 个", "TypeScript：1 个"],
    "项目徽标统计已发现的混合语言与待解析文件");
  const focus = async id => {
    await page.locator('.node-item[data-node-id="' + id + '"] .node-select').click();
    await page.locator("#focus-node").click();
  };

  await project();
  check(!(await badge.getAttribute("title")).includes("CSS："), "项目语言统计排除可见外库 CSS 文件");
  await page.screenshot({ path: screenshots + "/language-scope-project.png", fullPage: true });

  await focus("language-src");
  await expectBadge("Rust", ["当前目录：src", "已载入 0 个 · 待解析 2 个", "Rust：2 个（100.0%）"],
    "聚焦 src 目录时只按待解析 .rs 文件显示 Rust");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["analyze-scope", "analyze-project"].includes(message.type))), "查看目录语言不会隐式发起源码解析");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.nodes.find(node => node.id === "language-src").pendingSource = null;
    memory.pushState();
  });
  await expectBadge("Rust", ["当前目录：src", "已载入 0 个 · 待解析 2 个"],
    "目录完成本层发现并清除 pendingSource 后，qualifiedName 保持正确范围");
  await page.screenshot({ path: screenshots + "/language-scope-rust-pending.png", fullPage: true });

  await page.locator("#breadcrumbs button").click();
  await focus("language-web");
  await expectBadge("JavaScript", ["当前目录：web", "已载入 2 个 · 待解析 0 个", "JavaScript：2 个（100.0%）"],
    "切换 web 目录后显示 JavaScript，不沿用 src 的 Rust 徽标");
  await page.locator("#focus-back").click();
  await project();
  check(!(await badge.getAttribute("title")).includes("当前目录"), "返回项目地图恢复项目语言范围");

  await page.locator('.node-item[data-node-id="language-web"] .expand-button').click();
  await focus("language-main-js");
  await expectBadge("JavaScript", ["当前文件：main.js", "已载入 1 个 · 待解析 0 个", "JavaScript：1 个（100.0%）"],
    "聚焦 main.js 只统计中心文件，不重复计数函数或相邻文件");
  const caller = page.locator('.graph-node[data-node-id="language-caller-ts"] .node-box');
  await caller.waitFor({ state: "visible" });
  await caller.click();
  await page.waitForFunction(() => document.getElementById("inspector-title").textContent.includes("caller.ts"));
  await expectBadge("JavaScript", ["当前文件：main.js", "已载入 1 个 · 待解析 0 个"],
    "阅读范围外 TypeScript 调用方时语言徽标仍属于 JavaScript 中心文件");

  // 通过既有宿主通知契约切换为 web 目录关系；代表文件不能把范围缩成单文件。
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, node = memory.state.graph.nodes.find(node => node.id === "language-main-js");
    const pending = { commandId: "language-scope-directory", nodeId: node.id, focusMode: "path-relations",
      projectId: memory.state.projectId, snapshotId: memory.state.graph.snapshotId,
      analysisScope: { kind: "directory", path: "web", label: "web" } };
    memory.state.pendingFileFocus = pending;
    const packet = structuredClone(memory.state);
    memory.emit({ requestId: null, type: "select-node", ok: true, data: { ...pending, node: structuredClone(node) } });
    memory.emit({ requestId: null, type: "state", ok: true, data: packet });
  });
  await expectBadge("JavaScript", ["当前目录：web", "已载入 2 个 · 待解析 0 个"],
    "宿主 analysisScope 的目录范围优先于代表文件，统计 web 的两个文件");
  await caller.click();
  await expectBadge("JavaScript", ["当前目录：web", "已载入 2 个 · 待解析 0 个"],
    "目录关系中选择上游调用方保持目录语言统计");
  await page.screenshot({ path: screenshots + "/language-scope-directory-caller.png", fullPage: true });

  await page.locator('[data-tab="overview"]').click();
  await project();
  check(await page.locator("#overview-panel").isVisible(), "概览页显示项目语言，不沿用地图的目录范围");
  await page.locator('[data-tab="map"]').click();
  await expectBadge("JavaScript", ["当前目录：web", "已载入 2 个 · 待解析 0 个"],
    "返回地图后恢复先前目录范围的语言徽标");
  await page.screenshot({ path: screenshots + "/language-scope-map-restored.png", fullPage: true });
}
