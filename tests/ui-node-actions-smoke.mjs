/** 节点双击、快捷菜单与最大化阅读向导；真实 Chrome + 隔离内存宿主。 */
export async function verifyNodeActions(page, check, screenshots) {
  const settle = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const card = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  const menu = page.locator("#node-context-menu"), guide = page.locator("#path-panel");
  const maximized = () => page.locator("#maximize-map").getAttribute("aria-pressed").then(value => value === "true");
  const selected = () => page.locator(".graph-node.selected").getAttribute("data-node-id");
  const openMenu = async (id, keyboard = false) => {
    if (keyboard) { await card(id).focus(); await page.keyboard.press("Shift+F10"); }
    else await card(id).locator(".node-box").click({ button: "right" });
    await menu.waitFor({ state: "visible" });
  };
  const action = async (id, name) => {
    await openMenu(id, true); await page.locator("#node-context-" + name).click(); await settle();
  };
  const guideFits = () => page.evaluate(() => {
    const guide = document.getElementById("path-panel").getBoundingClientRect();
    const graph = document.getElementById("graph-viewport").getBoundingClientRect();
    return guide.width > 100 && guide.height > 80 && guide.bottom <= innerHeight + 1 &&
      graph.height >= 80 && guide.left >= 0 && guide.right <= innerWidth + 1 &&
      document.documentElement.scrollWidth <= innerWidth + 1;
  });
  await page.locator("#format-map").click(); await settle();
  if (await guide.evaluate(node => node.open)) await guide.locator("summary").click();
  await card("center").locator(".node-box").dblclick(); await settle();
  check((await page.locator("#breadcrumbs").textContent()).includes("center.rs · 文件关系") &&
    !await card("unrelated").count() && await page.locator("#node-detail-dialog").isHidden(),
    "普通画布双击文件复用聚焦行为，进入文件关系范围而不弹详情");
  await page.locator("#focus-back").click(); await settle();
  check(await card("unrelated").count() === 1 && !(await page.locator("#breadcrumbs").textContent()).includes("文件关系"),
    "双击聚焦可返回原地图范围");

  const blank = await page.locator("#graph-viewport").evaluate(viewport => {
    const r = viewport.getBoundingClientRect();
    for (const x of [r.left + 8, r.right - 8]) for (const y of [r.top + 8, r.bottom - 8]) {
      const hit = document.elementFromPoint(x, y);
      if (hit?.closest("#graph-viewport") && !hit.closest(".graph-node,.graph-edge-hit,button")) return { x, y };
    }
  });
  check(Boolean(blank), "合成地图存在可点击空白");
  await page.mouse.click(blank.x, blank.y); await settle(); await page.locator("#zoom-fit").click();
  check(await page.locator("#inspector").isHidden(), "双击边界从阅读栏收起状态开始");
  await card("center").locator(".node-box").dblclick(); await settle();
  check((await page.locator("#breadcrumbs").textContent()).includes("center.rs · 文件关系"),
    "阅读栏原先收起时，首次双击也能聚焦文件");
  await page.locator("#focus-back").click(); await settle();

  const beforeMenu = await selected();
  await openMenu("center");
  check(await menu.locator("[data-node-action]").count() === 6 && await selected() === beforeMenu &&
    await menu.locator('[data-node-action]:disabled').count() === 0,
    "右键新增六个节点操作，打开菜单仍不抢走当前阅读选择");
  await page.locator("#node-context-focus").click(); await settle();
  check(await menu.isHidden() && await selected() === "center" &&
    (await page.locator("#breadcrumbs").textContent()).includes("center.rs · 文件关系"),
    "菜单聚焦作用于右键目标并关闭菜单");
  await action("center", "upstream");
  check((await page.locator("#breadcrumbs").textContent()).includes("上游") &&
    await card("caller").count() === 1 && !await card("callee").count() &&
    await page.locator("#upstream").getAttribute("aria-pressed") === "true",
    "菜单上游复用当前范围的方向筛选，工具条状态同步");
  await openMenu("center", true);
  check(await page.locator("#node-context-upstream").getAttribute("aria-checked") === "true",
    "再次打开菜单正确标记已启用的上游状态");
  await page.locator("#node-context-upstream").click(); await settle();
  check(await card("caller").count() === 1 && await card("callee").count() === 1,
    "再次选择上游恢复双向，行为与现有按钮一致");
  await action("center", "downstream");
  check((await page.locator("#breadcrumbs").textContent()).includes("下游") &&
    await card("callee").count() === 1 && !await card("caller").count(),
    "菜单下游只保留下游关联");
  await action("center", "downstream");

  await action("caller", "pin");
  check(await card("caller").locator(".node-pin").count() === 1 &&
    await page.locator("#pin-node").textContent() === "取消保留",
    "菜单保留右键节点并同步图钉与工具条文案");
  await openMenu("caller", true);
  check((await page.locator("#node-context-pin").textContent()).includes("取消保留") &&
    await page.locator("#node-context-pin").getAttribute("aria-checked") === "true",
    "已保留节点的菜单动态显示取消保留");
  await page.locator("#node-context-pin").click(); await settle();
  check(!await card("caller").locator(".node-pin").count(), "菜单取消保留复用原操作");
  await action("callee", "hide");
  check(!await card("callee").count() && await page.locator("#show-hidden").isVisible() && await menu.isHidden(),
    "菜单隐藏右键节点，恢复入口保留且菜单关闭");
  await page.locator("#show-hidden").click(); await settle();
  check(await card("callee").count() === 1, "被菜单隐藏的节点可按原入口恢复");

  await action("center-entry", "guide");
  check(await guide.evaluate(node => node.open) && await guide.locator(".guide-body").isVisible() &&
    (await page.locator("#guide-start-label").textContent()).includes("center_entry") &&
    await page.locator("#add-path").getAttribute("aria-expanded") === "true",
    "菜单阅读向导使用右键节点，实际展开已有推荐路线界面");
  const routes = page.locator("#guide-routes .guide-route-card");
  check(await routes.count() > 0, "向导可实际生成源码关系推荐路线");
  await routes.first().click(); await settle();
  const pathCount = await page.locator("#path-count").textContent();
  check(Number(pathCount) >= 2, "选择推荐路线生成可阅读的多个真实步骤");
  await page.locator("#add-path").click(); await settle();
  check(!await guide.evaluate(node => node.open), "普通模式可收起向导并保留阅读路线");
  await page.locator("#maximize-map").click(); await settle(); await page.locator("#zoom-fit").click();
  const focusedBeforeDetail = await page.locator("#breadcrumbs").textContent();
  await card("center-entry").locator(".node-box").dblclick();
  await page.locator("#node-detail-dialog").waitFor({ state: "visible" });
  check(await maximized() && await page.locator("#node-detail-title").textContent() === "节点详情" &&
    await page.locator("#breadcrumbs").textContent() === focusedBeforeDetail,
    "最大化画布双击仍打开节点详情，不改变既有聚焦范围");
  await page.locator("#close-node-detail").click(); await settle();
  await action("center-entry", "guide");
  check(await maximized() && await guide.locator(".guide-body").isVisible() && await guideFits() &&
    await page.locator("#path-count").textContent() === pathCount,
    "最大化中菜单真正展开阅读向导，画布和路线都保持可见且步骤不丢失");
  const openHeight = await page.locator("#graph-viewport").evaluate(node => node.getBoundingClientRect().height);
  await page.screenshot({ path: screenshots + "/node-actions-guide-max.png", fullPage: false });
  await page.locator("#add-path").click(); await settle();
  check(!await guide.evaluate(node => node.open) && await maximized() &&
    await page.locator("#graph-viewport").evaluate(node => node.getBoundingClientRect().height) > openHeight + 30,
    "最大化向导可用原按钮收起，并把空间还给画布");
  await page.locator("#add-path").click(); await settle();
  await page.locator("#guide-custom-tab").click();
  await page.locator("#path-target").fill("callee_run");
  await page.locator("#maximize-map").click(); await settle();
  check(!await maximized() && await guide.evaluate(node => node.open) &&
    await page.locator("#path-target").inputValue() === "callee_run" &&
    await page.locator("#path-count").textContent() === pathCount,
    "退出最大化保留已展开向导、自定义输入与阅读步骤");
  await page.locator("#add-path").click(); await settle();

  await page.setViewportSize({ width: 390, height: 440 });
  await page.locator("#maximize-map").click(); await settle(); await page.locator("#zoom-fit").click();
  await openMenu("center-entry", true);
  const bounds = await menu.evaluate(node => {
    const r = node.getBoundingClientRect(), frame = document.getElementById("graph-viewport").getBoundingClientRect();
    return { inside: r.left >= 0 && r.right <= innerWidth + 1 && r.top >= frame.top &&
      r.bottom <= frame.bottom + 1, scrollable: node.scrollHeight > node.clientHeight };
  });
  check(bounds.inside && bounds.scrollable, "窄且矮的最大化窗口内八项菜单受画布约束，可内部滚动");
  await page.keyboard.press("End"); await settle();
  check(await page.locator("#node-context-guide").evaluate(node => document.activeElement === node) &&
    await menu.isVisible() && await menu.evaluate(node => node.scrollTop > 0),
    "End可到达末项并滚动菜单，滚动不会误关菜单");
  await page.keyboard.press("Home"); await settle();
  check(await page.locator("#node-context-analyze").evaluate(node => document.activeElement === node),
    "Home返回首个可用操作");
  await menu.hover(); await page.mouse.wheel(0, 180); await settle();
  check(await menu.isVisible() && await menu.evaluate(node => node.scrollTop > 0),
    "菜单内部鼠标滚轮正常滚动，不被全局关闭监听打断");
  await page.keyboard.press("Escape");
  check(await menu.isHidden() && await maximized(), "Escape只关闭窄窗菜单，保留最大化");
  await page.setViewportSize({ width: 390, height: 700 }); await settle(); await page.locator("#zoom-fit").click();
  await action("center-entry", "guide");
  check(await guideFits() && await maximized(), "窄窗最大化阅读向导展开后保留可用画布且不横向溢出");
  await page.screenshot({ path: screenshots + "/node-actions-guide-narrow.png", fullPage: false });
  await page.locator("#add-path").click(); await settle();
  await page.locator("#maximize-map").click(); await settle();
  check(!await maximized() && !await guide.evaluate(node => node.open) &&
    await page.locator("#path-count").textContent() === pathCount,
    "窄窗收起向导并退出最大化后，阅读路线仍完整保留");
  check(await page.evaluate(() => !window.__ATLAS_TEST__.messages.some(message =>
    ["open-source", "ai-request", "analyze-project", "save-note", "set-window-mode"].includes(message.type))),
    "聚焦、菜单和向导不隐式跳转编辑器、调用模型、分析全项目或保存笔记");
}
