import { makeFixture } from "./ui-fixture.js";

export function makeMultiSelectFixture() {
  const fixture = makeFixture(), template = fixture.graph.nodes.find(node => node.id === "build");
  const root = fixture.graph.nodes.find(node => node.id === "root");
  fixture.graph.nodes = [root, ...[
    ["multi-a", "模块 A", "struct", "root"],
    ["multi-b", "节点 B", "function", "root"],
    ["multi-c", "节点 C", "function", "root"],
    ["multi-child", "子节点", "function", "multi-a"]
  ].map(([id, name, kind, parentId]) => ({ ...structuredClone(template), id, name, kind, parentId,
    entryPoint: false, qualifiedName: "atlas_ui_fixture::" + id,
    source: { ...structuredClone(template.source), symbol: id, kind } }))];
  fixture.graph.edges = fixture.graph.nodes.filter(node => node.parentId).map(node => ({
    id: "contains-" + node.id, from: node.parentId, to: node.id, kind: "contains",
    confidence: "confirmed", evidence: "合成多选层级", conditions: []
  }));
  fixture.graph.edges.push({ id: "multi-call", from: "multi-a", to: "multi-b", kind: "calls",
    confidence: "confirmed", evidence: "合成多选连线", conditions: [] });
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: null,
    expanded: ["root", "multi-a"], filters: ["layout:compact-v2"], zoom: .65, panX: 20, panY: 20,
    nodePositions: { root: { x: 350, y: 10 }, "multi-a": { x: 60, y: 150 },
      "multi-b": { x: 380, y: 150 }, "multi-c": { x: 700, y: 340 }, "multi-child": { x: 60, y: 340 } } };
  return fixture;
}

export async function verifyMultiSelect(page, check, screenshots) {
  const node = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  const box = id => node(id).locator(".node-box");
  const chosen = () => page.locator(".graph-node.selected").evaluateAll(nodes =>
    nodes.map(node => node.dataset.nodeId).sort());
  const positions = () => page.locator(".graph-node").evaluateAll(nodes => Object.fromEntries(nodes.map(node => {
    const m = node.transform.baseVal.consolidate().matrix;
    return [node.dataset.nodeId, { x: m.e, y: m.f }];
  })));
  const transform = () => page.locator("#graph-transform").evaluate(node => {
    const m = node.transform.baseVal.consolidate().matrix; return { zoom: m.a, x: m.e, y: m.f };
  });
  const near = (a, b) => Math.abs(a - b) < .05;
  const center = async id => { const r = await box(id).boundingBox(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; };
  const controlClick = async (id, modifier = "Control") => box(id).click({ modifiers: [modifier] });
  await box("multi-a").waitFor();
  const readsBefore = await page.evaluate(() => window.__ATLAS_TEST__.messages.length);
  const children = page.locator("#node-context-children");
  await controlClick("multi-b");
  await box("root").click({ button: "right" });
  await children.click();
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b", "multi-c"]),
    "右键选中直接子节点，保留已选子节点，不加入父节点或孙节点");
  await box("multi-a").click({ button: "right" });
  await children.click();
  check((await chosen()).length === 4 && await node("multi-child").getAttribute("aria-pressed") === "true",
    "继续选择另一层子节点，保留原有多选");
  await box("multi-child").click({ button: "right" });
  await page.waitForTimeout(360); // 等待上次菜单操作的双击穿透保护结束。
  check(await children.isDisabled(), "叶节点禁用选中子节点");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await controlClick("multi-a"); await controlClick("multi-b");
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b", "multi-child"]) &&
    await node("multi-a").getAttribute("aria-pressed") === "true" &&
    await page.locator("#graph-selection-count").isVisible() &&
    await page.evaluate(count => window.__ATLAS_TEST__.messages.length === count, readsBefore),
    "Ctrl点击加入节点及可见直接子节点，不触发阅读请求、分析或源码跳转");
  await controlClick("multi-a");
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-b"]), "Ctrl再次点击移除整组，保留其他节点");
  await controlClick("multi-a", "Meta");
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b", "multi-child"]) &&
    !await page.locator("#node-detail-dialog").isVisible(),
    "Command兼容多选且修饰点击不误触双击详情或聚焦");

  const before = await positions(), zoom = (await transform()).zoom;
  const routeBefore = await page.locator('[data-edge-id="multi-call"]').getAttribute("d");
  const start = await center("multi-a");
  await page.mouse.move(start.x, start.y); await page.mouse.down();
  await page.mouse.move(start.x + 52, start.y + 26, { steps: 5 });
  const during = await positions();
  check(near(during["multi-a"].x - before["multi-a"].x, 52 / zoom) &&
    near(during["multi-a"].y - before["multi-a"].y, 26 / zoom) &&
    near(during["multi-b"].x - before["multi-b"].x, 52 / zoom) &&
    near(during["multi-b"].y - before["multi-b"].y, 26 / zoom) &&
    near(during["multi-child"].x - before["multi-child"].x, 52 / zoom) &&
    near(during["multi-b"].x - during["multi-a"].x, before["multi-b"].x - before["multi-a"].x) &&
    JSON.stringify(during["multi-c"]) === JSON.stringify(before["multi-c"]) &&
    await page.locator('[data-edge-id="multi-call"]').getAttribute("d") !== routeBefore,
    "0.65倍缩放下拖动任一选中节点，整组位移一致、相对位置不变、外部节点不动且连线实时跟随");
  await page.mouse.up();
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b", "multi-child"]) &&
    !await page.locator("#source-comment-tooltip").isVisible(),
    "释放多选拖动保留选择，不触发悬浮预览、阅读或双击");
  await page.locator("#save-view").click();
  check(await page.evaluate(() => {
    const message = window.__ATLAS_TEST__.messages.filter(message => message.type === "save-view").at(-1);
    return Boolean(message?.payload.view?.nodePositions["multi-a"] && message.payload.view.nodePositions["multi-b"]);
  }), "保存视图包含整组选中节点的手工坐标");

  const committed = await positions(), cancelStart = await center("multi-b");
  await page.mouse.move(cancelStart.x, cancelStart.y); await page.mouse.down();
  await page.mouse.move(cancelStart.x + 28, cancelStart.y + 18, { steps: 3 });
  await page.keyboard.press("Escape"); await page.mouse.up();
  const restored = await positions();
  check(["multi-a", "multi-b"].every(id => near(restored[id].x, committed[id].x) && near(restored[id].y, committed[id].y)),
    "Escape取消正在拖动时整组回滚到按下前坐标");

  const blank = await page.locator("#graph-viewport").evaluate(viewport => {
    const r = viewport.getBoundingClientRect();
    for (const y of [r.bottom - 28, r.top + 30]) for (const x of [r.left + 14, r.left + 50]) {
      if (!document.elementFromPoint(x, y)?.closest(".graph-node,.graph-edge-hit,button")) return { x, y };
    }
    throw new Error("合成画布没有可用空白点");
  });
  const panBefore = await transform();
  await page.mouse.move(blank.x, blank.y); await page.mouse.down();
  await page.mouse.move(blank.x + 30, blank.y - 10, { steps: 3 }); await page.mouse.up();
  const panAfter = await transform();
  check(near(panAfter.x - panBefore.x, 30) && near(panAfter.y - panBefore.y, -10) &&
    JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b", "multi-child"]),
    "普通空白拖动仍平移画布并保留多选，不变成框选");

  const bounds = await Promise.all(["multi-a", "multi-b"].map(id => box(id).boundingBox()));
  const frame = { x: Math.min(...bounds.map(r => r.x)) - 12, y: Math.min(...bounds.map(r => r.y)) - 12,
    right: Math.max(...bounds.map(r => r.x + r.width)) + 12, bottom: Math.max(...bounds.map(r => r.y + r.height)) + 12 };
  const framePan = await transform();
  await page.keyboard.down("Control");
  await page.mouse.move(frame.x, frame.y); await page.mouse.down();
  await page.mouse.move(frame.right, frame.bottom, { steps: 6 });
  check(await page.locator("#graph-selection-box").isVisible() &&
    JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b"]),
    "Ctrl空白拖动显示框选区域并按缩放后的可见节点边界选择");
  await page.mouse.up(); await page.keyboard.up("Control");
  check(!await page.locator("#graph-selection-box").isVisible() &&
    JSON.stringify(await transform()) === JSON.stringify(framePan) &&
    !await page.locator("#node-context-menu").isVisible(), "完成框选不平移、不打开菜单，选择保留");
  await page.screenshot({ path: screenshots + "/multi-selection.png", fullPage: false });
  await page.locator("#graph-viewport").focus(); await page.keyboard.press("Escape");
  check((await chosen()).length === 0 && !await page.locator("#graph-selection-count").isVisible(),
    "Escape清除多选，不修改坐标或阅读草稿");

  await controlClick("multi-a");
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-child"]), "Ctrl点击自动选中直接子节点");
  await box("root").click();
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-b", "multi-c", "root"]),
    "单击展开的根节点选中本人及直接子节点，排除孙节点");
  await box("multi-a").click();
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-a", "multi-child"]) &&
    (await page.locator("#inspector-title").textContent()).includes("模块 A"), "单击展开的父节点同时选中子节点，阅读栏显示父节点");
  await node("multi-a").locator(".node-expand").click();
  check(await node("multi-child").count() === 0 && JSON.stringify(await chosen()) === JSON.stringify(["multi-a"]),
    "折叠父节点后移除不可见的子节点选择");
  await controlClick("multi-b");
  await box("multi-b").click();
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-b"]) &&
    (await page.locator("#inspector-title").textContent()).includes("节点 B"), "普通点击恢复单选并正常阅读该节点");
  await controlClick("multi-c");
  await box("multi-b").click({ button: "right" });
  check(await page.locator("#node-context-menu").isVisible() &&
    JSON.stringify(await chosen()) === JSON.stringify(["multi-b", "multi-c"]),
    "真正的右键菜单仍可用且不改变多选集合");
  await page.keyboard.press("Escape");
  check(JSON.stringify(await chosen()) === JSON.stringify(["multi-b", "multi-c"]),
    "关闭右键菜单的Escape不会穿透清除选择");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.nodes = memory.state.graph.nodes.filter(node => node.id !== "multi-c");
    memory.state.graph.edges = memory.state.graph.edges.filter(edge => edge.from !== "multi-c" && edge.to !== "multi-c");
    memory.state.graph.snapshotId = "multi-selection-new-snapshot"; memory.pushState();
  });
  check(await node("multi-c").count() === 0 && JSON.stringify(await chosen()) === JSON.stringify(["multi-b"]),
    "新快照删除节点后清除失效选择，保留仍存在的选中节点");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.projectId = "multi-other-project"; memory.state.projectRoot = "/test/multi-other-project";
    memory.state.graph.project.id = memory.state.projectId; memory.state.graph.project.root = memory.state.projectRoot;
    memory.state.workspace.config.projectId = memory.state.projectId; memory.state.workspace.view.selectedNode = null;
    memory.pushState();
  });
  check((await chosen()).length === 0 && !await page.locator("#graph-selection-count").isVisible(),
    "切换项目即使节点ID相同也不继承旧项目多选");
  await page.evaluate(dep => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.nodes.push(dep);
    memory.state.graph.edges.push({ id: "external-call", from: "multi-a", to: dep.id,
      kind: "calls", confidence: "confirmed", conditions: [] });
    memory.state.graph.snapshotId = "external-edge-test";
    memory.pushState();
  }, makeFixture().graph.nodes.find(item => item.id === "dep"));
  await page.locator("#show-all-edges").check();
  const external = page.locator('[data-edge-id="external-call"]');
  const toggle = page.locator("#node-context-external-edges");
  await external.waitFor();
  await box("multi-a").click({ button: "right" });
  await toggle.click();
  check(await external.count() === 0 && await node("dep").count() === 1 &&
    await page.locator('[data-edge-id="multi-call"]').count() === 1, "隐藏外部依赖连线保留节点和项目内部连线");
  await box("multi-b").click({ button: "right" });
  check(await toggle.textContent() === "显示外部依赖连线", "任意节点均可恢复外部依赖连线");
  await toggle.click();
  check(await external.count() === 1, "恢复外部依赖连线");
}
