import { makeFixture } from "./ui-fixture.js";

/** 与真实归档工作图一致：语义父链在前，物理目录清单及第二条 contains 链在后。 */
export function makeHierarchyFixture() {
  const fixture = makeFixture(), base = fixture.graph.nodes.find(node => node.id === "build");
  const pkg = fixture.graph.packages[0], projectId = fixture.projectId, snapshotId = fixture.graph.snapshotId;
  const folder = (id, path, parentId) => ({
    id, name: path.split("/").at(-1) || "层级验证项目", qualifiedName: path, kind: path ? "directory" : "project",
    parentId, packageId: "", source: null, external: false, entryPoint: false, conditions: [],
    signature: "", documentation: "", summary: "合成目录清单；展开只浏览结构",
    pendingSource: { path, kind: "directory" }
  });
  const source = (id, path, kind, parentId) => ({
    ...base, id, name: kind === "file" ? path.split("/").at(-1) : id, kind, parentId,
    qualifiedName: "hierarchy_fixture::" + id, packageId: pkg.id, entryPoint: false, documentation: "", summary: "",
    source: { ...base.source, projectId, snapshotId, path, kind, symbol: id, package: { ...pkg },
      range: { start: { line: 0, character: 0 }, end: { line: 2, character: 1 } } }
  });
  const directories = [
    folder("h-backend", "backend", "root"), folder("h-src", "backend/src", "h-backend"),
    folder("h-modules", "backend/src/modules", "h-src"), folder("h-agent", "backend/src/modules/agent", "h-modules"),
    folder("h-approval", "backend/src/modules/agent/approval", "h-agent"),
    folder("h-execution", "backend/src/modules/agent/approval/execution", "h-approval"),
    folder("h-bulk", "backend/src/modules/agent/approval/bulk", "h-approval"),
    folder("h-attachments", "backend/src/modules/agent/attachments", "h-agent")
  ];
  const files = [
    source("h-agent-file", "backend/src/modules/agent/mod.rs", "file", "h-target"),
    source("h-crypto", "backend/src/modules/agent/approval/crypto.rs", "file", "h-target"),
    source("h-policy", "backend/src/modules/agent/approval/execution/policy.rs", "file", "h-target"),
    source("h-attachment-file", "backend/src/modules/agent/attachments/mod.rs", "file", "h-target"),
    ...Array.from({ length: 240 }, (_, i) =>
      source("h-bulk-file-" + i, "backend/src/modules/agent/approval/bulk/item" + i + ".rs", "file", "h-target"))
  ];
  const symbols = [
    source("h-run", files[0].source.path, "function", "h-agent-file"),
    source("h-encrypt", files[1].source.path, "function", "h-crypto"),
    source("h-allow", files[2].source.path, "function", "h-policy"),
    source("h-attach", files[3].source.path, "function", "h-attachment-file")
  ];
  const semantic = [
    folder("root", "", null),
    { ...fixture.graph.nodes.find(node => node.id === "pkg"), parentId: "root", name: "backend-package" },
    { ...fixture.graph.nodes.find(node => node.id === "lib"), id: "h-target", parentId: "pkg",
      name: "未链接文件", source: null, entryPoint: false },
    ...files, ...symbols
  ];
  const edge = (id, from, to, kind = "contains") => ({
    id, from, to, kind, confidence: "confirmed", evidence: "明确标记的合成层级证据", conditions: []
  });
  fixture.graph.nodes = [...semantic, ...directories];
  fixture.graph.packages = [pkg];
  fixture.graph.edges = [
    ...semantic.filter(node => node.parentId).map(node => edge("semantic-" + node.id, node.parentId, node.id)),
    ...directories.map(node => edge("catalog-contains-" + node.id, node.parentId, node.id)),
    ...files.map(node => {
      const path = node.source.path.slice(0, node.source.path.lastIndexOf("/"));
      return edge("catalog-contains-" + node.id, directories.find(dir => dir.qualifiedName === path).id, node.id);
    }),
    edge("h-call-policy", "h-encrypt", "h-allow", "calls"),
    edge("h-call-attachment", "h-run", "h-attach", "calls")
  ];
  fixture.graph.project.name = "atlas-ui-fixture · 目录层级（合成验证项目）";
  fixture.graph.coverage = { ...fixture.graph.coverage, filesDiscovered: files.length,
    filesAnalyzed: files.length, truncated: false, limitations: ["浏览器合成夹具，不是用户项目结果"] };
  fixture.analysisMode = "on-demand";
  fixture.workspace.view = {
    ...fixture.workspace.view, tab: "map", selectedNode: "h-agent", focusedNode: "h-agent",
    expanded: ["root", "pkg", "h-target", "h-backend", "h-src", "h-modules", "h-agent"],
    pinned: [], hidden: [], path: [], query: "", nodePositions: {}, zoom: 0,
    filters: ["layout:compact-v2", "direction:downstream"]
  };
  return fixture;
}

export async function verifyHierarchy(page, check, screenshots) {
  const card = id => page.locator('.graph-node[data-node-id="' + id + '"]');
  const has = async id => await card(id).count() === 1;
  const expand = async id => {
    await page.locator("#zoom-fit").click();
    await card(id).locator(".node-expand").click();
  };
  const analysisCount = () => page.evaluate(() => window.__ATLAS_TEST__.messages.filter(message =>
    ["analyze-project", "analyze-scope", "analyze-current", "analyze-directory", "expand-dependency"].includes(message.type)).length);
  await card("h-agent").waitFor({ state: "visible" });
  check(await has("h-approval") && await has("h-attachments") && await has("h-agent-file"),
    "目录下游聚焦保留当前目录、直属子目录和直属文件");
  check(!await has("h-crypto") && !await has("h-policy") && !await has("h-attachment-file") &&
    !await page.locator('.graph-node[data-node-id^="h-bulk-file-"]').count(),
    "已解析深层文件不会越过折叠目录直接平铺，目录在240个前置源码节点后仍可见");
  check(await card("h-approval").locator(".node-expand").getAttribute("aria-expanded") === "false" &&
    await card("h-attachments").locator(".node-expand").count() === 1,
    "中间目录有独立展开按钮和折叠状态");
  const before = await analysisCount();
  await expand("h-approval");
  check(await has("h-crypto") && await has("h-execution") && await has("h-bulk") && !await has("h-policy"),
    "展开approval只显示crypto及execution/bulk下一层，保留独立子目录");
  await expand("h-execution");
  check(await has("h-policy") && !await has("h-allow"), "展开execution显示直属文件，文件内符号继续折叠");
  await expand("h-policy");
  check(await has("h-allow"), "继续展开文件才显示其函数");
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/directory-hierarchy-expanded.png", fullPage: false });
  await expand("h-execution");
  check(!await has("h-policy") && !await has("h-allow") && await has("h-execution"),
    "折叠中间目录同时收起后代文件与代码，目录节点保留");
  await expand("h-execution");
  check(await has("h-policy") && await has("h-allow"), "重新展开中间目录恢复用户已展开的子层状态");
  await expand("h-approval");
  check(!await has("h-crypto") && !await has("h-execution") && !await has("h-policy") && await has("h-approval"),
    "折叠上层approval恢复清晰的目录分组");
  check(await analysisCount() === before, "目录与已解析文件展开收起不隐式启动分析或外部源码加载");
  await page.locator("#maximize-map").click();
  await expand("h-attachments");
  check(await has("h-attachment-file"), "最大化画布中仍可独立展开attachments目录");
  await expand("h-attachments");
  check(!await has("h-attachment-file"), "最大化画布中收起目录后代消失");
  await page.locator("#maximize-map").click();

  // 双父链必须保留两种阅读入口：目录用物理树，真正的包/分组聚焦用语义树。
  await page.locator("#breadcrumbs button").first().click();
  await page.locator("#zoom-fit").click();
  check(await has("pkg"), "项目地图保留独立包节点");
  check(await has("h-target") && await card("h-target").locator(".node-expand").getAttribute("aria-expanded") === "false",
    "目录视图中的语义分组仍显示可进入内容的加号，不被旧展开状态渲染为空分组减号");
  await expand("h-target");
  check(await has("h-agent-file") && (await page.locator("#breadcrumbs").textContent()).includes("未链接文件"),
    "直接展开分组进入它的语义层级并显示真实文件，不复制来源节点");
  await page.locator("#focus-back").click();
  check(await has("pkg") && await has("h-backend"), "从分组返回恢复原项目目录视图");
  await page.locator("#zoom-fit").click();
  await card("pkg").dblclick();
  await card("h-target").waitFor({ state: "visible" });
  check(await has("h-target"), "聚焦包后保留独立的构建目标或未链接文件分组");
  if (await card("h-target").locator(".node-expand").getAttribute("aria-expanded") === "true") await expand("h-target");
  check(!await has("h-crypto") && await has("h-target"), "收起语义分组会收起它的文件，不受物理目录父链干扰");
  await expand("h-target");
  check(await page.locator('.graph-node[data-node-id^="h-"]').count() > 2 &&
    await page.locator(".graph-node").count() <= 220 && await has("pkg") && await has("h-target"),
    "展开大分组遵守画布上限并优先保留包和分组祖先");
  check(await analysisCount() === before, "包与分组的浏览不触发全项目递归分析");
  await page.locator("#zoom-fit").click();
  await page.screenshot({ path: screenshots + "/package-group-hierarchy.png", fullPage: false });
}
