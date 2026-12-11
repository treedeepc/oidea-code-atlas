import { makeDemandCatalogFixture } from "./ui-analysis-lifecycle-smoke.mjs";

/** 合成冷重载宿主；所有请求留在内存，不调用真实分析或 AI。 */
export async function verifyNoGraphRecovery(page, check) {
  const catalog = makeDemandCatalogFixture();
  const file = catalog.graph.nodes.find(node => node.id === "catalog-main");
  file.name = "lib.rs"; file.qualifiedName = "src/lib.rs"; file.pendingSource.path = "src/lib.rs";
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-body").fill("冷重载期间必须保留的笔记草稿");
  await page.evaluate(catalog => {
    const memory = window.__ATLAS_TEST__, original = window.openidea.postMessage;
    memory.state.workspace.config.ai.providerId = "synthetic-no-graph";
    memory.pushState();
    memory.coldOld = structuredClone(memory.state);
    memory.coldCatalog = catalog;
    memory.coldCatalog.graph.project.name = memory.state.graph.project.name;
    memory.coldHeld = [];
    memory.coldNext = null;
    memory.coldCounts = () => Object.fromEntries(["ready", "analyze-scope", "analyze-project", "ai-request", "save-note"]
      .map(type => [type, memory.messages.filter(message => message.type === type).length]));
    memory.coldReply = (message, data = memory.state) => memory.emit({
      requestId: message.requestId, type: message.type, ok: true, data: structuredClone(data)
    });
    memory.coldError = message => memory.emit({ requestId: message.requestId, type: message.type, ok: false,
      error: { code: "NO_GRAPH", message: "宿主工作区已重载，当前图尚未恢复。" } });
    window.openidea.postMessage = raw => {
      const message = JSON.parse(raw), next = memory.coldNext;
      if (next?.type === message.type && (!next.nodeId || next.nodeId === message.payload.nodeId)) {
        memory.coldNext = null;
        memory.messages.push(message); memory.coldHeld.push(message);
        if (next.stateFirst) {
          memory.state = structuredClone(memory.coldCatalog);
          memory.pushState();
        }
        queueMicrotask(() => memory.coldError(message));
        return;
      }
      if (["ready", "analyze-scope"].includes(message.type)) {
        memory.messages.push(message); memory.coldHeld.push(message);
        return;
      }
      original(raw);
    };
    memory.coldBaseline = memory.coldCounts();
  }, catalog);
  const select = id => page.locator('.node-item[data-node-id="' + id + '"] .node-select').click();
  const resetOld = async () => {
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__;
      memory.state = structuredClone(memory.coldOld); memory.pushState();
    });
    await select("build");
  };
  const triggerColdRead = async () => {
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__;
      memory.coldRound = memory.coldCounts();
      memory.coldNext = { type: "select-node", nodeId: "lib", stateFirst: true };
    });
    await select("lib");
    await page.waitForFunction(() => {
      const memory = window.__ATLAS_TEST__;
      return memory.coldCounts().ready === memory.coldRound.ready + 1;
    });
  };
  const replyReady = () => page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.coldReply(memory.coldHeld.findLast(message => message.type === "ready"));
  });
  const scopeCount = () => page.evaluate(() => window.__ATLAS_TEST__.coldCounts()["analyze-scope"]);

  await triggerColdRead();
  await page.evaluate(() => window.__ATLAS_TEST__.pushState());
  check((await page.locator("#banner-text").textContent()).includes("恢复目录") &&
    await scopeCount() === 0 && await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__, counts = memory.coldCounts();
      return memory.state.status === "catalog" && counts.ready === memory.coldBaseline.ready + 1 &&
        ["analyze-project", "ai-request", "save-note"].every(type => counts[type] === memory.coldBaseline[type]);
    }), "旧节点点击遇到先state后NO_GRAPH，只恢复一次目录；无ID state不当成ready回执或重放其它操作");

  await replyReady();
  await page.waitForFunction(() => window.__ATLAS_TEST__.coldCounts()["analyze-scope"] === 1);
  check(await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, scope = memory.coldHeld.findLast(message => message.type === "analyze-scope");
    return scope.payload.nodeId === "catalog-main" && !("path" in scope.payload) &&
      scope.payload.projectId === memory.state.projectId && scope.payload.expectedSnapshotId === memory.state.graph.snapshotId &&
      document.querySelector('.node-item[data-node-id="catalog-main"]').classList.contains("active");
  }), "只有关联ready回执把旧target源码路径精确映射到新目录节点，并发送绑定新快照的单文件按需请求");

  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__, state = memory.state;
    const scope = memory.coldHeld.findLast(message => message.type === "analyze-scope");
    const pending = state.graph.nodes.find(node => node.id === "catalog-main");
    const source = structuredClone(memory.coldOld.graph.nodes.find(node => node.id === "lib").source);
    state.graph.snapshotId = "cold-read-completed"; source.snapshotId = state.graph.snapshotId;
    Object.assign(pending, { id: "parsed-cold-file", kind: "file", source, pendingSource: null, packageId: source.package.id });
    for (const edge of state.graph.edges) if (edge.to === "catalog-main") edge.to = pending.id;
    state.graph.packages = [source.package]; state.status = "partial"; state.selectedNodeId = pending.id;
    state.demandScope = { path: "src/lib.rs", kind: "file", completed: 1, total: 1, hasMore: false, cacheHit: false };
    memory.coldReply(scope);
  });
  await page.waitForFunction(() => document.querySelector('.node-item[data-node-id="parsed-cold-file"]')?.classList.contains("active"));
  check(await page.locator("#banner").isHidden() && await page.evaluate(() =>
    !window.__ATLAS_TEST__.messages.some(message => message.type === "analyze-project")),
    "冷重载续读成功采用已解析的真实文件节点，解除恢复提示而不运行全量");
  await resetOld();
  await page.locator('[data-inspector="notes"]').click();
  check(await page.locator("#note-body").inputValue() === "冷重载期间必须保留的笔记草稿",
    "旧图被目录替换及路径重新绑定后，原节点未保存笔记草稿仍完整保留");

  await triggerColdRead();
  await replyReady();
  const secondScope = await scopeCount();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.coldError(memory.coldHeld.findLast(message => message.type === "analyze-scope"));
  });
  check((await page.locator("#banner-text").textContent()).includes("读取仍未完成") &&
    await page.evaluate(() => {
      const memory = window.__ATLAS_TEST__;
      return memory.coldCounts().ready === memory.coldRound.ready + 1;
    }) && await scopeCount() === secondScope,
    "恢复后再次NO_GRAPH显示真实失败并停止，不形成ready或按需解析重试循环");

  await resetOld();
  await triggerColdRead();
  const beforeNewSelection = await scopeCount();
  await select("catalog-service");
  await replyReady();
  check(await page.locator('.node-item[data-node-id="catalog-service"]').evaluate(node => node.classList.contains("active")) &&
    await scopeCount() === beforeNewSelection,
    "等待目录回执时用户选择其它文件，旧续读不抢回选择也不自动解析旧路径");

  await resetOld();
  await triggerColdRead();
  const beforeRootSwitch = await scopeCount();
  await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.coldLateReady = memory.coldHeld.findLast(message => message.type === "ready");
    memory.coldLateState = structuredClone(memory.state);
    memory.state.projectRoot = "/test/another-root";
    memory.state.graph.project.root = memory.state.projectRoot;
    memory.pushState();
    memory.coldReply(memory.coldLateReady, memory.coldLateState);
  });
  check(await scopeCount() === beforeRootSwitch && (await page.locator("#project-path").textContent()).includes("/test/another-root"),
    "同项目ID切换根目录后，旧ready回执不能恢复旧选择或在新根目录启动解析");

  await resetOld();
  await page.locator('[data-inspector="analysis"]').click();
  await page.locator("#ai-question").fill("工作区重载不能自动重复此问题");
  const beforeAi = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.coldNext = { type: "ai-request", stateFirst: true };
    return memory.coldCounts();
  });
  await page.locator("#ai-send").click();
  check(await page.evaluate(before => {
    const counts = window.__ATLAS_TEST__.coldCounts();
    return counts["ai-request"] === before["ai-request"] + 1 && counts.ready === before.ready &&
      counts["analyze-scope"] === before["analyze-scope"] && counts["analyze-project"] === before["analyze-project"];
  }, beforeAi) && await page.locator("#ai-question").inputValue() === "工作区重载不能自动重复此问题",
    "AI请求的NO_GRAPH只显示失败并保留问题，不自动恢复后重放AI或全量");

  await resetOld();
  await page.locator('[data-inspector="notes"]').click();
  await page.locator("#note-title").fill("冷重载保留草稿");
  const beforeSave = await page.evaluate(() => {
    const memory = window.__ATLAS_TEST__;
    memory.coldNext = { type: "save-note", stateFirst: true };
    return memory.coldCounts();
  });
  await page.locator("#save-note").click();
  check(await page.evaluate(before => {
    const counts = window.__ATLAS_TEST__.coldCounts();
    return counts["save-note"] === before["save-note"] + 1 && counts.ready === before.ready &&
      counts["analyze-scope"] === before["analyze-scope"];
  }, beforeSave), "写入遇到NO_GRAPH保留失败，不把原保存操作自动迁移到新图重放");

  await resetOld();
  check(await page.locator("#note-body").inputValue() === "冷重载期间必须保留的笔记草稿" &&
    await page.locator("#note-title").inputValue() === "冷重载保留草稿",
    "写入失败及根目录往返后笔记标题与正文仍保持未保存草稿");

  await page.clock.install();
  await triggerColdRead();
  const beforeLateReady = await scopeCount();
  await page.clock.fastForward(46000);
  await replyReady();
  check(await scopeCount() === beforeLateReady,
    "目录恢复已真实超时后，迟到ready可以更新目录但不会重新启动自动按需续读");
}
