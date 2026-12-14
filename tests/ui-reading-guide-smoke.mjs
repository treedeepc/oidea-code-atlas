// 代码阅读向导端到端回归：合成静态图 + 主 harness 的内存宿主，不调用模型。
import { makeFixture } from "./ui-fixture.js";

export function makeReadingGuideFixture() {
  const fixture = makeFixture(), prototype = fixture.graph.nodes.find(node => node.id === "build");
  const pkg = fixture.graph.packages[0], dependency = fixture.graph.packages[1];
  dependency.name = "sqlx";
  const source = (symbol, path, index, external = false) => ({
    ...structuredClone(prototype.source), symbol, path, kind: "function",
    package: structuredClone(external ? dependency : pkg),
    range: { start: { line: index * 10, character: 0 }, end: { line: index * 10 + 4, character: 1 } },
    excerpt: "/// 代码阅读向导的合成测试源码\npub fn " + symbol.split("::").at(-1) + "() {}\n"
  });
  const node = (id, name, kind, parentId, path, index, extra = {}) => {
    const symbol = kind === "file" ? path : "atlas_ui_fixture::" + id.replace("guide-", "") + "::" + name;
    return { ...prototype, id, name, kind, parentId, qualifiedName: symbol, packageId: pkg.id,
      entryPoint: false, external: false, source: { ...source(symbol, path, index), kind },
      signature: kind === "function" ? "pub fn " + name + "()" : "", documentation: "", ...extra };
  };
  const roots = fixture.graph.nodes.filter(item => ["root", "pkg", "lib", "dep"].includes(item.id));
  const nodes = [
    ...roots,
    node("guide-file", "orders.rs", "file", "lib", "src/orders.rs", 0),
    node("guide-store-file", "repository.rs", "file", "lib", "src/orders/repository.rs", 0),
    node("guide-audit-file", "audit.rs", "file", "lib", "src/audit.rs", 0),
    node("guide-entry", "handle_order", "function", "guide-file", "src/orders.rs", 1, { entryPoint: true }),
    node("guide-service", "create_order", "function", "guide-file", "src/orders.rs", 2),
    node("guide-store", "save", "function", "guide-store-file", "src/orders/repository.rs", 3),
    node("guide-audit", "save", "function", "guide-audit-file", "src/audit.rs", 4),
    node("guide-db", "execute", "function", "dep", "/test/cache/sqlx/src/lib.rs", 5, {
      external: true, packageId: dependency.id, qualifiedName: "sqlx::execute",
      source: source("sqlx::execute", "/test/cache/sqlx/src/lib.rs", 5, true)
    })
  ];
  fixture.graph.nodes = nodes;
  fixture.graph.edges = nodes.filter(item => item.parentId).map(item => ({
    id: "guide-contains-" + item.id, from: item.parentId, to: item.id,
    kind: "contains", confidence: "confirmed", evidence: "合成源码的包含关系", conditions: []
  }));
  for (const [id, from, to, evidence] of [
    ["guide-call-entry", "guide-entry", "guide-service", "入口把订单交给 create_order"],
    ["guide-call-store", "guide-service", "guide-store", "create_order 调用 repository::save"],
    ["guide-call-audit", "guide-service", "guide-audit", "create_order 调用 audit::save"],
    ["guide-call-db", "guide-store", "guide-db", "repository::save 调用 sqlx::execute"]
  ]) fixture.graph.edges.push({ id, from, to, kind: "calls", confidence: "confirmed", evidence, conditions: [] });
  fixture.graph.coverage = { ...fixture.graph.coverage, filesDiscovered: 3, filesAnalyzed: 3, truncated: false };
  fixture.workspace.config.ai.mode = "disabled";
  fixture.workspace.view = { ...fixture.workspace.view, tab: "map", selectedNode: "guide-service",
    expanded: ["root", "pkg", "lib", "guide-file", "guide-store-file", "guide-audit-file"],
    filters: ["layout:compact-v2", "all-edges"], path: [], focusedNode: null };
  return fixture;
}

export async function verifyReadingGuide(page, check) {
  const ui = id => page.locator("#" + id);
  const messages = type => page.evaluate(type =>
    window.__ATLAS_TEST__.messages.filter(message => message.type === type), type);
  const lastPayload = async type => (await messages(type)).at(-1)?.payload;
  const waitMessage = async (type, count) => page.waitForFunction(({ type, count }) =>
    window.__ATLAS_TEST__.messages.filter(message => message.type === type).length > count, { type, count });
  const routeIds = () => page.locator("#reading-path .path-step").evaluateAll(nodes => nodes.map(node => node.dataset.nodeId));
  const chooseResult = async (which, id) => {
    const option = page.locator("#path-" + which + "-results [data-node-id='" + id + "']");
    await option.waitFor({ state: "visible" }); await option.click();
  };
  const fillEndpoint = async (which, text, id) => {
    await ui("path-" + which).fill(text); await chooseResult(which, id);
  };
  const openCustomRoute = async () => {
    await ui("guide-custom-tab").click();
    await fillEndpoint("source", "handle_order", "guide-entry");
    await fillEndpoint("target", "save", "guide-store");
    await ui("find-path").click();
    await page.waitForFunction(() => document.querySelectorAll("#reading-path .path-step").length === 3);
  };
  const takeScreenshot = async name => {
    const folder = process.env.ATLAS_UI_SCREENSHOTS || "/tmp/atlas-ui-qa";
    await page.screenshot({ path: folder + "/" + name + ".png", fullPage: false });
  };

  await ui("add-path").click();
  await page.locator(".guide-route-card").first().waitFor();
  check(await ui("guide-recommended-tab").getAttribute("aria-selected") === "true" &&
    (await ui("path-panel").locator("summary").textContent()).includes("代码阅读向导"),
    "打开代码阅读向导默认进入推荐路线");
  check(await page.locator(".guide-route-card").count() > 0 && (await messages("ai-request")).length === 0 &&
    await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.config.ai.mode) === "disabled",
    "模型关闭时仍能从真实静态调用图推荐路线，且没有发送 AI 请求");
  await page.locator(".guide-route-card").first().click();
  check(await ui("guide-active-route").isVisible() && (await routeIds()).length >= 2 &&
    (await ui("guide-step-purpose").textContent()).trim().length > 0,
    "选择推荐路线立即生成可逐步阅读的步骤与阅读重点");
  check(await ui("flow-explain-step").isDisabled() && await ui("flow-explain").isDisabled() &&
    (await ui("flow-explain-step").getAttribute("title")).includes("AI 已关闭") &&
    (await ui("flow-explain").getAttribute("aria-label")).includes("AI 已关闭") && await ui("flow-next").isEnabled(),
    "初始关闭AI时两处讲解禁用并说明原因，静态路线仍可逐步阅读");
  const pathBeforeCollapse = await routeIds();
  await ui("add-path").click();
  check(!await ui("path-panel").evaluate(node => node.open) &&
    JSON.stringify(await routeIds()) === JSON.stringify(pathBeforeCollapse),
    "点击已展开的阅读向导按钮立即收起，已选阅读路线不丢失");
  await ui("add-path").click();
  check(await ui("path-panel").evaluate(node => node.open) &&
    JSON.stringify(await routeIds()) === JSON.stringify(pathBeforeCollapse),
    "再次点击阅读向导重新展开，原路线与步骤保持不变");
  const priorNode = (await lastPayload("select-node"))?.nodeId;
  await ui("flow-next").click();
  check((await lastPayload("select-node"))?.nodeId !== priorNode &&
    await page.locator("#reading-path [aria-current='step']").count() === 1 &&
    (await messages("open-source")).length === 0,
    "下一步更新当前步骤与源码预览，不自动跳转宿主编辑器");

  await ui("clear-path").click();
  check(await ui("guide-active-route").isHidden() && await ui("path-count").textContent() === "0",
    "清空路线移除当前步骤，保留向导入口");
  await page.locator(".node-item[data-node-id='guide-file'] .node-select").click();
  await ui("add-path").click();
  check(!await ui("path-panel").evaluate(node => node.open) && await ui("path-count").textContent() === "0",
    "向导已展开时再次点击按钮会收起，阅读状态不被清空");
  await ui("add-path").click();
  await page.locator(".guide-route-card").first().waitFor();
  check(await ui("path-panel").evaluate(node => node.open) &&
    (await ui("guide-start-label").textContent()).includes("src/orders.rs"),
    "文件可作为推荐种子，起点显示具体源码路径");
  await page.locator(".guide-route-card").first().click();
  const fileRoute = await routeIds();
  check(fileRoute.length >= 2 && !fileRoute.includes("guide-file") &&
    await page.evaluate(ids => ids.every(id => ["function", "method"].includes(
      window.__ATLAS_TEST__.state.graph.nodes.find(node => node.id === id)?.kind)), fileRoute),
    "文件推荐下钻到真实函数调用，未把包含关系拼成调用路线");

  await ui("guide-recommended-tab").focus();
  await page.keyboard.press("ArrowRight");
  check(await ui("guide-custom-tab").getAttribute("aria-selected") === "true" &&
    await ui("guide-custom-tab").evaluate(node => document.activeElement === node),
    "方向键切换向导模式并同步焦点与 aria 状态");
  await ui("path-source").fill("handle_order");
  await page.locator("#path-source-results [role='option']").first().waitFor();
  await ui("path-source").press("ArrowDown"); await ui("path-source").press("Enter");
  check((await ui("path-source-selection").textContent()).includes("handle_order") &&
    await ui("path-source").getAttribute("aria-expanded") === "false",
    "起点搜索支持方向键和回车选择真实符号");
  await ui("path-target").fill("save");
  await page.locator("#path-target-results [data-node-id='guide-store']").waitFor();
  check(await page.locator("#path-target-results [role='option']").count() >= 2 &&
    await ui("find-path").isDisabled(), "同名终点显示多条来源，未明确选择前不能生成路线");
  await ui("path-target").press("Enter");
  check(await ui("find-path").isDisabled(), "同名自由文本按回车不会猜选第一个函数");
  await chooseResult("target", "guide-store");
  check(!(await ui("find-path").isDisabled()) &&
    (await ui("path-target-selection").textContent()).includes("src/orders/repository.rs"),
    "选择终点后显示完整来源并允许生成路线");
  await ui("path-target").fill("save");
  check(await ui("find-path").isDisabled(), "编辑已选搜索文本立即清除旧节点绑定");
  await chooseResult("target", "guide-store");
  await ui("find-path").click();
  check(JSON.stringify(await routeIds()) === JSON.stringify(["guide-entry", "guide-service", "guide-store"]),
    "自定义路线严格按入口、业务、存储的有向调用顺序生成");
  await ui("flow-next").click();
  check((await lastPayload("select-node"))?.nodeId === "guide-service" &&
    (await ui("guide-step-evidence").textContent()).includes("repository::save"),
    "逐步阅读展示当前步骤及前后调用证据");
  const opens = (await messages("open-source")).length;
  await ui("flow-open-source").click(); await waitMessage("open-source", opens);
  check((await lastPayload("open-source")).nodeId === "guide-service" &&
    (await lastPayload("open-source")).expectedSnapshotId === "snapshot-test-1",
    "打开源码仅发送当前步骤，并绑定当前源码快照");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.globalConfig = { ...memory.state.workspace.config.ai, mode: "host-agent", providerId: "fixture-agent" };
    memory.state.workspace.config.ai = structuredClone(memory.globalConfig);
    memory.emit({ type: "global-ai-config", ok: true, data: { globalAiUpdate: { scope: "global",
      config: memory.globalConfig, configurationSaved: true, secretUpdated: false, apiSecretSet: memory.secretSet } } });
    memory.pushState();
  });
  await page.locator("[data-inspector='analysis']").click();
  check(await ui("flow-explain-step").isEnabled() && await ui("flow-explain").isEnabled() &&
    !(await ui("flow-explain").getAttribute("title")).includes("AI 已关闭"),
    "宿主推送已生效的开启状态后两处讲解恢复，不保留旧关闭文案");
  await ui("ai-question").fill("请同时关注错误传播。");
  const stepCount = (await messages("ai-request")).length;
  await ui("flow-explain-step").click(); await waitMessage("ai-request", stepCount);
  const stepRequest = await lastPayload("ai-request");
  check(stepRequest.kind === "explain" && JSON.stringify(stepRequest.nodeIds) === JSON.stringify(["guide-service"]) &&
    stepRequest.question.includes("create_order") && stepRequest.question.includes("当前第") &&
    stepRequest.question.includes("错误传播"), "本步 AI 讲解只发送当前节点，并附阅读目标和用户补充问题");
  const flowCount = (await messages("ai-request")).length;
  await ui("flow-explain").click(); await waitMessage("ai-request", flowCount);
  const flowRequest = await lastPayload("ai-request");
  check(flowRequest.kind === "flow" && JSON.stringify(flowRequest.nodeIds) ===
    JSON.stringify(["guide-entry", "guide-service", "guide-store"]) &&
    flowRequest.question.includes("handle_order") && flowRequest.question.includes("create_order") &&
    flowRequest.question.includes("静态") && flowRequest.expectedSnapshotId === "snapshot-test-1",
    "整条路线 AI 讲解保持节点顺序，并注明静态证据和来源快照");

  const savedBefore = (await messages("save-reading")).length;
  await ui("path-to-reading").click();
  await ui("reading-title").waitFor({ state: "visible" });
  check((await ui("reading-summary").inputValue()).includes("handle_order") &&
    (await ui("reading-summary").inputValue()).includes("src/orders/repository.rs") &&
    (await messages("save-reading")).length === savedBefore,
    "阅读摘要带入有序路线与源码位置，用户保存前保持为草稿");
  await ui("reading-title").fill("订单调用路线阅读");
  await ui("save-reading").click(); await waitMessage("save-reading", savedBefore);
  const reading = (await lastPayload("save-reading")).record;
  check(reading.anchors.length === 3 &&
    reading.anchors.map(anchor => anchor.symbol.split("::").at(-1)).join(",") === "handle_order,create_order,save" &&
    reading.anchors.every(anchor => anchor.projectId === "ui-test-project" && anchor.snapshotId === "snapshot-test-1"),
    "保存阅读摘要保留全部步骤的原项目、源码快照及顺序");
  await page.locator("[data-tab='map']").click();
  await ui("guide-recommended-tab").click();
  await takeScreenshot("reading-guide-recommended");
  await ui("guide-custom-tab").click();
  await page.setViewportSize({ width: 390, height: 780 });
  check(await page.evaluate(() => {
    const guide = document.getElementById("path-panel"), body = guide.querySelector(".guide-body");
    const endpoints = guide.querySelector(".guide-endpoints");
    return [guide, body, endpoints].every(node => node.scrollWidth <= node.clientWidth + 1) &&
      guide.getBoundingClientRect().width <= innerWidth &&
      guide.clientHeight > 0 && getComputedStyle(guide).overflowY === "auto";
  }), "窄窗口中向导、搜索与步骤不横向溢出，内容保持独立滚动");
  await ui("path-target").focus(); await ui("path-target").press("ArrowDown");
  await ui("path-target").press("Escape");
  check(await ui("path-target").getAttribute("aria-expanded") === "false" &&
    await ui("path-target-results").isHidden(), "Escape 关闭符号搜索，不改动已生成路线");
  await takeScreenshot("reading-guide-narrow");
  await page.setViewportSize({ width: 1360, height: 900 });

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.snapshotId = "snapshot-guide-2";
    for (const node of memory.state.graph.nodes) if (node.source) {
      node.source.snapshotId = "snapshot-guide-2"; node.source.contentHash = "b".repeat(64);
    }
    memory.pushState();
  });
  await page.waitForFunction(() => document.getElementById("guide-status").textContent.includes("快照"));
  check(JSON.stringify(await routeIds()) === JSON.stringify(["guide-entry", "guide-service", "guide-store"]),
    "源码快照更新后保留仍存在的阅读步骤，并明确要求重新核对");
  const afterSnapshot = (await messages("ai-request")).length;
  await ui("flow-explain").click(); await waitMessage("ai-request", afterSnapshot);
  check((await lastPayload("ai-request")).expectedSnapshotId === "snapshot-guide-2" &&
    await page.evaluate(() => window.__ATLAS_TEST__.state.workspace.requests.at(-1).anchors
      .every(anchor => anchor.snapshotId === "snapshot-guide-2")),
    "更新后的路线讲解使用新快照与新源码锚点，未复用旧请求来源");
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.state.graph.snapshotId = "snapshot-guide-3";
    memory.state.graph.nodes = memory.state.graph.nodes.filter(node => node.id !== "guide-store");
    memory.state.graph.edges = memory.state.graph.edges.filter(edge => edge.from !== "guide-store" && edge.to !== "guide-store");
    for (const node of memory.state.graph.nodes) if (node.source) node.source.snapshotId = "snapshot-guide-3";
    memory.pushState();
  });
  check(await ui("flow-explain").isDisabled() && await ui("find-path").isDisabled() &&
    await page.locator("#reading-path [data-node-id='guide-store']").isDisabled(),
    "路线节点缺失时禁用整条讲解和旧终点，并保留可识别的缺失步骤");

  const other = makeReadingGuideFixture();
  other.projectId = "reading-guide-other"; other.graph.project.id = other.projectId;
  other.graph.project.name = "atlas-ui-fixture-other"; other.workspace.config.projectId = other.projectId;
  other.graph.snapshotId = "snapshot-other";
  for (const node of other.graph.nodes) if (node.source) {
    node.source.projectId = other.projectId; node.source.snapshotId = other.graph.snapshotId;
  }
  await page.evaluate(state => { window.__ATLAS_TEST__.state = state; window.__ATLAS_TEST__.pushState(); }, other);
  await page.waitForFunction(() => document.getElementById("project-name").textContent === "atlas-ui-fixture-other");
  check(await ui("path-count").textContent() === "0" && await ui("path-target").inputValue() === "" &&
    await ui("guide-recommended-tab").getAttribute("aria-selected") === "true",
    "切换项目清空旧路线与搜索终点，并恢复推荐模式");
  await ui("add-path").click();
  await openCustomRoute();
  await ui("clear-path").click();
  check(await ui("path-count").textContent() === "0" && await ui("guide-active-route").isHidden(),
    "新项目独立生成及清空路线，旧项目状态不会污染新工作区");
}
