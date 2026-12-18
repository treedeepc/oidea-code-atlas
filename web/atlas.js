import { setupNovel } from "./atlas-novel.js";
import {
  NODE_LABELS, EDGE_LABELS, AI_LABELS, REQUEST_LABELS, ACTIVE_REQUESTS, GRAPH_LIMIT, MIN_GRAPH_ZOOM, canUpdateRequest,
  text, array, clamp, shortHash, label, lines, prettyTime, currentProject, fullAnalysisCompletion, snapshot,
  normalizeWorkspace, normalizeGraph, applyGraphDelta, indexGraph, initialExpanded, ancestors, boundPayload, recordsForSource, analysisIsCurrent, analysisFamily, describeGraphRelation, analysisScopeRoot,
  layoutGraph, graphNodeContext, sourceCommentPreview, routeGraphEdge, nodeInAnalysisScope, anchorKey, sameAnchor, sameNoteSource, sameSourceFamily, wheelIntent,
  positionLayout, graphPoint, translatedNodePositions, nodesInSelectionRect, canOpenSource, edgeVisibleByDefault, navigationSections, sanitizePanelWidths, fittedPanelWidths, PANEL_WIDTH_LIMITS,
  relatedNote, matchingBinding, latestRevision, noteBody, anchorSummary, anchorDetails, sourceLines, relationLegendType,
  viewForSave, restoreView, collectAnchors, validateBundle, validateAiResultText, RequestGate
} from "./atlas-core.js";
import { projectTour, responsibility } from "./atlas-tour.js";
import { projectLanguages } from "./atlas-languages.js";
import { createRuntimeView, matchingRuntimeView } from "./atlas-runtime-view.js";
import { canExplainNode, scopeMatchesNode, recordsForAiNode, aiRecordIsCurrent, scopeCoverageText } from "./atlas-ai-scope.js";
import { archivedDirectory, analysisWorkingSetNotice } from "./atlas-analysis-state.js";
import { installArchiveFilePager, relationPageProgressText } from "./atlas-archive-pages.js";
import { mergeSettingsUpdate, mergeGlobalSettingsUpdate, settingsSaveConfirmed, settingsBackendLabel } from "./atlas-settings.js";
import { ChunkAssembler, encodeTransport } from "./atlas-transport.js";
import { renderMarkdownPreview, parseStreamingAnalysis } from "./atlas-markdown.js";
import { renderProjectOverview } from "./atlas-overview.js";
import { installSourceCommentTooltip } from "./atlas-comments.js";
import { fileDependencies, readingLayout, summaryQuestion } from "./atlas-explore.js";
import { createSearchUI } from "./atlas-search-ui.js";
import { createExplorer } from "./atlas-tools.js";
import { createReadingGuide } from "./atlas-reading-guide.js";
import { fillAnalysisBudgetFields, readAnalysisBudgetFields, validateAnalysisBudgetFields,
  installAnalysisBudgetUI, analysisBudgetNotice, analysisArchiveBudget } from "./atlas-budgets.js";

const $ = id => document.getElementById(id);
const $$ = selector => [...document.querySelectorAll(selector)];
const host = window.openidea;
const connected = Boolean(host && typeof host.postMessage === "function" && typeof host.onMessage === "function");
const gate = new RequestGate();
const transport = new ChunkAssembler();
let state = { graph: null, workspace: normalizeWorkspace(null), projectRoot: "", status: connected ? "loading" : "disconnected", warnings: [], capabilities: {} };
let view = restoreView(null, null);
let graphIndex = indexGraph(null);
const ui = {
  tab: "overview", inspector: "source", kind: "all", edgeKind: "all", candidates: true, showExternalUsers: true,
  stagedFullTaskId: null, stagedFullPaths: new Set(),
  direction: null, scopeMode: null, analysisScope: null, inspectorPinned: false, inspectorOpen: false, canvasMaximized: false, nodeDetailOpen: false, detailDialogKind: null, focusHistory: [], fileFocusCommands: new Set(), detail: null, sourceLoading: false, sourceError: "", allEdges: false, drawnEdges: 0, layoutAnchorId: null, selectedEdgeId: null, highlightEdgeKind: null,
  layout: null, visible: null, nodeMenu: null, graphNodes: new Map(), cancelGraphDrag: null, listOverride: null, navigationCollapsed: new Set(["dependencies"]), cancelPanelResize: null, flowIndex: -1, activeNoteId: null,
  noteDrafts: new Map(), notePreferences: new Map(), analysisNoteLinks: new Map(), readingDrafts: new Map(), reading: null,
  requestStreams: new Map(), aiResult: null, aiResultDrafts: new Map(), pending: new Set(), timers: new Map(), analysisBinding: null, retiredAnalysisTasks: new Set(), initialProject: null, runtimeReady: false, commandSelection: null,
  viewDirty: false, settingsDirty: false, settingsEditVersion: 0, settingsFeedback: null, analysisSettingsDirty: false, analysisSettingsEditVersion: 0, globalModelUpdate: null, migration: null, toastTimer: null, fitPending: false, lastErrorType: null, importBundle: null, windowUnsupported: false, staleRecovery: null, staleRecoveryCutoff: null, graphRecovery: null, selectionVersion: 0, bannerOwner: null,
  bannerNotice: null, dismissedBanners: new Set(), bannerRequests: new Map(),
  sourceNavigationRequest: null, sourceNavigationRetry: null,
  graphSelection: new Set(), suppressGraphMenuUntil: 0, hideExternalEdges: false, inspectorMaximized: false
};
const sourceComments = installSourceCommentTooltip({
  container: $("graph-nodes"), tooltip: $("source-comment-tooltip"), readNode: id => graphIndex.nodes.get(id),
  isBlocked: () => ui.tab !== "map" || Boolean(ui.nodeMenu) || $("graph-viewport").matches(".dragging,.node-dragging")
});
const analysisBudgets = installAnalysisBudgetUI({
  onAdjust: code => {
    openSettings();
    $("analysis-budget-settings").open = true;
    const input = code ? document.querySelector('[data-analysis-budget="' + code + '"]') : $("config-max-files");
    input?.focus();
  },
  onRestore: () => {
    editAnalysisSettings();
    setAnalysisSettingsStatus("推荐预算已填入草稿；点击「保存配置」后生效。");
  }
});
const archiveFilePager = installArchiveFilePager({ onRequest: payload => send("archive-file-page", payload) });
const now = () => new Date().toISOString();
const uid = prefix => prefix + "-" + (globalThis.crypto?.randomUUID?.() || Date.now().toString(36) + "-" + Math.random().toString(36).slice(2));
const runtimeView = createRuntimeView({
  clientId: uid("view"), send: payload => send("runtime-view-checkpoint", payload),
  read: () => ({
    projectId: currentProject(state), projectRoot: state.projectRoot, expectedSnapshotId: snapshot(state),
    view: viewForSave(view, ui.tab), viewDirty: ui.viewDirty,
    ui: { selectedEdgeId: ui.selectedEdgeId, highlightEdgeKind: ui.highlightEdgeKind,
      inspector: ui.inspector, inspectorOpen: ui.inspectorOpen, canvasMaximized: ui.canvasMaximized,
      graphSelection: [...ui.graphSelection], listOverride: ui.listOverride,
      navigationCollapsed: [...ui.navigationCollapsed], activeNoteId: ui.activeNoteId,
      readingId: state.workspace.readings.find(record => record.id === ui.reading?.id)?.id || null }
  })
});
function assertWindowCanMove() {
  const message = $("ai-question").value.trim() && $("ai-question").value !== ui.submittedQuestion ?
    "解读问题尚未提交，请先发送或清空再切换窗口。" :
    isBusy("ai-request") ? "AI 解读正在提交，请等宿主确认后再切换窗口。" :
    ui.settingsDirty || ui.analysisSettingsDirty ? "设置仍有未保存的修改，请先保存设置再切换窗口。" :
    [...ui.noteDrafts.values()].some(draft => draft.dirty) ? "仍有未保存的笔记，请先保存笔记再切换窗口。" :
    ui.reading?.dirty || [...ui.readingDrafts.values()].some(draft => draft.dirty) ?
      "仍有未保存的阅读记录，请先保存记录再切换窗口。" :
    [...ui.aiResultDrafts.values()].some(value => Boolean(value?.trim())) ?
      "仍有未接收的解读结果，请先接收或清理结果再切换窗口。" : null;
  if (message) throw new Error(message);
}
function requestWindowMode(mode) {
  try { assertWindowCanMove(); send("set-window-mode", runtimeView.modePayload(mode)); }
  catch (error) { showBanner(errorMessage(error), "error", "generic", uid("notice")); }
}
const selectedNode = () => graphIndex.nodes.get(view.selectedNode) || null;
const revision = () => state.workspace.revision;
const isBusy = type => [...ui.pending].some(id => gate.get(id)?.type === type);
const settingsBusy = () => isBusy("save-config") || isBusy("save-ai-config");
const archivePageBusy = () => [...ui.pending].some(id => {
  const request = gate.get(id);
  return request?.type === "archive-file-page" && request.projectId === currentProject(state) &&
    request.root === state.projectRoot && request.snapshot === snapshot(state) &&
    request.payload.path === state.analysisArchive?.filePage?.path;
});
const ANALYSIS_REQUESTS = new Set(["ready", "refresh", "analyze-project", "analysis-resume", "analyze-scope", "analyze-current"]);
const canResumeFullScan = () => state.analysisResume && Number.isInteger(state.analysisResume.completed) &&
  state.analysisResume.completed > 0 && state.analysisResume.total > state.analysisResume.completed &&
  state.analysisTask?.status !== "running";
function closeProjectAnalysisMenu() {
  $("analysis-project-menu").hidden = true;
  $("analyze-project").setAttribute("aria-expanded", "false");
}
function reconcileAnalysisState(reason) {
  // Wasm 限额 trap 会直接销毁后端实例；停止命令会收到“任务不存在/已结束”。
  // 不复活旧任务，也不伪造停止成功；读取宿主真实小状态并展示已保存断点。
  closeProjectAnalysisMenu();
  showBanner(reason + "；正在同步宿主实际任务状态，已保存进度不会被清空。", "warning", "analysis-sync");
  if (!isBusy("ready")) send("ready", {}, { analysisStatusSync: true });
}
const analysisRunning = () => state.analysisTask?.status === "running" || Boolean(state.analysisProgress) ||
  state.status === "loading" && ui.initialProject !== null;
const analysisBusy = () => analysisRunning() || [...ANALYSIS_REQUESTS].some(isBusy);
const catalogPending = () => state.analysisMode === "on-demand" && state.status === "catalog" &&
  !array(state.graph?.coverage?.errors).length && !array(state.warnings).length &&
  !state.fileAnalysisError && !state.error && !analysisBudgetNotice(state);
const onDemandCoverageText = coverage => state.analysisMode === "scope" && state.analysisTask?.status === "running" ?
  "目录范围 · 后台读取" : ["on-demand", "scope"].includes(state.analysisMode) && ["partial", "paused"].includes(state.status) ?
    coverage?.filesAnalyzed < coverage?.filesDiscovered ? "按需范围 · 其余源码尚未解析" : "按需范围 · 仅覆盖本次解析范围" : "";
const scopeTask = () => state.analysisTask?.mode === "scope" && ["directory", "layer"].includes(state.analysisTask.scope?.kind) ? state.analysisTask : null;
function scopeProgressText(task = scopeTask()) {
  if (!task) return "";
  const result = task.result || state.demandScope || {}, progress = state.analysisProgress || {};
  const completed = result.completed ?? progress.completed ?? 0;
  const attempted = result.attempted ?? progress.attempted ?? completed, total = result.total ?? progress.total ?? 0;
  const target = task.scope.label || task.scope.path || "项目目录";
  return (task.scope.kind === "layer" ? "当前层：" : "") + target + (total ? " · 已完成 " + completed + " / " + total + " 个文件 · 已尝试 " + attempted +
    " · 尚未读取 " + Math.max(0, total - attempted) : " · 正在准备目录范围");
}
function scopeStopMessage(task = scopeTask()) {
  if (!task || task.status === "running") return "";
  const workingNotice = analysisWorkingSetNotice(state);
  if (workingNotice && task.id === state.analysisTask?.id) return workingNotice.message;
  const reason = { "budget-limit": "目录分析因预算停止", "relation-buffer-limit": "目录分析因关系候选缓冲上限停止",
    "listing-limit": "目录分析因清单枚举上限停止", replaced: "目录分析已被新的范围任务替换" }[task.reason];
  return (reason || (task.status === "failed" ? "目录分析失败" : task.status === "completed" ? "所选目录分析完成" : "目录分析已停止")) +
    "；" + scopeProgressText(task) + (task.status === "completed" ? "。结果仅覆盖所选目录。" : "。已纳入结果仍可阅读，未纳入批次不计为完成。");
}
function canReplaceDirectoryTask(node) {
  const task = scopeTask();
  return task?.status === "running" && node?.pendingSource?.kind === "directory" &&
    node.pendingSource.path !== task.scope.path && !ui.analysisBinding?.syncPending &&
    !isBusy("analysis-cancel") && ![...ANALYSIS_REQUESTS].some(isBusy);
}
function samePreviewSource(before, after) {
  return before && after && before.projectId === after.projectId && before.path === after.path &&
    typeof before.contentHash === "string" && before.contentHash.length > 0 && before.contentHash === after.contentHash &&
    before.unsaved === after.unsaved && Boolean(before.package?.id) && before.package.id === after.package?.id &&
    JSON.stringify(before.range) === JSON.stringify(after.range);
}
const searchUI = createSearchUI({
  context: () => ({state,view,ui,index:graphIndex}),
  refresh: () => { markViewDirty(); renderMap(); fitGraph(); },
  preview: id => { ui.inspector="source"; selectNode(id); if (ui.canvasMaximized) openNodeDetailDialog(); }, send, icon
});
const explorer = createExplorer({
  setTab,
  context: () => ({ state, ui, view, index:graphIndex }),
  select: id => { ui.inspector = "source"; selectNode(id,true); },
  redraw: renderMap, change: markViewDirty, choose: updateGraphSelection, center: centerNode,
  explain: requestAi, notify: message => toast(message,"warning"),
  openGuide: route => readingGuide.applyRoute(route)
});
const readingGuide = createReadingGuide({
  getContext: () => ({ graph: state.graph, projectId: currentProject(state), snapshotId: snapshot(state),
    selectedNodeId: view.selectedNode, path: view.path, candidates: ui.candidates, connected, aiBusy: isBusy("ai-request"),
    aiEnabled: state.workspace.config.ai.mode !== "disabled",
    question: $("ai-question").value }),
  onApplyRoute: route => {
    view.path = [...route.nodeIds]; ui.flowIndex = 0; ui.inspector = "source";
    if (route.kind === "business") {
      if ($("node-density").value === "original") $("node-density").value = "semantic";
      view.zoom = Math.max(view.zoom, .85);
    }
    selectNode(route.nodeIds[0], true);
    if (route.kind !== "business") fitGraph();
  },
  onSelectStep: id => { ui.inspector = "source"; selectNode(id, true); },
  onClearRoute: () => { view.path = []; ui.flowIndex = -1; markViewDirty(); renderMap(); },
  onOpenSource: id => send("open-source", { nodeId: id }),
  onExplain: request => requestAi(request.kind, request),
  onWriteSummary: values => {
    createReading(true);
    Object.assign(ui.reading, values, { dirty: true });
    ui.readingDrafts.set(currentProject(state) + ":" + ui.reading.id, ui.reading);
    setTab("records"); renderJournal(); renderStatus(); $("reading-title").focus();
  }
});

// 项目文本与源码只写入 textContent；AI 正文由独立 Markdown 组件创建固定 DOM，禁止拼接原始 HTML / SVG。
function element(tag, className, value) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (value != null) node.textContent = text(value);
  return node;
}
function svgElement(tag, attributes = {}, value) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [key, val] of Object.entries(attributes)) node.setAttribute(key, text(val));
  if (value != null) node.textContent = text(value);
  return node;
}
function button(value, className, action, title) {
  const node = element("button", className, value);
  node.type = "button";
  if (title) node.title = title;
  node.addEventListener("click", action);
  return node;
}
// 图标仅来自固定路径表，用户源码与名称始终通过 textContent 显示。
const ICON_PATHS = {
  code: ["M8 5 2 12l6 7m8-14 6 7-6 7M14 3l-4 18"],
  // 图标统一为 IDE 风格的 24px 线性图形；导航与节点类别保持同一套语义。
  file: ["M6 3h9l5 5v13H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z", "M15 3v6h5M8 13h8M8 17h6"],
  package: ["m12 3 9 5v8l-9 5-9-5V8l9-5Z", "m3 8 9 5 9-5M12 13v8M7.5 5.5l9 5"],
  project: ["M3 7h7l2 3h9v10H3V7Z", "M3 7V4h7l2 3h7v3"],
  module: ["M4 4h7v7H4zM15 4h5v5h-5zM15 15h5v5h-5zM4 15h7v5H4z", "M11 7h4M11 18h4M7 11v4"],
  function: ["M9 5C6.5 5 6 6.5 6 9v6c0 2.5-.5 4-3 4", "M3 12h7", "M14 8l6 8M20 8l-6 8"],
  component: ["M9 3h6v6H9zM3 15h6v6H3zM15 15h6v6h-6z", "M12 9v3M6 15v-3h12v3"],
  style: ["M9 3 7 21M17 3l-2 18M4 8h16M3 16h16"],
  target: ["M5 3v18", "M5 4h13l-3 5 3 5H5", "M8 18h12"],
  type: ["M12 3 3 8v8l9 5 9-5V8l-9-5Z", "M3 8l9 5 9-5M12 13v8"],
  macro: ["m13 2-8 12h6l-1 8 9-12h-6l1-8Z"],
  chevron: ["m9 5 7 7-7 7"],
  pin: ["M9 3h6l-1 6 4 4v2H6v-2l4-4-1-6ZM12 15v6"],
  map: ["m3 5 6-2 6 2 6-2v16l-6 2-6-2-6 2V5Z", "M9 3v16M15 5v16"],
  history: ["M3 9l9-6 9 6H3zM5 12v6m5-6v6m4-6v6m5-6v6M3 21h18"],
  study: ["M12 6.7C9 4.6 5.6 4.2 2 5.1V19c3.6-.9 7-.5 10 1.6 3-2.1 6.4-2.5 10-1.6V5.1c-3.6-.9-7-.5-10 1.6Zm0 0v13.9","M15 5.2V13l2-1.6 2 1.6V4.7c-1.35-.06-2.69.11-4 .5Z"],
  novel: ["M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14"],
  journal: ["M5 3h14v18H5zM8 7h8M8 11h8M8 15h5"],
  overview: ["M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z"],
  save: ["M5 3h12l4 4v14H3V3h2Z", "M7 3v6h10V3M7 21v-8h10v8"],
  restore: ["M3 4v6h6M4 9a8 8 0 1 1-1 7"],
  window: ["M14 3h7v7M21 3 11 13", "M11 5H3v16h16v-8"],
  dock: ["M3 3h18v18H3zM15 3v18M7 8l4 4-4 4"],
  import: ["M12 3v12m-4-4 4 4 4-4M4 16v5h16v-5"],
  export: ["M12 16V4m-4 4 4-4 4 4M4 16v5h16v-5"],
  format: ["M3 4h7v5H3zM14 4h7v5h-7zM3 15h7v5H3zM14 15h7v5h-7zM6 9v6M18 9v6"],
  list: ["M8 5h13M8 12h13M8 19h13M3 5h1M3 12h1M3 19h1"],
  fit: ["M3 9V3h6M15 3h6v6M21 15v6h-6M9 21H3v-6"],
  maximize: ["M3 3h18v18H3zM8 8h8v8H8z"],
  minimize: ["M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5", "M9 5v4H5M15 5v4h4M19 15h-4v4M9 19v-4H5"],
  folder: ["M3 5h7l2 3h9v12H3zM3 10h18"],
  children: ["M9 3h6v5H9zM12 8v4M5 16v-4h14v4M2 16h6v5H2zM16 16h6v5h-6z"],
  back: ["m10 5-7 7 7 7M3 12h18"]
};
function icon(name, className = "") {
  const svg = svgElement("svg", { class: "ui-icon " + className, viewBox: "0 0 24 24", "aria-hidden": "true" });
  for (const d of ICON_PATHS[name] || ICON_PATHS.code) svg.append(svgElement("path", { d }));
  if (name === "study") svg.lastElementChild.setAttribute("fill", "currentColor");
  return svg;
}
function nodeIcon(kind) {
  return ({ project: "project", directory: "project", package: "package", target: "target", file: "file", configuration: "file", module: "module",
    function: "function", method: "function", constructor: "function", component: "component", class: "type", interface: "type", record: "type", annotation: "type", object: "type", field: "code", property: "code", macro: "macro", struct: "type", enum: "type", trait: "type",
    element: "code", selector: "style", "style-variable": "style", impl: "type", type: "type", union: "type", constant: "code" })[kind] || "code";
}
function installActionIcons() {
  const actions = { "save-view": "save", "restore-view": "restore", "open-window": "window", "dock-window": "dock",
    "import-open": "import", export: "export", "focus-back": "back", "reset-map": "restore",
    "format-map": "format", "toggle-node-list": "list" };
  for (const [id, name] of Object.entries(actions)) $(id).prepend(icon(name));
  for (const tab of $$("[data-tab]")) tab.prepend(icon(tab.dataset.tab === "records" ? "journal" : tab.dataset.tab));
  $("reading-switch").prepend(icon("novel"));
  $("reading-switch").append(icon("chevron","reading-chevron"));
  $("zoom-fit").replaceChildren(icon("fit"));
  $("inspector-pin").replaceChildren(icon("pin"));
}
function pauseBannerHide() {
  const notice = ui.bannerNotice;
  if (notice?.timer == null) return;
  clearTimeout(notice.timer); notice.timer = null;
  notice.remaining = Math.max(0, notice.remaining - (Date.now() - notice.started));
}
function scheduleBannerHide() {
  const notice = ui.bannerNotice, banner = $("banner");
  if (!notice?.autoHide || notice.timer != null || banner.hidden || document.hidden ||
      banner.matches(":hover") || banner.contains(document.activeElement)) return;
  notice.started = Date.now();
  notice.timer = setTimeout(() => {
    if (ui.bannerNotice !== notice) return;
    notice.timer = null; notice.remaining = 0;
    dismissBanner();
  }, notice.remaining);
}
function dismissBanner() {
  const banner = $("banner"), focused = banner.contains(document.activeElement);
  if (ui.bannerNotice) {
    ui.dismissedBanners.add(ui.bannerNotice.key);
    if (ui.dismissedBanners.size > 64) ui.dismissedBanners.delete(ui.dismissedBanners.values().next().value);
  }
  showBanner("");
  if (focused) {
    const details = $("analysis-budget-review");
    const target = details.getClientRects().length && !details.disabled ? details :
      document.querySelector('.workspace-tab.active');
    target?.focus({ preventScroll: true });
  }
}
function showBanner(message, kind = "", owner = "generic", requestId = null) {
  const banner = $("banner");
  if (!message) {
    pauseBannerHide(); ui.bannerNotice = null; ui.bannerOwner = null;
    banner.hidden = true; $("banner-text").textContent = "";
    return;
  }
  // 终态通知按项目和任务去重；重复 state/心跳只更新正文，不重置阅读时间。
  const task = owner === "analysis-task" ? state.analysisTask : null;
  let key = JSON.stringify([currentProject(state), state.projectRoot, owner, kind,
    task ? [task.id, task.status, task.reason || ""] : message]);
  if (!task) {
    // 新请求的同文案失败是新通知；无请求 ID 的 state 重放沿用最近一次失败，不能复活已关闭提示。
    if (requestId) {
      ui.bannerRequests.set(key, requestId);
      if (ui.bannerRequests.size > 64) ui.bannerRequests.delete(ui.bannerRequests.keys().next().value);
    }
    key = JSON.stringify([key, ui.bannerRequests.get(key) || null]);
  }
  if (ui.dismissedBanners.has(key)) return;
  if (ui.bannerNotice?.key !== key) {
    pauseBannerHide();
    ui.bannerNotice = { key, autoHide: owner === "analysis-task" && kind !== "error",
      remaining: 8000, started: 0, timer: null };
  }
  ui.bannerOwner = owner;
  banner.hidden = false; banner.className = "banner " + kind;
  if ($("banner-text").textContent !== message) $("banner-text").textContent = message;
  scheduleBannerHide();
}
function toast(message, kind = "") {
  clearTimeout(ui.toastTimer);
  $("toast-region").replaceChildren(element("div", "toast " + kind, message));
  ui.toastTimer = setTimeout(() => $("toast-region").replaceChildren(), kind === "error" ? 7000 : 4500);
}
function errorMessage(error) { return text(error?.message || error || "操作未完成"); }
function recoverStaleSource(entry) {
  // 错误仍可提示原保存失败，但过期上下文不能触发当前项目的新一轮分析。
  if (entry?.snapshot && snapshot(state) && entry.snapshot !== snapshot(state)) return;
  if (entry?.staleRecoverySelection || entry?.staleRecoveryRefresh) {
    if (ui.staleRecovery) ui.staleRecovery.phase = "failed";
    ui.sourceLoading = false;
    ui.sourceError = "项目仍在更新，暂时无法取得当前源码。请稍后重新分析；未保存内容已保留。";
    showBanner(ui.sourceError, "warning", "stale-source"); renderSource();
    return;
  }
  const cutoff = ui.staleRecoveryCutoff;
  if (entry && cutoff?.projectId === currentProject(state) && cutoff.root === state.projectRoot && entry.startedAt <= cutoff.at) return;
  if (ui.staleRecovery?.projectId === currentProject(state) && ui.staleRecovery.phase === "refreshing") return;
  ui.staleRecovery = { projectId: currentProject(state), root: state.projectRoot,
    cause: entry?.type || "select-node", phase: "refreshing", requestId: null };
  ui.sourceLoading = false; ui.sourceError = "";
  showBanner("项目源码有更新，正在重新取得目录与当前范围。已保留未保存内容。", "", "stale-source");
  // 只恢复地图与只读预览；AI、写入和编辑器跳转必须由用户再次明确发起。
  const awaiting = [...ui.pending].map(id => gate.get(id)).find(request =>
    request?.id === gate.latestSnapshotRequest && ANALYSIS_REQUESTS.has(request.type));
  if (awaiting) ui.staleRecovery.requestId = awaiting.id;
  else {
    // 过期读取仅重新取得按需目录与当前范围；全项目分析必须由用户明确发起。
    const id = send("ready", {}, { staleRecoveryRefresh: true });
    if (ui.staleRecovery) { ui.staleRecovery.requestId = id; if (!id) ui.staleRecovery.phase = "failed"; }
  }
}


function readRecoveryTarget(node) {
  if (!node || node.external) return null;
  const pending = node.pendingSource;
  const directory = ["project", "directory"].includes(node.kind);
  if (!pending && !directory && node.source?.projectId !== currentProject(state)) return null;
  const kind = pending?.kind || (directory ? "directory" : "file");
  let path = pending ? pending.path : directory ? node.kind === "project" ? "" : node.qualifiedName : node.source?.path;
  if (!["file", "directory"].includes(kind) || typeof path !== "string" || /[\\\0]/.test(path)) return null;
  const root = text(state.projectRoot).replace(/\/+$/, "");
  if (path.startsWith("/")) {
    if (!root || !path.startsWith(root + "/")) return null;
    path = path.slice(root.length + 1);
  }
  if (/^[A-Za-z]:/.test(path) || path.split("/").some(part => part === "." || part === ".." || !part) &&
      !(path === "" && kind === "directory")) return null;
  return { path, kind };
}
function currentReadRecovery(entry) {
  return entry && ["select-node", "analyze-scope"].includes(entry.type) && entry.readTarget &&
    entry.projectId === currentProject(state) && entry.root === state.projectRoot &&
    entry.readSelectionVersion === ui.selectionVersion;
}
function currentGraphRecovery(entry) {
  const recovery = ui.graphRecovery;
  return recovery && recovery.projectId === currentProject(state) && recovery.root === state.projectRoot &&
    recovery.selectionVersion === ui.selectionVersion &&
    (!entry || recovery.requestId === entry.id || recovery.readRequestId === entry.id);
}
function failGraphRecovery(message) {
  if (ui.graphRecovery) ui.graphRecovery.phase = "failed";
  ui.sourceLoading = false; ui.sourceError = message;
  showBanner(message, "warning", "no-graph"); renderSource();
}
function recoverMissingGraph(entry, explanation) {
  if (!currentReadRecovery(entry)) return false;
  if (entry.graphRecoveryAttempt) {
    failGraphRecovery(explanation + " [NO_GRAPH]。目录恢复后的读取仍未完成，请重新选择后重试；未保存内容已保留。");
    return true;
  }
  if (currentGraphRecovery()) return true;
  const recovery = ui.graphRecovery = { projectId: entry.projectId, root: entry.root,
    selectionVersion: ui.selectionVersion, target: entry.readTarget, phase: "ready", requestId: null };
  ui.detail = null; ui.sourceLoading = false; ui.sourceError = "";
  showBanner("宿主工作区已重载，正在恢复目录并重新定位刚才选择的文件。未保存内容已保留。", "", "no-graph");
  recovery.requestId = send("ready", {}, { graphRecoveryReady: true });
  if (!recovery.requestId) failGraphRecovery("目录恢复请求未能发送，请稍后重试。未保存内容已保留。");
  return true;
}
function resumeGraphRecovery(entry) {
  if (!entry?.graphRecoveryReady || ui.graphRecovery?.requestId !== entry.id) return false;
  const recovery = ui.graphRecovery;
  if (!currentGraphRecovery(entry) || recovery.phase !== "ready") {
    ui.graphRecovery = null;
    if (ui.bannerOwner === "no-graph") showBanner("");
    return false;
  }
  // 必须等这次 ready 的关联回执；同项目无 requestId 的 state 只更新目录，不自动续读。
  const matches = array(state.graph?.nodes).filter(node => {
    const target = readRecoveryTarget(node);
    return target && target.path === recovery.target.path && target.kind === recovery.target.kind &&
      (node.pendingSource || node.kind === "file");
  });
  const pending = matches.filter(node => node.pendingSource);
  const candidates = pending.length ? pending : matches;
  if (candidates.length !== 1) {
    failGraphRecovery("目录已恢复，但无法唯一定位刚才选择的源码。请在当前目录重新选择文件；未保存内容已保留。");
    return true;
  }
  const node = candidates[0];
  view.selectedNode = node.id;
  ui.graphSelection = new Set([node.id]);
  view.expanded = [...new Set([...view.expanded, ...ancestors(node.id, graphIndex)])];
  ui.activeNoteId = ui.notePreferences.get(currentProject(state) + ":" + node.id) || null;
  ui.detail = null; ui.sourceError = ""; ui.selectedEdgeId = null; ui.fitPending = true;
  recovery.phase = "reading";
  markViewDirty(); renderMap(); renderInspector();
  const meta = { graphRecoveryAttempt: true, explicitRead: true };
  recovery.readRequestId = node.pendingSource ? requestDemandScope(node.id, meta) : loadSelection(meta);
  if (!recovery.readRequestId) failGraphRecovery("目录已恢复，当前读取尚未开始，请在所选节点重试。未保存内容已保留。");
  return true;
}
function finishGraphRecovery(entry) {
  if (!entry?.graphRecoveryAttempt || !currentGraphRecovery(entry)) return;
  ui.graphRecovery = null;
  if (ui.bannerOwner === "no-graph") showBanner("");
}

function currentSourceNavigation(entry) {
  return entry?.type === "open-source" && entry.id === ui.sourceNavigationRequest &&
    entry.projectId === currentProject(state) && entry.root === state.projectRoot &&
    entry.snapshot === snapshot(state) && entry.sourceSelectionVersion === ui.selectionVersion;
}
function currentSourceNavigationRecovery(entry) {
  return entry?.sourceNavigationRecovery && entry.projectId === currentProject(state) &&
    entry.root === state.projectRoot && entry.snapshot === snapshot(state) &&
    entry.readSelectionVersion === ui.selectionVersion && entry.payload.nodeId === view.selectedNode;
}
function sourceNavigationNeedsRead(node) {
  const target = ui.sourceNavigationRetry;
  return target && target.nodeId === node.id && target.projectId === currentProject(state) &&
    target.root === state.projectRoot && target.snapshot === snapshot(state);
}
function send(type, payload = {}, meta = {}) {
  if (!connected) { showBanner("尚未连接宿主。请在 OpenIDEA 的 Atlas 工具窗口中打开此页面。", "warning"); return null; }
  if (type === "ready") payload = { ...payload, runtimeClientId: runtimeView.clientId };
  const replaceDirectory = type === "analyze-scope" && payload.directoryAnalysis === true &&
    canReplaceDirectoryTask(graphIndex.nodes.get(payload.nodeId));
  if (["refresh", "analyze-project", "analysis-resume", "analyze-scope", "analyze-current", "archive-file-page"].includes(type) && analysisBusy() && !replaceDirectory) {
    toast("当前项目仍在分析，请等待完成或先停止当前任务。"); return null;
  }
  if (type === "archive-file-page" && archivePageBusy()) return null;
  if (type === "analysis-cancel" && (state.analysisTask?.status !== "running" ||
      payload.taskId !== state.analysisTask.id || isBusy("analysis-cancel"))) return null;
  if (type === "open-source") {
    const node = graphIndex.nodes.get(payload.nodeId);
    if (!canOpenSource(node)) return null;
    // 固定用户此次点击所见的完整锚点；后台仅更新其它文件时仍能精确核验目标。
    payload = { ...payload, projectRoot: state.projectRoot, expectedSource: structuredClone(node.source) };
  }
  payload = boundPayload(type, state, payload);
  const requestId = gate.begin(type, state, payload);
  const request = gate.get(requestId);
  Object.assign(request, meta);
  if (type === "open-source") {
    ui.sourceNavigationRequest = requestId;
    request.sourceSelectionVersion = ui.selectionVersion;
  }
  if (["select-node", "analyze-scope", "analyze-current"].includes(type)) {
    request.readTarget = readRecoveryTarget(graphIndex.nodes.get(payload.nodeId));
    request.readSelectionVersion = meta.explicitRead && payload.nodeId === view.selectedNode ? ui.selectionVersion : null;
  }
  ui.pending.add(requestId);
  try {
    // 正式宿主桥接收字符串。请求 ID 仅关联 UI 状态，项目和源码归属仍由两端分别校验。
    const messages = encodeTransport({ requestId, type, payload }, currentProject(state), uid("transfer"));
    for (const message of messages) host.postMessage(message);
    ui.timers.set(requestId, setTimeout(() => {
      if (!ui.pending.has(requestId)) return;
      const entry = gate.get(requestId);
      if (entry?.projectId && entry.projectId !== currentProject(state) || entry?.root && entry.root !== state.projectRoot) {
        finishRequest(requestId);
        if (entry?.unifiedSettings) {
          setSettingsStatus("尚未收到原项目的保存结果，请核对当前设置后重试。", "error"); renderStatus();
        }
        return;
      }
      if (entry?.type === "open-source" && !currentSourceNavigation(entry) ||
          entry?.sourceNavigationRecovery && !currentSourceNavigationRecovery(entry)) {
        finishRequest(requestId); return;
      }
      ui.pending.delete(requestId); ui.timers.delete(requestId);
      if (type === "search-source") {
        gate.finish(requestId); searchUI.receive(requestId,null,"查询超时，请重试"); return;
      }
      if (type === "runtime-view-checkpoint") {
        runtimeView.settle(entry?.payload, { message: "宿主未确认临时视图，未切换窗口。" });
        gate.finish(requestId); return;
      }
      if ((entry?.graphRecoveryReady || entry?.graphRecoveryAttempt) && currentGraphRecovery(entry))
        failGraphRecovery("宿主尚未确认目录恢复或当前文件读取，请稍后重试。未保存内容已保留。");
      if (ANALYSIS_REQUESTS.has(type) && ui.staleRecovery?.requestId === requestId) {
        ui.staleRecovery.phase = "failed";
        showBanner("地图更新尚未完成，请稍后重新分析。未保存内容已保留。", "warning", "stale-source");
      }
      if (type === "ai-request") ui.aiFeedback = { nodeId: entry?.aiNode,
        message: "两分钟内未收到宿主回执。请先检查 IDE 授权提示和下方任务，避免重复提交。" };
      renderStatus();
      if (type === "analysis-cancel") {
        reconcileAnalysisState("停止请求未收到确认（插件可能因内存不足重启）");
        return;
      }
      if (type === "save-ai-config") setSettingsStatus(
        "尚未收到全局模型保存结果，输入已保留。请检查宿主状态后重试；当前不能确认配置或密钥是否已保存。", "error");
      if (type === "save-config") setSettingsStatus("尚未收到配置保存结果，草稿已保留；当前不能确认全部设置已保存。", "error");
      const name = ({ ready: "载入目录", refresh: "更新目录", "analyze-project": "重新分析", "analysis-resume": "继续分析", "analyze-scope": "分析所选源码", "analyze-current": "解析当前", "archive-file-page": "读取关系分片", "analysis-cancel": "停止分析" })[type] || type;
      toast("尚未收到「" + name + "」的宿主回执。" +
        (analysisRunning() ? "当前分析状态与已保存进度仍保留。" : "输入已保留，可稍后重试。"), "error");
    }, type === "runtime-view-checkpoint" ? 2500 : type === "ai-request" ? 120000 : 45000));
    renderStatus();
    return requestId;
  } catch (error) {
    gate.finish(requestId); ui.pending.delete(requestId);
    showBanner("无法发送请求：" + errorMessage(error), "error", "generic", requestId);
    renderStatus();
    return null;
  }
}
function finishRequest(id) {
  ui.pending.delete(id);
  clearTimeout(ui.timers.get(id));
  ui.timers.delete(id);
  return gate.finish(id);
}
function acknowledgeAnalysisRequest(id, taskId) {
  const entry = gate.get(id);
  if (!entry || !ANALYSIS_REQUESTS.has(entry.type)) return;
  entry.analysisTaskId = taskId;
  ui.pending.delete(id);
  clearTimeout(ui.timers.get(id)); ui.timers.delete(id);
  // 真实任务已接手请求。保留门禁条目，直到关联回执到来，旧回执仍不能越过更新的任务。
}
function observeAnalysisTask(data, fullState = false) {
  const task = data.analysisTask, projectId = text(data.projectId), root = text(data.projectRoot);
  if (!task || typeof task.id !== "string" || !task.id ||
      !["running", "completed", "cancelled", "failed"].includes(task.status) ||
      task.requestId != null && (typeof task.requestId !== "string" || !task.requestId) ||
      !projectId || !root) return false;
  if (!fullState && (projectId !== currentProject(state) || root !== state.projectRoot)) return false;
  if (task.mode === "scope" && (!["directory", "layer"].includes(task.scope?.kind) || !normalizeAnalysisScope(task.scope))) return false;
  if (data.graphDelta && (task.mode !== "scope" || data.graphDelta.project?.id !== projectId ||
      data.graphDelta.project?.root !== root || projectId !== currentProject(state) || root !== state.projectRoot)) return false;
  const key = JSON.stringify([projectId, root, task.id]), previous = ui.analysisBinding;
  if (ui.retiredAnalysisTasks.has(key)) return false;
  const sameContext = previous?.projectId === projectId && previous.root === root;
  const sameTask = sameContext && previous.id === task.id;
  if (sameTask && ((previous.mode || "full") !== (task.mode || "full") ||
      previous.mode === "scope" && (previous.scope.kind !== task.scope?.kind || previous.scope.path !== task.scope?.path))) return false;
  if (sameTask && previous.syncPending && data.graphDelta) return false;
  const latest = gate.get(gate.latestSnapshotRequest);
  if (sameTask && data.graphDelta && latest?.type === "analyze-scope" && latest.payload.directoryAnalysis === true &&
      latest.id !== task.requestId && ui.pending.has(latest.id)) return false;
  const origin = task.requestId && gate.get(task.requestId);
  const originMatches = origin && ANALYSIS_REQUESTS.has(origin.type) &&
    origin.id === gate.latestSnapshotRequest && origin.projectId === projectId && origin.root === root &&
    (!origin.analysisTaskId || origin.analysisTaskId === task.id) &&
    (task.mode !== "scope" || origin.type === "analyze-scope" && origin.payload.directoryAnalysis === true &&
      origin.readTarget?.kind === "directory" && origin.readTarget.path === task.scope.path ||
      origin.type === "analyze-current" && task.scope?.kind === "layer" &&
      origin.readTarget?.kind === "directory" && origin.readTarget.path === task.scope.path);
  if (!sameTask && !fullState && !originMatches) return false;
  if (sameTask && ((previous.requestId || null) !== (task.requestId || null) ||
      previous.status !== "running" && task.status !== previous.status)) return false;
  const progress = data.analysisProgress;
  if (progress != null && (!Number.isInteger(progress.completed) || progress.completed < 0 ||
      !Number.isInteger(progress.total) || progress.total < progress.completed)) return false;
  if (sameTask && task.status === "running" && progress && progress.completed < previous.completed) return false;
  if (sameContext && !sameTask) {
    ui.retiredAnalysisTasks.add(previous.key);
    if (ui.retiredAnalysisTasks.size > 64) ui.retiredAnalysisTasks.delete(ui.retiredAnalysisTasks.values().next().value);
  }
  ui.analysisBinding = { ...task, projectId, root, key,
    completed: progress?.completed ?? task.result?.completed ?? (sameTask ? previous.completed : 0),
    selectedNodeId: sameTask ? previous.selectedNodeId : originMatches ? origin.payload.nodeId : null,
    selectionVersion: sameTask ? previous.selectionVersion : originMatches ? origin.readSelectionVersion : null,
    readTarget: sameTask ? previous.readTarget : originMatches ? origin.readTarget : null,
    syncRequested: sameTask && previous.syncRequested, syncPending: sameTask && previous.syncPending };
  if (originMatches) acknowledgeAnalysisRequest(task.requestId, task.id);
  if (task.status !== "running" && originMatches) gate.finish(task.requestId);
  return true;
}
function preservePendingSelection(previousNode) {
  if (graphIndex.nodes.has(view.selectedNode) || !previousNode?.pendingSource) return;
  const target = previousNode.pendingSource;
  const matches = state.graph.nodes.filter(node => !node.external && (target.kind === "file" ?
    node.kind === "file" && (node.source?.path || node.pendingSource?.path) === target.path :
    node.pendingSource?.kind === "directory" && node.pendingSource.path === target.path));
  if (matches.length === 1) view.selectedNode = matches[0].id;
}
function synchronizeAnalysisGraph() {
  const binding = ui.analysisBinding;
  if (!binding || binding.syncRequested) return;
  binding.syncRequested = true; binding.syncPending = true;
  showBanner("目录结果的增量基线未匹配，正在同步已有地图；不会重新启动分析。", "warning", "analysis-sync");
  send("ready", {}, { analysisGraphSyncTaskId: binding.id });
}
function applyAnalysisDelta(delta) {
  const result = applyGraphDelta(state.graph, delta, { projectId: currentProject(state), projectRoot: state.projectRoot });
  if (!result.graph) { synchronizeAnalysisGraph(); return false; }
  const previousNode = selectedNode(), position = ui.layout?.positions.get(view.selectedNode);
  const screen = position ? { x: position.x * view.zoom + view.panX, y: position.y * view.zoom + view.panY } : null;
  const previousSnapshot = snapshot(state);
  state.graph = result.graph; graphIndex = indexGraph(state.graph);
  if (previousSnapshot !== snapshot(state)) {
    ui.sourceNavigationRetry = null;
    if (ui.bannerOwner === "source-navigation") showBanner("");
  }
  view = restoreView(view, state.graph); preservePendingSelection(previousNode);
  const node = selectedNode();
  ui.detail = ui.detail && samePreviewSource(previousNode?.source, node?.source) ? { ...ui.detail, node } : null;
  ui.sourceLoading = false;
  if (ui.selectedEdgeId && !state.graph.edges.some(edge => edge.id === ui.selectedEdgeId)) ui.selectedEdgeId = null;
  renderAll();
  if (screen && node) keepNodePosition(node.id, screen);
  analysisBudgets.update(state);
  return true;
}
function applyAnalysisProgress(data) {
  // 任务身份已核验；进度只携带本批已解析路径，不复制大图或伪造源码锚点。
  if (data.analysisTask.mode === "full" && data.analysisTask.status === "running") {
    if (ui.stagedFullTaskId !== data.analysisTask.id) {
      ui.stagedFullTaskId = data.analysisTask.id; ui.stagedFullPaths.clear();
    }
    for (const path of array(data.analyzedPaths).slice(0, 64)) {
      if (typeof path === "string" && path.length <= 2048 && !path.includes("\0")) ui.stagedFullPaths.add(path);
    }
  } else {
    ui.stagedFullTaskId = null; ui.stagedFullPaths.clear();
  }
  state.analysisTask = { ...data.analysisTask };
  if (Object.hasOwn(data, "analysisResume")) state.analysisResume = data.analysisResume;
  else if (data.analysisTask.mode === "full" && data.analysisTask.status !== "running") {
    const r = data.analysisTask.result;
    state.analysisResume = r?.completed > 0 && r?.completed < r?.total ?
      { completed:r.completed, total:r.total, unread:r.total-r.completed, reason:data.analysisTask.reason } : null;
  } else state.analysisResume = null;
  state.analysisProgress = data.analysisTask.status === "running" ? data.analysisProgress ?? state.analysisProgress : null;
  state.status = data.analysisTask.status === "running" ? "loading" :
    data.status && data.status !== "loading" ? data.status :
      data.analysisTask.status === "failed" ? "error" : data.analysisTask.status === "cancelled" ? "paused" : state.graph ? "partial" : "empty";
  if (Array.isArray(data.warnings)) state.warnings = data.warnings;
  if (["on-demand", "scope", "full"].includes(data.analysisMode)) state.analysisMode = data.analysisMode;
  if (data.demandScope?.taskId === data.analysisTask.id) state.demandScope = data.demandScope;
  if (Object.hasOwn(data, "analysisUsage")) state.analysisUsage = data.analysisUsage;
  if (Object.hasOwn(data, "analysisArchive")) state.analysisArchive = data.analysisArchive;
  else if (data.analysisTask.status === "running" && state.analysisArchive?.taskId !== data.analysisTask.id)
    state.analysisArchive = null;
  if (scopeTask()?.status !== "running" && scopeTask()) {
    showBanner(scopeStopMessage() + (state.warnings.length ? " " + state.warnings.join("；") : ""),
      scopeTask().status === "failed" ? "error" : scopeTask().reason ? "warning" : "info", "analysis-task");
  } else if (analysisWorkingSetNotice(state)) showBanner(analysisWorkingSetNotice(state).message, "warning", "analysis-task");
  else if (data.analysisTask.status === "failed") showBanner(data.message || state.warnings.join("；") ||
    "本次分析未完成，已有地图和未保存内容仍保留。", "error", "analysis-task");
  else if (data.analysisTask.status === "running" && ui.bannerOwner === "analysis-task") showBanner("");
  if (data.graphDelta && applyAnalysisDelta(data.graphDelta)) return;
  if (Object.hasOwn(data, "graph") && data.graph) acceptState({ ...state, ...data, workspace: state.workspace });
  else {
    renderStatus(); renderArchitectureOverview(); renderSource(); analysisBudgets.update(state);
    if (data.analysisTask.mode === "full" && ui.tab === "map" && ui.layout?.positions) renderSvg();
  }
}
function responseHasState(data) { return data && data.workspace && Object.hasOwn(data, "graph"); }
let novelReply;
async function receive(raw) {
  let message;
  try { message = typeof raw === "string" ? JSON.parse(raw) : raw; } catch { return; }
  if (message?.type === "transport-chunk") {
    const assembled = transport.push(message);
    if (assembled) return receive(assembled);
    return;
  }
  if (novelReply?.(message)) return;
  const entry = gate.get(message?.requestId);
  // 切换节点、项目或源码快照之后，旧响应不得覆盖当前阅读栏或保存状态。
  const checked = responseHasState(message?.data) ? { ...message, type: "state", responseType: message.type } : message;
  // 冷重载可能先推送目录，使旧节点从视图消失；只允许原用户选择序号的 NO_GRAPH 继续恢复。
  const gateSelection = message.error?.code === "NO_GRAPH" && currentReadRecovery(entry) ? entry.payload.nodeId : view.selectedNode;
  if (!gate.accepts(checked, state, gateSelection)) {
    if (entry?.type === "ai-request" && entry.projectId === currentProject(state) && entry.root === state.projectRoot)
      ui.aiFeedback = { nodeId: entry.aiNode, message: "解读回执与当前快照不符，未应用。请检查下方任务。" };
    if (entry?.type === "runtime-view-checkpoint")
      runtimeView.settle(entry.payload, { message: "项目或源码快照已改变，未切换窗口。" });
    if (entry?.type === "save-config" && entry.unifiedSettings &&
        entry.globalSettingsGeneration === gate.globalSettingsGeneration && entry.id === gate.latestGlobalSave &&
        (entry.projectId !== currentProject(state) || entry.root !== state.projectRoot)) {
      applyGlobalSettingsUpdate(message.error?.globalAiUpdate || message.data?.globalAiUpdate);
      setSettingsStatus(message.error ? "上一项目的保存未完成：" + text(message.error.message) :
        "项目已切换，当前项目预算保持不变；请核对模型草稿后再保存。", message.error ? "error" : "info");
      renderConfigMode(); renderAnalysis(); renderArchitectureOverview();
    }
    if (message?.requestId) finishRequest(message.requestId);
    renderStatus();
    return;
  }
  if (entry?.type === "runtime-view-checkpoint") {
    finishRequest(message.requestId);
    const acknowledged = entry.snapshot === snapshot(state) && message.data?.status === "cached" &&
      message.data.runtimeClientId === entry.payload.runtimeClientId &&
      message.data.viewSequence === entry.payload.viewSequence;
    runtimeView.settle(entry.payload, message.ok === false || message.error ?
      message.error || { message: "临时视图缓存失败。" } :
      acknowledged ? null : { message: "宿主未确认临时视图。" });
    return;
  }
  if (entry?.type === "search-source") {
    finishRequest(message.requestId);
    searchUI.receive(message.requestId,message.data,message.error?.message);
    return;
  }
  if (message.type === "global-ai-config" || ["get-ai-config", "save-ai-config"].includes(entry?.type)) {
    receiveGlobalSettings(message, entry);
    return;
  }
  if (entry?.type === "save-config" && entry.unifiedSettings)
    applyGlobalSettingsUpdate(message.error?.globalAiUpdate || message.data?.globalAiUpdate);
  if (message.type === "progress") { receiveProgress(message.data || {}); return; }
  if (message.ok === false || message.error) {
    finishRequest(message.requestId);
    const code = text(message.error?.code || "HOST_ERROR");
    const explanation = text(message.error?.message || "宿主未完成请求");
    if (entry?.type === "ai-request") {
      ui.aiFeedback = { nodeId: entry.aiNode, message: explanation + " [" + code + "]" };
      if (code === "AI_SECRET_MISSING" && state.capabilities.apiSecretSet !== null)
        state.capabilities.apiSecretSet = false;
    }
    const noticeRequestId = message.requestId || uid("notice");
    const sourceReply = (entry?.type || message.type) === "open-source";
    if (sourceReply && (entry || message.requestId || code === "STALE_SOURCE") && !currentSourceNavigation(entry) ||
        entry?.sourceNavigationRecovery && !currentSourceNavigationRecovery(entry)) {
      renderStatus(); return;
    }
    if (array(message.error?.budgetExceeded).length || code === "FILE_ANALYSIS_LIMIT")
      analysisBudgets.update(state, message.error);
    if (["analyze-current", "analyze-file", "analyze-editor-file"].includes(entry?.type || message.type)) {
      if (entry?.sourceNavigationRecovery) {
        ui.sourceLoading = false; ui.sourceError = explanation;
        ui.sourceNavigationRetry = entry.sourceNavigationRecovery; renderSource();
      }
      // 文件菜单命令由用户明确触发；失败只回显，不把 STALE_SOURCE 自动重发成全项目分析。
      showBanner(explanation + " [" + code + "]", "error", "file-analysis", noticeRequestId);
      ui.lastErrorType = entry?.type || message.type; renderStatus(); return;
    }
    if (entry?.type === "ai-import-result" && ui.aiResult?.requestId === entry.payload.requestId) {
      $("ai-result-status").textContent = explanation + " 输入已保留。";
    }
    if (code === "STALE_SOURCE" && (entry?.type || message.type) === "open-source") {
      // 旧跳转不能给新地图或之后的用户选择留下错误提示，也不能重放导航。
      ui.sourceNavigationRetry = { nodeId: entry.payload.nodeId, projectId: entry.projectId,
        root: entry.root, snapshot: entry.snapshot };
      showBanner(explanation + " [" + code + "]。请再次选择该节点以重新读取当前文件，或右键选择「解析当前」；完成后再跳转 Source。",
        "warning", "source-navigation", noticeRequestId);
      renderStatus(); return;
    }
    if (entry?.type === "analysis-cancel" &&
        ["STALE_ANALYSIS_TASK", "ANALYSIS_TASK_FINISHED", "ANALYSIS_TASK_NOT_FOUND"].includes(code)) {
      reconcileAnalysisState("旧分析任务已不在运行，停止命令无需重复执行");
      return;
    }
    if (code === "NO_GRAPH" && recoverMissingGraph(entry, explanation)) { renderStatus(); return; }
    if ((entry?.graphRecoveryReady || entry?.graphRecoveryAttempt) && currentGraphRecovery(entry)) {
      failGraphRecovery(explanation + " [" + code + "]。自动恢复已停止，未保存内容已保留。"); renderStatus(); return;
    }
    if (code === "STALE_SOURCE") { recoverStaleSource(entry); renderStatus(); return; }
    if (["ready", "refresh"].includes(entry?.type) && ui.staleRecovery?.projectId === currentProject(state)) ui.staleRecovery.phase = "failed";
    if (code === "WINDOW_MODE_UNAVAILABLE" && entry?.type === "set-window-mode" && entry.payload.mode === "window") {
      // 由真实执行结果确认能力缺失；禁用此入口，停靠和其它工作区功能仍可继续。
      ui.windowUnsupported = true; ui.lastErrorType = null;
      showBanner("当前 OpenIDEA 不支持插件独立窗口。请使用支持此功能的 IDE 版本；Atlas 可继续在工具窗口中使用。");
      renderStatus(); return;
    }
    showBanner(explanation + " [" + code + "]", "error", "generic", noticeRequestId);
    ui.lastErrorType = entry?.type || message.type;
    if (["select-node", "analyze-scope"].includes(entry?.type)) { ui.sourceLoading = false; ui.sourceError = explanation; renderSource(); }
    if (entry?.type === "import") $("import-status").textContent = explanation;
    if (entry?.type === "save-config") {
      const updated = mergeSettingsUpdate(state, message.error?.settingsUpdate, entry);
      if (updated) acceptState(updated);
      setSettingsStatus(explanation + " [" + code + "]", "error");
      renderSettingsDraft();
    }
    renderStatus(); renderArchitectureOverview();
    return;
  }
  const data = message.data || {};
  if (entry?.type === "analysis-status" &&
      (!data.analysisTask || data.analysisTask.id !== state.analysisTask?.id)) {
    if (message.requestId) finishRequest(message.requestId);
    reconcileAnalysisState("原分析任务已不存在或被新的宿主实例替换");
    return;
  }
  if (entry?.type && ui.lastErrorType === entry.type) { showBanner(""); ui.lastErrorType = null; }
  if (message.type === "analysis-progress" || data.analysisTask) {
    if (!observeAnalysisTask(data, responseHasState(data))) {
      // 不匹配的任务/根目录不是本次请求的回执；保留等待与超时，不能伪装成已接手。
      renderStatus(); return;
    }
    if (!responseHasState(data)) {
      applyAnalysisProgress(data);
      if (message.requestId) finishRequest(message.requestId);
      return;
    }
  } else if (entry?.analysisTaskId && responseHasState(data)) {
    // 已有具名任务进度后，缺少任务身份的旧启动回执不能回滚当前图或任务状态。
    if (message.requestId) finishRequest(message.requestId);
    renderStatus(); return;
  }
  if (responseHasState(data)) {
    if (message.requestId) finishRequest(message.requestId);
    acceptState(data, entry);
    renderStatus(); renderArchitectureOverview();
    return;
  }
  switch (entry?.type || message.type) {
    case "save-config":
      setSettingsStatus("宿主尚未确认全部配置保存成功，草稿已保留。", "error");
      break;
    case "select-node":
      if (!entry && data.node) {
        ui.commandSelection = data;
        if (applyCommandSelection()) {
          renderAll();
          if (!ui.detail) loadSelection();
        }
        break;
      }
      if (data.node?.id === view.selectedNode) {
        ui.detail = data; ui.sourceLoading = false; ui.sourceError = "";
        finishGraphRecovery(entry);
        renderInspector();
        if (entry?.type === "select-node" && state.status === "stale" &&
          data.source?.available === false && data.source?.historical === true) recoverStaleSource(entry);
      }
      break;
    case "overview-request":
      if (data.request) mergeRequest(data.request);
      if (data.analysis) mergeAnalysis(data.analysis);
      if (data.overview) state.overview = data.overview;
      toast(data.delivery === "permission-required" ?
        "等待网络授权。请点击 IDE 底部状态栏的“Atlas：授权并继续”。" : "项目架构图生成请求已提交。");
      break;
    case "ai-request":
      ui.aiFeedback = null;
      if (entry?.payload.question) ui.submittedQuestion = entry.payload.question;
      if (data.request) mergeRequest(data.request);
      if (data.analysis) mergeAnalysis(data.analysis);
      toast(data.delivery === "permission-required" ? "等待网络授权，尚未发送模型请求。请点击 IDE 底部状态栏的“Atlas：授权并继续”。" :
        data.delivery === "host-prefill" ? "已将代码和问题带入 IDE Agent，请在 IDE 中确认后发送。分析结果回写后会显示在 Atlas。" :
          "AI 请求已提交，结果会绑定本次源码快照。");
      renderAnalysis();
      break;
    case "ai-cancel":
      if (data.request) mergeRequest(data.request);
      else {
        const request = state.workspace.requests.find(r => r.id === entry?.payload.requestId);
        if (request) request.status = "cancelled";
      }
      toast(entry?.awaitingApiAuthorization ? "已取消尚未发送的 API 请求。" :
        "已停止 Atlas 接收此请求。宿主会话或远端生成不一定同步中止。");
      renderAnalysis();
      break;
    case "show-api-authorization-notice":
      if (data.request) mergeRequest(data.request);
      toast("通知请求已提交。未看到通知时，请在 IDE 动作搜索运行“Atlas：授权并继续 AI 解读”。");
      renderAnalysis();
      break;
    case "open-authorization-actions":
      toast("已请求打开 IDE 动作搜索。请运行“Atlas：授权并继续 AI 解读”完成授权。");
      break;
    case "open-notification-center":
      toast("已请求切换 IDE 通知中心。未看到授权通知时，请在 IDE 动作搜索运行“Atlas：授权并继续 AI 解读”。");
      break;
    case "open-plugin-permissions":
      toast("已请求打开插件权限。");
      break;
    case "export":
      if (typeof data.content === "string") await saveExport(data);
      else toast("宿主未返回导出内容；请检查默认导出目录。", "error");
      break;
    case "open-source":
      if (!currentSourceNavigation(entry)) break;
      ui.sourceNavigationRetry = null;
      if (ui.bannerOwner === "source-navigation") showBanner("");
      toast("已请求在宿主编辑器中打开源码。");
      break;
    case "set-window-mode":
      // requested 只代表宿主接受命令；原生窗口创建/回退由宿主负责，前端不伪造当前模式。
      toast(data.status === "requested" ? (data.message || (data.mode === "window" ?
        "已请求宿主打开独立窗口。" : "已请求宿主将 Atlas 停靠回主窗口。")) :
        "宿主尚未确认窗口切换请求。", data.status === "requested" ? "" : "error");
      break;
    case "set-secret":
      if (data.overview) state.overview = data.overview;
      $("config-secret-value").value = "";
      setSettingsStatus("API 密钥已安全保存，可在所有项目中使用。", "success");
      toast("API 密钥保存成功。"); break;
    case "semantic": toast(data.message || "语义关系已请求。"); break;
    default: break;
  }
  if (message.requestId) finishRequest(message.requestId);
  renderStatus(); renderArchitectureOverview();
}
function mergeRequest(request) {
  if (request.projectId !== currentProject(state)) return;
  const list = state.workspace.requests;
  const index = list.findIndex(item => item.id === request.id);
  if (index >= 0) { if (canUpdateRequest(list[index], request)) list[index] = request; } else list.push(request);
}
function mergeAnalysis(analysis) {
  if (analysis.graphSnapshotId !== snapshot(state) ||
    state.workspace.requests.some(request => request.id === analysis.requestId && request.status === "cancelled")) return;
  const list = state.workspace.analyses;
  const index = list.findIndex(item => item.id === analysis.id);
  if (index >= 0) list[index] = analysis; else list.push(analysis);
  if (analysis.kind === "summary") explorer.refresh();
}
function receiveProgress(data) {
  if (data.saved === false) {
    showBanner(data.message || "AI 请求状态尚未写入项目，请检查保存错误后重试。", "warning");
    ui.lastErrorType = "ai-state-unsaved";
  }
  const previousRequest = data.request && state.workspace.requests.find(request => request.id === data.request.id);
  if (data.request) {
    // 终态、旧项目和旧快照的迟到分片不能追加到本次预览，也不能复活已停止的请求。
    if (data.request.projectId !== currentProject(state) || data.request.graphSnapshotId !== snapshot(state) ||
      previousRequest?.status === "cancelled" || !canUpdateRequest(previousRequest, data.request)) return;
    mergeRequest(data.request);
  }
  if (data.analysis) mergeAnalysis(data.analysis);
  if (data.overview) state.overview = data.overview;
  if (data.delta && data.request?.id && !["completed", "failed", "cancelled"].includes(previousRequest?.status)) {
    const previous = ui.requestStreams.get(data.request.id) || "";
    ui.requestStreams.set(data.request.id, (previous + text(data.delta)).slice(0, 524288));
  }
  if (data.request?.status === "completed") ui.requestStreams.delete(data.request.id);
  if (data.message) $("footer-coverage").textContent = text(data.message);
  renderAnalysis(); renderStatus(); renderArchitectureOverview();
}
function acceptState(data, entry) {
  sourceComments.hide();
  ui.cancelPanelResize?.();
  ui.cancelGraphDrag?.();
  const previousProject = currentProject(state);
  const navigationRead = currentSourceNavigationRecovery(entry);
  const previousSnapshot = snapshot(state), previousNode = selectedNode(), previousDetail = ui.detail;
  const demandSelected = entry?.type === "analyze-scope" && view.selectedNode === entry.payload.nodeId ? data.selectedNodeId : null;
  const demandExpanded = entry?.type === "analyze-scope" && view.expanded.includes(entry.payload.nodeId);
  const layoutAnchorId = ui.layoutAnchorId || view.selectedNode;
  const previousPosition = ui.layout?.positions.get(layoutAnchorId);
  const previousScreen = previousPosition ? { x: previousPosition.x * view.zoom + view.panX, y: previousPosition.y * view.zoom + view.panY } : null;
  const incoming = { ...data, graph: normalizeGraph(data.graph), workspace: normalizeWorkspace(data.workspace),
    warnings: array(data.warnings), capabilities: data.capabilities || {}, projectRoot: text(data.projectRoot) };
  if (entry?.type === "save-config" && entry.unifiedSettings) {
    // 项目配置中的 AI 影子值不能替代已确认的全局模型；全局回读已在 receive 中单独合并。
    incoming.workspace.config.ai = state.workspace.config.ai;
    incoming.capabilities.backend = state.capabilities.backend;
    incoming.capabilities.apiSecretSet = state.capabilities.apiSecretSet;
  }
  const nextProject = currentProject(incoming);
  const projectChanged = previousProject !== nextProject || state.projectRoot !== incoming.projectRoot;
  if (!projectChanged && ui.analysisBinding?.status === "running" && !incoming.analysisTask) {
    // 不相关的保存/视图状态没有任务终态，不能把正在运行的分析清成完成。
    incoming.analysisTask = state.analysisTask; incoming.analysisProgress = state.analysisProgress; incoming.status = "loading";
  }
  if (!projectChanged && incoming.analysisTask?.status === "running" && !incoming.graph) incoming.graph = state.graph;
  if (projectChanged && !incoming.analysisTask) ui.analysisBinding = null;
  if (projectChanged) {
    ui.aiFeedback = null;
    $("ai-question").value = ""; ui.submittedQuestion = ""; $("ai-use-path").checked = false;
    runtimeView.reset(); runtimeView.enable(false); ui.runtimeReady = false;
    ui.selectionVersion++; ui.graphRecovery = null;
    if (ui.bannerOwner === "no-graph") showBanner("");
  }
  const recovery = ui.staleRecovery;
  const recovered = !projectChanged && recovery?.projectId === nextProject && recovery.root === incoming.projectRoot &&
    incoming.graph && ["ready", "partial", "catalog"].includes(incoming.status);
  if (projectChanged) { ui.staleRecovery = null; ui.staleRecoveryCutoff = null; if (ui.bannerOwner === "stale-source") showBanner(""); }
  if (projectChanged && ui.reading?.dirty) ui.readingDrafts.set(ui.reading.projectId + ":" + ui.reading.id, ui.reading);
  state = ui.globalModelUpdate ? mergeGlobalSettingsUpdate(incoming, ui.globalModelUpdate) || incoming : incoming;
  if (projectChanged || previousSnapshot !== snapshot(state)) {
    ui.sourceNavigationRetry = null;
    if (ui.bannerOwner === "source-navigation") showBanner("");
  }
  if (state.analysisTask?.status !== "running" || state.analysisTask.mode !== "full") {
    ui.stagedFullTaskId = null;
    ui.stagedFullPaths.clear();
  }
  graphIndex = indexGraph(state.graph);
  finishGraphRecovery(entry);
  // Only the first ready in this document may consume a runtime handoff.
  // An unsolicited graph state can arrive first; it must not prevent ready
  // restoration, nor may a later ready overwrite new user edits.
  const firstRuntimeReady = entry?.type === "ready" && !ui.runtimeReady;
  const transient = firstRuntimeReady && (projectChanged || ui.initialProject === null || !ui.viewDirty) ?
    matchingRuntimeView(state) : null;
  if (projectChanged || ui.initialProject === null || transient) {
    readingGuide.reset(); explorer.reset();
    transport.clear();
    analysisBudgets.reset();
    ui.initialProject = nextProject;
    ui.listOverride = null;
    ui.navigationCollapsed = new Set(["dependencies"]);
    ui.selectedEdgeId = null;
    ui.analysisSettingsDirty = false; ui.analysisSettingsEditVersion += 1; ui.aiResult = null;
    if ($("settings-dialog").open) {
      $("config-metadata").checked = Boolean(state.workspace.config.analysis?.useCargoMetadata);
      fillAnalysisBudgetFields(state.workspace.config.analysis, document, state.analysisBudgetDefaults);
    }
    closeNodeDetailDialog();
    for (const dialog of $$("dialog[open]")) if (dialog.id !== "settings-dialog") dialog.close();
    view = restoreView(transient?.view || state.workspace.view, state.graph);
    ui.graphSelection = new Set(view.selectedNode ? [view.selectedNode] : []);
    ui.tab = ["overview", "map", "records", "novel", "history", "study"].includes(view.tab) ? view.tab : "overview";
    readFiltersFromView();
    ui.inspectorOpen = ui.inspectorPinned || Boolean(view.selectedNode); ui.canvasMaximized = false;
    ui.inspectorMaximized = false;
    ui.detail = null; ui.focusHistory = []; ui.fileFocusCommands.clear(); ui.activeNoteId = null;
    ui.reading = null; ui.viewDirty = transient?.viewDirty ?? false; ui.sourceError = "";
    if (transient?.ui) {
      const extra = transient.ui;
      ui.selectedEdgeId = state.graph?.edges.some(edge => edge.id === extra.selectedEdgeId) ? extra.selectedEdgeId : null;
      ui.highlightEdgeKind = typeof extra.highlightEdgeKind === "string" ? extra.highlightEdgeKind : null;
      ui.inspector = ["source", "analysis", "notes"].includes(extra.inspector) ? extra.inspector : "source";
      ui.inspectorOpen = Boolean(extra.inspectorOpen);
      ui.listOverride = typeof extra.listOverride === "boolean" ? extra.listOverride : null;
      if (Array.isArray(extra.navigationCollapsed)) ui.navigationCollapsed = new Set(extra.navigationCollapsed);
      ui.activeNoteId = state.workspace.notes.find(note => note.id === extra.activeNoteId)?.id || null;
      ui.canvasMaximized = Boolean(extra.canvasMaximized) && ui.tab === "map";
      ui.graphSelection = new Set(array(extra.graphSelection).filter(id => graphIndex.nodes.has(id)));
      renderLegendSelection();
    }
    ui.requestStreams.clear();
    // 旧布局的坐标无法直接用于分区网格；首次恢复只适应画布，保留选择、路径和筛选。
    ui.fitPending = !transient && (!state.workspace.view?.zoom || !array(state.workspace.view?.filters).includes("layout:compact-v2"));
    const record = state.workspace.readings.find(item => item.id === transient?.ui?.readingId);
    if (record) chooseReading(record); else createReading(false);
    if (previousProject && projectChanged) showBanner("已切换项目。上一项目的未保存草稿仍保留在当前页面内存中。");
  } else if (previousSnapshot !== snapshot(state)) {
    // 目录批次保留当前阅读；草稿仍绑定原锚点，不能随累计图自动改写。
    view = restoreView(view, state.graph);
    preservePendingSelection(previousNode);
    ui.detail = state.analysisTask?.mode === "scope" && previousDetail &&
      samePreviewSource(previousNode?.source, selectedNode()?.source) ? { ...previousDetail, node: selectedNode() } : null;
    ui.sourceError = ""; ui.selectedEdgeId = null;
    if (ui.viewDirty && state.analysisTask?.mode !== "scope") toast("源码快照已更新；阅读视角保留，笔记版本需要重新核对。");
  }
  if (firstRuntimeReady) {
    ui.runtimeReady = true;
    runtimeView.enable(state.capabilities.runtimeViewCheckpoint);
  }
  const binding = ui.analysisBinding;
  if (!projectChanged && binding?.mode === "scope" && binding.selectedNodeId === view.selectedNode &&
      binding.selectionVersion === ui.selectionVersion && data.selectedNodeId && graphIndex.nodes.has(data.selectedNodeId))
    view.selectedNode = data.selectedNodeId;
  if (binding && incoming.analysisTask?.id === binding.id && (entry?.analysisGraphSyncTaskId === binding.id ||
      incoming.analysisTask.status !== "running")) {
    binding.syncPending = false;
    if (ui.bannerOwner === "analysis-sync") showBanner("");
  }
  if (entry?.type === "analyze-scope") {
    if (demandSelected && graphIndex.nodes.has(demandSelected)) view.selectedNode = demandSelected;
    if (demandExpanded && data.selectedNodeId && graphIndex.nodes.has(data.selectedNodeId))
      view.expanded = [...new Set([...view.expanded, data.selectedNodeId])];
    ui.sourceLoading = false;
    if (data.demandScope?.kind === "file") toast(data.demandScope.cacheHit ? "已读取此文件的分析结果。" : "所选文件已分析。");
  }
  if (entry?.type === "ai-import-result") {
    const request = state.workspace.requests.find(item => item.id === entry.payload.requestId);
    const accepted = request?.status === "completed" && state.workspace.analyses.some(item => item.requestId === request.id);
    if (accepted) {
      const unchanged = ui.aiResultDrafts.get(entry.resultDraftKey) === entry.payload.resultText;
      if (unchanged) ui.aiResultDrafts.delete(entry.resultDraftKey);
      if (ui.aiResult?.requestId === request.id) {
        if (unchanged) { $("ai-result-dialog").close(); ui.aiResult = null; }
        else $("ai-result-status").textContent = "提交时的解读已保存；之后修改的文本仍保留，请核对。";
      }
      toast("已接收并保存 Agent 解读，来源已绑定到原任务。");
    } else if (ui.aiResult?.requestId === entry.payload.requestId) {
      $("ai-result-status").textContent = "宿主尚未确认结果已保存，输入已保留。";
    }
  }
  if (entry?.type === "ai-check-result" && data.resultCheck) {
    const check = data.resultCheck;
    const message = text(check.message || ({ accepted: "已接收并保存任务结果。", missing: "尚未找到任务结果，可稍后再检查或手动接收。", pending: "当前仍在检查任务结果。" })[check.status] || "结果检查已返回，请核对任务状态。");
    toast(message);
    if (ui.aiResult?.requestId === entry.payload.requestId) $("ai-result-status").textContent = message;
  }
  if (["save-note", "save-analysis-note"].includes(entry?.type)) acknowledgeNoteSave(entry, data.createdNoteId);
  if (entry?.type === "save-reading") {
    const draft = ui.readingDrafts.get(entry.readingKey);
    if (draft && readingFingerprint(draft) === entry.fingerprint) {
      draft.dirty = false; draft.updatedAt = entry.payload.record.updatedAt;
    }
  }
  if (entry?.type === "migrate-note") {
    const draft = ui.noteDrafts.get(entry.draftKey);
    if (draft && sameAnchor(entry.anchor, selectedNode()?.source)) draft.anchor = entry.anchor;
    $("migration-dialog").close();
    toast("新增了当前版本绑定，旧版本与历史修订已保留。");
  }
  if (entry?.type === "save-config") acknowledgeSettingsSave(data, entry);
  if (entry?.type === "save-view") {
    const unchanged = JSON.stringify(viewForSave(view, ui.tab)) === entry.fingerprint;
    if (unchanged) ui.viewDirty = false;
    toast(unchanged ? "当前视图与阅读路径已保存。" : "提交时的视图已保存；之后的视角变化仍未保存。");
  }
  if (["save-note", "save-analysis-note"].includes(entry?.type)) toast("笔记修订已保存，版本来源保持可追溯。");
  if (entry?.type === "save-reading") toast("阅读记录已保存。");
  if (entry?.type === "import") {
    $("import-dialog").close(); $("import-status").textContent = "";
    const report = data.importReport;
    if (report) {
      const message = "已导入 " + report.imported + " 项，跳过 " + report.skipped + " 项，保留 " + report.conflicts + " 项冲突副本。";
      toast(message);
      if (report.conflicts || report.warnings?.length) showBanner(message + " " + array(report.warnings).join("；"), "warning");
    } else toast("导入已合并。");
  }
  if (recovered) {
    // 同一轮其它在途请求可能晚到 STALE_SOURCE，不能再连锁刷新。
    ui.staleRecoveryCutoff = { projectId: nextProject, root: incoming.projectRoot, at: Date.now() };
    ui.staleRecovery = null; ui.detail = null; ui.sourceError = "";
    if (ui.bannerOwner === "stale-source") showBanner("");
    const retry = recovery.cause === "overview-request" ? "请再次生成项目架构图。" :
      recovery.cause === "ai-request" ? "请再次发起解读。" :
      ["save-note", "save-reading", "migrate-note"].includes(recovery.cause) ? "请核对版本后再次保存；草稿已保留。" :
      recovery.cause === "open-source" ? "如需在编辑器打开，请右键节点，选择「跳转 Source」。" : "当前节点预览正在重新读取。";
    toast((state.status === "catalog" ? "目录已更新。" : "地图已更新。") + retry);
  }
  if (state.status === "stale") {
    if (ui.staleRecovery?.phase !== "refreshing") showBanner("当前地图来自较早的源码快照。请重新分析，再核对版本绑定。", "warning", "stale-source");
  } else if (state.status === "error" && scopeTask()?.status !== "failed")
    showBanner(state.warnings.join("；") || "项目分析未完成。已有记录仍可阅读。", "error");
  else if (ui.bannerOwner === "stale-source" && ["ready", "partial", "catalog"].includes(state.status)) showBanner("");
  else if (!recovery && !entry?.staleRecoveryRefresh && (entry?.type === "refresh" || entry?.type === "ready")) showBanner("");
  if (scopeTask() && scopeTask().status !== "running")
    showBanner(scopeStopMessage() + (state.warnings.length ? " " + state.warnings.join("；") : ""),
      scopeTask().status === "failed" ? "error" : scopeTask().reason ? "warning" : "info", "analysis-task");
  else if (analysisWorkingSetNotice(state)) showBanner(analysisWorkingSetNotice(state).message, "warning", "analysis-task");
  else if (state.analysisTask?.status === "running" && ui.bannerOwner === "analysis-task") showBanner("");
  // 首次显示工具窗口可能错过即时错误；在通用就绪清理之后重放当前项目的文件分析失败。
  if (state.fileAnalysisError) {
    showBanner(text(state.fileAnalysisError.message || "文件分析未完成") + " [" +
      text(state.fileAnalysisError.code || "HOST_ERROR") + "]", "error", "file-analysis");
  } else if (ui.bannerOwner === "file-analysis") {
    showBanner("");
    if (["analyze-current", "analyze-file", "analyze-editor-file"].includes(ui.lastErrorType)) ui.lastErrorType = null;
  }
  // 首次打开面板可能错过即时通知；ready 的待处理意图与同一 commandId 去重。
  const pendingFocus = state.pendingFileFocus;
  if (["file-relations", "path-relations"].includes(pendingFocus?.focusMode) && pendingFocus.projectId === currentProject(state) &&
    !ui.fileFocusCommands.has(pendingFocus.commandId) && (!ui.commandSelection?.node ||
      ui.commandSelection.commandId !== pendingFocus.commandId || ui.commandSelection.snapshotId !== pendingFocus.snapshotId)) {
    ui.commandSelection = { ...pendingFocus, node: graphIndex.nodes.get(pendingFocus.nodeId) };
  }
  const commandApplied = applyCommandSelection();
  renderAll();
  if (!projectChanged && previousScreen && !ui.fitPending) keepNodePosition(layoutAnchorId, previousScreen);
  ui.layoutAnchorId = null;
  const graphResumed = resumeGraphRecovery(entry);
  if (navigationRead && entry.readSelectionVersion === ui.selectionVersion && graphIndex.nodes.has(view.selectedNode)) {
    // 幂等重读可能保留同一快照；成功也必须重新取得预览，不能停留在读取中。
    ui.detail = null; ui.sourceLoading = false; loadSelection({ explicitRead: true });
  } else if (!graphResumed && recovered && graphIndex.nodes.has(view.selectedNode)) loadSelection({ staleRecoverySelection: true });
  else if (!graphResumed && view.selectedNode && !ui.detail && (commandApplied || projectChanged || previousSnapshot !== snapshot(state))) loadSelection();
  analysisBudgets.update(state);
  if (projectChanged) syncGlobalModel();
  runtimeView.schedule();
}
function applyCommandSelection() {
  const data = ui.commandSelection;
  if (!data) return false;
  if (!data.node && data.nodeId) data.node = graphIndex.nodes.get(data.nodeId);
  if (!data.node || !graphIndex.nodes.has(data.node.id)) return false;
  if (data.projectId && data.projectId !== currentProject(state) ||
    data.node.source?.projectId && data.node.source.projectId !== currentProject(state)) {
    ui.commandSelection = null; return false;
  }
  const fileFocus = ["file-relations", "path-relations"].includes(data.focusMode);
  const analysisScope = data.focusMode === "path-relations" ? normalizeAnalysisScope(data.analysisScope) : null;
  if (data.focusMode === "path-relations" && !analysisScope) return false;
  const catalogDirectory = analysisScope?.kind === "directory" && data.node.pendingSource?.kind === "directory" &&
    data.node.pendingSource.path === analysisScope.path;
  if (fileFocus && (data.node.kind !== "file" && !catalogDirectory || data.node.external ||
    data.snapshotId && data.snapshotId !== snapshot(state))) return false;
  if (fileFocus && data.commandId && ui.fileFocusCommands.has(data.commandId)) {
    ui.commandSelection = null; return false;
  }
  if (fileFocus) prepareFocus(data.node.id, null, true, analysisScope);
  else {
    if (isRelationScope()) { rememberFocus(); view.nodePositions = {}; }
    view.focusedNode = null; ui.scopeMode = null; ui.analysisScope = null; ui.direction = null; view.query = "";
    view.expanded = [...new Set([...view.expanded, ...ancestors(data.node.id, graphIndex)])];
  }
  ui.selectionVersion++;
  view.selectedNode = data.node.id;
  if (scopeTask()?.requestId === data.commandId && ui.analysisBinding?.id === scopeTask().id) {
    ui.analysisBinding.selectedNodeId = data.node.id; ui.analysisBinding.selectionVersion = ui.selectionVersion;
    ui.analysisBinding.readTarget = readRecoveryTarget(data.node);
  }
  ui.tab = "map"; ui.kind = "all"; ui.detail = data.source ? data : null; ui.sourceLoading = false;
  ui.sourceError = ""; ui.selectedEdgeId = null;
  ui.activeNoteId = ui.notePreferences.get(currentProject(state) + ":" + data.node.id) || null;
  ui.flowIndex = view.path.indexOf(data.node.id); ui.inspector = "source"; ui.inspectorOpen = true;
  ui.commandSelection = null; ui.fitPending = true; ui.viewDirty = true; updateFilters();
  if (fileFocus && data.commandId) {
    // 先记已应用再确认；迟到的相同 state 不能把用户后来选中的邻居重新拉回起点。
    ui.fileFocusCommands.add(data.commandId);
    send("file-focus-applied", { commandId: data.commandId });
  }
  return true;
}
function isRelationScope() { return ["file-relations", "path-relations"].includes(ui.scopeMode); }
function normalizeAnalysisScope(scope) {
  if (!scope || !["directory", "package"].includes(scope.kind) || typeof scope.path !== "string") return null;
  if (/^(?:\/|[A-Za-z]:)/.test(scope.path)) return null;
  const path = scope.path.replace(/\/+$/, "");
  if (path.includes("\\") || path.split("/").some(part => part === ".." || part === ".")) return null;
  return { kind: scope.kind, path, label: text(scope.label) || path.split("/").at(-1) || "项目" };
}
function readFiltersFromView(restoreGroups = true) {
  const filters = array(view.filters);
  if (restoreGroups) { explorer.restore(filters); searchUI.restore(filters); }
  ui.kind = filters.find(f => f.startsWith("kind:"))?.slice(5) || "all";
  ui.edgeKind = filters.find(f => f.startsWith("edge:"))?.slice(5) || "all";
  ui.candidates = !filters.includes("confirmed-only");
  ui.showExternalUsers = !filters.includes("hide-external-users");
  ui.allEdges = filters.includes("all-edges");
  ui.hideExternalEdges = filters.includes("hide-external-edges");
  ui.direction = filters.find(f => f.startsWith("direction:"))?.slice(10) || null;
  ui.inspectorPinned = filters.includes("inspector:pinned");
  ui.analysisScope = null;
  if (filters.includes("scope:path-relations")) {
    try {
      ui.analysisScope = normalizeAnalysisScope({
        kind: filters.find(f => f.startsWith("scope-kind:"))?.slice(11),
        path: decodeURIComponent(filters.find(f => f.startsWith("scope-path:"))?.slice(11) ?? "")
      });
    } catch { /* 损坏的范围编码不扩大到任意路径，恢复为普通地图。 */ }
  }
  ui.scopeMode = ui.analysisScope ? "path-relations" : filters.includes("scope:file-relations") ? "file-relations" : null;
}
function updateFilters() {
  view.filters = ["kind:" + ui.kind, "edge:" + ui.edgeKind, ...(ui.candidates ? [] : ["confirmed-only"]),
    ...(ui.direction ? ["direction:" + ui.direction] : []), ...(ui.allEdges ? ["all-edges"] : []),
    ...(ui.showExternalUsers ? [] : ["hide-external-users"]),
    ...(ui.hideExternalEdges ? ["hide-external-edges"] : []),
    ...(ui.scopeMode === "file-relations" ? ["scope:file-relations"] : []),
    ...(ui.scopeMode === "path-relations" && ui.analysisScope ? ["scope:path-relations",
      "scope-kind:" + ui.analysisScope.kind, "scope-path:" + encodeURIComponent(ui.analysisScope.path)] : []),
    ...(ui.inspectorPinned ? ["inspector:pinned"] : []), "layout:compact-v2", ...searchUI.save(), ...explorer.save()];
}
// 固定是可保存的偏好；临时展开和最大化只属于当前页面，不写入项目视图。
function updateMapChrome() {
  runtimeView.schedule();
  const maximized = ui.canvasMaximized && ui.tab === "map";
  document.querySelector(".app-shell").classList.toggle("canvas-maximized", maximized);
  const inspectorVisible = !maximized && (ui.inspectorPinned || ui.inspectorOpen);
  if (!inspectorVisible || ui.tab !== "map") ui.inspectorMaximized = false;
  document.querySelector(".app-shell").classList.toggle("inspector-maximized", ui.inspectorMaximized);
  const expand = $("maximize-inspector");
  expand.hidden = maximized;
  expand.title = ui.inspectorMaximized ? "还原阅读栏 · Esc" : "最大化阅读栏";
  expand.setAttribute("aria-label", expand.title);
  expand.setAttribute("aria-pressed", String(ui.inspectorMaximized));
  expand.replaceChildren(icon(ui.inspectorMaximized ? "minimize" : "maximize"));
  document.querySelector(".map-workspace").classList.toggle("inspector-hidden", !inspectorVisible);
  const popupVisible = maximized && ui.nodeDetailOpen && $("node-detail-dialog").open;
  $("inspector").hidden = !inspectorVisible && !popupVisible;
  $("inspector-pin").setAttribute("aria-pressed", String(ui.inspectorPinned));
  $("inspector-pin").title = ui.inspectorPinned ? "取消固定阅读面板" : "固定阅读面板";
  $("inspector-pin").setAttribute("aria-label", $("inspector-pin").title);
  const maximize = $("maximize-map");
  maximize.setAttribute("aria-pressed", String(maximized));
  maximize.title = maximized ? "退出画布最大化 · Escape" : "在 Atlas 内最大化画布";
  maximize.replaceChildren(icon(maximized ? "minimize" : "maximize"), document.createTextNode(maximized ? "退出最大化" : "最大化画布"));
}
function resizeMapDisplay(change) {
  const before = $("graph-viewport").getBoundingClientRect();
  const center = graphPoint({ x: before.width / 2, y: before.height / 2 }, view);
  change(); updateMapChrome(); applyPanelWidths();
  const after = $("graph-viewport").getBoundingClientRect();
  if (before.width && before.height && after.width && after.height) {
    view.panX = after.width / 2 - center.x * view.zoom;
    view.panY = after.height / 2 - center.y * view.zoom;
    applyTransform();
  }
}
function setInspectorOpen(open) {
  if (ui.inspectorOpen === open) return;
  // 阅读栏只改变画布可用宽度，保留左上角原点和当前缩放。
  ui.inspectorOpen = open;
  updateMapChrome();
  applyPanelWidths();
}
function openNodeDetailDialog() {
  if (!ui.canvasMaximized || ui.tab !== "map" || !selectedNode() || activeEdge()) return;
  $("node-detail-title").textContent = "节点详情";
  ui.detailDialogKind = "node";
  sourceComments.hide();
  const dialog = $("node-detail-dialog");
  if (ui.nodeDetailOpen && dialog.open) return;
  // 移动同一阅读栏而非复制：既有监听、AI问题输入、笔记草稿和选中tab都保持。
  $("node-detail-host").append($("inspector"));
  ui.nodeDetailOpen = true; $("inspector").hidden = false;
  dialog.showModal(); updateMapChrome();
  $("inspector").querySelector(".inspector-tabs .active")?.focus({ preventScroll: true });
}
function openRelationDetailDialog() {
  if (!ui.canvasMaximized || ui.tab !== "map" || !activeEdge()) return;
  const dialog = $("node-detail-dialog");
  if (ui.nodeDetailOpen && dialog.open) return;
  sourceComments.hide();
  $("node-detail-title").textContent = "关系详情";
  ui.detailDialogKind = "relation";
  $("node-detail-host").append($("inspector"));
  ui.nodeDetailOpen = true;
  dialog.showModal();
  renderInspector();
  $("relation-panel").focus({ preventScroll: true });
}
function closeNodeDetailDialog(restoreFocus = false) {
  const dialog = $("node-detail-dialog"), inspector = $("inspector");
  if (!ui.nodeDetailOpen && !dialog.open && inspector.parentElement !== $("node-detail-host")) return;
  const dialogKind = ui.detailDialogKind;
  ui.nodeDetailOpen = false; ui.detailDialogKind = null;
  if (dialog.open) dialog.close();
  // 同步归位；退出最大化、恢复视图和项目切换不能依赖随后才触发的close事件。
  $("inspector-home").after(inspector);
  updateMapChrome(); applyPanelWidths();
  if (restoreFocus && ui.canvasMaximized && ui.tab === "map") {
    const edgeHit = dialogKind === "relation" ? [...document.querySelectorAll(".graph-edge-hit")]
      .find(hit => hit.dataset.edgeHit === ui.selectedEdgeId) : null;
    sourceComments.focusWithoutPreview(edgeHit || ui.graphNodes.get(view.selectedNode) || $("graph-viewport"));
  }
}
function setInspectorMaximized(maximized) {
  if (ui.inspectorMaximized === maximized) return;
  sourceComments.hide();
  ui.cancelGraphDrag?.(); ui.cancelPanelResize?.();
  ui.inspectorMaximized = maximized;
  updateMapChrome();
  applyPanelWidths();
  $("maximize-inspector").focus({ preventScroll: true });
}
function setCanvasMaximized(maximized) {
  if (ui.canvasMaximized === maximized) return;
  sourceComments.hide();
  ui.cancelGraphDrag?.(); ui.cancelPanelResize?.();
  if (!maximized) closeNodeDetailDialog();
  resizeMapDisplay(() => { ui.canvasMaximized = maximized; });
  $("maximize-map").focus({ preventScroll: true });
}
function markViewDirty() { ui.viewDirty = true; updateFilters(); renderStatus(); runtimeView.schedule(); }
function renderAll() { renderStatus(); renderTabs(); renderOverview(); renderMap(); renderInspector(); renderJournal(); }
function setupReadingPicker() {
  const picker = $("reading-picker"), trigger = $("reading-switch"), menu = $("reading-choices");
  const items = [...menu.querySelectorAll("button")];
  function close(restore = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    trigger.setAttribute("aria-expanded", "false");
    if (restore) trigger.focus();
  }
  function position() {
    if (menu.hidden) return;
    const box = trigger.getBoundingClientRect();
    menu.style.left = Math.max(6, Math.min(box.left, innerWidth - menu.offsetWidth - 6)) + "px";
    menu.style.top = (box.bottom + 4) + "px";
    menu.style.maxHeight = Math.max(40, innerHeight - box.bottom - 10) + "px";
  }
  function open(index) {
    menu.hidden = false;
    trigger.setAttribute("aria-expanded", "true");
    position();
    (items[index] || items.find(item => item.dataset.tab === ui.tab) || items[0]).focus();
  }
  trigger.onclick = () => menu.hidden ? open() : close();
  picker.addEventListener("keydown", event => {
    const key = event.key;
    if (key === "Escape" && !menu.hidden) {
      event.stopPropagation();
      event.preventDefault();
      close(true);
    } else if (["ArrowDown","ArrowUp","Home","End"].includes(key)) {
      event.preventDefault();
      const i = items.indexOf(document.activeElement);
      if (key === "Home" || (i < 0 && key === "ArrowDown")) open(0);
      else if (key === "End" || i < 0) open(items.length-1);
      else open((i + (key === "ArrowDown" ? 1 : -1) + items.length) % items.length);
    }
  });
  menu.addEventListener("click", event => { if (event.target.closest("button")) close(true); });
  for (const type of ["pointerdown","focusin"]) {
    document.addEventListener(type, event => { if (!picker.contains(event.target)) close(); });
  }
  window.addEventListener("resize",position);
  window.addEventListener("blur",() => close());
}
function renderTabs() {
  explorer.recordTab();
  for (const tab of ["overview", "map", "records", "novel", "history", "study"]) $(tab + "-panel").hidden = ui.tab !== tab;
  const choice = [...$$("#reading-choices button")].find(button => button.dataset.tab === ui.tab);
  const trigger = $("reading-switch");
  trigger.classList.toggle("active", Boolean(choice));
  const label = choice?.textContent || "阅读与学习";
  if ($("reading-label").textContent !== label) {
    $("reading-label").textContent = label;
    trigger.firstElementChild.replaceWith(icon(choice?.dataset.tab || "novel"));
  }
  for (const button of $$("[data-tab]")) {
    const active = button.dataset.tab === ui.tab;
    button.classList.toggle("active", active);
    if (active) button.setAttribute("aria-current", "page"); else button.removeAttribute("aria-current");
  }
}
function setTab(tab) {
  sourceComments.hide();
  if (tab !== "map" && ui.canvasMaximized) setCanvasMaximized(false);
  ui.tab = tab; view.tab = tab; markViewDirty(); renderTabs(); updateMapChrome();
  if (tab === "map") { renderMap(); if (ui.fitPending) requestAnimationFrame(fitGraph); }
  if (tab === "records") renderJournal();
}
function renderStatus() {
  readingGuide.updateActions();
  const archive = analysisArchiveBudget(state);
  const archiveCount = value => value == null ? "未知" : value.toLocaleString("zh-CN");
  const archiveSummary = archive ? "累计读取 " + archiveCount(archive.usage.maxFiles) + " 个文件 · " +
    archiveCount(archive.usage.maxNodes) + " 个节点 · " + archiveCount(archive.usage.maxEdges) + " 条关系；当前载入 " +
    array(state.graph?.nodes).length.toLocaleString("zh-CN") + " 个节点。其余已分析结果已保存，选择文件时加载。" +
    (archive.errorCount ? " 归档含 " + archiveCount(archive.errorCount) + " 条诊断，部分关系可能不完整。" : "") : "";
  $("graph-archive-summary").hidden = !archive;
  $("graph-archive-summary").textContent = archiveSummary;
  archiveFilePager.update(state, { loading: !connected || analysisBusy() || archivePageBusy() });
  const languages = projectLanguages(state.graph, ui.tab === "map" ? {
    focusedNode: view.focusedNode, analysisScope: ui.analysisScope, index: graphIndex
  } : {});
  $("brand-language").textContent = languages.caption;
  $("brand-language").title = archive ? languages.tooltip.replace("待解析", "未载入") : languages.tooltip;
  const busy = analysisBusy();
  const fullCompletion = fullAnalysisCompletion(state);
  const workingNotice = analysisWorkingSetNotice(state);
  const status = !connected ? "disconnected" : busy ? "loading" : workingNotice ? "limited" : fullCompletion?.status || state.status || "empty";
  const progress = state.analysisProgress;
  const labels = { disconnected: "未连接宿主", loading: "正在分析", ready: "已就绪", catalog: "目录已就绪", empty: "等待分析",
    partial: "部分覆盖", limited: "覆盖受限", stale: "快照待更新", cached: "缓存快照", paused: "分析待续", error: "需要重试" };
  const relationProgress = relationPageProgressText(progress);
  const progressLabel = (progress?.total > 0 ? ` · ${progress.completed} / ${progress.total} 文件` : " · 准备范围") +
    (relationProgress ? " · " + relationProgress : "");
  $("connection-status").className = "status-pill " + status;
  const directoryTask = scopeTask();
  $("connection-status").lastElementChild.textContent = directoryTask ? directoryTask.status === "running" ?
    "目录分析中" + progressLabel : directoryTask.reason === "budget-limit" ? "目录预算停止" :
      directoryTask.reason === "relation-buffer-limit" ? "关系缓冲停止" : directoryTask.reason === "listing-limit" ? "目录清单受限" :
      directoryTask.status === "completed" ? (archivedDirectory(directoryTask, archive) ?
        "目录已归档 " + archive.completed + " / " + archive.total : "所选目录已分析") : directoryTask.status === "failed" ? "目录分析失败" : workingNotice?.label || "目录分析已停止" :
    status === "loading" && progress ? labels.loading + progressLabel : workingNotice?.label || fullCompletion?.label || labels[status] || status;
  $("connection-status").title = [workingNotice?.message, fullCompletion?.tooltip, archiveSummary,
    relationProgress && "当前文件的关系分片暂存中；全部提交后才计入完成文件和累计用量。"].filter(Boolean).join(" ");
  $("project-name").textContent = state.graph?.project?.name || (state.projectRoot ? state.projectRoot.split("/").filter(Boolean).at(-1) : "源码阅读工作区");
  $("project-path").textContent = state.projectRoot || "等待项目上下文";
  $("refresh").disabled = !connected || busy;
  $("refresh").querySelector("span").textContent = isBusy("refresh") ? "更新中…" : "更新目录";
  $("empty-analyze").disabled = !connected || busy;
  $("analyze-project").disabled = !connected || !currentProject(state) || busy;
  if ($("analyze-project").disabled) closeProjectAnalysisMenu();
  $("analysis-resume").disabled = !connected || busy || !canResumeFullScan();
  $("analysis-resume-hint").textContent = canResumeFullScan() ?
    `从 ${state.analysisResume.completed} / ${state.analysisResume.total} 个文件继续` : "没有可继续的断点";
  $("analysis-restart").disabled = !connected || busy;
  const canStop = state.analysisTask?.status === "running", stopping = isBusy("analysis-cancel");
  $("analysis-status-dot").hidden = canStop;
  $("analysis-cancel").hidden = !canStop;
  $("analysis-cancel").disabled = !connected || !canStop || stopping;
  $("analysis-cancel").title = stopping ? "正在停止当前分析，等待宿主确认" : "停止当前分析";
  $("analysis-cancel").setAttribute("aria-label", stopping ? "正在停止当前分析" : "停止当前分析");
  $("analysis-cancel").setAttribute("aria-busy", String(stopping));
  if (canStop && stopping) $("connection-status").lastElementChild.textContent = "正在停止…" + (progress ? progressLabel : "");
  if ($("source-analyze")) $("source-analyze").disabled = !connected || busy && !canReplaceDirectoryTask(selectedNode());
  $("save-view").disabled = !connected || !currentProject(state) || isBusy("save-view");
  $("restore-view").disabled = !state.graph;
  $("format-map").disabled = !state.graph;
  for (const [id, mode] of [["open-window", "window"], ["float-window", "float"], ["dock-window", "dockPinned"]]) {
    const supported = state.capabilities.windowModeRequests === true && array(state.capabilities.windowModes).includes(mode);
    $(id).disabled = !connected || !currentProject(state) || !supported || isBusy("set-window-mode") || mode === "window" && ui.windowUnsupported;
    $(id).title = mode === "window" && ui.windowUnsupported ? "当前 IDE 不支持插件独立窗口；请使用支持此功能的 OpenIDEA 版本" : supported ? (mode === "window" ? "请求宿主原生独立窗口；实际支持由宿主执行结果确认" : mode === "float" ? "请求宿主将 Atlas 切换为浮动窗口" : "请求宿主将 Atlas 停靠回主窗口") :
      "当前连接未提供窗口切换请求接口";
  }
  $("export").disabled = !connected || !currentProject(state) || isBusy("export");
  $("confirm-import").disabled = !connected || isBusy("import");
  $("save-config").disabled = !connected || settingsBusy();
  $("save-config").textContent = settingsBusy() ? "正在保存…" : "保存配置";
  $("settings-form").setAttribute("aria-busy", String(settingsBusy()));
  $("save-config").classList.toggle("settings-saved", !settingsBusy() && ui.settingsFeedback?.kind === "success" &&
    !ui.settingsDirty && !ui.analysisSettingsDirty);
  for (const input of $$("#analysis-budget-settings input")) input.disabled = !currentProject(state);
  $("restore-analysis-budgets").disabled = !currentProject(state);
  $("plugin-permissions").disabled = !connected || isBusy("open-plugin-permissions");
  $("confirm-migration").disabled = !connected || isBusy("migrate-note");
  $("save-reading").disabled = !connected || !currentProject(state) || isBusy("save-reading");
  $("records-count").textContent = state.workspace.readings.length + state.workspace.notes.length;
  $("footer-project").replaceChildren(element("span", "status-dot"), document.createTextNode(
    currentProject(state) ? (state.graph?.project?.name || "当前项目") : "等待宿主"));
  const coverage = state.graph?.coverage, budgetNotice = analysisBudgetNotice(state);
  $("footer-coverage").textContent = directoryTask ? scopeProgressText(directoryTask) + (directoryTask.status === "running" ? " · 后台自动推进，可停止" : directoryTask.reason === "budget-limit" ? " · 目录预算停止" : " · 仅所选目录范围") : progress ?
    (progress.total > 0 ? `分析 ${progress.completed} / ${progress.total} 文件 · 已保存阶段结果` : "正在准备分析 · 现有源码图仍可阅读") :
    fullCompletion ? fullCompletion.footer :
    coverage ? coverage.filesAnalyzed + " / " + coverage.filesDiscovered + " 个输入文件 · " +
    (catalogPending() ? "尚未解析 · 按需读取" : budgetNotice ?
      budgetNotice.workingWindow ? "本批工作窗口受限" : "达到预算上限 · " + (budgetNotice.failed ? "本次范围未完成" : "已截断") :
      onDemandCoverageText(coverage) || (coverage.truncated ? "已截断" : state.status === "stale" ? "快照待更新" : "仅静态证据")) : "仅展示已获得的源码证据";
  if (relationProgress) $("footer-coverage").textContent += " · " + relationProgress + "（本文件尚未提交）";
  $("footer-revision").textContent = ".atlas/ · " + (revision() ? "r" + revision() : "尚未保存");
  const noteDirty = [...ui.noteDrafts.values()].some(d => d.projectId === currentProject(state) && d.dirty);
  $("footer-dirty").textContent = noteDirty || ui.reading?.dirty ? "有未保存草稿" : ui.viewDirty ? "视图未保存" : "";
  $("save-note").disabled = !connected || (!selectedNode()?.source && !(activeDraft()?.analysisOrigin && !activeDraft()?.noteId)) || noteNeedsMigration() || isBusy("save-note") || isBusy("save-analysis-note");
  renderAiFeedback();
  for (const control of $$("[data-ai-task-action]")) {
    const request = state.workspace.requests.find(item => item.id === control.dataset.requestId);
    const action = control.dataset.aiTaskAction;
    const allowed = action === "cancel" ? ACTIVE_REQUESTS.has(request?.status) :
      ["authorization", "notifications", "permissions"].includes(action) ? awaitingApiAuthorization(request) : request?.status === "handed-off";
    control.disabled = !connected || !allowed || aiTaskBusy(control.dataset.requestId) ||
      action === "permissions" && isBusy("open-plugin-permissions") ||
      action === "notifications" && isBusy("open-notification-center");
  }
  const resultRequest = aiResultRequest();
  $("confirm-ai-result").disabled = !connected || !resultRequest || resultRequest.status !== "handed-off" ||
    aiTaskBusy(resultRequest.id) || !$("ai-result-content").value.trim();
  $("confirm-ai-result").textContent = resultRequest && aiTaskBusy(resultRequest.id) ? "正在处理…" : "接收并保存";
  if ($("ai-result-dialog").open && resultRequest && !ACTIVE_REQUESTS.has(resultRequest.status)) {
    $("ai-result-status").textContent = resultRequest.status === "completed" ?
      "此任务的结果已保存，弹窗中的未提交文本仍保留供核对。" : "此任务已停止接收，弹窗中的输入仍保留。";
  }
}
let tourIndex, cachedTour;
function renderTour(graph) {
  if (tourIndex !== graphIndex) {
    cachedTour = projectTour(graph, graphIndex);
    tourIndex = graphIndex;
  }
  const tour = cachedTour;
  $("tour-language").textContent = projectLanguages(graph).caption;
  const modules = tour.modules.map(item => item.node.name).slice(0, 3);
  $("tour-intro").textContent = (tour.intro || (tour.topics.length ? "从名称推测，项目涉及" + tour.topics.join("、") + "。" : "")) +
    (modules.length ? "从 " + modules.join("、") +
    " 了解 " + graph.project.name + " 的结构。" : "从项目文件了解 " + graph.project.name + "。") +
    (catalogPending() ? " 当前只有目录，选择文件后按需解析。" : " 选择阅读起点，沿已解析的调用或渲染关系追踪业务流程。");
  for (const [id, items] of [["tour-modules", tour.modules], ["tour-starts", tour.entries]]) {
    const starts = id === "tour-starts";
    const rows = items.map(({ node, reason }) => {
      const location = node.source?.path || node.pendingSource?.path || node.qualifiedName || node.name;
      const row = button("", "tour-item", () => {
        setTab("map");
        selectNode(node.id, true);
        if (starts) readingGuide.openBusiness();
        else if (!starts && nodeExpansion(node).expandable && !view.expanded.includes(node.id)) toggleExpansion(node.id);
      }, location);
      row.dataset.nodeId = node.id;
      row.append(element("strong", "", node.name), element("span", "subtle", reason),
        element("span", "tour-description", responsibility(node) + " · " + location));
      return row;
    });
    if (!rows.length) rows.push(element("p", "subtle", starts ?
      "尚无阅读起点，请在地图中选择文件。" : "当前范围尚未发现目录或模块。"));
    $(id).replaceChildren(...rows);
  }
}
function renderOverview() {
  const graph = state.graph;
  const hasGraph = Boolean(graph?.nodes.length);
  if (!hasGraph) { tourIndex = null; cachedTour = null; }
  $("empty-overview").hidden = hasGraph;
  $("overview-content").hidden = !hasGraph;
  $("empty-message").textContent = !connected ?
    "此页面需要宿主提供项目与文件上下文。请在 OpenIDEA 的 Atlas 工具窗口打开；静态页面不会伪造分析结果。" :
    "分析工作区中的包、模块与符号，保留来源和覆盖范围。阅读成果会保存在当前项目的 .atlas/。";
  $("overview-snapshot").textContent = hasGraph ? "snapshot / " + shortHash(graph.snapshotId) : "尚未分析";
  if (!hasGraph) return;
  $("overview-intro").textContent = graph.project.name + " · 从包和入口出发，沿着可以核对的关系阅读。";
  const ownPackages = graph.packages.filter(p => p.workspace);
  const metrics = [[ownPackages.length, "工作区包"], [graph.nodes.length, "源码节点"],
    [graph.edges.length, "关系 · 含候选"], [state.workspace.notes.length + state.workspace.readings.length, "阅读成果"]];
  $("metrics").replaceChildren(...metrics.map(([value, name]) => {
    const node = element("div", "metric");
    node.append(element("div", "metric-value", value), element("div", "metric-label", name));
    return node;
  }));
  renderTour(graph);
  renderArchitectureOverview();
  const entries = graph.nodes.filter(n => n.entryPoint).slice(0, 8);
  $("entry-list").replaceChildren(...entries.map(node => {
    const row = button("", "", () => { setTab("map"); selectNode(node.id, true); });
    row.append(element("strong", "", node.qualifiedName || node.name),
      element("span", "subtle", node.source?.path || label(node.kind)));
    return row;
  }));
  if (!entries.length) $("entry-list").append(element("p", "list-empty", "当前覆盖范围内没有可确认的入口标记。"));
  const coverage = graph.coverage;
  const partial = coverage.truncated || coverage.errors?.length || coverage.limitations?.length, catalog = catalogPending();
  const budgetNotice = analysisBudgetNotice(state), demandCoverage = onDemandCoverageText(coverage);
  $("coverage-badge").textContent = catalog ? "目录清单" : budgetNotice?.workingWindow ? "本批受限" : budgetNotice ? "达到预算" : demandCoverage ? "按需范围" : partial ? "部分覆盖" : "静态分析";
  $("coverage-detail").replaceChildren(element("p", "coverage-line", catalog ?
    coverage.filesDiscovered + " 个输入文件已列入目录，尚未解析源码。" : coverage.filesAnalyzed + " / " + coverage.filesDiscovered + " 个输入文件已分析。"));
  const details = [...array(coverage.errors), ...array(coverage.limitations), ...array(state.warnings)].map(message =>
    catalog && text(message).startsWith("on-demand-catalog:") ? "目录已载入；选择文件或目录后才读取源码和静态关系。" : message);
  if (budgetNotice) details.unshift(budgetNotice.workingWindow && !budgetNotice.taskStopped ?
    "本批工作窗口受限，归档文件进度与关系完整性分别统计。" : budgetNotice.scopeStopped ? "目录任务因预算停止：被拒批次未纳入，已保留累计结果。" :
    budgetNotice.failed ? "达到预算上限：本次范围未完成；当前地图保留此前结果。" :
    "达到预算上限：当前只保留了部分结果，可查看限制详情。");
  else if (demandCoverage) details.unshift(demandCoverage + "；这张图仅展示已取得的静态证据。");
  else if (coverage.truncated && !catalog) details.unshift("当前仅取得部分源码证据，覆盖尚未完成。");
  for (const message of [...new Set(details)].slice(0, 8)) $("coverage-detail").append(element("p", "coverage-line" + (catalog ? "" : " warning"), message));
  if (!details.length) $("coverage-detail").append(element("p", "coverage-line", "结构来自静态源码。宏展开、动态派发与运行时行为需要另行验证。"));
  $("continuation-copy").textContent = state.workspace.readings.length ?
    "已有 " + state.workspace.readings.length + " 份阅读摘要与 " + state.workspace.notes.length + " 条版本笔记，可继续整理与验证。" :
    "沿地图挑选节点，记录问题、证据与待验证的想法。";
}

function renderArchitectureOverview() {
  const container = $("architecture-overview");
  if (!container || !state.graph?.nodes.length) return;
  const request = state.workspace.requests.find(item => item.id === state.overview?.requestId);
  renderProjectOverview(container, {
    state, connected, busy: analysisBusy() || isBusy("overview-request") || Boolean(request && aiTaskBusy(request.id)),
    progress: ui.requestStreams,
    onLocalDiagram: panel => {
      const pairs = fileDependencies(state.graph, graphIndex);
      panel.replaceChildren(element("p","help-text",pairs.length ?
        "本地静态关系 · 按文件合并，展示最多 12 组。选择文件查看一处关联源码。" :
        "尚无跨文件关系。请先在地图中解析相关文件。"));
      const endpoint = n => button(n.source.path, "text-button", () => {
        setTab("map"); explorer.setMode("map"); setInspector("source"); selectNode(n.id,true);
      },n.qualifiedName);
      for (const pair of pairs) {
        const row = element("div","local-dependency");
        row.append(endpoint(pair.from),element("span","subtle", (pair.candidate ? "候选 " : "") + pair.count + " →"),endpoint(pair.to));
        row.title = pair.evidence || "";
        panel.append(row);
      }
    },
    onTourModules: modules => {
      const line = $("tour-architecture");
      line.hidden = !modules.length;
      line.textContent = modules.length ? "AI 架构概括 · 待核对  " + modules.slice(0, 3)
        .map(module => module.name + "（" + module.responsibility.slice(0, 90) + "）").join("、") : "";
    },
    onGenerate: () => {
      // 总览只用 Atlas API；必须由明确点击触发，复用后端真实项目/快照/权限校验。
      syncGlobalModel({ kind: "overview", projectId: currentProject(state), root: state.projectRoot, snapshot: snapshot(state) });
      renderArchitectureOverview();
    },
    onConfigure: () => openSettings({ forOverview: true }),
    onCancel: requestId => {
      const task = state.workspace.requests.find(item => item.id === requestId);
      send("ai-cancel", { requestId }, { awaitingApiAuthorization: awaitingApiAuthorization(task) });
      renderArchitectureOverview();
    },
    onAuthorize: () => send("open-notification-center"),
    onResendAuthorization: requestId => send("show-api-authorization-notice", { requestId }),
    onPermissions: () => send("open-plugin-permissions"),
    onSelectSource: ({ nodeId, anchor, stale }) => {
      const node = graphIndex.nodes.get(nodeId);
      // 旧总览只能查看原证据；稳定 nodeId 不能把历史引用悄悄变成新版源码。
      if (stale || anchor?.projectId !== currentProject(state) || anchor?.snapshotId !== snapshot(state) ||
        !node || !sameAnchor(node.source, anchor)) {
        toast("此架构图引用的源码版本已变化。请查看原路径与摘录，刷新架构图后再定位当前代码。");
        return;
      }
      setTab("map"); selectNode(node.id, true); setInspector("source");
    }
  });
}
function graphOptions() {
  return { kind: ui.kind, edgeKind: ui.edgeKind, candidates: ui.candidates, direction: ui.direction, scopeMode: ui.scopeMode,
    analysisScope: ui.analysisScope, showExternalUsers: ui.showExternalUsers, hideExternalEdges: ui.hideExternalEdges };
}
function nodeCardLines(node, density) {
  if (density === "compact") return [];
  const role = explorer.role(node);
  if (density === "semantic") return [role];
  const children = graphIndex.children.get(node.id)?.length || 0;
  const detail = node.signature && !role.includes(node.signature) ? node.signature :
    children ? children + " 个直接子节点" : node.source ? anchorSummary(node.source) : node.pendingSource?.path;
  return [role, detail].filter(Boolean);
}
function renderMap() {
  closeNodeMenu();
  ui.cancelGraphDrag?.();
  $("node-search").value = view.query;
  $("kind-filter").value = ui.kind;
  $("edge-filter").value = ui.edgeKind;
  $("show-candidates").checked = ui.candidates;
  $("show-all-edges").checked = ui.allEdges;
  $("show-external-users").checked = ui.showExternalUsers;
  $("show-external-users").disabled = !isRelationScope();
  $("external-users-filter").title = isRelationScope() ?
    "显示当前文件、目录或包之外调用或引用本范围的已分析源码；不影响下游和第三方依赖" :
    "在文件、目录或包的分析范围内可筛选外部使用者";
  const workspace = document.querySelector(".map-workspace");
  workspace.classList.toggle("list-hidden", ui.listOverride === false);
  workspace.classList.toggle("list-visible", ui.listOverride === true);
  $("node-sidebar").hidden = ui.listOverride === false;
  $("toggle-node-list").setAttribute("aria-expanded", String(ui.listOverride !== false));
  updateMapChrome(); applyPanelWidths();
  $("show-hidden").hidden = !view.hidden.length;
  $("show-hidden").textContent = "恢复隐藏 (" + view.hidden.length + ")";
  $("focus-back").disabled = !ui.focusHistory.length && !view.focusedNode && !isRelationScope();
  const focused = graphIndex.nodes.get(view.focusedNode) || (ui.analysisScope ?
    [...graphIndex.nodes.values()].find(node => node.kind === "file" && nodeInAnalysisScope(node, state.graph, ui.analysisScope)) : null);
  $("breadcrumbs").replaceChildren(button("项目地图", "text-button", resetMap));
  if (focused || ui.analysisScope) {
    const scopeLabel = ui.analysisScope ? ui.analysisScope.label + (ui.analysisScope.kind === "package" ? " · 包关系" : " · 目录关系") :
      focused.name + (ui.scopeMode === "file-relations" ? " · 文件关系" : "");
    const scope = element("span", "", scopeLabel + (ui.direction === "upstream" ? " · 上游" : ui.direction === "downstream" ? " · 下游" : ""));
    scope.title = ui.analysisScope?.path || focused?.qualifiedName || focused?.name || "";
    $("breadcrumbs").append(document.createTextNode(" / "), scope);
  }
  const previouslySelectedEdge = ui.selectedEdgeId;
  ui.visible = explorer.prepare(searchUI.prepare(state.graph, view, graphOptions()));
  const visibleIds = new Set((searchUI.grouped() ? ui.visible.allNodes : ui.visible.nodes).map(node => node.id));
  ui.graphSelection = new Set([...ui.graphSelection].filter(id => visibleIds.has(id)));
  $("external-user-count").hidden = !ui.visible.fileScope;
  $("external-user-count").textContent = ui.visible.fileScope?.externalUserCount ?? 0;
  if (!ui.visible.edges.some(edge => edge.id === ui.selectedEdgeId)) ui.selectedEdgeId = null;
  const density = explorer.density();
  const heightFor = density === "original" ? undefined : node => density === "compact" ? 46 :
    (node.kind === "file" ? 84 : 66) + 18 * nodeCardLines(node, density).length;
  ui.layout = layoutGraph(ui.visible.nodes, state.graph, view.nodePositions,
    { fileScope: ui.visible.fileScope, hierarchy: ui.visible.hierarchy, heightFor });
  $("node-count").textContent = ui.visible.total;
  $("format-map").disabled = !state.graph;
  renderNodeList();
  renderSvg();
  updateGraphSelection();
  const empty = !ui.visible.nodes.length;
  $("graph-empty").hidden = !empty;
  $("graph-empty").querySelector("h2").textContent = state.graph ? "没有符合条件的节点" : "地图将在分析后出现";
  $("graph-empty").querySelector("p").textContent = state.graph ? "调整搜索、过滤或聚焦范围，或恢复隐藏节点。" : "这里仅展示项目的真实结构和证据。";
  $("graph-info").textContent = !empty ? ui.visible.nodes.length + " 个节点 · " + ui.drawnEdges + " / " + ui.visible.edges.length + " 条连线" +
    (ui.drawnEdges < ui.visible.edges.length ? " · 选中节点展开关系" : "") +
    (ui.hideExternalEdges ? " · 外部依赖连线已隐藏" : "") +
    (ui.visible.fileScope ? " · " + (ui.analysisScope?.kind === "package" ? "包" : ui.analysisScope ? "目录" : "文件") + "直接关联" : "") +
    (ui.visible.truncated ? " · 画布显示前 " + GRAPH_LIMIT + " 个，请聚焦或搜索" : "") : "";
  const budgetNotice = analysisBudgetNotice(state), demandCoverage = onDemandCoverageText(state.graph?.coverage);
  if (catalogPending()) $("graph-info").textContent +=
    ($("graph-info").textContent ? " · " : "") + "目录清单 · 按需读取";
  else if (budgetNotice) $("graph-info").textContent +=
    ($("graph-info").textContent ? " · " : "") + (budgetNotice.scopeStopped ? "目录预算停止 · 已保留累计结果" :
      budgetNotice.workingWindow ? "本批工作窗口受限 · 部分关系可能不完整" :
      "达到预算上限 · " + (budgetNotice.failed ? "本次范围未完成" : "部分结果已截断"));
  else if (demandCoverage) $("graph-info").textContent +=
    ($("graph-info").textContent ? " · " : "") + demandCoverage;
  else if (state.graph?.coverage?.truncated) $("graph-info").textContent +=
    ($("graph-info").textContent ? " · " : "") + "部分覆盖：源码分析已截断";
  if (ui.visible.fileScope && ui.visible.fileScope.relationCount === 0) {
    $("graph-info").textContent += " · " +
      (state.analysisProgress || state.graph?.coverage?.truncated ?
        "当前范围暂无已取得的上下游关系；分析未完整覆盖，不能据此判断没有调用方或依赖" :
        "当前范围暂无可展示的直接关系");
  }
  for (const direction of ["upstream", "downstream"]) {
    $(direction).setAttribute("aria-pressed", String(isRelationScope() && ui.direction === direction));
    $(direction).title = isRelationScope() ? "查看当前" + (ui.analysisScope?.kind === "package" ? "包" : ui.analysisScope ? "目录" : "文件") + "的" + (direction === "upstream" ? "上游" : "下游") + "，再次点击恢复双向" : "";
  }
  renderEdgeSelection();
  // 投影沿用原始边 ID；展开后端点或汇总内容仍可能变化，详情须同步刷新。
  if (previouslySelectedEdge) renderInspector();
  for (const node of $$(".needs-node")) node.disabled = !selectedNode();
  if (isRelationScope() && ui.visible.fileScope?.centerId) for (const id of ["upstream", "downstream"]) $(id).disabled = false;
  $("selected-label").textContent = selectedNode()?.qualifiedName || selectedNode()?.name || "选择节点以查看源码";
  $("pin-node").textContent = view.pinned.includes(view.selectedNode) ? "取消保留" : "保留节点";
  $("pin-node").setAttribute("aria-pressed", String(view.pinned.includes(view.selectedNode)));
  renderPath();
  explorer.finish();
  searchUI.finish(ui.visible);
  fitGraphLabels();
  applyTransform();
  if (ui.tab === "map" && ui.fitPending) requestAnimationFrame(fitGraph);
}
function nodeExpansion(node) {
  const children = (ui.visible?.fileScope?.expandableChildren || ui.visible?.expandableChildren || graphIndex.children).get(node.id) || [];
  const loadable = node.external && node.kind === "package" && !graphIndex.children.has(node.id);
  const semanticEntry = !node.external && ui.visible?.hierarchy === "catalog" &&
    ["package", "target", "module"].includes(node.kind) && children.length > 0;
  return { children, loadable, semanticEntry, expandable: children.length > 0 || loadable || node.pendingSource?.kind === "file" };
}
function renderNodeList() {
  if (searchUI.sidebar(ui.visible)) return;
  const list = $("node-list"), visible = ui.visible, fragment = document.createDocumentFragment();
  const searching = Boolean(view.query.trim() || ui.kind !== "all");
  let remaining = 1000;
  for (const section of navigationSections(state.graph, visible.allNodes, { semantic: visible.hierarchy === "semantic" })) {
    const group = element("details", "navigation-group");
    group.dataset.section = section.id;
    group.open = searching || !ui.navigationCollapsed.has(section.id);
    const heading = element("summary", "navigation-group-heading");
    heading.append(icon("chevron", "section-chevron"), icon(section.icon), element("strong", "", section.title),
      element("span", "count", section.total));
    const hint = element("p", "navigation-group-hint", searching ? "当前搜索与筛选结果" : section.hint);
    const body = element("div", "navigation-group-body");
    body.setAttribute("role", "list");
    body.setAttribute("aria-label", section.title);
    for (const entry of section.rows.slice(0, Math.max(0, remaining))) {
      const { node, depth, detail, typeLabel } = entry;
      const row = element("div", "node-item" + (node.id === view.selectedNode ? " active" : "") + (node.external ? " external" : ""));
      row.dataset.nodeId = node.id; row.dataset.nodeKind = node.kind; row.setAttribute("role", "listitem");
      row.style.setProperty("--node-depth", Math.min(5, depth));
      const expansion = nodeExpansion(node), expandable = expansion.expandable;
      const expanded = !expansion.semanticEntry && view.expanded.includes(node.id);
      const toggle = button("", "expand-button", () => toggleExpansion(node.id));
      toggle.disabled = !expandable;
      if (expandable) {
        toggle.append(icon("chevron"));
        toggle.setAttribute("aria-label", (expansion.semanticEntry ? "展开分组 " : expanded ? "折叠 " : "展开 ") + node.name);
        toggle.setAttribute("aria-expanded", String(expanded));
      } else { toggle.setAttribute("aria-hidden", "true"); toggle.tabIndex = -1; }
      const select = button("", "node-select", () => selectNode(node.id),
        [node.qualifiedName, typeLabel, detail].filter(Boolean).join("\n"));
      select.setAttribute("aria-haspopup", "menu");
      select.setAttribute("aria-controls", "node-context-menu");
      if (node.id === view.selectedNode) select.setAttribute("aria-current", "true");
      const content = element("span", "node-copy"), title = element("span", "node-title");
      title.append(element("span", "node-label", node.name));
      // 保留节点图钉紧跟名称，和入口标记共享标题行，不再占用右侧独立列。
      if (view.pinned.includes(node.id)) title.append(icon("pin", "pin-indicator"));
      if (node.entryPoint) title.append(element("span", "node-entry", "入口"));
      title.append(element("span", "node-type", typeLabel));
      content.append(title, element("span", "node-location", detail));
      const glyph = element("span", "node-kind-icon kind-" + nodeIcon(node.kind));
      glyph.append(icon(nodeIcon(node.kind)));
      select.append(glyph, content);
      row.append(toggle, select);
      // 类型仍靠右；入口与图钉随标题排列，节点无额外右侧标记列。
      body.append(row);
    }
    remaining -= section.rows.length;
    if (!section.total) body.append(element("p", "list-empty", state.graph ? "当前范围内没有" + section.title + "。" : "分析后显示真实节点。"));
    group.append(heading, hint, body);
    // 折叠的是导航分区，不修改地图中的真实节点展开状态或任何阅读数据。
    group.addEventListener("toggle", () => {
      if (!group.isConnected || searching) return;
      if (group.open) ui.navigationCollapsed.delete(section.id); else ui.navigationCollapsed.add(section.id);
    });
    fragment.append(group);
  }
  if (visible.total > 1000) fragment.append(element("p", "list-empty", "列表显示前 1000 个节点，请继续搜索缩小范围。"));
  list.replaceChildren(fragment);
}
function activeEdge() { return ui.visible?.edges.find(edge => edge.id === ui.selectedEdgeId) || null; }
function renderEdgeSelection() {
  const edge = activeEdge();
  $("edge-selection").hidden = !edge;
  if (!edge) { $("edge-selection-text").textContent = ""; return; }
  const from = graphIndex.nodes.get(edge.from), to = graphIndex.nodes.get(edge.to);
  $("edge-selection-text").textContent = (from?.name || edge.from) + " → " + (to?.name || edge.to) +
    " · " + label(edge.kind, EDGE_LABELS) + " · " + (edge.confidence === "candidate" ? "候选" : "已确认") +
    (edge.projected || edge.sourceEdges?.length > 1 ? " · 汇总 " + edge.sourceEdges.length + " 条原始关系" : "");
  $("edge-selection-text").title = [from?.qualifiedName, "→ " + to?.qualifiedName, edge.evidence].filter(Boolean).join("\n");
}
function selectEdge(id) {
  if (id && !ui.visible?.edges.some(edge => edge.id === id)) return;
  if (id && !ui.canvasMaximized) setInspectorOpen(true);
  ui.selectedEdgeId = id || null;
  runtimeView.schedule();
  // 连线选择只改变临时关系阅读，不修改节点选择、笔记草稿或持久化视图。
  renderSvg(); renderEdgeSelection(); renderInspector();
  // 重绘会替换 SVG 元素，恢复焦点以保留键盘 Escape 与后续操作。
  const target = [...document.querySelectorAll(".graph-edge-hit")].find(hit => hit.dataset.edgeHit === ui.selectedEdgeId);
  (target || $("graph-viewport")).focus({ preventScroll: true });
}
function renderLegendSelection() {
  for (const choice of $$(".graph-legend .legend-choice")) {
    const selected = ui.highlightEdgeKind === choice.dataset.legendEdge;
    choice.setAttribute("aria-pressed", String(selected));
    choice.title = selected ? "取消突出显示，恢复全部关系线" : "突出显示此类关系线，其他连线变暗";
  }
}
function strokeRouteBeforeArrow(route) {
  // routeGraphEdge 保证末段是轴向直线。6 单位处已在最细 7×1.1 箭身内，
  // 也足以容纳最粗 3.5 单位描边；尖端仍由完整路径上的 marker 定位，不移动箭头。
  const tail = route.match(/([-+\deE.]+)\s+([-+\deE.]+)\s+L([-+\deE.]+)\s+([-+\deE.]+)$/);
  if (!tail) return route;
  const [fromX, fromY, endX, endY] = tail.slice(1).map(Number);
  const length = Math.hypot(endX - fromX, endY - fromY);
  if (!Number.isFinite(length) || length < 12) return route;
  return route.slice(0, route.lastIndexOf("L")) + "L" +
    (endX + (fromX - endX) * 6 / length) + " " + (endY + (fromY - endY) * 6 / length);
}
function renderSvgGeometry() {
  const edges = document.createDocumentFragment();
  const groups = document.createDocumentFragment();
  for (const zone of ui.layout.groups) {
    const group = svgElement("g", { class: "graph-group " + zone.kind, "aria-hidden": "true" });
    group.append(svgElement("rect", { x: zone.x, y: zone.y, width: zone.width, height: zone.height, rx: 8 }),
      svgElement("text", { x: zone.x + 20, y: zone.y + 28 }, zone.label));
    groups.append(group);
  }
  $("graph-groups").replaceChildren(groups);
  ui.drawnEdges = 0;
  const positions = ui.layout.positions;
  for (const edge of ui.visible.edges) {
    const a = positions.get(edge.from), b = positions.get(edge.to);
    if (!a || !b) continue;
    const inPath = view.path.some((id, i) => id === edge.from && view.path[i + 1] === edge.to);
    // 两端函数/方法/组件已显示时，已记录的调用和渲染关系默认保留（包括跨文件）。
    const relationStyle = relationLegendType(edge);
    if (!edgeVisibleByDefault(edge, graphIndex, { allEdges: ui.allEdges, nodeCount: ui.visible.nodes.length,
      selectedNode: view.selectedNode, path: view.path }) && edge.id !== ui.selectedEdgeId &&
      ui.highlightEdgeKind !== relationStyle) continue;
    // 点击带和箭头保留完整几何；可见描边只缩短末端，收在箭身内部以免露出尖端。
    const route = routeGraphEdge(edge, positions);
    if (!route) continue;
    ui.drawnEdges++;
    const classes = ["graph-edge", explorer.dimEdge(edge) ? "reading-dim" : "", "edge-" + relationStyle, edge.projected ? "projected" : "",
      edge.confidence === "candidate" ? "candidate" : "", edge.id === ui.selectedEdgeId ? "edge-focused" : "",
      ui.highlightEdgeKind ? (ui.highlightEdgeKind === relationStyle ? "legend-matched" : "legend-dimmed") : "",
      inPath ? "in-path" : edge.from === view.selectedNode || edge.to === view.selectedNode ? "selected-edge" : ""].join(" ");
    const path = svgElement("path", { d: strokeRouteBeforeArrow(route), class: classes, "data-edge-id": edge.id });
    const arrow = svgElement("path", { d: route, class: classes.replace("graph-edge", "graph-arrow"),
      "data-edge-arrow": edge.id, "marker-end": "url(#edge-arrow-" + relationStyle + ")", "aria-hidden": "true" });
    path.append(svgElement("title", {}, label(edge.kind, EDGE_LABELS) + " · " +
      (edge.confidence === "candidate" ? "候选关系，尚未语义确认" : "已确认关系") + "\n" + edge.evidence +
      (edge.projected || edge.sourceEdges?.length > 1 ? "\n按可见祖先展示 " + edge.sourceEdges.length + " 条原始关系：\n" +
        edge.sourceEdges.slice(0, 12).map(source => (graphIndex.nodes.get(source.from)?.qualifiedName || source.from) + " → " +
          (graphIndex.nodes.get(source.to)?.qualifiedName || source.to) + " · " + source.evidence).join("\n") +
        (edge.sourceEdges.length > 12 ? "\n其余来源可展开节点查看。" : "") : "")));
    // 透明点击带保持屏幕像素宽度，缩小地图后仍可稳定命中细线。
    const hit = svgElement("path", { d: route, class: "graph-edge-hit", "data-edge-hit": edge.id, tabindex: "0", role: "button",
      "aria-label": label(edge.kind, EDGE_LABELS) + "：" + (graphIndex.nodes.get(edge.from)?.name || edge.from) + " → " + (graphIndex.nodes.get(edge.to)?.name || edge.to) + "。点击查看右侧关系，最大化时双击打开详情" });
    hit.addEventListener("keydown", event => {
      if (["Enter", " "].includes(event.key)) {
        event.preventDefault(); event.stopPropagation();
        const wasSelected = ui.selectedEdgeId === edge.id;
        selectEdge(edge.id);
        if (ui.canvasMaximized && wasSelected && event.key === "Enter") openRelationDetailDialog();
      }
    });
    hit.addEventListener("click", event => { if (!event.detail) { event.stopPropagation(); selectEdge(edge.id); } });
    // 统一在组上合成透明度，避免线与箭身重叠后变深；marker 载体自身没有可见描边。
    const relation = svgElement("g", { class: classes.replace("graph-edge", "graph-relation"), "data-relation-id": edge.id });
    relation.append(hit, path, arrow);
    edges.append(relation);
    if (edge.projected || edge.sourceEdges?.length > 1) edges.append(svgElement("text",
      { class: "edge-summary" + (ui.highlightEdgeKind && ui.highlightEdgeKind !== relationStyle ? " legend-dimmed" : ""), x: (a.x + a.width / 2 + b.x + b.width / 2) / 2,
        y: (a.y + a.height / 2 + b.y + b.height / 2) / 2 - 5, "text-anchor": "middle" },
      "汇总 " + edge.sourceEdges.length));
  }
  $("graph-edges").replaceChildren(edges);
}
function fitNodeLabel(node, value, available, tail = false) {
  const characters = Array.from(value);
  node.textContent = value;
  if (node.getComputedTextLength() <= available) return;
  let low = 0, high = characters.length;
  const shortened = length => tail ? "…" + (length ? characters.slice(-length).join("") : "") : characters.slice(0, length).join("") + "…";
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    node.textContent = shortened(middle);
    if (node.getComputedTextLength() <= available) low = middle; else high = middle - 1;
  }
  node.textContent = shortened(low);
}
// Hidden SVG text measures as zero. Keep the current render's full labels until
// the directory view, reading board, or host has made the graph measurable.
let graphLabels = [], labelsPending = false;
function fitGraphLabels(force = false) {
  if (force) labelsPending = graphLabels.length > 0;
  if (!labelsPending) return;
  const bounds = $("graph").getBoundingClientRect();
  if (!bounds.width || !bounds.height) return;
  labelsPending = false;
  for (const item of graphLabels) {
    if (item.node.isConnected) fitNodeLabel(item.node, item.value, item.width(), item.tail);
  }
  if (view.query.trim()) for (const node of ui.visible.nodes) {
    const group = ui.graphNodes.get(node.id);
    if (group) searchUI.decorate(group,node);
  }
}
function renderSvg() {
  sourceComments.hide();
  renderSvgGeometry();
  const edge = activeEdge(), endpoints = new Set(edge ? [edge.from, edge.to] : []);
  const covered = archivedDirectory(state.analysisTask, analysisArchiveBudget(state));
  const nodes = document.createDocumentFragment(), positions = ui.layout.positions, labelsToFit = [];
  ui.graphNodes.clear();
  const density = explorer.density();
  for (const node of ui.visible.nodes) {
    const p = positions.get(node.id), context = graphNodeContext(node, state.graph), comment = sourceCommentPreview(node);
    const expansion = nodeExpansion(node), isFile = node.kind === "file", children = expansion.children.length;
    const expandable = expansion.expandable, pinned = view.pinned.includes(node.id);
    const directoryLabel = context.directory || "路径未记录";
    const directoryScope = ({ package: "包内目录", project: "项目目录", source: "源码目录" })[context.directoryScope] || "目录";
    const sourceContext = (context.packageLabel ? "所属包：" + context.packageLabel : isFile ? "包信息未记录" : "") +
      (isFile ? "；" + directoryScope + "：" + directoryLabel : "");
    const graphSelected = ui.graphSelection.has(node.id);
    const className = "graph-node" + (graphSelected ? " selected" + (ui.graphSelection.size > 1 ? " multi-selected" : "") : "") +
      (node.external ? " external" : "") + (view.path.includes(node.id) ? " in-path" : "") +
      (endpoints.has(node.id) ? " edge-endpoint" : edge ? " relationship-dimmed" : "");
    const group = svgElement("g", { class: className, "data-node-id": node.id, "data-node-kind": node.kind, transform: "translate(" + p.x + " " + p.y + ")",
      tabindex: "0", role: "button", "aria-haspopup": "menu", "aria-controls": "node-context-menu",
      "aria-pressed": String(graphSelected),
      "aria-label": label(node.kind) + " " + (node.qualifiedName || node.name) + (sourceContext ? "；" + sourceContext : "") +
        (comment.summary ? "；源码注释：" + comment.summary : "") +
        (node.external ? "，外部依赖，仅预览" : "") + "；Ctrl或Command点击多选节点及可见直接子节点，拖动选中节点整体移动；Enter 阅读节点，空格展开；最大化时双击查看详情；右键或 Shift+F10 打开节点菜单" });
    const name = svgElement("text", { class: "node-name", x: 14, y: 27 }, node.name);
    const meta = svgElement("text", { class: "node-meta", x: 14, y: isFile ? 46 : 47 });
    const type = svgElement("tspan", { class: "node-type" }, label(node.kind));
    const staged = node.pendingSource?.kind === "file" && ui.stagedFullPaths.has(node.pendingSource.path);
    const packageLabel = staged ? "已解析·待整合" : covered?.(node) ?
      (node.kind === "directory" ? "已归档" : "已归档·按需加载") : node.kind === "project" ? "" : node.kind === "package" ? context.packageVersion :
      context.packageLabel || (node.pendingSource ? (node.kind === "directory" ? "目录清单" : "待解析") : isFile ? "包信息未记录" : "");
    const metadata = (node.external ? " · 外部" : node.entryPoint ? " · 入口" : "") + (packageLabel ? " · " + packageLabel : "");
    const packageText = svgElement("tspan", { class: "node-package" }, metadata);
    meta.append(type, packageText);
    group.append(svgElement("title", {}, (node.qualifiedName || node.name) + (sourceContext ? "\n" + sourceContext : "") +
      "\n" + (node.source ? anchorSummary(node.source) : label(node.kind))),
      svgElement("rect", { class: "node-box", width: p.width, height: p.height, rx: 5 }),
      svgElement("rect", { class: "node-accent", x: 0, y: 14, width: 3, height: p.height - 28, rx: 1 }), name, meta);
    const pin = pinned ? svgElement("text", { class: "node-marker node-pin", x: expandable ? p.width - 47 : p.width - 14,
      y: 25, "text-anchor": "end" }, "◆") : null;
    if (pin) group.append(pin);
    const count = children && (expansion.semanticEntry || !view.expanded.includes(node.id)) ? svgElement("text",
      { class: "node-marker node-child-count", x: p.width - 14, y: isFile ? 66 : 47, "text-anchor": "end" }, "+" + children) : null;
    if (count) group.append(count);
    const countSpace = () => count ? count.getComputedTextLength() + 8 : 0;
    const badge = explorer.badge(node.id);
    const displayName = badge?.folded ? "▸ " + badge.name + " (" + badge.ids.length + ")" : node.name;
    explorer.decorate(group, node.id);
    labelsToFit.push({ node: name, value: displayName,
      width: () => (pin ? pin.getBBox().x - 8 : expandable ? p.width - 40 : p.width - 14) - 14 },
      { node: packageText, value: metadata, width: () => p.width - 28 - type.getComputedTextLength() - (isFile ? 0 : countSpace()) });
    if (isFile) {
      const directory = svgElement("text", { class: "node-directory", x: 14, y: 66,
        "data-directory-scope": context.directoryScope }, directoryLabel);
      group.append(directory);
      labelsToFit.push({ node: directory, value: directoryLabel, width: () => p.width - 28 - countSpace(), tail: true });
    }
    if (density === "compact") {
      meta.remove(); count?.remove(); group.querySelector(".node-directory")?.remove();
    } else if (density !== "original") {
      const lines = nodeCardLines(node, density);
      group.querySelector("title").textContent += "\n" + lines.join("\n");
      group.setAttribute("aria-label", group.getAttribute("aria-label") + "；" + lines.join("；"));
      lines.forEach((value, i) => {
        const line = svgElement("text", { class: i ? "node-directory" : "node-role",
          x: 14, y: (isFile ? 84 : 66) + i * 18 }, value);
        group.append(line);
        labelsToFit.push({ node: line, value, width: () => p.width - 28 });
      });
    } else if (comment.summary) {
      const summary = svgElement("text", { class: "node-comment", x: 14, y: isFile ? 84 : 66 }, "源码注释 · " + comment.summary);
      group.append(summary);
      labelsToFit.push({ node: summary, value: "源码注释 · " + comment.summary, width: () => p.width - 28 });
    }
    if (expandable) {
      const expanded = !expansion.semanticEntry && view.expanded.includes(node.id);
      const expand = svgElement("g", { class: "node-expand", "data-expand-node": node.id, transform: "translate(" + (p.width - 32) + " 8)",
        tabindex: "0", role: "button", "aria-label": (expanded ? "折叠 " : "展开 ") + node.name, "aria-expanded": expanded });
      expand.append(svgElement("rect", { width: 24, height: 24, rx: 4 }),
        svgElement("text", { x: 12, y: 17, "text-anchor": "middle" }, expanded ? "−" : "+"));
      expand.addEventListener("click", event => { event.stopPropagation(); toggleExpansion(node.id); });
      expand.addEventListener("keydown", event => {
        if (event.key === "Enter" || event.key === " ") { event.preventDefault(); event.stopPropagation(); toggleExpansion(node.id); }
      });
      group.append(expand);
    }
    // 指针点击由统一手势状态机确认；辅助技术的无指针 click 仍可使用等价入口。
    group.addEventListener("click", event => {
      if (event.detail === 0 && !event.target.closest(".node-expand")) {
        if (event.ctrlKey || event.metaKey) toggleGraphSelection(node.id);
        else selectGraphNode(node.id);
      }
    });
    group.addEventListener("keydown", event => {
      if (event.target !== group) return;
      if ((event.ctrlKey || event.metaKey) && ["Enter", " "].includes(event.key)) {
        event.preventDefault(); event.stopPropagation(); toggleGraphSelection(node.id); return;
      }
      if (event.key === "Enter") {
        event.preventDefault(); selectGraphNode(node.id); if (ui.canvasMaximized) openNodeDetailDialog();
      }
      if (event.key === " ") { event.preventDefault(); toggleExpansion(node.id); }
    });
    ui.graphNodes.set(node.id, group);
    nodes.append(group);
  }
  $("graph-nodes").replaceChildren(nodes);
  graphLabels = labelsToFit;
  fitGraphLabels(true);
}
function applyTransform() {
  sourceComments.hide();
  closeNodeMenu();
  $("graph-transform").setAttribute("transform", "translate(" + view.panX + " " + view.panY + ") scale(" + view.zoom + ")");
  explorer.zoomChanged();
  $("zoom-label").textContent = view.zoom < .01 ? "<1%" : Math.round(view.zoom * 100) + "%";
}
function fitGraph() {
  if (ui.tab !== "map" || !ui.layout || !ui.visible?.nodes.length) return;
  const rect = $("graph-viewport").getBoundingClientRect();
  if (!rect.width || !rect.height) return;
  // 按实际节点和分组边界适应，避免为布局的最小空画布预留额外留白；负坐标仍完整保留。
  const boxes = [...ui.layout.groups, ...ui.layout.positions.values()];
  const left = Math.min(...boxes.map(box => box.x)), top = Math.min(...boxes.map(box => box.y));
  const right = Math.max(...boxes.map(box => box.x + box.width)), bottom = Math.max(...boxes.map(box => box.y + box.height));
  const bounds = { x: left, y: top, width: Math.max(1, right - left), height: Math.max(1, bottom - top) };
  const padding = 16;
  view.zoom = clamp(Math.min((rect.width - padding * 2) / bounds.width, (rect.height - padding * 2) / bounds.height, 1), MIN_GRAPH_ZOOM, 3);
  view.panX = (rect.width - bounds.width * view.zoom) / 2 - bounds.x * view.zoom;
  view.panY = (rect.height - bounds.height * view.zoom) / 2 - bounds.y * view.zoom;
  ui.fitPending = false;
  applyTransform(); markViewDirty();
}
function zoomGraph(factor, position) {
  const rect = $("graph-viewport").getBoundingClientRect();
  const x = position?.x ?? rect.width / 2, y = position?.y ?? rect.height / 2;
  const zoom = clamp(view.zoom * factor, MIN_GRAPH_ZOOM, 3);
  const ratio = zoom / view.zoom;
  view.panX = x - (x - view.panX) * ratio;
  view.panY = y - (y - view.panY) * ratio;
  view.zoom = zoom;
  applyTransform(); markViewDirty();
}
function keepNodePosition(id, screen) {
  const position = ui.layout?.positions.get(id);
  if (!position || !screen) return;
  view.panX = screen.x - position.x * view.zoom; view.panY = screen.y - position.y * view.zoom;
  applyTransform();
}
function centerNode(id) {
  const position = ui.layout?.positions.get(id);
  const rect = $("graph-viewport").getBoundingClientRect();
  if (!position || !rect.width) return;
  view.panX = rect.width / 2 - (position.x + position.width / 2) * view.zoom;
  view.panY = rect.height / 2 - (position.y + position.height / 2) * view.zoom;
  applyTransform();
}
function toggleExpansion(id) {
  const oldPosition = ui.layout?.positions.get(id);
  const oldScreen = oldPosition ? { x: oldPosition.x * view.zoom + view.panX, y: oldPosition.y * view.zoom + view.panY } : null;
  const node = graphIndex.nodes.get(id);
  if (!node) return;
  const expansion = nodeExpansion(node);
  if (!expansion.expandable) return;
  if (expansion.semanticEntry) {
    // 目录中显式展开语义分组才切换到它的真实成员；保留返回位置，不触发源码分析。
    prepareFocus(id); view.expanded = [...new Set([...view.expanded, id])];
    markViewDirty(); renderMap(); keepNodePosition(id, oldScreen); return;
  }
  if (view.expanded.includes(id)) view.expanded = view.expanded.filter(value => value !== id);
  else {
    view.expanded = [...view.expanded, id];
    if (node.pendingSource?.kind === "file") requestDemandScope(id);
    // 外部依赖只有用户显式展开后才申请读取，默认不会扩大源码访问范围。
    if (expansion.loadable) {
      ui.layoutAnchorId = id;
      send("expand-dependency", { packageId: node.packageId });
    }
  }
  markViewDirty(); renderMap(); keepNodePosition(id, oldScreen);
}
function rememberFocus() {
  updateFilters();
  // 只恢复地图呈现状态；阅读路径、固定节点和面板宽度继续保留用户后续操作。
  ui.focusHistory.push({
    selectedNode: view.selectedNode, focusedNode: view.focusedNode, expanded: [...view.expanded],
    hidden: [...view.hidden], filters: [...view.filters], query: view.query,
    nodePositions: structuredClone(view.nodePositions), zoom: view.zoom, panX: view.panX, panY: view.panY
  });
}
function prepareFocus(id, direction = null, resetFilters = false, analysisScope = null) {
  const scopeRoot = analysisScope ? analysisScopeRoot(state.graph, analysisScope) : null;
  id = scopeRoot?.id || id;
  const node = graphIndex.nodes.get(id);
  if (!node) return;
  ui.graphSelection = new Set([id]);
  const fileMode = node.kind === "file" && !node.external;
  const scopeMode = analysisScope ? "path-relations" : fileMode ? "file-relations" : null;
  const changedScope = scopeMode !== ui.scopeMode || view.focusedNode !== id || resetFilters ||
    analysisScope?.path !== ui.analysisScope?.path || analysisScope?.kind !== ui.analysisScope?.kind;
  rememberFocus();
  if (scopeMode && changedScope) {
    // 局部地图独立保存手工坐标；目录/包先展示折叠文件，避免一次展开整包符号。
    view.nodePositions = {}; view.hidden = []; view.query = "";
    view.expanded = analysisScope ? scopeRoot ? [id] : [] : [...graphIndex.nodes.values()].filter(item => item.kind === "file" && !item.external &&
      item.source?.path === node.source?.path && item.packageId === node.packageId).map(item => item.id);
    if (!analysisScope && !view.expanded.includes(id)) view.expanded.push(id);
    ui.allEdges = true;
  } else if (isRelationScope() && !scopeMode) view.nodePositions = {};
  if (resetFilters) { ui.kind = "all"; ui.edgeKind = "all"; ui.candidates = true; }
  view.focusedNode = id; ui.scopeMode = scopeMode; ui.analysisScope = analysisScope; ui.direction = direction;
  if (!scopeMode) view.expanded = [...new Set([...view.expanded, id, ...ancestors(id, graphIndex)])];
}
function focusNode(id, direction = null) {
  if (!graphIndex.nodes.has(id)) return;
  prepareFocus(id, direction);
  markViewDirty(); renderMap(); fitGraph();
}
function focusDirection(direction) {
  // 方向围绕分析范围展开；点击邻居只改变阅读对象，不把目录/包缩成代表文件。
  if (isRelationScope()) {
    prepareFocus(ui.visible?.fileScope?.centerId || view.focusedNode, ui.direction === direction ? null : direction, false, ui.analysisScope);
    markViewDirty(); renderMap(); fitGraph();
  } else focusNode(view.selectedNode, direction);
}
function focusBack() {
  ui.graphSelection.clear();
  ui.selectionVersion++;
  const previous = ui.focusHistory.pop();
  if (previous) {
    const inspectorPinned = ui.inspectorPinned;
    Object.assign(view, previous); readFiltersFromView(false); ui.inspectorPinned = inspectorPinned;
  }
  else {
    if (isRelationScope()) { view.nodePositions = {}; view.expanded = initialExpanded(state.graph); }
    view.focusedNode = null; ui.scopeMode = null; ui.analysisScope = null; ui.direction = null;
  }
  ui.graphSelection = new Set(view.selectedNode ? [view.selectedNode] : []);
  ui.detail = null; ui.sourceError = ""; ui.selectedEdgeId = null;
  // 返回会恢复原节点，笔记选择也必须按节点恢复，避免把邻居的草稿带进当前编辑区。
  ui.activeNoteId = ui.notePreferences.get(currentProject(state) + ":" + view.selectedNode) || null;
  ui.flowIndex = view.path.indexOf(view.selectedNode);
  markViewDirty(); renderAll();
  if (graphIndex.nodes.has(view.selectedNode)) loadSelection();
}
function resetMap() {
  searchUI.restore([]);
  ui.graphSelection = new Set(view.selectedNode ? [view.selectedNode] : []);
  if (isRelationScope()) view.nodePositions = {};
  view.focusedNode = null; view.query = ""; view.hidden = []; view.expanded = initialExpanded(state.graph);
  ui.scopeMode = null; ui.analysisScope = null; ui.direction = null; ui.focusHistory = []; ui.kind = "all"; ui.edgeKind = "all";
  markViewDirty(); renderMap(); fitGraph();
}
function formatMap() {
  ui.cancelGraphDrag?.();
  // 只清理手工坐标；选择、展开、固定、隐藏、筛选、路径和笔记草稿均保持原样。
  view.nodePositions = {};
  markViewDirty(); renderMap(); fitGraph();
  toast("已恢复自动布局并适应画布。阅读上下文保持不变，保存视图后会记录此布局。");
}
// 菜单保存右键目标与来源上下文，不借用之后可能变化的阅读选中项。
function closeNodeMenu(restoreFocus = false) {
  const previous = ui.nodeMenu;
  ui.nodeMenu = null;
  $("node-context-menu").hidden = true;
  if (!restoreFocus || !previous) return;
  const target = previous.surface === "graph" ? ui.graphNodes.get(previous.nodeId) :
    [...$("node-list").querySelectorAll(".node-item")].find(row => row.dataset.nodeId === previous.nodeId)?.querySelector(".node-select");
  sourceComments.focusWithoutPreview(target?.isConnected ? target : $(previous.surface === "graph" ? "graph-viewport" : "node-list"));
}
function openNodeMenu(event, nodeElement, surface, keyboard = false) {
  sourceComments.hide();
  const node = graphIndex.nodes.get(nodeElement.dataset.nodeId);
  if (!node) return;
  event.preventDefault(); event.stopPropagation();
  ui.cancelGraphDrag?.();
  closeNodeMenu();
  const menu = $("node-context-menu"), action = $("node-context-source"), analyze = $("node-context-analyze");
  const canAnalyze = !node.external && (node.kind === "project" || node.kind === "directory" ||
    node.pendingSource?.kind === "file" || !!node.source?.path);
  analyze.disabled = !connected || !canAnalyze || analysisBusy();
  analyze.title = analyze.disabled ? "当前节点不可解析或有分析任务正在进行" :
    ["project", "directory"].includes(node.kind) ? "仅解析当前目录与直接下一层支持的源码文件，子目录不递归" :
      "解析当前源码文件，并复用和合并已解析的其它文件与关系";
  const trigger = surface === "graph" ? nodeElement : nodeElement.querySelector(".node-select");
  const anchor = trigger.getBoundingClientRect();
  const frame = $(surface === "graph" ? "graph-viewport" : "node-list").getBoundingClientRect();
  const left = Math.max(0, frame.left) + 6, top = Math.max(0, frame.top) + 6;
  const right = Math.min(window.innerWidth, frame.right) - 6, bottom = Math.min(window.innerHeight, frame.bottom) - 6;
  ui.nodeMenu = { nodeId: node.id, surface, projectId: currentProject(state), snapshotId: snapshot(state) };
  action.disabled = !connected || !canOpenSource(node);
  const children = $("node-context-children");
  children.disabled = !nodeExpansion(node).children.some(id => ui.graphNodes.has(id));
  $("node-context-external-edges").querySelector("span").textContent = ui.hideExternalEdges ? "显示外部依赖连线" : "隐藏外部依赖连线";
  children.title = children.disabled ? "画布上没有可见的直接子节点" : "将画布上可见的直接子节点加入当前选区";
  action.title = action.disabled ? node.external ? "外部源码仅支持 Atlas 内预览" : "此节点没有可定位的源码" : "在编辑器中定位 " + node.name;
  $("node-context-pin").querySelector("span").textContent = view.pinned.includes(node.id) ? "取消保留" : "保留节点";
  for (const item of menu.querySelectorAll("[data-node-action]")) {
    const control = $(item.dataset.nodeAction);
    item.disabled = node.id === view.selectedNode ? control.disabled : false;
    item.title = control.title;
    if (item.dataset.nodeAction === "pin-node") item.setAttribute("aria-checked", String(view.pinned.includes(node.id)));
    else if (["upstream", "downstream"].includes(item.dataset.nodeAction))
      item.setAttribute("aria-checked", control.getAttribute("aria-pressed") || "false");
  }
  menu.setAttribute("aria-label", node.name + " 的节点操作");
  menu.style.maxWidth = Math.max(1, right - left) + "px";
  menu.style.maxHeight = Math.max(1, bottom - top) + "px";
  menu.style.left = "0px"; menu.style.top = "0px"; menu.hidden = false;
  const bounds = menu.getBoundingClientRect();
  const x = keyboard ? anchor.left : event.clientX, y = keyboard ? anchor.bottom : event.clientY;
  menu.style.left = clamp(x, left, Math.max(left, right - bounds.width)) + "px";
  menu.style.top = clamp(y, top, Math.max(top, bottom - bounds.height)) + "px";
  (action.disabled ? analyze.disabled ? menu.querySelector("button:not(:disabled)") || menu : analyze : action).focus({ preventScroll: true });
}
function setupNodeMenu() {
  const menu = $("node-context-menu"), action = $("node-context-source");
  let activationGuard = null;
  action.prepend(icon("window"));
  const analyze = $("node-context-analyze");
  analyze.prepend(icon("code"));
  const children = $("node-context-children");
  const externalEdges = $("node-context-external-edges");
  for (const item of menu.querySelectorAll("[data-node-action], #node-context-children, #node-context-external-edges, #node-context-impact, #node-context-trace")) {
    const controlId = item.dataset.nodeAction;
    item.prepend(icon(item.id === "node-context-impact" ? "target" : item.id === "node-context-trace" ? "list" : item === children || item === externalEdges ? "children" : ({ "focus-node": "target", upstream: "back", downstream: "chevron",
      "pin-node": "pin", "hide-node": "minimize", "add-path": "journal" })[controlId]));
    item.addEventListener("click", () => {
      const target = ui.nodeMenu;
      if (!target) return;
      activationGuard = { until: performance.now() + 350, bounds: menu.getBoundingClientRect() };
      closeNodeMenu(true);
      if (target.projectId !== currentProject(state) || target.snapshotId !== snapshot(state) ||
          !graphIndex.nodes.has(target.nodeId)) {
        toast("项目地图已更新，请在新节点上重新选择操作。", "warning"); return;
      }
      if (item === externalEdges) {
        ui.hideExternalEdges = !ui.hideExternalEdges;
        markViewDirty();
        renderMap();
        return;
      }
      if (item === children) {
        const ids = nodeExpansion(graphIndex.nodes.get(target.nodeId)).children;
        updateGraphSelection([...ui.graphSelection, ...ids]);
        return;
      }
      if (!controlId) {
        selectNode(target.nodeId,true);
        explorer.setMode(item.id === "node-context-impact" ? "impact" : "trace",target.nodeId);
        return;
      }
      // 只有执行节点动作才改变阅读选择；复用工具条的权限、方向与开合逻辑。
      selectNode(target.nodeId);
      $(controlId).click();
      if (controlId !== "add-path")
        sourceComments.focusWithoutPreview(ui.graphNodes.get(target.nodeId) || $("graph-viewport"));
    });
  }
  analyze.addEventListener("click", () => {
    const target = ui.nodeMenu;
    if (!target) return;
    activationGuard = { until: performance.now() + 350, bounds: menu.getBoundingClientRect() };
    closeNodeMenu(true);
    if (target.projectId !== currentProject(state) || target.snapshotId !== snapshot(state)) {
      toast("项目地图已更新，请在新节点上重新选择「解析当前」。", "warning"); return;
    }
    if (connected) send("analyze-current", { nodeId:target.nodeId }, {explicitRead:true});
  });
  action.addEventListener("click", () => {
    const target = ui.nodeMenu;
    if (!target) return;
    activationGuard = { until: performance.now() + 350, bounds: menu.getBoundingClientRect() };
    closeNodeMenu(true);
    // 先关菜单再发送，双击不会重复提交；项目/快照变化后旧目标也不能误跳转。
    if (target.projectId !== currentProject(state) || target.snapshotId !== snapshot(state)) {
      toast("项目地图刚刚更新，请在新图中的节点上重新选择「跳转 Source」。", "error");
      return;
    }
    if (connected && canOpenSource(graphIndex.nodes.get(target.nodeId))) send("open-source", { nodeId: target.nodeId });
  });
  for (const [id, surface, selector] of [["graph-viewport", "graph", ".graph-node"], ["node-list", "navigation", ".node-item"], ["directory-map", "navigation", ".node-item"]]) {
    const container = $(id);
    container.addEventListener("contextmenu", event => {
      const node = event.target.closest(selector);
      // macOS 可在主键按下后先派发原生 Ctrl+单击菜单，此时由 openNodeMenu 取消待定点击。
      const primaryMenu = node && event.button === 0 && !container.classList.contains("dragging");
      if (surface === "graph" && event.ctrlKey && !primaryMenu && performance.now() < ui.suppressGraphMenuUntil) {
        event.preventDefault(); event.stopPropagation(); return;
      }
      if (node && container.contains(node)) openNodeMenu(event, node, surface);
    });
    container.addEventListener("keydown", event => {
      if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
      const node = event.target.closest(selector);
      if (node && container.contains(node)) openNodeMenu(event, node, surface, true);
    });
  }
  // 菜单项双击的第二下不能穿透到刚露出的画布，误选节点或收起阅读面板。
  const consumeRepeatedActivation = event => {
    // 用户已重新打开菜单时，下一次选择属于新操作；只拦截关闭后的双击穿透。
    if (ui.nodeMenu) activationGuard = null;
    if (!activationGuard || event.button !== 0 || performance.now() > activationGuard.until) return false;
    const r = activationGuard.bounds;
    if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) {
      activationGuard = null; return false;
    }
    event.preventDefault(); event.stopImmediatePropagation(); return true;
  };
  document.addEventListener("pointerdown", event => {
    if (consumeRepeatedActivation(event)) return;
    if (ui.nodeMenu && !menu.contains(event.target)) closeNodeMenu();
  }, true);
  document.addEventListener("click", event => { if (event.detail) consumeRepeatedActivation(event); }, true);
  document.addEventListener("focusin", event => {
    if (ui.nodeMenu && !menu.contains(event.target)) closeNodeMenu();
  });
  // 捕获 Escape，避免关闭菜单的同一次按键继续退出最大化或改变地图范围。
  document.addEventListener("keydown", event => {
    if (!ui.nodeMenu) return;
    if (event.key === "Escape") {
      event.preventDefault(); event.stopPropagation(); closeNodeMenu(true);
    } else if (event.key === "Tab") closeNodeMenu(true);
    else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      event.preventDefault(); event.stopPropagation();
      const items = [...menu.querySelectorAll("button:not(:disabled)")];
      const current = items.indexOf(document.activeElement);
      const next = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 :
        (current + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
      (items[next] || menu).focus({ preventScroll: true });
      items[next]?.scrollIntoView({ block: "nearest" });
    }
  }, true);
  document.addEventListener("wheel", event => { if (!menu.contains(event.target)) closeNodeMenu(); }, { capture: true, passive: true });
  document.addEventListener("scroll", event => { if (!menu.contains(event.target)) closeNodeMenu(); }, true);
  window.addEventListener("blur", () => closeNodeMenu());
  window.addEventListener("resize", () => closeNodeMenu());
}
function updateGraphSelection(ids = ui.graphSelection) {
  ui.graphSelection = new Set([...ids].filter(id => ui.layout?.positions.has(id)));
  runtimeView.schedule();
  for (const [id, group] of ui.graphNodes) {
    const selected = ui.graphSelection.has(id);
    group.classList.toggle("selected", selected);
    group.classList.toggle("multi-selected", selected && ui.graphSelection.size > 1);
    group.setAttribute("aria-pressed", String(selected));
  }
  explorer.selectionChanged();
  const count = $("graph-selection-count");
  if (count) {
    count.hidden = ui.graphSelection.size < 2;
    count.textContent = "已选 " + ui.graphSelection.size + " 个节点 · 拖动任一节点整体移动";
  }
}
function graphSelectionGroup(id, expandedOnly = false) {
  const node = graphIndex.nodes.get(id);
  if (!node) return [];
  const expansion = nodeExpansion(node);
  if (expandedOnly && (expansion.semanticEntry || !view.expanded.includes(id))) return [id];
  return [id, ...expansion.children.filter(child => ui.graphNodes.has(child))];
}
function selectGraphNode(id) {
  selectNode(id, false, graphSelectionGroup(id, true));
}
function toggleGraphSelection(id) {
  sourceComments.hide(); closeNodeMenu();
  const ids = new Set(ui.graphSelection);
  const group = graphSelectionGroup(id);
  const remove = group.every(member => ids.has(member));
  for (const member of group) {
    if (remove) ids.delete(member);
    else ids.add(member);
  }
  updateGraphSelection(ids);
}
function selectNode(id, reveal = false, selection = [id]) {
  const node = graphIndex.nodes.get(id);
  if (!node) return;
  explorer.reveal(id);
  explorer.record(id);
  ui.graphSelection = new Set(selection);
  const navigationRetry = sourceNavigationNeedsRead(node) ? ui.sourceNavigationRetry : null;
  ui.selectionVersion++;
  const changed = view.selectedNode !== id;
  if (!ui.canvasMaximized) setInspectorOpen(true);
  ui.selectedEdgeId = null;
  ui.navigationCollapsed.delete(node.external ? "dependencies" : "workspace");
  ui.layoutAnchorId = null;
  view.selectedNode = id;
  if (reveal) {
    view.hidden = view.hidden.filter(value => value !== id && !ancestors(id, graphIndex).includes(value));
    view.expanded = [...new Set([...view.expanded, ...ancestors(id, graphIndex)])];
    const relatedToFile = isRelationScope() && array(ui.visible?.fileScope?.scopeIds).includes(id);
    if (view.focusedNode && !relatedToFile && !ancestors(id, graphIndex).includes(view.focusedNode) && id !== view.focusedNode) {
      if (isRelationScope()) view.nodePositions = {};
      view.focusedNode = null; ui.scopeMode = null; ui.analysisScope = null; ui.direction = null;
    }
    view.query = ""; ui.kind = "all";
  }
  if (changed || navigationRetry) {
    ui.detail = null; ui.sourceError = "";
    ui.activeNoteId = ui.notePreferences.get(currentProject(state) + ":" + id) || null;
  }
  ui.flowIndex = view.path.indexOf(id);
  markViewDirty(); renderMap(); renderInspector();
  // 选择只更新 Atlas 的阅读内容；源码跳转由节点菜单中的明确动作单独发起。
  if (navigationRetry) {
    // 只在用户再次选择后重读当前文件；错误回执、重绘和进度都不启动分析或跳转。
    const requestId = send("analyze-current", { nodeId: id }, { explicitRead: true, sourceNavigationRecovery: navigationRetry });
    if (requestId) {
      ui.sourceNavigationRetry = null; ui.sourceLoading = true;
      if (ui.bannerOwner === "source-navigation") showBanner("");
      renderSource();
    }
  } else if (node.pendingSource?.kind === "file") requestDemandScope(id);
  else if (changed || !ui.detail) loadSelection({ explicitRead: true });
  if (reveal) centerNode(id);
}
function requestDemandScope(id, meta = {}) {
  const node = graphIndex.nodes.get(id);
  if (!node?.pendingSource || !["file", "directory"].includes(node.pendingSource.kind)) return null;
  if (node.pendingSource.kind === "directory" && meta.directoryAnalysis !== true) return null;
  const requestId = send("analyze-scope", { nodeId: id, ...(node.pendingSource.kind === "directory" ? { directoryAnalysis: true } : {}) },
    { explicitRead: true, ...meta });
  if (requestId && view.selectedNode === id) { ui.sourceLoading = true; ui.sourceError = ""; renderSource(); }
  return requestId;
}
function loadSelection(meta = {}) {
  const node = graphIndex.nodes.get(view.selectedNode);
  if (!node) return;
  // 恢复视图、进度重绘和源码快照更新都不能自动触发尚未选择的源码解析。
  if (node.pendingSource) { ui.sourceLoading = false; renderSource(); return; }
  ui.sourceLoading = true; renderSource();
  return send("select-node", { nodeId: view.selectedNode }, meta);
}
function renderPath() { readingGuide.render(); }
function relationEndpointCard(endpoint, role) {
  const card = element("section", "relation-endpoint");
  card.append(element("span", "relation-label", role), element("strong", "relation-name", endpoint.name));
  if (endpoint.qualifiedName !== endpoint.name) card.append(element("div", "relation-qualified", endpoint.qualifiedName));
  card.append(element("span", "relation-meta", label(endpoint.kind) + (endpoint.path ? " · " + endpoint.path : "")));
  if (graphIndex.nodes.has(endpoint.id)) card.append(button("阅读节点", "text-button", () => {
    if (ui.nodeDetailOpen) closeNodeDetailDialog();
    selectNode(endpoint.id, true);
    if (ui.canvasMaximized) openNodeDetailDialog();
  }, "在代码地图中阅读此节点，不会自动跳转 IDE 编辑器"));
  return card;
}
function renderRelationPanel(relation) {
  const container = $("relation-content"), fragment = document.createDocumentFragment();
  const heading = element("div", "relation-summary");
  heading.append(element("span", "badge", relation.kindLabel),
    element("span", "badge " + (relation.confidence === "candidate" ? "candidate" : ""), relation.confidenceLabel));
  if (relation.projected) heading.append(element("span", "badge", "折叠关系 · 汇总 " + relation.sourceCount + " 条"));
  fragment.append(heading);
  const direction = element("div", "relation-direction");
  direction.append(relationEndpointCard(relation.from, relation.fromRole),
    element("div", "relation-direction-arrow", "→"), relationEndpointCard(relation.to, relation.toRole));
  fragment.append(direction, element("p", "relation-direction-hint", "方向：" + relation.direction +
    " · 箭头始终由起点指向终点"));
  const facts = element("section", "relation-facts");
  const field = (name, value) => {
    const row = element("div", "relation-fact");
    row.append(element("span", "relation-label", name), element("div", "relation-fact-value", value));
    facts.append(row);
  };
  field("关系类型", relation.kindLabel + "（" + relation.kind + "）");
  field("证据状态", relation.confidenceLabel);
  field("证据说明", relation.evidence);
  if (relation.conditions.length) field("适用条件", relation.conditions.join(" · "));
  if (relation.source) {
    const source = relation.source;
    const location = source.path + (source.range?.start?.line != null ?
      " · L" + (Number(source.range.start.line) + 1) : "");
    field("源码位置", location);
    if (source.symbol) field("源码符号", source.symbol);
    if (source.contentHash) field("源码版本", source.contentHash);
    if (source.gitCommit) field("Git 提交", source.gitCommit);
    if (source.unsaved) field("来源状态", "未保存源码快照");
  } else field("来源", "当前连线没有独立源码锚点；可阅读两端节点核对具体实现");
  fragment.append(facts);
  if (relation.projected || relation.sourceCount > 1) {
    const originals = element("details", "relation-originals");
    originals.append(element("summary", "", "原始关系（" + relation.sourceCount + " 条）"));
    const list = element("ol", "relation-original-list");
    for (const original of relation.originalRelations) {
      const item = element("li", "relation-original-item");
      item.append(element("strong", "", original.from.qualifiedName + " → " + original.to.qualifiedName),
        element("span", "relation-meta", original.kindLabel + " · " + original.confidence),
        element("p", "", original.evidence));
      if (original.source?.path) item.append(element("span", "relation-meta", original.source.path +
        (original.source.range?.start?.line != null ? " · L" + (Number(original.source.range.start.line) + 1) : "")));
      list.append(item);
    }
    originals.append(list);
    if (relation.sourceCount > relation.originalRelations.length) originals.append(element("p", "help-text",
      "当前仅展示前 " + relation.originalRelations.length + " 条；请进一步展开对应节点查看其余来源。"));
    fragment.append(originals);
  }
  fragment.append(element("p", "help-text", "本详情来自静态源码关系图。候选、动态调用及未分析范围不能视为已确认的运行时行为。"));
  container.replaceChildren(fragment);
}
function renderInspector() {
  updateMapChrome(); applyPanelWidths();
  const relation = describeGraphRelation(activeEdge(), graphIndex.nodes);
  $("relation-panel").hidden = !relation;
  $("inspector").setAttribute("aria-label", relation ? "关系阅读面板" : "节点阅读面板");
  if (relation) {
    $("inspector-kind").textContent = "关系 · " + relation.kindLabel;
    $("inspector-title").textContent = relation.from.name + " → " + relation.to.name;
    $("inspector-title").title = relation.from.qualifiedName + " → " + relation.to.qualifiedName;
    for (const id of ["inspector-location", "source-anchor-summary", "source-anchor-details", "source-anchor"]) $(id).hidden = true;
    $("inspector").querySelector(".inspector-tabs").hidden = true;
    for (const tab of ["source", "analysis", "notes"]) $(tab + "-panel").hidden = true;
    renderRelationPanel(relation);
    renderStatus();
    return;
  }
  $("inspector").querySelector(".inspector-tabs").hidden = false;
  const node = selectedNode();
  $("inspector-title").textContent = node?.name || node?.qualifiedName || "选一个节点，开始阅读。";
  $("inspector-title").title = node?.qualifiedName || node?.name || "";
  $("inspector-kind").textContent = node ? label(node.kind) + (node.external ? " · 外部源码" : " · 项目源码") : "源码阅读";
  const source = node?.source, anchor = $("source-anchor"), summary = $("source-anchor-summary");
  const details = $("source-anchor-details"), location = $("inspector-location");
  const identity = currentProject(state) + ":" + (node?.id || "");
  // 同一节点的刷新保留手动展开；切换节点后先展示紧凑摘要，完整来源仍可随时核对。
  if (details.dataset.nodeId !== identity) { details.open = false; details.dataset.nodeId = identity; }
  for (const item of [anchor, summary, details, location]) item.hidden = !source;
  anchor.replaceChildren(); summary.replaceChildren(); location.textContent = "";
  anchor.title = ""; summary.title = ""; location.title = "";
  if (source) {
    const packageLabel = source.package.name + " @ " + (source.package.version || "workspace");
    const locationLabel = source.path + " · L" + (Number(source.range?.start?.line || 0) + 1);
    location.textContent = locationLabel; location.title = locationLabel;
    summary.append(element("span", "anchor-package", packageLabel),
      element("span", "badge", "#" + shortHash(source.contentHash)));
    summary.title = "源码 " + source.contentHash + " · snapshot " + source.snapshotId;
    if (source.unsaved) summary.append(element("span", "badge candidate", "未保存快照"));
    if (ui.detail?.source?.historical) summary.append(element("span", "badge candidate", "历史快照"));
    anchor.append(element("span", "anchor-package", packageLabel));
    if (node.qualifiedName) anchor.append(element("span", "anchor-path", node.qualifiedName));
    anchor.append(element("span", "anchor-path", source.package.source || "来源未记录"),
      element("span", "anchor-path", locationLabel),
      element("span", "anchor-path", "源码 " + source.contentHash),
      element("span", "anchor-path", "snapshot " + source.snapshotId));
    anchor.title = anchorDetails(source);
    if (source.gitCommit) anchor.append(element("span", "anchor-path", "git " + source.gitCommit));
    if (source.package.features?.length) anchor.append(element("span", "anchor-path", "features: " + source.package.features.join(", ")));
    if (source.unsaved) anchor.append(element("span", "badge candidate", "未保存源码快照"));
  }
  for (const tab of ["source", "analysis", "notes"]) $(tab + "-panel").hidden = ui.inspector !== tab;
  for (const tab of $$("[data-inspector]")) {
    const active = tab.dataset.inspector === ui.inspector;
    tab.classList.toggle("active", active); tab.setAttribute("aria-selected", String(active));
  }
  renderSource(); renderAnalysis(); renderNotes(); renderStatus();
}
function setInspector(tab) { ui.inspector = tab; renderInspector(); runtimeView.schedule(); }
function renderSource() {
  const node = selectedNode(), source = ui.detail?.source;
  $("source-empty").hidden = Boolean(node);
  $("source-content").hidden = !node;
  const description = $("source-description"), identity = currentProject(state) + ":" + (node?.id || "");
  if (description.dataset.nodeId !== identity) { description.open = false; description.dataset.nodeId = identity; }
  description.hidden = !node || !(node.signature || node.documentation || node.summary);
  if (!node) return;
  // 签名和说明与源码经常重复，按需展开，默认把阅读空间留给真实代码。
  $("source-signature").textContent = node.signature || "";
  $("source-signature").hidden = !node.signature;
  $("source-docs").textContent = node.documentation || node.summary || "";
  $("source-docs").hidden = !(node.documentation || node.summary);
  $("source-file").textContent = node.pendingSource?.path || source?.path || node.source?.path || "此节点无独立源码";
  const pendingLabel = node.pendingSource?.kind === "directory" ? "目录" : "文件";
  const demandPending = node.pendingSource && [...ui.pending].some(id => {
    const entry = gate.get(id); return entry?.type === "analyze-scope" && entry.payload.nodeId === node.id;
  });
  const covered = node.pendingSource && archivedDirectory(state.analysisTask, analysisArchiveBudget(state))?.(node);
  let notice = ui.sourceError || (node.pendingSource ? demandPending ? "正在分析所选" + pendingLabel + "，已有地图与草稿保持可读…" :
    node.pendingSource.kind === "file" && ui.stagedFullPaths.has(node.pendingSource.path) ?
      "此文件已完成源码解析，静态关系将在全项目任务结束时合并展示。已保存进度可继续。" :
    covered ?
      "此" + pendingLabel + "在已完成的目录归档范围内。选择文件按需加载详情，跨文件关系可能不完整。" :
    "此" + pendingLabel + "来自项目目录，尚未解析源码。点击分析此" + pendingLabel + "后显示真实符号与关系。" :
    ui.sourceLoading ? "正在读取已验证来源的源码…" : "");
  if (!notice && source?.historical) notice = "当前展示分析时的历史快照。项目源码状态更新后需重新核验，旧内容不会标记为当前源码。";
  if (!notice && !node.pendingSource && ["project", "directory"].includes(node.kind)
      && node.summary?.startsWith("当前层已解析"))
    notice = "当前目录及直接子级源码已解析并缓存。更深层目录仍需右键选择「解析当前」，已分析结果会累计合并。";
  if (!notice && !source?.available) notice = source?.error || (node.source?.excerpt ? "完整源码暂不可用，显示分析时保存的源码摘录。" : "此节点暂未获得可预览源码。");
  if (!notice && node.external) notice = "外部依赖使用 Atlas 自有预览；记录仍保存在当前项目。";
  $("source-notice").hidden = !notice; $("source-notice").textContent = notice;
  $("source-notice").className = "inline-notice" + (ui.sourceError || !node.pendingSource && source?.historical ? " warning" : "");
  if (node.pendingSource) {
    const task = scopeTask(), selectedTask = task?.scope.path === node.pendingSource.path && pendingLabel === "目录" ? task : null;
    if (!ui.sourceError && pendingLabel === "目录" && !covered) {
      $("source-notice").textContent = selectedTask ? selectedTask.status === "running" ?
        scopeProgressText(selectedTask) + "。后台会自动处理后续批次，可随时停止。" : scopeStopMessage(selectedTask) :
        (canReplaceDirectoryTask(node) ? "分析此目录会停止当前目录任务，再在后台逐批处理新范围。" :
          "目录展开仅展示子目录和文件。明确分析此目录后，将在后台逐批解析其范围。");
    } else if (!ui.sourceError && task?.status === "running" && pendingLabel === "文件")
      $("source-notice").textContent = "此文件尚未解析。目录任务正在运行；请先停止当前任务，再读取此文件。";
    const analyze = button(selectedTask?.status === "running" ? "目录分析中…" :
      (selectedTask || covered && pendingLabel === "目录" ? "重新分析此目录" : covered ? "加载文件详情" : "分析此" + pendingLabel), "text-button",
      () => requestDemandScope(node.id, { directoryAnalysis: pendingLabel === "目录" }));
    analyze.id = "source-analyze"; analyze.disabled = !connected || analysisBusy() && !canReplaceDirectoryTask(node);
    $("source-notice").append(document.createTextNode(" "), analyze);
  }
  const lineNumber = source?.available && searchUI.lineFor(node.id);
  const hitRange = lineNumber ? {start:{line:lineNumber-1},end:{line:lineNumber-1}} : null;
  const snippet = sourceLines(hitRange ? {...source,range:hitRange} : source, node.source);
  const fragment = document.createDocumentFragment();
  let targetLine;
  for (const row of snippet.rows) {
    const line = element("div", "code-line" + (row.active ? " active" : ""));
    if (row.number === lineNumber) targetLine = line;
    const code = element("code", "", row.text || " ");
    if (row.text) searchUI.markSource(code,row.text);
    line.append(element("span", "line-number", row.number),code);
    fragment.append(line);
  }
  // 所有行共用最长行的宽度，横滚时短行与空行的选中背景也能覆盖整个内容区域。
  const lines = element("div", "source-lines"); lines.append(fragment);
  $("source-code").replaceChildren(lines);
  $("source-code").hidden = !node.source && !source?.text;
  if (targetLine) {
    const panel = $("source-code");
    panel.scrollTop += targetLine.getBoundingClientRect().top - panel.getBoundingClientRect().top - panel.clientHeight / 3;
  }
  if (snippet.clipped) $("source-code").append(element("p", "list-empty", "预览已限制为节点附近最多 600 行。可在宿主打开工作区源码查看更多。"));
  $("source-conditions").replaceChildren(...array(node.conditions).map(condition => element("span", "tag", condition)));
  const evidence = array(state.graph?.edges).filter(e => e.from === node.id || e.to === node.id);
  $("evidence-count").textContent = evidence.length;
  $("evidence-list").replaceChildren(...evidence.slice(0, 100).map(edge => {
    const other = graphIndex.nodes.get(edge.from === node.id ? edge.to : edge.from);
    const item = element("div", "evidence-item"), title = element("div", "evidence-title");
    title.append(element("span", "", (edge.from === node.id ? "→ " : "← ") + label(edge.kind, EDGE_LABELS)),
      element("span", "badge " + (edge.confidence === "candidate" ? "candidate" : "confirmed"), edge.confidence === "candidate" ? "候选" : "已确认"));
    if (other) title.append(button(other.qualifiedName || other.name, "text-button", () => selectNode(other.id, true)));
    item.append(title, element("p", "", edge.evidence || "未附加证据文本"));
    if (edge.conditions?.length) item.append(element("p", "", "条件：" + edge.conditions.join(" · ")));
    return item;
  }));
  if (!evidence.length) $("evidence-list").append(element("p", "list-empty", "当前没有该节点的关系证据。"));
  if (evidence.length > 100) $("evidence-list").append(element("p", "list-empty", "此处显示前 100 条关系；请在地图中过滤。"));
  for (const control of $$("[data-semantic]")) control.disabled = !connected || !node.source || node.external || isBusy("semantic");
}

function getNote(id) { return state.workspace.notes.find(note => note.id === id) || null; }
function draftKey(noteId = ui.activeNoteId) { return currentProject(state) + ":" + view.selectedNode + ":" + (noteId || "new"); }
function noteFingerprint(draft) {
  return JSON.stringify([draft.title, draft.body, draft.scope, draft.status, draft.tags, draft.author, anchorKey(draft.anchor)]);
}
function activeDraft() {
  const node = selectedNode();
  if (!node?.source) {
    const draft = ui.noteDrafts.get(draftKey());
    const analysis = state.workspace.analyses.find(item => item.id === draft?.analysisOrigin?.analysisId);
    // 目录只可显示用户明确选择引用后建立的解读草稿，不生成伪目录源码绑定。
    return draft && draft.projectId === currentProject(state) && scopeMatchesNode(analysis, node) &&
      sameAnchor(draft.anchor, array(analysis.anchors)[draft.analysisOrigin.sourceIndex]) ? draft : null;
  }
  const key = draftKey();
  let draft = ui.noteDrafts.get(key);
  const note = getNote(ui.activeNoteId);
  if (draft && !draft.dirty && note && note.updatedAt !== draft.savedUpdatedAt) draft = null;
  if (!draft) {
    const binding = matchingBinding(note, node.source) || array(note?.bindings).at(-1);
    draft = {
      projectId: currentProject(state), nodeId: node.id, noteId: note?.id || null,
      title: note?.title || "", body: note ? noteBody(note, binding) : "", scope: note?.scope || (node.external ? "library-source" : "project-usage"),
      status: note?.status || "draft", tags: array(note?.tags).join(", "), author: note?.author || "",
      anchor: binding?.anchor || node.source, dirty: false, savedUpdatedAt: note?.updatedAt || ""
    };
    ui.noteDrafts.set(key, draft);
  }
  return draft;
}
function noteNeedsMigration() {
  const source = selectedNode()?.source;
  const draft = activeDraft();
  if (!source || !draft) return false;
  // 解读生成的新草稿首次保存由后端按 analysisId/sourceIndex 取可信原锚点；不能改绑当前节点。
  if (draft.analysisOrigin && !draft.noteId) return false;
  const note = getNote(draft.noteId);
  return !sameNoteSource(draft.anchor, source, draft.scope) || Boolean(note && !matchingBinding(note, source));
}
function chooseNote(id) {
  ui.activeNoteId = id;
  ui.notePreferences.set(currentProject(state) + ":" + view.selectedNode, id);
  renderNotes(); renderStatus();
}
function readNoteForm() {
  const draft = activeDraft();
  if (!draft) return;
  Object.assign(draft, { title: $("note-title").value, body: $("note-body").value, scope: $("note-scope").value,
    status: $("note-status").value, tags: $("note-tags").value, author: $("note-author").value, dirty: true });
  $("note-dirty").textContent = "未保存的修改";
  $("note-dirty").classList.add("dirty");
  renderStatus();
}
let notePreview = null;
function setNotePreview(show) {
  const body = $("note-body"), preview = $("note-preview-body");
  const key = draftKey();
  show = show && !body.disabled;
  $("note-edit").disabled = $("note-preview").disabled = body.disabled;
  $("note-edit").setAttribute("aria-pressed", String(!show));
  $("note-preview").setAttribute("aria-pressed", String(show));
  if (show && (notePreview?.key !== key || notePreview.text !== body.value)) {
    notePreview = { key, text: body.value, scroll: body.scrollTop };
    preview.replaceChildren(body.value.trim() ? renderMarkdownPreview(body.value,
      { openLink: url => send("open-external-link", { url }) }) : element("p", "help-text", "还没有可预览的内容。"));
    preview.scrollTop = 0;
  }
  body.hidden = show;
  preview.hidden = !show;
  if (!show && notePreview) {
    if (notePreview.key === key) body.scrollTop = notePreview.scroll;
    notePreview = null;
    preview.replaceChildren();
  }
}
function renderNotes() {
  const node = selectedNode();
  const related = state.workspace.notes.filter(note => relatedNote(note, node));
  $("note-count").textContent = related.length;
  $("related-notes").replaceChildren(...related.map(note => {
    const exact = matchingBinding(note, node?.source);
    const row = button("", "related-note" + (note.id === ui.activeNoteId ? " active" : ""), () => chooseNote(note.id));
    row.append(element("strong", "", note.title || "未命名笔记"),
      element("span", "", (exact ? "当前版本" : "其他版本 / 来源 · 需要显式关联") + " · " + note.revisions.length + " 个修订"));
    return row;
  }));
  const draft = activeDraft();
  for (const field of ["note-title", "note-body", "note-scope", "note-status", "note-tags", "note-author"]) $(field).disabled = !draft;
  $("new-note").disabled = !node?.source;
  $("note-title").value = draft?.title || "";
  $("note-body").value = draft?.body || "";
  setNotePreview(notePreview?.key === draftKey());
  $("note-scope").value = draft?.scope || "library-source";
  const fromAnalysis = Boolean(draft?.analysisOrigin && !draft.noteId);
  $("note-scope").disabled = !draft || Boolean(draft.noteId) || fromAnalysis;
  $("note-status").disabled = !draft || fromAnalysis;
  if (draft?.status && ![...$("note-status").options].some(option => option.value === draft.status)) {
    const option = element("option", "", draft.status); option.value = draft.status; $("note-status").append(option);
  }
  $("note-status").value = draft?.status || "draft";
  $("note-tags").value = draft?.tags || "";
  $("note-author").value = draft?.author || "";
  const migration = noteNeedsMigration();
  $("migrate-note").hidden = !migration;
  $("note-state").textContent = !draft ? "选择具有源码锚点的节点后记录笔记。" : migration ?
    "笔记或草稿绑定的源码版本与当前节点不同。请核对来源后显式新增关联；正文不会自动迁移。" :
    draft.noteId ? "此修订绑定当前源码。修改正文会新增修订，历史版本保留。" : "新笔记将绑定当前包来源、源码哈希与快照。";
  if (fromAnalysis) {
    const originAnalysis = state.workspace.analyses.find(item => item.id === draft.analysisOrigin.analysisId);
    const historical = scopeMatchesNode(originAnalysis, node) ?
      !aiRecordIsCurrent(originAnalysis, node, snapshot(state), false, state.graph?.nodes) : !sameAnchor(draft.anchor, node?.source);
    $("note-state").textContent = (historical ? "历史版本草稿" : "AI 解读草稿") +
      " · 首次保存将保留解读原始来源（#" + shortHash(draft.anchor.contentHash) +
      "，snapshot " + shortHash(draft.anchor.snapshotId) + "），不会改绑当前代码。请核对后编辑。";
  }
  $("note-state").className = "inline-notice" + (migration || fromAnalysis && !sameAnchor(draft.anchor, node?.source) ? " warning" : "");
  const originContext = $("note-analysis-context");
  originContext.hidden = !draft?.analysisOrigin;
  originContext.replaceChildren();
  if (draft?.analysisOrigin) {
    originContext.append(element("summary", "", "解读来源与引用（" + array(draft.analysisReferences).length + "）"),
      element("p", "help-text", "来源解读：" + draft.analysisOrigin.analysisId + " · 来源 " + (draft.analysisOrigin.sourceIndex + 1)),
      element("p", "help-text", "笔记绑定：" + anchorSummary(draft.anchor)));
    for (const anchor of array(draft.analysisReferences)) originContext.append(element("p", "help-text", anchorSummary(anchor)));
  }
  $("note-dirty").textContent = draft?.dirty ? "未保存的修改" : draft?.noteId ? "已保存" : "新笔记";
  $("note-dirty").classList.toggle("dirty", Boolean(draft?.dirty));
  const note = getNote(draft?.noteId);
  $("note-history").hidden = !note;
  $("note-history-list").replaceChildren();
  if (note) renderNoteHistory(note);
}
function renderNoteHistory(note) {
  const container = $("note-history-list");
  for (const binding of note.bindings.slice().reverse()) {
    const item = element("div", "history-item");
    const exact = sameNoteSource(binding.anchor, selectedNode()?.source, note.scope);
    item.append(element("strong", "", exact ? "当前版本绑定" : "保留的历史绑定"),
      element("p", "", anchorSummary(binding.anchor)),
      element("p", "", "snapshot " + shortHash(binding.anchor.snapshotId) + " · " + prettyTime(binding.confirmedAt) +
        (binding.migratedFrom ? " · 显式迁移自 " + shortHash(binding.migratedFrom) : "")));
    const excerpt = element("details");
    excerpt.append(element("summary", "subtle", "查看绑定的源码摘录"),
      element("pre", "history-body", binding.anchor.excerpt || "该历史绑定未保存源码摘录，不能推断原内容。"));
    item.append(excerpt);
    container.append(item);
  }
  for (const rev of note.revisions.slice().reverse().slice(0, 30)) {
    const item = element("div", "history-item");
    item.append(element("strong", "", "正文修订 · " + prettyTime(rev.createdAt)),
      element("p", "", shortHash(rev.id) + (rev.origin ? " · " + rev.origin : "")));
    const details = element("details");
    details.append(element("summary", "subtle", "查看正文"), element("div", "history-body", rev.body));
    item.append(details, button("复制为新修订草稿", "text-button", () => {
      const draft = activeDraft();
      if (!draft) return;
      draft.body = rev.body; draft.dirty = true;
      renderNotes(); renderStatus();
      toast("历史正文已复制为草稿，尚未保存。来源绑定保持不变。");
    }));
    container.append(item);
  }
}
function saveNote(event) {
  event.preventDefault();
  const draft = activeDraft(), node = selectedNode();
  if (!draft || !node?.source && !(draft.analysisOrigin && !draft.noteId)) return toast("此节点没有可绑定的源码锚点。", "error");
  readNoteForm();
  if (!draft.title.trim() || !draft.body.trim()) return toast("请填写笔记标题和正文。", "error");
  if (noteNeedsMigration()) return openMigration();
  const fromAnalysis = draft.analysisOrigin && !draft.noteId;
  // 首次 AI 草稿只传记录索引，不发送网页锚点；历史/library 来源完全由已保存解读决定。
  const identity = fromAnalysis ? { analysisId: draft.analysisOrigin.analysisId, sourceIndex: draft.analysisOrigin.sourceIndex } :
    { ...(draft.noteId ? { noteId: draft.noteId } : {}), nodeId: node.id };
  send(fromAnalysis ? "save-analysis-note" : "save-note", { ...identity,
    title: draft.title.trim(), body: draft.body, status: fromAnalysis ? "draft" : draft.status,
    tags: draft.tags.split(/[,，]/).map(s => s.trim()).filter(Boolean),
    scope: draft.scope, author: draft.author, expectedRevision: revision(), createdAt: now() },
    { draftKey: draftKey(), activeNoteId: ui.activeNoteId, fingerprint: noteFingerprint(draft),
      anchor: fromAnalysis ? draft.anchor : node.source, knownNoteIds: state.workspace.notes.map(note => note.id) });
}
function acknowledgeNoteSave(entry, createdNoteId) {
  const draft = ui.noteDrafts.get(entry.draftKey);
  if (!draft) return;
  const wasActive = draftKey() === entry.draftKey;
  const saved = createdNoteId ? getNote(createdNoteId) : entry.payload.noteId ? getNote(entry.payload.noteId) : state.workspace.notes.find(note =>
    !entry.knownNoteIds.includes(note.id) && note.title === entry.payload.title &&
    latestRevision(note)?.body === entry.payload.body && matchingBinding(note, entry.anchor));
  const unchanged = noteFingerprint(draft) === entry.fingerprint;
  if (saved) {
    draft.noteId = saved.id; draft.savedUpdatedAt = saved.updatedAt;
    if (unchanged) draft.anchor = entry.anchor;
    const newKey = draft.projectId + ":" + draft.nodeId + ":" + saved.id;
    ui.noteDrafts.set(newKey, draft);
    if (newKey !== entry.draftKey) ui.noteDrafts.delete(entry.draftKey);
    const preferenceKey = draft.projectId + ":" + draft.nodeId;
    if (wasActive || ui.notePreferences.get(preferenceKey) === entry.activeNoteId) ui.notePreferences.set(preferenceKey, saved.id);
    if (wasActive) ui.activeNoteId = saved.id;
    if (draft.analysisOrigin) ui.analysisNoteLinks.set(draft.projectId + ":" + draft.analysisOrigin.analysisId +
      ":" + draft.analysisOrigin.sourceIndex, saved.id);
  }
  if (unchanged && saved) draft.dirty = false;
}
function openMigration() {
  const draft = activeDraft(), source = selectedNode()?.source;
  if (!draft || !source) return;
  ui.migration = { noteId: draft.noteId, nodeId: view.selectedNode, draftKey: draftKey(),
    from: draft.anchor, to: source, draftOnly: !draft.noteId };
  $("migration-from").textContent = anchorDetails(draft.anchor);
  $("migration-to").textContent = anchorDetails(source);
  $("confirm-migration").textContent = draft.noteId ? "确认新增关联" : "确认草稿使用当前来源";
  $("migration-dialog").showModal();
}
function confirmMigration() {
  const migration = ui.migration;
  if (!migration || !sameAnchor(migration.to, selectedNode()?.source)) {
    $("migration-dialog").close();
    return toast("源码版本在确认期间已变化，请重新核对。", "error");
  }
  if (migration.draftOnly) {
    const draft = ui.noteDrafts.get(migration.draftKey);
    if (draft) { draft.anchor = migration.to; draft.dirty = true; }
    $("migration-dialog").close(); renderNotes(); renderStatus();
    return toast("草稿已显式改为当前来源，尚未保存。");
  }
  send("migrate-note", { noteId: migration.noteId, nodeId: migration.nodeId,
    expectedRevision: revision(), createdAt: now() }, { draftKey: migration.draftKey, anchor: migration.to });
}

function readingFingerprint(record) {
  return JSON.stringify([record.title, record.question, record.summary, record.candidateChanges,
    record.constraints, record.verificationClues, record.questions, record.anchors.map(anchorKey)]);
}
function createReading(capture = true) {
  if (ui.reading) ui.readingDrafts.set(ui.reading.projectId + ":" + ui.reading.id, ui.reading);
  const createdAt = now();
  ui.reading = { id: uid("reading"), title: "", question: "", summary: "", candidateChanges: [],
    constraints: [], verificationClues: [], questions: [], createdAt, updatedAt: createdAt,
    anchors: capture ? collectAnchors(state.graph, view.path.length ? view.path : view.selectedNode ? [view.selectedNode] : []) : [],
    dirty: false, projectId: currentProject(state) };
  renderReadingEditor();
}
function readReadingForm() {
  if (!ui.reading) createReading(false);
  Object.assign(ui.reading, { title: $("reading-title").value, question: $("reading-question").value,
    summary: $("reading-summary").value, candidateChanges: lines($("reading-changes").value),
    constraints: lines($("reading-constraints").value), verificationClues: lines($("reading-verification").value),
    questions: lines($("reading-questions").value), dirty: true });
  ui.readingDrafts.set(currentProject(state) + ":" + ui.reading.id, ui.reading);
  $("reading-dirty").textContent = "未保存的修改"; $("reading-dirty").classList.add("dirty");
  renderStatus();
}
function chooseReading(record) {
  if (ui.reading) ui.readingDrafts.set(ui.reading.projectId + ":" + ui.reading.id, ui.reading);
  ui.reading = ui.readingDrafts.get(currentProject(state) + ":" + record.id) ||
    { ...record, anchors: [...array(record.anchors)], dirty: false, projectId: currentProject(state) };
  renderJournal(); runtimeView.schedule();
}
function renderJournal() {
  $("reading-count").textContent = state.workspace.readings.length;
  $("all-note-count").textContent = state.workspace.notes.length;
  const drafts = [...ui.readingDrafts.values()].filter(record => record.projectId === currentProject(state) &&
    record.dirty && !state.workspace.readings.some(saved => saved.id === record.id));
  const records = [...drafts, ...state.workspace.readings.slice().reverse()];
  $("reading-list").replaceChildren(...records.map(record => {
    const row = button("", "journal-item" + (record.id === ui.reading?.id ? " active" : ""), () => chooseReading(record));
    row.append(element("strong", "", record.title || "未命名草稿"),
      element("p", "", record.question || record.summary || "尚无摘要"),
      element("div", "journal-meta", (record.dirty ? "未保存草稿 · " : "") + prettyTime(record.updatedAt) +
        " · " + array(record.anchors).length + " 处引用"));
    return row;
  }));
  if (!records.length) $("reading-list").append(element("p", "list-empty", "还没有阅读记录。带着一个问题，从源码开始。"));
  $("all-note-list").replaceChildren(...state.workspace.notes.slice().reverse().map(note => {
    const row = button("", "journal-item", () => {
      const anchor = note.bindings.at(-1)?.anchor;
      if (anchor && visitAnchor(anchor)) { ui.activeNoteId = note.id; setInspector("notes"); }
      else toast("当前地图未包含笔记绑定的源码。请分析对应项目或依赖后查看。", "error");
    });
    row.append(element("strong", "", note.title || "未命名笔记"),
      element("p", "", note.bindings.at(-1)?.anchor?.package?.name + " · " + note.revisions.length + " 个修订"),
      element("div", "journal-meta", prettyTime(note.updatedAt)));
    return row;
  }));
  if (!state.workspace.notes.length) $("all-note-list").append(element("p", "list-empty", "选择源码节点后添加版本笔记。"));
  renderReadingEditor();
}
function renderReadingEditor() {
  if (!ui.reading) return;
  const record = ui.reading;
  $("reading-title").value = record.title; $("reading-question").value = record.question; $("reading-summary").value = record.summary;
  $("reading-changes").value = array(record.candidateChanges).join("\n");
  $("reading-constraints").value = array(record.constraints).join("\n");
  $("reading-verification").value = array(record.verificationClues).join("\n");
  $("reading-questions").value = array(record.questions).join("\n");
  $("reading-dirty").textContent = record.dirty ? "未保存的修改" :
    state.workspace.readings.some(r => r.id === record.id) ? "已保存" : "新记录";
  $("reading-dirty").classList.toggle("dirty", Boolean(record.dirty));
  $("reading-anchors").replaceChildren(...array(record.anchors).map(anchor =>
    button(anchorSummary(anchor), "anchor-link", () => visitAnchor(anchor))));
  if (!record.anchors.length) $("reading-anchors").append(element("p", "help-text", "尚未引用源码。可从地图选择节点，或加入当前阅读路径。"));
}
function captureReadingAnchors() {
  if (!ui.reading) createReading(false);
  const collected = collectAnchors(state.graph, view.path.length ? view.path : view.selectedNode ? [view.selectedNode] : []);
  if (!collected.length) return toast("先在地图中选择有源码的节点或建立阅读路径。");
  const all = [...ui.reading.anchors, ...collected], keys = new Set();
  ui.reading.anchors = all.filter(anchor => { const key = anchorKey(anchor); if (keys.has(key)) return false; keys.add(key); return true; });
  ui.reading.dirty = true;
  ui.readingDrafts.set(currentProject(state) + ":" + ui.reading.id, ui.reading);
  renderReadingEditor(); renderStatus();
}
function saveReading(event) {
  event.preventDefault(); readReadingForm();
  const draft = ui.reading;
  if (!draft.title.trim()) return toast("请为这次阅读填写一个标题。", "error");
  const { dirty, projectId, ...record } = draft;
  record.updatedAt = now();
  send("save-reading", { record, expectedRevision: revision() },
    { fingerprint: readingFingerprint(draft), readingKey: currentProject(state) + ":" + draft.id });
}
function visitAnchor(anchor) {
  const nodes = state.graph?.nodes || [];
  const exact = nodes.find(node => sameAnchor(node.source, anchor));
  const related = nodes.filter(node => sameSourceFamily(node.source, anchor));
  const node = exact || (related.length === 1 ? related[0] : null);
  if (!node) return false;
  setTab("map"); selectNode(node.id, true);
  if (!exact) showBanner("该记录引用的是历史来源；当前显示的是另一源码快照。历史引用不会自动改绑。", "warning");
  return true;
}

// 同一解读可能同时引用多个节点；只选精确或唯一同源锚点，不能拿第一个来源凑数。
function analysisNoteSourceIndex(analysis, node = selectedNode()) {
  if (!node?.source) return -1;
  const anchors = array(analysis.anchors);
  const exact = anchors.map((anchor, index) => sameAnchor(anchor, node.source) ? index : -1).filter(index => index >= 0);
  if (exact.length === 1) return exact[0];
  if (exact.length > 1) return -1;
  const family = anchors.map((anchor, index) => analysisFamily(anchor, node.source) ? index : -1).filter(index => index >= 0);
  return family.length === 1 ? family[0] : -1;
}
function addAnalysisNote(analysisId, chosenSourceIndex = null) {
  const analysis = state.workspace.analyses.find(item => item.id === analysisId), node = selectedNode();
  if (!analysis || !node) return;
  const sourceIndex = scopeMatchesNode(analysis, node) && Number.isInteger(chosenSourceIndex) ? chosenSourceIndex : analysisNoteSourceIndex(analysis, node);
  if (sourceIndex < 0) return toast("无法唯一匹配解读来源，请先选择对应源码节点。", "error");
  const anchor = array(analysis.anchors)[sourceIndex];
  if (!anchor) return toast("请选择该解读中真实存在的源码引用。", "error");
  const originKey = currentProject(state) + ":" + analysis.id + ":" + sourceIndex;
  const savedId = ui.analysisNoteLinks.get(originKey);
  const saved = getNote(savedId) || state.workspace.notes.find(note =>
    array(note.revisions).some(revision => revision.origin === "ai-analysis:" + analysis.id) &&
    array(note.bindings).some(binding => sameAnchor(binding.anchor, anchor)));
  const id = saved?.id || "analysis-draft:" + analysis.id + ":" + sourceIndex, key = draftKey(id);
  if (!saved && !ui.noteDrafts.has(key)) {
    // 独立键保留手写草稿和其他解读草稿；重复点击复用编辑中的正文。
    ui.noteDrafts.set(key, {
      projectId: currentProject(state), nodeId: node.id, noteId: null,
      title: analysis.title || "AI 解读", body: (analysis.scopeBinding ? "解读范围：" + scopeCoverageText(analysis) + "\n\n" : "") + (analysis.markdown || ""), status: "draft",
      scope: !anchor.package?.workspace && /^(registry|git)\+/.test(anchor.package?.source || "") ? "library-source" : "project-usage",
      tags: "AI 解读", author: "", anchor: structuredClone(anchor), dirty: true, savedUpdatedAt: "",
      analysisOrigin: { analysisId: analysis.id, sourceIndex }, analysisReferences: structuredClone(array(analysis.anchors))
    });
  }
  ui.inspector = "notes"; if (!ui.canvasMaximized) ui.inspectorOpen = true;
  chooseNote(id); renderInspector(); updateMapChrome();
  $("note-title").focus();
}
function awaitingApiAuthorization(request) {
  return request?.status === "pending" && Boolean(request.apiAuthorization);
}
function apiSecretStatus() {
  const configured = state.capabilities.apiSecretSet;
  if (configured === true) return "宿主已保存密钥，尚未验证模型连接。";
  if (configured === false) return "宿主尚未保存密钥，请填写后保存配置。";
  return configured === null ? "请先在插件权限中允许密钥服务（secrets）。" : "宿主未返回密钥状态。";
}
function renderAiFeedback() {
  const config = state.workspace.config.ai, busy = isBusy("ai-request");
  const node = selectedNode(), button = $("ai-send"), feedback = $("ai-feedback");
  button.disabled = !connected || !canExplainNode(node) || config.mode === "disabled" || busy;
  button.textContent = busy ? "正在提交…" : config.mode === "host-agent" ? "在 IDE Agent 中解读" :
    config.mode === "disabled" ? "AI 已关闭" : "AI 解读";
  const error = ui.aiFeedback?.nodeId === node?.id ? ui.aiFeedback?.message : "";
  feedback.textContent = busy ? (config.mode === "compatible-api" ?
    "正在准备源码并等待宿主响应，请留意 IDE 网络授权提示。" : "正在向 IDE Agent 提交解读…") :
    error || (!connected ? "尚未连接宿主。" : config.mode === "disabled" ? "请在设置中启用 AI。" :
    !canExplainNode(node) ? "请选择已载入的源码、目录或模块。" :
    config.mode === "compatible-api" && (state.capabilities.apiSecretSet === false || state.capabilities.apiSecretSet === null) ?
      apiSecretStatus() : "");
  feedback.hidden = !feedback.textContent;
}
function renderAnalysis() {
  const node = selectedNode(), config = state.workspace.config.ai;
  $("ai-backend-description").textContent = config.mode === "compatible-api" ?
    "独立兼容 API · " + (config.model || "模型尚未指定") :
    config.mode === "disabled" ? "AI 已关闭（所有项目通用）。" : "将所选代码和问题带入新任务，请在 IDE 中确认后发送。" + (config.providerId ? " 当前 Agent：" + config.providerId : " 请先在设置中选择 Agent。");
  renderAiFeedback();
  const ownRequests = state.workspace.requests.filter(request => request.projectId === currentProject(state) && request.kind !== "project-architecture");
  const history = node ? recordsForAiNode(ownRequests, node) : ownRequests;
  const list = $("ai-request-list");
  const older = element("details", "older-ai-tasks");
  older.dataset.scope = JSON.stringify([currentProject(state), node?.id]);
  older.open = list.querySelector("details[open]")?.dataset.scope === older.dataset.scope;
  const pending = history.slice(0, -1).filter(request => ACTIVE_REQUESTS.has(request.status)).reverse();
  const cards = [...history.slice(-1), ...pending].map(request => {
    const item = element("section", "request-card"), header = element("div", "request-card-header");
    const needsAuthorization = awaitingApiAuthorization(request);
    item.dataset.requestId = request.id;
    header.append(element("strong", "", AI_LABELS[request.kind] || request.kind),
      element("span", "request-status " + request.status + (needsAuthorization ? " permission-required" : ""),
        needsAuthorization ? "等待网络授权" : REQUEST_LABELS[request.status] || request.status));
    item.append(header);
    const metadata = element("p", "request-meta", prettyTime(request.createdAt) + " · 任务 " + text(request.id).slice(-10));
    metadata.title = request.id; item.append(metadata);
    if (request.scopeBinding) item.append(element("p", "help-text", scopeCoverageText(request)));
    if (request.question) item.append(element("p", "request-question", request.question === summaryQuestion ?
      "逐项解读 " + request.anchors.length + " 个节点的职责与协作关系" : request.question));
    if (node && !aiRecordIsCurrent(request, node, snapshot(state), Boolean(ui.detail?.source?.historical), state.graph?.nodes)) {
      item.append(element("p", "", "历史来源请求 · snapshot " + shortHash(request.graphSnapshotId)));
    }
    if (request.status === "handed-off") {
      item.append(element("p", "", "尚未收到结果。Agent 对话结束后，结果仍需传回 Atlas。"));
      if (request.hostAgent?.contextReceived) item.append(element("p", "", "Agent 已读取此任务的 Atlas 上下文。"));
      const receiver = state.hostReceivers?.[request.id];
      if (receiver?.status === "paused") item.append(element("p", "", "自动检查已暂停。可点击“检查结果”重试，或手动接收 JSON。"));
      else if (receiver?.status === "polling") item.append(element("p", "", "正在检查当前项目的结果文件。"));
      else if (request.hostAgent?.mcpAvailable === false) item.append(element("p", "", "此任务通过当前项目的结果文件回传，也可手动接收 JSON。"));
    }
    if (needsAuthorization) {
      item.classList.add("awaiting-authorization");
      let domain = "模型服务";
      try { domain = new URL(config.endpoint).hostname || domain; } catch { /* 旧配置可能没有有效地址。 */ }
      header.after(element("strong", "authorization-step", "点击 IDE 底部状态栏的“Atlas：授权并继续”"),
        element("p", "", "尚未发送到模型。请在 IDE 中确认对 " + domain + " 的访问权限，无需重新提交解读。"),
        element("p", "", "如果没有弹出授权提示，请在“插件权限”中检查按域名询问网络访问（net:ask）。"));
      const alternative = element("p", "authorization-help", "未看到状态栏入口？可在 IDE 动作搜索运行 ");
      alternative.append(element("strong", "", "Atlas：授权并继续 AI 解读"), document.createTextNode("。"));
      item.append(alternative);
    }
    if (request.error && !needsAuthorization) item.append(element("p", "", request.error));
    const stream = ui.requestStreams.get(request.id);
    const partial = parseStreamingAnalysis(stream);
    const incomplete = ["cancelled", "failed"].includes(request.status);
    if (request.status === "streaming" || incomplete && partial.markdown) {
      const preview = element("div", "stream-preview");
      // 分片只在本页预览；未闭合的协议 JSON 不显示，也不会提前成为可保存的正式解读。
      preview.append(element("p", "stream-state", incomplete ? "未完成 · 仅保留本页已接收内容，尚未保存为解读。" :
        partial.markdown ? "正在生成 · 内容尚未完成" : "已连接模型，等待正文…"));
      if (partial.title) preview.append(element("h4", "stream-title", partial.title));
      if (partial.markdown) preview.append(renderMarkdownPreview(partial.markdown,
        { openLink: url => send("open-external-link", { url }) }));
      item.append(preview);
    }
    const actions = element("div", "request-actions");
    if (request.status === "handed-off") {
      actions.append(aiTaskButton(request, "check", "检查结果", () => send("ai-check-result", { requestId: request.id })),
        aiTaskButton(request, "receive", "接收结果", () => openAiResult(request)));
    }
    if (needsAuthorization) {
      // WebView 只请求通知/界面入口；真正续发由用户在原生通知或 IDE 动作搜索中触发。
      const notifications = aiTaskButton(request, "notifications", "通知中心", () => send("open-notification-center"));
      notifications.title = "打开或关闭 IDE 通知中心";
      actions.append(notifications, aiTaskButton(request, "authorization", "重新发送通知", () =>
        send("show-api-authorization-notice", { requestId: request.id })),
      aiTaskButton(request, "permissions", "插件权限", () => send("open-plugin-permissions")));
    }
    if (ACTIVE_REQUESTS.has(request.status)) actions.append(aiTaskButton(request, "cancel", needsAuthorization ? "取消请求" : "停止接收",
      () => send("ai-cancel", { requestId: request.id }, { awaitingApiAuthorization: needsAuthorization })));
    if (actions.childElementCount) item.append(actions);
    return item;
  });
  if (pending.length) {
    older.append(element("summary", "", "其他未完成请求（" + pending.length + "）"), ...cards.slice(1));
  }
  list.replaceChildren(...cards.slice(0, 1), ...(pending.length ? [older] : []));
  const analyses = recordsForAiNode(state.workspace.analyses.filter(analysis => analysis.kind !== "project-architecture"), node).slice().reverse();
  $("analysis-count").textContent = analyses.length;
  $("analysis-list").replaceChildren(...analyses.slice(0, 25).map(analysis => {
    const item = element("article", "analysis-item"), meta = element("div", "analysis-meta");
    item.dataset.analysisId = analysis.id;
    const hostRecord = array(ui.detail?.analyses).find(record => record.id === analysis.id);
    const current = hostRecord?.status !== "historical" &&
      aiRecordIsCurrent(analysis, node, snapshot(state), Boolean(ui.detail?.source?.historical), state.graph?.nodes);
    meta.append(element("span", "badge", "AI 解读 · 待核对"),
      element("span", "", current ? "当前快照" : "历史快照 " + shortHash(analysis.graphSnapshotId)),
      element("span", "", prettyTime(analysis.createdAt)));
    const request = state.workspace.requests.find(r => r.id === analysis.requestId);
    const layout = readingLayout(analysis, request);
    const summaries = new Map();
    if (request?.question === summaryQuestion) {
      for (const line of layout.markdown.split("\n")) {
        const row = line.match(/^@(\d+)\s+(.+)$/);
        const source = row && request.anchors[Number(row[1])-1];
        if (source) summaries.set(anchorKey(source),row[2]);
      }
    }
    item.append(meta, element("h3", "", analysis.title || AI_LABELS[analysis.kind] || "源码解读"));
    if (layout.anchors.length > 1) {
      const visual = element("div", "ai-source-layout ai-" + layout.style);
      visual.setAttribute("aria-label", "解读引用 · " + layout.style);
      item.append(element("p","help-text",layout.style === "flow" ? "AI 建议阅读顺序 · 请核对实际调用关系" :
        layout.style === "compare" ? "源码对照" : "相关源码"),visual);
      layout.anchors.forEach((anchor,i) => {
        const tile = button("", "explore-card", () => {
          const match = state.graph.nodes.find(n => sameAnchor(n.source,anchor));
          if (match) { setInspector("source"); selectNode(match.id,true); }
          else toast("当前图缺少该版本的来源。","warning");
        },anchorSummary(anchor));
        tile.disabled = !current;
        tile.append(element("strong","", (i+1) + " · " + (anchor.symbol || anchor.kind)),
          element("small","",anchor.path + " · L" + ((anchor.range?.start?.line || 0)+1)));
        if (summaries.has(anchorKey(anchor))) tile.append(element("span","",summaries.get(anchorKey(anchor))));
        visual.append(tile);
      });
    }
    const narrative = summaries.size && layout.anchors.length > 1 ?
      layout.markdown.split("\n").filter(line => !/^@\d+\s+/.test(line)).join("\n").trim() : layout.markdown;
    if (narrative) item.append(renderMarkdownPreview(narrative, { openLink: url => send("open-external-link", { url }) }));
    if (analysis.scopeBinding) item.append(element("p", "help-text", scopeCoverageText(analysis)));
    const citations = element("div", "analysis-anchors");
    for (const anchor of array(analysis.anchors)) citations.append(button(anchor.symbol + " · #" + shortHash(anchor.contentHash),
      "text-button", () => { if (!visitAnchor(anchor)) toast("此来源未包含在当前图中，保留原始引用。"); }, anchorSummary(anchor)));
    item.append(citations);
    const scopeSource = scopeMatchesNode(analysis, node) ? element("select", "analysis-note-source") : null;
    if (scopeSource) {
      scopeSource.setAttribute("aria-label", "选择笔记绑定的源码引用");
      const placeholder = element("option", "", "选择笔记的源码引用…"); placeholder.value = ""; scopeSource.append(placeholder);
      array(analysis.anchors).forEach((anchor, index) => {
        const option = element("option", "", anchor.path + " · " + (anchor.symbol || anchor.kind));
        option.value = String(index); scopeSource.append(option);
      });
    }
    const addNote = button("添加到笔记", "text-button", () => addAnalysisNote(analysis.id, scopeSource?.value ? Number(scopeSource.value) : null));
    const updateAddNote = () => { addNote.disabled = (scopeSource ? scopeSource.value === "" : analysisNoteSourceIndex(analysis, node) < 0) || Boolean(request && request.status !== "completed"); };
    updateAddNote();
    scopeSource?.addEventListener("change", updateAddNote);
    if (addNote.disabled) addNote.title = "解读需已完成，且当前节点必须唯一匹配解读来源";
    item.append(element("div", "analysis-actions"));
    if (scopeSource) item.lastChild.append(scopeSource);
    item.lastChild.append(addNote);
    return item;
  }));
  if (!analyses.length) $("analysis-list").append(element("p", "panel-empty", "这里将显示明确回写的 AI 解读。源码事实以锚点与关系证据为准。"));
}
function aiTaskBusy(requestId) {
  return [...ui.pending].some(id => {
    const entry = gate.get(id);
    return ["ai-import-result", "ai-check-result", "ai-cancel", "show-api-authorization-notice", "open-authorization-actions"].includes(entry?.type) && entry.payload.requestId === requestId;
  });
}
function aiTaskButton(request, action, title, handler) {
  const control = button(title, "text-button", handler);
  control.dataset.aiTaskAction = action; control.dataset.requestId = request.id;
  control.disabled = !connected || aiTaskBusy(request.id);
  return control;
}
function aiResultRequest() {
  if (ui.aiResult?.projectId !== currentProject(state)) return null;
  return state.workspace.requests.find(request => request.id === ui.aiResult.requestId && request.projectId === currentProject(state)) || null;
}
function openAiResult(request) {
  if (request.projectId !== currentProject(state) || request.status !== "handed-off") return;
  const key = currentProject(state) + ":" + request.id;
  ui.aiResult = { projectId: currentProject(state), requestId: request.id, key };
  $("ai-result-request-id").textContent = request.id;
  $("ai-result-snapshot").textContent = request.graphSnapshotId;
  $("ai-result-question").textContent = request.question || AI_LABELS[request.kind] || request.kind;
  $("ai-result-content").value = ui.aiResultDrafts.get(key) || "";
  $("ai-result-status").textContent = "最多 1 MiB。来源与内容由插件核对后保存。";
  $("ai-result-dialog").showModal(); renderStatus(); $("ai-result-content").focus();
}
function confirmAiResult(event) {
  event.preventDefault();
  const request = aiResultRequest();
  if (!request || request.status !== "handed-off") {
    $("ai-result-status").textContent = "此任务已不处于接收状态，请核对任务列表。输入已保留。"; return;
  }
  let resultText;
  try { resultText = validateAiResultText($("ai-result-content").value); }
  catch (error) { $("ai-result-status").textContent = errorMessage(error); return; }
  ui.aiResultDrafts.set(ui.aiResult.key, resultText);
  $("ai-result-status").textContent = "正在核对原任务、源码快照与引用…";
  // 身份来自明确选择的任务卡，绝不以当前选中节点重建结果来源。
  send("ai-import-result", { requestId: request.id, resultText, expectedRevision: revision() }, { resultDraftKey: ui.aiResult.key });
}
function requestAi(kindOverride, selection = null, globallySynced = false) {
  if (!globallySynced) {
    const nodeIds = selection?.nodeIds || (kindOverride === "flow" || $("ai-use-path").checked ? view.path : [view.selectedNode]);
    return syncGlobalModel({ kind: "explain", projectId: currentProject(state), root: state.projectRoot,
      snapshot: snapshot(state), selectionVersion: ui.selectionVersion, kindOverride: kindOverride || $("ai-kind").value,
      selection: { nodeIds: [...nodeIds], question: selection?.question ?? $("ai-question").value } });
  }
  if (isBusy("ai-request")) return toast("AI 讲解正在提交，请稍候。");
  const config = state.workspace.config.ai;
  if (config.mode === "disabled") {
    openSettings();
    return toast("请先在设置中启用并配置 AI 讲解；阅读路线和源码浏览可继续使用。");
  }
  if (config.mode === "host-agent" && !config.providerId.trim() ||
    config.mode === "compatible-api" && (!config.model.trim() || !config.endpoint.trim())) {
    openSettings();
    return toast("请先指定 AI 提供方或独立模型配置。");
  }
  if (config.mode === "compatible-api" && (state.capabilities.apiSecretSet === false || state.capabilities.apiSecretSet === null)) {
    openSettings();
    setSettingsStatus(apiSecretStatus(), "error");
    return;
  }
  const path = selection?.nodeIds || (kindOverride === "flow" || $("ai-use-path").checked ? view.path : [view.selectedNode]);
  const nodeIds = [...new Set(path.filter(id => canExplainNode(graphIndex.nodes.get(id))))];
  if (!nodeIds.length) return toast("请先选择源码、目录或模块节点。", "error");
  const kind = kindOverride || $("ai-kind").value;
  $("ai-kind").value = kind;
  ui.aiFeedback = null;
  const sent = send("ai-request", { nodeIds, kind, question: selection?.question ?? $("ai-question").value, createdAt: now() },
    { aiNode: view.selectedNode });
  if (!sent) ui.aiFeedback = { nodeId: view.selectedNode, message: "未能向宿主发送解读请求，请检查连接。" };
  if (!ui.canvasMaximized) setInspectorOpen(true);
  setInspector("analysis");
}

function configFingerprint(config) { return JSON.stringify(config); }
function setSettingsStatus(message, kind = "info") {
  ui.settingsFeedback = { message, kind };
  const status = $("settings-status"), saving = settingsBusy();
  status.textContent = message;
  status.dataset.state = kind;
  status.setAttribute("aria-live", kind === "error" ? "assertive" : "polite");
  $("save-config").textContent = saving ? "正在保存…" : "保存配置";
  $("save-config").classList.toggle("settings-saved", !saving && kind === "success" && !ui.settingsDirty && !ui.analysisSettingsDirty);
}
function renderSettingsDraft() {
  $("api-secret-status").textContent = $("config-secret-value").value ?
    "已填写新密钥，点击「保存配置」后生效。" : apiSecretStatus();
  const effective = settingsBackendLabel(state.workspace.config.ai);
  const draft = $("config-mode").value === "disabled" ? "关闭 AI" : settingsBackendLabel({ mode: $("config-mode").value, model: $("config-model").value.trim(), providerId: $("config-provider").value.trim() });
  $("settings-draft-status").textContent = ui.settingsDirty ?
    "尚未保存的模型草稿：" + draft + "。当前生效：" + effective + "；点击「保存配置」后才会切换。" :
    "当前生效：" + effective + (ui.analysisSettingsDirty ? "。分析预算有未保存的修改，点击「保存配置」后生效。" : "。修改后点击「保存配置」生效。");
  $("disabled-config").textContent = state.workspace.config.ai.mode === "disabled" ?
    "AI 已关闭（所有项目通用）。源码地图、笔记与阅读记录仍可使用。" :
    "尚未保存：保存配置后将在所有项目关闭 AI。源码地图、笔记与阅读记录仍可使用。";
}
function setAnalysisSettingsStatus(message, kind = "info") {
  const status = $("analysis-settings-status");
  status.textContent = message; status.dataset.state = kind;
}
function editAnalysisSettings() {
  ui.analysisSettingsDirty = true; ui.analysisSettingsEditVersion += 1;
  if (!settingsBusy()) {
    setAnalysisSettingsStatus("分析预算有未保存的修改。");
    setSettingsStatus("设置有未保存的修改，点击「保存配置」后生效。");
  }
  renderSettingsDraft(); renderStatus();
}
function editSettings(event) {
  if (event?.target?.closest("#analysis-budget-settings")) { editAnalysisSettings(); return; }
  ui.settingsDirty = true; ui.settingsEditVersion += 1;
  if (!settingsBusy()) setSettingsStatus("设置有未保存的修改，点击「保存配置」后生效。");
  renderConfigMode();
}
function fillModelFields() {
  const ai = state.workspace.config.ai;
  $("config-mode").value = ai.mode || "host-agent";
  $("config-provider").value = ai.providerId || "";
  $("config-endpoint").value = ai.endpoint || "";
  $("config-model").value = ai.model || "";
}
function openSettings(options = {}) {
  if (!ui.settingsDirty) fillModelFields();
  if (!ui.analysisSettingsDirty) {
    const analysis = state.workspace.config.analysis || {};
    $("config-metadata").checked = Boolean(analysis.useCargoMetadata);
    fillAnalysisBudgetFields(analysis, document, state.analysisBudgetDefaults);
  }
  renderConfigMode();
  setSettingsStatus(settingsBusy() ? "正在保存配置，请等待宿主确认。" :
    ui.settingsDirty || ui.analysisSettingsDirty ? "设置有未保存的修改。" :
    options?.forOverview && $("config-mode").value === "disabled" ? "AI 已关闭。生成架构图需明确启用模型并保存设置，项目导读和业务流程仍可使用。" : "", settingsBusy() ? "saving" : "info");
  setAnalysisSettingsStatus(ui.analysisSettingsDirty ? "当前项目的分析设置有未保存修改。" :
    currentProject(state) ? "分析预算保存到当前项目。" : "打开项目后可修改该项目的分析设置。");
  if (!$("settings-dialog").open) $("settings-dialog").showModal();
  if (options?.forOverview === true)
    ($("config-mode").value === "compatible-api" ? $("config-endpoint") : $("config-mode")).focus();
  syncGlobalModel();
}
function renderConfigMode() {
  const mode = $("config-mode").value;
  $("host-config").hidden = mode !== "host-agent";
  $("api-config").hidden = mode !== "compatible-api";
  $("disabled-config").hidden = mode !== "disabled";
  renderSettingsDraft();
}
function readModelForm() {
  return { mode: $("config-mode").value, providerId: $("config-provider").value.trim(),
    endpoint: $("config-endpoint").value.trim(), model: $("config-model").value.trim(), secretName: "atlas-model-key" };
}
function readConfigForm() {
  return { ...state.workspace.config, schemaVersion: state.workspace.config.schemaVersion || 1,
    projectId: currentProject(state),
    ai: readModelForm(),
    analysis: { ...readAnalysisBudgetFields(state.workspace.config.analysis),
      useCargoMetadata: $("config-metadata").checked } };
}
function saveConfig(event) {
  event.preventDefault();
  if (settingsBusy()) return;
  const hasProject = Boolean(currentProject(state));
  const config = hasProject ? readConfigForm() : { ai: readModelForm() };
  const secretValue = $("config-secret-value").value;
  if (config.ai.mode === "compatible-api") {
    let url;
    try { url = new URL(config.ai.endpoint); } catch { setSettingsStatus("请输入完整的模型 API 地址（Chat Completions 或 Responses）。", "error"); return; }
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash ||
        (url.protocol === "http:" && !["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)) || !config.ai.model) {
      setSettingsStatus("请输入 HTTPS 地址和明确模型名称；仅本机服务可使用 HTTP。地址中不能包含登录信息、查询参数或片段。", "error"); return;
    }
  }
  if (secretValue && (secretValue !== secretValue.trim() || /^(?:Bearer|Authorization:)(?:\s|$)/i.test(secretValue))) {
    setSettingsStatus("请仅填写 API Key，去掉首尾空格、Authorization 和 Bearer 前缀。","error");
    $("config-secret-value").focus();
    return;
  }
  if (secretValue && (!secretValue.trim() || new TextEncoder().encode(secretValue).byteLength > 16 * 1024 || /[\x00-\x1f\x7f]/.test(secretValue))) {
    setSettingsStatus("API 密钥必须为不超过 16 KiB 的单行文本；留空会保留已保存密钥。", "error"); return;
  }
  if (hasProject) {
    const error = validateAnalysisBudgetFields(config.analysis);
    if (error) {
      $("analysis-budget-settings").open = true;
      setAnalysisSettingsStatus(error, "error"); setSettingsStatus(error, "error");
      const invalid = $("analysis-budget-settings").querySelector("input:invalid");
      invalid?.focus({ preventScroll: true }); invalid?.scrollIntoView({ block: "nearest" }); return;
    }
  }
  setAnalysisSettingsStatus("");
  setSettingsStatus("正在保存…", "saving");
  // 密钥独立于 config 传输，关联队列会剔除它；不写入项目文件、日志或浏览器存储。
  const secret = secretValue ? { secretValue } : {};
  const sent = send(hasProject ? "save-config" : "save-ai-config", hasProject ?
    { config, expectedRevision: revision(), expectedSnapshotId: snapshot(state), ...secret } : { ai: config.ai, ...secret },
    { unifiedSettings: true, fingerprint: configFingerprint(config.ai), hasSecret: Boolean(secretValue),
      settingsEditVersion: ui.settingsEditVersion, analysisFingerprint: hasProject ? configFingerprint(config.analysis) : null,
      analysisSettingsEditVersion: ui.analysisSettingsEditVersion });
  if (!sent) setSettingsStatus("保存请求未发送成功，输入已保留。", "error");
}
function saveSettingsOnEnter(event) {
  if (event.key !== "Enter" || event.defaultPrevented || event.isComposing || event.keyCode === 229 ||
      event.ctrlKey || event.metaKey || event.altKey || event.shiftKey ||
      !(event.target instanceof HTMLInputElement) || !["text", "url", "password", "number"].includes(event.target.type)) return;
  event.preventDefault();
  if (!event.repeat) saveConfig(event);
}
function acknowledgeSettingsSave(data, entry) {
  if (!settingsSaveConfirmed(data, entry)) {
    setSettingsStatus("宿主尚未确认全部配置保存成功，草稿已保留。", "error");
    renderSettingsDraft(); return;
  }
  const modelUnchanged = ui.settingsEditVersion === entry.settingsEditVersion &&
    configFingerprint(readModelForm()) === entry.fingerprint;
  const analysisUnchanged = ui.analysisSettingsEditVersion === entry.analysisSettingsEditVersion &&
    configFingerprint(readConfigForm().analysis) === entry.analysisFingerprint;
  if (modelUnchanged) { ui.settingsDirty = false; $("config-secret-value").value = ""; }
  if (analysisUnchanged) ui.analysisSettingsDirty = false;
  setAnalysisSettingsStatus(ui.analysisSettingsDirty ? "分析预算有未保存的修改。" : "");
  const unchanged = !ui.settingsDirty && !ui.analysisSettingsDirty;
  setSettingsStatus(unchanged ? "保存成功" : "提交后的新修改尚未保存。", unchanged ? "success" : "info");
  if (unchanged) toast("保存成功");
  renderSettingsDraft();
}
function syncGlobalModel(globalAction = null) {
  if (!connected) return null;
  if (settingsBusy()) {
    if (globalAction) toast("配置正在保存，请等待确认后再试。");
    return null;
  }
  if (!globalAction && isBusy("get-ai-config")) return null;
  return send("get-ai-config", {}, { globalAction });
}
function applyGlobalSettingsUpdate(update) {
  const merged = mergeGlobalSettingsUpdate(state, update);
  if (!merged) return false;
  ui.globalModelUpdate = structuredClone(update); state = merged;
  return true;
}
function receiveGlobalSettings(message, entry) {
  if (message.requestId) finishRequest(message.requestId);
  const update = message.error?.globalAiUpdate || message.data?.globalAiUpdate;
  const merged = applyGlobalSettingsUpdate(update);
  if (merged) {
    if (message.data?.capabilities?.granted) state.capabilities.granted = message.data.capabilities.granted;
    if (!ui.settingsDirty && !settingsBusy() && $("settings-dialog").open) fillModelFields();
  }
  if (message.error || message.ok === false) {
    const explanation = (message.error?.message || "全局模型配置未读取或保存成功") + " [" + (message.error?.code || "HOST_ERROR") + "]";
    if (entry?.type === "save-ai-config" || $("settings-dialog").open) setSettingsStatus(explanation, "error");
    if (entry?.type === "save-ai-config" || entry?.globalAction) toast(explanation, "error");
  } else if (entry?.type === "save-ai-config") {
    const confirmed = merged && update.configurationSaved === true &&
      (!entry.hasSecret || update.secretUpdated === true && update.apiSecretSet === true);
    if (!confirmed) setSettingsStatus("宿主尚未确认全局模型配置或密钥保存成功；输入已保留，请重试。", "error");
    else {
      const unchanged = ui.settingsEditVersion === entry.settingsEditVersion &&
        configFingerprint(readModelForm()) === entry.fingerprint;
      if (unchanged) { ui.settingsDirty = false; $("config-secret-value").value = ""; }
      setSettingsStatus(unchanged ? "保存成功" : "提交后的新修改尚未保存。", unchanged ? "success" : "info");
      if (unchanged) toast("保存成功");
    }
  }
  renderStatus(); renderConfigMode(); renderAnalysis(); readingGuide.render(); renderArchitectureOverview();
  const action = entry?.globalAction;
  if (!message.error && message.ok !== false && merged && action &&
      action.projectId === currentProject(state) && action.root === state.projectRoot && action.snapshot === snapshot(state)) {
    if (action.kind === "explain" && action.selectionVersion === ui.selectionVersion)
      requestAi(action.kindOverride, action.selection, true);
    else if (action.kind === "overview") {
      send("overview-request", { createdAt: now(), expectedSnapshotId: snapshot(state) });
      renderArchitectureOverview();
    }
  }
}
async function saveExport(data) {
  if (typeof host?.saveFile !== "function") {
    toast("导出副本已由宿主写入项目 .atlas/exports/；当前宿主未提供另存对话框。");
    return;
  }
  try {
    const filename = text(data.filename).split(/[\\/]/).at(-1) || "atlas-reading-export.json";
    const destination = await host.saveFile({ name: filename, data: data.content });
    toast(destination ? "导出副本已另存到所选位置。" : "已取消另存。项目 .atlas/exports/ 中的副本仍保留。");
  } catch (error) { toast("另存未完成：" + errorMessage(error) + "。项目导出副本仍保留。", "error"); }
}
async function chooseImportFile() {
  if (typeof host?.openFile !== "function") {
    $("import-status").textContent = "当前宿主未提供文件对话框，请粘贴 JSON 内容。"; return;
  }
  try {
    const file = await host.openFile({});
    if (!file) return;
    const content = typeof file.data === "string" ? file.data :
      new TextDecoder("utf-8", { fatal: true }).decode(file.data instanceof Uint8Array ? file.data : new Uint8Array(file.data));
    setImportContent(content, file.name);
  } catch (error) { $("import-status").textContent = errorMessage(error); }
}
function setImportContent(content, name = "粘贴内容") {
  validateBundle(content);
  // 大型 JSON 只渲染有界预览，完整字节仍在内存中参与后端校验与合并。
  const large = content.length > 48000;
  ui.importBundle = large ? content : null;
  $("import-content").readOnly = large;
  $("import-content").value = large ? content.slice(0, 4000) + "\n…（有界预览；将提交完整文件内容）" : content;
  $("import-status").textContent = name + " · " + Math.ceil(new TextEncoder().encode(content).byteLength / 1024) + " KiB · 等待合并确认" +
    (large ? " · 仅展示前 4000 字符" : "");
}
function clearImportContent() {
  ui.importBundle = null; $("import-content").value = ""; $("import-content").readOnly = false;
  $("import-status").textContent = ""; $("import-content").focus();
}
function confirmImport() {
  const bundle = ui.importBundle ?? $("import-content").value;
  try { validateBundle(bundle); } catch (error) { $("import-status").textContent = errorMessage(error); return; }
  $("import-status").textContent = "正在检查并合并…";
  send("import", { bundle, expectedRevision: revision() });
}
function saveView() {
  const saved = viewForSave(view, ui.tab);
  send("save-view", { view: saved, expectedRevision: revision() }, { fingerprint: JSON.stringify(saved) });
}
function restoreSavedView() {
  ui.selectionVersion++;
  ui.cancelGraphDrag?.();
  closeNodeDetailDialog();
  explorer.reset();
  view = restoreView(state.workspace.view, state.graph);
  readFiltersFromView();
  if (ui.inspectorPinned || view.selectedNode) ui.inspectorOpen = true;
  ui.canvasMaximized = false;
  ui.tab = ["overview", "map", "records", "novel", "history", "study"].includes(view.tab) ? view.tab : "map";
  ui.focusHistory = []; ui.viewDirty = false; ui.detail = null;
  ui.fitPending = !array(state.workspace.view?.filters).includes("layout:compact-v2");
  ui.activeNoteId = ui.notePreferences.get(currentProject(state) + ":" + view.selectedNode) || null;
  renderAll();
  if (view.selectedNode) loadSelection();
  toast("已恢复保存的视图；未保存的笔记与阅读草稿仍保留。");
}
function setupEvents() {
  searchUI.install();
  explorer.install();
  const checkpoint = () => { runtimeView.flush().catch(() => {}); };
  window.addEventListener("blur", checkpoint);
  window.addEventListener("pagehide", checkpoint);
  document.addEventListener("visibilitychange", () => { if (document.hidden) checkpoint(); });
  setupReadingPicker();
  novelReply = setupNovel(connected ? host : null, uid, () => setTab("novel"));
  for (const node of $$("[data-tab]")) node.addEventListener("click", () => setTab(node.dataset.tab));
  for (const node of $$("[data-go]")) node.addEventListener("click", () => setTab(node.dataset.go));
  for (const node of $$("[data-inspector]")) node.addEventListener("click", () => setInspector(node.dataset.inspector));
  for (const node of $$("[data-close-dialog]")) node.addEventListener("click", () => node.closest("dialog").close());
  $("close-node-detail").addEventListener("click", () => closeNodeDetailDialog(true));
  $("node-detail-dialog").addEventListener("cancel", event => {
    event.preventDefault(); event.stopPropagation(); closeNodeDetailDialog(true);
  });
  $("node-detail-dialog").addEventListener("close", () => {
    if (!$("node-detail-dialog").open) closeNodeDetailDialog(true);
  });
  $("refresh").addEventListener("click", () => send(currentProject(state) ? "refresh" : "ready"));
  $("empty-analyze").addEventListener("click", () => send(currentProject(state) ? "refresh" : "ready"));
  $("analyze-project").addEventListener("click", () => {
    if ($("analyze-project").disabled) return;
    const menu = $("analysis-project-menu");
    menu.hidden = !menu.hidden;
    $("analyze-project").setAttribute("aria-expanded", String(!menu.hidden));
    if (!menu.hidden) ($("analysis-resume").disabled ? $("analysis-restart") : $("analysis-resume")).focus();
  });
  $("analysis-resume").addEventListener("click", () => {
    closeProjectAnalysisMenu();
    if (canResumeFullScan()) send("analysis-resume");
    else toast("当前没有有效的全项目断点，请选择重新分析。", "warning");
  });
  $("analysis-restart").addEventListener("click", () => {
    closeProjectAnalysisMenu(); send("analyze-project");
  });
  document.addEventListener("click", event => {
    if (!event.target.closest(".analysis-action")) closeProjectAnalysisMenu();
  });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && !$("analysis-project-menu").hidden) {
      closeProjectAnalysisMenu(); $("analyze-project").focus();
    }
  });
  $("analysis-cancel").addEventListener("click", () => send("analysis-cancel", { taskId: state.analysisTask?.id }));
  $("settings-open").addEventListener("click", openSettings);
  $("ai-settings").addEventListener("click", openSettings);
  $("plugin-permissions").addEventListener("click", () => send("open-plugin-permissions"));
  $("banner-dismiss").addEventListener("click", dismissBanner);
  $("banner").addEventListener("pointerenter", pauseBannerHide);
  $("banner").addEventListener("pointerleave", scheduleBannerHide);
  $("banner").addEventListener("focusin", pauseBannerHide);
  $("banner").addEventListener("focusout", () => queueMicrotask(scheduleBannerHide));
  document.addEventListener("visibilitychange", () => document.hidden ? pauseBannerHide() : scheduleBannerHide());
  $("save-view").addEventListener("click", saveView);
  $("restore-view").addEventListener("click", restoreSavedView);
  $("open-window").addEventListener("click", () => requestWindowMode("window"));
  $("float-window").addEventListener("click", () => requestWindowMode("float"));
  $("dock-window").addEventListener("click", () => requestWindowMode("dockPinned"));
  $("export").addEventListener("click", () => send("export"));
  $("import-open").addEventListener("click", () => $("import-dialog").showModal());
  $("import-file").addEventListener("click", chooseImportFile);
  $("import-clear").addEventListener("click", clearImportContent);
  $("import-content").addEventListener("paste", event => {
    const content = event.clipboardData?.getData("text/plain");
    if (!content || content.length <= 48000) return;
    event.preventDefault();
    try { setImportContent(content); } catch (error) { $("import-status").textContent = errorMessage(error); }
  });
  $("confirm-import").addEventListener("click", confirmImport);
  $("confirm-ai-result").addEventListener("click", confirmAiResult);
  $("ai-result-form").addEventListener("submit", confirmAiResult);
  $("ai-result-content").addEventListener("input", () => {
    const value = $("ai-result-content").value;
    if (ui.aiResult) ui.aiResultDrafts.set(ui.aiResult.key, value);
    const request = aiResultRequest();
    if (request?.status === "handed-off" && !aiTaskBusy(request.id)) {
      try { validateAiResultText(value); $("ai-result-status").textContent = "最多 1 MiB。来源与内容由插件核对后保存。"; }
      catch (error) { $("ai-result-status").textContent = errorMessage(error); }
    }
    renderStatus();
  });

  let searchTimer;
  $("node-search").addEventListener("input", () => {
    view.query = $("node-search").value; markViewDirty();
    clearTimeout(searchTimer); searchTimer = setTimeout(() => { renderMap(); fitGraph(); }, 90);
  });
  $("kind-filter").addEventListener("change", () => { ui.kind = $("kind-filter").value; markViewDirty(); renderMap(); fitGraph(); });
  $("edge-filter").addEventListener("change", () => { ui.edgeKind = $("edge-filter").value; markViewDirty(); renderMap(); });
  $("show-candidates").addEventListener("change", () => { ui.candidates = $("show-candidates").checked; markViewDirty(); renderMap(); });
  for (const choice of $$(".graph-legend .legend-choice")) {
    choice.addEventListener("click", event => {
      event.stopPropagation();
      const kind = choice.dataset.legendEdge;
      ui.highlightEdgeKind = ui.highlightEdgeKind === kind ? null : kind;
      runtimeView.schedule();
      renderLegendSelection();
      if (ui.layout && ui.visible) renderSvgGeometry();
    });
  }
  renderLegendSelection();
  $("node-density").addEventListener("change", () => {
    renderMap();
    if (ui.layout?.positions.has(view.selectedNode)) centerNode(view.selectedNode);
  });
  $("show-all-edges").addEventListener("change", () => { ui.allEdges = $("show-all-edges").checked; markViewDirty(); renderMap(); });
  $("show-external-users").addEventListener("change", () => {
    ui.showExternalUsers = $("show-external-users").checked;
    markViewDirty(); renderMap();
    // 收起纯上游时转回中心，不丢该来源的笔记草稿；双向节点仍可作为下游保留。
    const scope = ui.visible.fileScope;
    if (scope && !scope.scopeIds.includes(view.selectedNode) && scope.centerId) selectNode(scope.centerId, true);
    fitGraph();
  });
  $("focus-node").addEventListener("click", () => focusNode(view.selectedNode));
  $("upstream").addEventListener("click", () => focusDirection("upstream"));
  $("downstream").addEventListener("click", () => focusDirection("downstream"));
  $("focus-back").addEventListener("click", focusBack);
  $("reset-map").addEventListener("click", resetMap);
  $("format-map").addEventListener("click", formatMap);
  $("maximize-map").addEventListener("click", () => setCanvasMaximized(!ui.canvasMaximized));
  $("maximize-inspector").addEventListener("click", () => setInspectorMaximized(!ui.inspectorMaximized));
  $("inspector-pin").addEventListener("click", () => {
    ui.inspectorPinned = !ui.inspectorPinned;
    // 取消固定不立即关掉正在阅读的内容，等下一次真正的空白点击。
    ui.inspectorOpen = true; markViewDirty(); updateMapChrome(); applyPanelWidths();
  });
  $("show-hidden").addEventListener("click", () => { view.hidden = []; markViewDirty(); renderMap(); });
  $("pin-node").addEventListener("click", () => {
    view.pinned = view.pinned.includes(view.selectedNode) ? view.pinned.filter(id => id !== view.selectedNode) : [...view.pinned, view.selectedNode];
    markViewDirty(); renderMap();
  });
  $("hide-node").addEventListener("click", () => {
    if (view.selectedNode) view.hidden = [...new Set([...view.hidden, view.selectedNode])];
    markViewDirty(); renderMap();
  });
  $("toggle-node-list").addEventListener("click", () => {
    const actuallyVisible = getComputedStyle($("node-sidebar")).display !== "none";
    ui.listOverride = !actuallyVisible; renderMap(); runtimeView.schedule();
  });
  $("zoom-in").addEventListener("click", () => zoomGraph(1.2));
  $("zoom-out").addEventListener("click", () => zoomGraph(1 / 1.2));
  $("zoom-fit").addEventListener("click", fitGraph);
  readingGuide.install();
  $("path-panel").addEventListener("toggle", () => {
    $("add-path").setAttribute("aria-expanded", String($("path-panel").open));
  });
  $("source-wrap").addEventListener("click", () => {
    const active = $("source-code").classList.toggle("wrap");
    $("source-wrap").setAttribute("aria-pressed", String(active));
  });
  for (const node of $$("[data-semantic]")) node.addEventListener("click", () => {
    if (view.selectedNode) send("semantic", { nodeId: view.selectedNode, kind: node.dataset.semantic });
  });
  $("ai-send").addEventListener("click", () => requestAi());
  $("new-note").addEventListener("click", () => chooseNote(null));
  $("note-preview").addEventListener("click", () => setNotePreview(true));
  $("note-edit").addEventListener("click", () => {
    setNotePreview(false);
    $("note-body").focus({ preventScroll: true });
  });
  $("note-form").addEventListener("input", readNoteForm);
  $("note-form").addEventListener("change", readNoteForm);
  $("save-note").addEventListener("click", saveNote);
  $("note-form").addEventListener("submit", saveNote);
  $("migrate-note").addEventListener("click", openMigration);
  $("confirm-migration").addEventListener("click", confirmMigration);
  $("new-reading").addEventListener("click", () => { createReading(); renderJournal(); $("reading-title").focus(); });
  $("reading-form").addEventListener("input", readReadingForm);
  $("save-reading").addEventListener("click", saveReading);
  $("reading-form").addEventListener("submit", saveReading);
  $("reading-capture").addEventListener("click", captureReadingAnchors);
  $("settings-form").addEventListener("input", editSettings);
  $("settings-form").addEventListener("change", editSettings);
  // 宿主禁止原生表单提交；点击与输入框 Enter 明确发送同一个保存请求。
  $("save-config").addEventListener("click", saveConfig);
  $("settings-form").addEventListener("keydown", saveSettingsOnEnter);
  $("settings-form").addEventListener("submit", saveConfig);
  window.addEventListener("focus", () => syncGlobalModel());
  setupNodeMenu();
  setupGraphGestures();
  setupPanelResizing();
  $("clear-edge-selection").addEventListener("click", () => selectEdge(null));
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && ui.inspectorMaximized && !event.defaultPrevented && !document.querySelector("dialog[open]")) {
      event.preventDefault(); setInspectorMaximized(false); return;
    }
    if (event.key === "Escape" && ui.canvasMaximized && !event.defaultPrevented && !document.querySelector("dialog[open]")) {
      event.preventDefault(); setCanvasMaximized(false); return;
    }
    const editing = event.target.matches("input,textarea,select,[contenteditable]");
    if (event.key === "/" && !editing && !document.querySelector("dialog[open]")) {
      event.preventDefault(); setInspectorMaximized(false); setCanvasMaximized(false); setTab("map"); $("node-search").focus();
    }
    const dialogs = $$("dialog[open]");
    const detailOnly = dialogs.length === 1 && dialogs[0] === $("node-detail-dialog");
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s" && (!dialogs.length || detailOnly)) {
      event.preventDefault();
      // 只有阅读详情是顶层弹窗时保存笔记；其上的设置、迁移及结果弹窗不触发底层保存。
      if (detailOnly) { if (ui.inspector === "notes") saveNote(event); return; }
      if (ui.tab === "records") saveReading(event);
      else if (ui.tab === "map" && ui.inspector === "notes" && !$("inspector").hidden) saveNote(event);
      else saveView();
    }
  });
  $("node-list").addEventListener("keydown", event => {
    if (!["ArrowDown", "ArrowUp"].includes(event.key)) return;
    const buttons = [...$("node-list").querySelectorAll(".node-select")].filter(button => button.getClientRects().length);
    const index = buttons.indexOf(document.activeElement);
    if (index < 0) return;
    event.preventDefault();
    buttons[clamp(index + (event.key === "ArrowDown" ? 1 : -1), 0, buttons.length - 1)]?.focus();
  });
  document.fonts?.addEventListener("loadingdone", () => fitGraphLabels(true));
  window.addEventListener("beforeunload", event => {
    const dirty = [...ui.noteDrafts.values()].some(d => d.dirty) || [...ui.readingDrafts.values()].some(d => d.dirty) || ui.reading?.dirty;
    if (dirty) { event.preventDefault(); event.returnValue = ""; }
  });
  if (typeof ResizeObserver === "function") {
    new ResizeObserver(() => {
      fitGraphLabels();
      if (ui.fitPending && ui.tab === "map") fitGraph();
    }).observe($("graph-viewport"));
  }
}
function applyPanelWidths() {
  const workspace = document.querySelector(".map-workspace");
  if (!workspace) return;
  const desktop = window.innerWidth > 850, navigationVisible = !ui.canvasMaximized && ui.listOverride !== false;
  const inspectorVisible = !ui.canvasMaximized && (ui.inspectorPinned || ui.inspectorOpen);
  const width = workspace.getBoundingClientRect().width;
  const fitted = fittedPanelWidths(view.panelWidths, width, navigationVisible);
  if (!inspectorVisible) fitted.navigation = clamp(sanitizePanelWidths(view.panelWidths).navigation,
    PANEL_WIDTH_LIMITS.navigation.min, Math.min(PANEL_WIDTH_LIMITS.navigation.max, Math.max(220, width - 326)));
  workspace.style.setProperty("--navigation-width", fitted.navigation + "px");
  workspace.style.setProperty("--inspector-width", fitted.inspector + "px");
  const splitterWidth = (navigationVisible ? 6 : 0) + (inspectorVisible ? 6 : 0);
  const minMap = Math.min(320, Math.max(190, width - (navigationVisible ? 220 : 0) - (inspectorVisible ? 300 : 0) - splitterWidth));
  for (const name of ["navigation", "inspector"]) {
    const handle = $(name + "-splitter"), limit = PANEL_WIDTH_LIMITS[name];
    const enabled = desktop && !ui.canvasMaximized && (name === "navigation" ? navigationVisible : inspectorVisible);
    const other = name === "navigation" ? (inspectorVisible ? fitted.inspector : 0) : navigationVisible ? fitted.navigation : 0;
    const maximum = Math.max(limit.min, Math.min(limit.max, width - other - minMap - splitterWidth));
    handle.hidden = !enabled;
    handle.tabIndex = enabled ? 0 : -1;
    handle.setAttribute("aria-valuemin", limit.min);
    handle.setAttribute("aria-valuemax", Math.round(maximum));
    handle.setAttribute("aria-valuenow", Math.round(fitted[name]));
    handle.setAttribute("aria-valuetext", Math.round(fitted[name]) + " 像素");
  }
}
function setupPanelResizing() {
  let resizing = null;
  let preferredNotesWidth = null;
  const readers = [...document.querySelectorAll(".novel-columns")];
  function fitReaders() {
    for (const columns of readers) {
      const width = columns.clientWidth;
      if (!width) continue;
      const handle = columns.querySelector(".panel-splitter");
      const max = Math.max(290, width - 366);
      const notes = Math.round(clamp(preferredNotesWidth ?? Math.min(440, width * .34), 290, max));
      columns.style.setProperty("--notes-width", notes + "px");
      handle.setAttribute("aria-controls", columns.querySelector("aside").id);
      handle.setAttribute("aria-valuemin", "290");
      handle.setAttribute("aria-valuemax", max);
      handle.setAttribute("aria-valuenow", notes);
      handle.setAttribute("aria-valuetext", notes + " 像素");
    }
  }
  const update = (name, width) => {
    const handle = $(name + "-splitter");
    const value = clamp(width, Number(handle.getAttribute("aria-valuemin")), Number(handle.getAttribute("aria-valuemax")));
    if (handle.closest(".novel-columns")) {
      preferredNotesWidth = value;
      fitReaders();
    } else {
      view.panelWidths = { ...sanitizePanelWidths(view.panelWidths), [name]: value };
      applyPanelWidths();
    }
  };
  const finish = (event, cancel = false) => {
    if (!resizing || event && event.pointerId !== resizing.pointer) return;
    const completed = resizing; resizing = null;
    document.body.classList.remove("panel-resizing"); completed.handle.classList.remove("resizing");
    if (completed.reader) {
      if (cancel) { preferredNotesWidth = completed.previous; fitReaders(); }
    } else if (cancel) { view.panelWidths = completed.previous; applyPanelWidths(); }
    else if (JSON.stringify(view.panelWidths) !== JSON.stringify(completed.previous)) markViewDirty();
    if (completed.handle.hasPointerCapture(completed.pointer)) completed.handle.releasePointerCapture(completed.pointer);
  };
  ui.cancelPanelResize = () => finish(null, true);
  for (const name of ["navigation", "inspector", "novel", "history"]) {
    const handle = $(name + "-splitter");
    const reader = !!handle.closest(".novel-columns");
    handle.addEventListener("pointerdown", event => {
      if (event.button !== 0 || event.isPrimary === false || handle.hidden || !handle.getClientRects().length) return;
      ui.cancelGraphDrag?.(); finish(null, true);
      resizing = { name, handle, reader, pointer: event.pointerId, startX: event.clientX,
        startWidth: Number(handle.getAttribute("aria-valuenow")), previous: reader ? preferredNotesWidth : sanitizePanelWidths(view.panelWidths) };
      handle.classList.add("resizing"); document.body.classList.add("panel-resizing");
      handle.focus({ preventScroll: true }); event.preventDefault(); event.stopPropagation();
      try { handle.setPointerCapture(event.pointerId); } catch { /* 合成事件可能没有活动捕获，取消路径仍生效。 */ }
    });
    handle.addEventListener("pointermove", event => {
      if (!resizing || resizing.pointer !== event.pointerId || resizing.name !== name) return;
      const delta = (event.clientX - resizing.startX) * (name === "navigation" ? 1 : -1);
      update(name, resizing.startWidth + delta);
    });
    handle.addEventListener("pointerup", event => finish(event));
    handle.addEventListener("pointercancel", event => finish(event, true));
    handle.addEventListener("lostpointercapture", event => finish(event, true));
    handle.addEventListener("dblclick", () => {
      if (handle.hidden) return;
      if (reader) { preferredNotesWidth = null; fitReaders(); return; }
      view.panelWidths = { ...sanitizePanelWidths(view.panelWidths), [name]: PANEL_WIDTH_LIMITS[name].default };
      applyPanelWidths(); markViewDirty();
    });
    handle.addEventListener("keydown", event => {
      if (event.key === "Escape" && resizing) { event.preventDefault(); finish(null, true); return; }
      if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key) || handle.hidden) return;
      event.preventDefault();
      const step = (event.shiftKey ? 32 : 16) * (name === "navigation" ? 1 : -1);
      const width = event.key === "Home" ? Number(handle.getAttribute("aria-valuemin")) :
        event.key === "End" ? Number(handle.getAttribute("aria-valuemax")) :
          Number(handle.getAttribute("aria-valuenow")) + (event.key === "ArrowRight" ? step : -step);
      update(name, width);
      if (!reader) markViewDirty();
    });
  }
  window.addEventListener("pointerup", event => finish(event));
  window.addEventListener("pointercancel", event => finish(event, true));
  window.addEventListener("blur", () => finish(null, true));
  window.addEventListener("resize", () => { if (resizing) finish(null, true); applyPanelWidths(); fitReaders(); });
  if (typeof ResizeObserver === "function") {
    new ResizeObserver(applyPanelWidths).observe(document.querySelector(".map-workspace"));
    const observer = new ResizeObserver(fitReaders);
    for (const columns of readers) observer.observe(columns);
  }
  fitReaders();
}
function setupGraphGestures() {
  const viewport = $("graph-viewport");
  const marquee = element("div", "graph-selection-box");
  marquee.id = "graph-selection-box"; marquee.hidden = true; marquee.setAttribute("aria-hidden", "true");
  const selectionCount = element("span", "graph-selection-count");
  selectionCount.id = "graph-selection-count"; selectionCount.hidden = true; selectionCount.setAttribute("aria-live", "polite");
  viewport.append(marquee, selectionCount);
  let drag = null, suppressClickUntil = 0, nodeClicks = null, edgeClicks = null;
  const localPoint = event => {
    const rect = viewport.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  };
  const moveNodes = positions => {
    ui.layout = positionLayout(ui.layout, positions);
    for (const id of Object.keys(positions)) {
      const placed = ui.layout.positions.get(id);
      if (placed) ui.graphNodes.get(id)?.setAttribute("transform", "translate(" + placed.x + " " + placed.y + ")");
    }
    // 一帧只更新一次连线与分区；整组节点的 DOM 和指针捕获保持稳定。
    renderSvgGeometry();
  };
  const finishDrag = (event, cancelled = false) => {
    if (!drag || event && event.pointerId !== drag.pointer) return;
    const completed = drag;
    drag = null;
    suppressClickUntil = performance.now() + 500;
    if (completed.modifier) ui.suppressGraphMenuUntil = suppressClickUntil;
    viewport.classList.remove("dragging", "node-dragging", "selecting");
    marquee.hidden = true;
    for (const id of Object.keys(completed.positions)) ui.graphNodes.get(id)?.classList.remove("dragging");
    if (completed.moved && completed.nodeId) sourceComments.suppressAfterDrag(ui.graphNodes.get(completed.nodeId));
    if (cancelled) {
      updateGraphSelection(completed.selection);
      if (completed.moved) {
        if (completed.nodeId) {
          for (const [id, previous] of Object.entries(completed.previous)) {
            if (previous) Object.defineProperty(view.nodePositions, id,
              { value: previous, enumerable: true, writable: true, configurable: true });
            else delete view.nodePositions[id];
          }
          moveNodes(completed.positions);
        } else if (!completed.marquee) {
          view.panX = completed.panX; view.panY = completed.panY; applyTransform();
        }
      }
    } else if (completed.moved && !completed.marquee) markViewDirty();
    if (cancelled || completed.moved || completed.modifier || !completed.nodeId) nodeClicks = null;
    if (cancelled || completed.moved || completed.modifier || !completed.edgeId) edgeClicks = null;
    // 先清空手势再释放捕获，避免 lostpointercapture 将正常结束误判为取消。
    if (viewport.hasPointerCapture(completed.pointer)) viewport.releasePointerCapture(completed.pointer);
    if (!cancelled && !completed.moved) {
      if (completed.nodeId) {
        if (completed.modifier) {
          toggleGraphSelection(completed.nodeId);
          sourceComments.focusWithoutPreview(ui.graphNodes.get(completed.nodeId));
          return;
        }
        const key = currentProject(state) + ":" + snapshot(state), at = performance.now();
        const repeated = nodeClicks?.id === completed.nodeId && nodeClicks.key === key &&
          at - nodeClicks.at <= 500 && Math.hypot(completed.x - nodeClicks.x, completed.y - nodeClicks.y) < 8;
        const nextClicks = repeated ? null : { id: completed.nodeId, key, at, x: completed.x, y: completed.y };
        const position = ui.layout?.positions.get(completed.nodeId);
        const screen = !ui.canvasMaximized && !ui.inspectorOpen && !ui.inspectorPinned && position ?
          { x: position.x * view.zoom + view.panX, y: position.y * view.zoom + view.panY } : null;
        selectGraphNode(completed.nodeId);
        if (screen) keepNodePosition(completed.nodeId, screen);
        nodeClicks = nextClicks;
        if (repeated) {
          if (ui.canvasMaximized) openNodeDetailDialog();
          else focusNode(completed.nodeId);
        }
        if (!ui.nodeDetailOpen) ui.graphNodes.get(completed.nodeId)?.focus({ preventScroll: true });
      } else {
        updateGraphSelection(!completed.edgeId && view.selectedNode ? [view.selectedNode] : []);
        if (completed.edgeId) {
          const key = currentProject(state) + ":" + snapshot(state), at = performance.now();
          const repeated = edgeClicks?.id === completed.edgeId && edgeClicks.key === key &&
            at - edgeClicks.at <= 500 && Math.hypot(completed.x - edgeClicks.x, completed.y - edgeClicks.y) < 8;
          edgeClicks = repeated ? null : { id: completed.edgeId, key, at, x: completed.x, y: completed.y };
          selectEdge(completed.edgeId);
          if (ui.canvasMaximized && repeated) openRelationDetailDialog();
        } else selectEdge(null);
        if (!completed.edgeId && !completed.modifier && !ui.inspectorPinned && !ui.canvasMaximized) setInspectorOpen(false);
      }
    }
  };
  ui.cancelGraphDrag = () => { nodeClicks = null; edgeClicks = null; finishDrag(null, true); };
  document.addEventListener("pointerdown", event => { if (!viewport.contains(event.target)) nodeClicks = null; }, true);
  viewport.addEventListener("pointerdown", event => {
    suppressClickUntil = 0;
    if (event.button !== 0 || event.isPrimary === false || drag || event.target.closest("button,.node-expand")) {
      nodeClicks = null; return;
    }
    const nodeElement = event.target.closest(".graph-node"), nodeId = nodeElement?.dataset.nodeId;
    const edgeElement = event.target.closest(".graph-edge-hit"), edgeId = edgeElement?.dataset.edgeHit;
    const modifier = event.ctrlKey || event.metaKey;
    const position = nodeId ? ui.layout?.positions.get(nodeId) : null;
    if (nodeId && !position) return;
    const selected = new Set(ui.graphSelection);
    const ids = nodeId ? selected.has(nodeId) ? [...selected] : modifier ? [...selected, nodeId] : [nodeId] : [];
    const positions = Object.fromEntries(ids.filter(id => ui.layout?.positions.has(id)).map(id =>
      [id, { ...ui.layout.positions.get(id) }]));
    const local = localPoint(event), point = graphPoint(local, view);
    drag = { x: event.clientX, y: event.clientY, panX: view.panX, panY: view.panY,
      pointer: event.pointerId, nodeId, edgeId, moved: false, modifier, marquee: modifier && !nodeId && !edgeId,
      selection: selected, additive: event.shiftKey, local, point, positions,
      previous: Object.fromEntries(Object.keys(positions).map(id =>
        [id, Object.hasOwn(view.nodePositions, id) ? { ...view.nodePositions[id] } : null])) };
    sourceComments.hide(); closeNodeMenu();
    if (modifier) { nodeClicks = null; edgeClicks = null; ui.suppressGraphMenuUntil = performance.now() + 1000; }
    event.preventDefault();
    try { viewport.setPointerCapture(event.pointerId); } catch { /* 非活动合成指针没有捕获权；取消监听仍有效。 */ }
    sourceComments.focusWithoutPreview(nodeElement || edgeElement || viewport);
  });
  viewport.addEventListener("pointermove", event => {
    if (!drag || drag.pointer !== event.pointerId) return;
    if (!drag.moved && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5) return;
    drag.moved = true;
    viewport.classList.add("dragging");
    if (drag.marquee) {
      viewport.classList.add("selecting");
      const local = localPoint(event);
      marquee.style.left = Math.min(drag.local.x, local.x) + "px";
      marquee.style.top = Math.min(drag.local.y, local.y) + "px";
      marquee.style.width = Math.abs(local.x - drag.local.x) + "px";
      marquee.style.height = Math.abs(local.y - drag.local.y) + "px";
      marquee.hidden = false;
      const ids = nodesInSelectionRect(ui.layout.positions, drag.point, graphPoint(local, view));
      updateGraphSelection(drag.additive ? new Set([...drag.selection, ...ids]) : new Set(ids));
    } else if (drag.nodeId) {
      viewport.classList.add("node-dragging");
      updateGraphSelection(new Set(Object.keys(drag.positions)));
      for (const id of Object.keys(drag.positions)) ui.graphNodes.get(id)?.classList.add("dragging");
      const point = graphPoint(localPoint(event), view);
      const positions = translatedNodePositions(drag.positions, { x: point.x - drag.point.x, y: point.y - drag.point.y });
      for (const [id, position] of Object.entries(positions)) Object.defineProperty(view.nodePositions, id,
        { value: position, enumerable: true, writable: true, configurable: true });
      moveNodes(positions);
    } else {
      view.panX = drag.panX + event.clientX - drag.x; view.panY = drag.panY + event.clientY - drag.y;
      applyTransform();
    }
  });
  viewport.addEventListener("pointerup", event => finishDrag(event));
  viewport.addEventListener("pointercancel", event => finishDrag(event, true));
  viewport.addEventListener("lostpointercapture", event => finishDrag(event, true));
  window.addEventListener("pointerup", event => finishDrag(event));
  window.addEventListener("pointercancel", event => finishDrag(event, true));
  window.addEventListener("blur", () => { nodeClicks = null; edgeClicks = null; finishDrag(null, true); });
  viewport.addEventListener("click", event => {
    if (event.detail && performance.now() < suppressClickUntil) {
      event.preventDefault(); event.stopPropagation();
    }
  }, true);
  const gesture = { active: false, scale: 1, endedAt: -Infinity };
  const gesturePoint = event => {
    const rect = viewport.getBoundingClientRect();
    return event.clientX >= rect.left && event.clientX <= rect.right && event.clientY >= rect.top && event.clientY <= rect.bottom ?
      { x: event.clientX - rect.left, y: event.clientY - rect.top } : { x: rect.width / 2, y: rect.height / 2 };
  };
  viewport.addEventListener("wheel", event => {
    event.preventDefault();
    nodeClicks = null; finishDrag(null, true);
    const rect = viewport.getBoundingClientRect(), intent = wheelIntent(event, rect);
    if (intent.kind === "zoom") {
      // WebKit 同时发出 gesture 和 ctrl-wheel 时只处理 gesture，避免一次捏合放大两次。
      if (gesture.active || performance.now() - gesture.endedAt < 120) return;
      zoomGraph(intent.factor, gesturePoint(event));
    } else {
      view.panX += intent.dx; view.panY += intent.dy;
      applyTransform(); markViewDirty();
    }
  }, { passive: false });
  viewport.addEventListener("gesturestart", event => {
    event.preventDefault(); nodeClicks = null; finishDrag(null, true); gesture.active = true; gesture.scale = Number(event.scale) || 1;
  }, { passive: false });
  viewport.addEventListener("gesturechange", event => {
    if (!gesture.active) return;
    event.preventDefault();
    const scale = Number(event.scale);
    if (Number.isFinite(scale) && scale > 0) {
      zoomGraph(scale / gesture.scale, gesturePoint(event)); gesture.scale = scale;
    }
  }, { passive: false });
  viewport.addEventListener("gestureend", event => {
    event.preventDefault(); gesture.active = false; gesture.endedAt = performance.now();
  }, { passive: false });
  viewport.addEventListener("keydown", event => {
    if (event.key === "Escape" && drag) { event.preventDefault(); finishDrag(null, true); return; }
    if (event.key === "Escape" && ui.graphSelection.size > 1) {
      event.preventDefault(); nodeClicks = null; updateGraphSelection(new Set()); sourceComments.hide(); return;
    }
    if (event.key === "Escape" && ui.canvasMaximized) { event.preventDefault(); setCanvasMaximized(false); return; }
    if (event.key === "Escape" && ui.selectedEdgeId) { event.preventDefault(); selectEdge(null); return; }
    if (event.target !== viewport) return;
    const actions = { "+": () => zoomGraph(1.2), "=": () => zoomGraph(1.2), "-": () => zoomGraph(1 / 1.2),
      "0": fitGraph, ArrowLeft: () => { view.panX += 50; }, ArrowRight: () => { view.panX -= 50; },
      ArrowUp: () => { view.panY += 50; }, ArrowDown: () => { view.panY -= 50; }, Escape: focusBack };
    if (actions[event.key]) { event.preventDefault(); actions[event.key](); applyTransform(); markViewDirty(); }
  });
}
function applyTheme(theme) {
  if (!theme) return;
  document.documentElement.dataset.theme = theme.dark ? "dark" : "light";
  const style = document.documentElement.style;
  let fontChanged = false;
  for (const [key, value] of Object.entries(theme.vars || {})) {
    if (!key.startsWith("--openidea-")) continue;
    if (["--openidea-font-ui","--openidea-font-mono"].includes(key) && style.getPropertyValue(key) !== text(value)) fontChanged = true;
    style.setProperty(key, text(value));
  }
  if (fontChanged) fitGraphLabels(true);
}

installActionIcons();
setupEvents();
createReading(false);
renderAll();
if (connected) {
  if (host.theme) applyTheme(host.theme);
  if (typeof host.onThemeChange === "function") host.onThemeChange(applyTheme);
  host.onMessage(raw => { receive(raw).catch(error => showBanner("处理宿主响应失败：" + errorMessage(error), "error", "generic", uid("notice"))); });
  setInterval(() => { if (transport.expire().length) showBanner("大型消息未在 30 秒内完整送达，请重新分析或刷新视图。", "warning"); }, 5000);
  // 15 秒一次的小任务回执心跳。Wasm 进程被宿主强制关闭时没有终态事件，
  // 下次心跳会重建轻会话并把“停止分析”自动切换为“继续分析/重新分析”。
  setInterval(() => {
    if (state.analysisTask?.status !== "running" || isBusy("analysis-status") || !currentProject(state)) return;
    send("analysis-status", { taskId: state.analysisTask.id });
  }, 15000);
  send("ready");
  syncGlobalModel();
} else {
  showBanner("当前为静态页面，未连接 OpenIDEA 宿主。没有加载任何演示项目或模拟结果。", "warning");
}
