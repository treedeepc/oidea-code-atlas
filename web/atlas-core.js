/**
 * Atlas 阅读域的纯函数：不访问 DOM、存储、网络或宿主。
 * JSON 字段与 model.rs 一致；未知节点类型仍可显示，避免扩展语法导致空白页。
 */
export const NODE_LABELS = {
  project: "项目", package: "包", target: "目标", module: "模块", file: "文件",
  struct: "结构体", enum: "枚举", trait: "Trait", impl: "实现", function: "函数",
  method: "方法", constant: "常量", type: "类型", macro: "宏", union: "联合"
};
export const EDGE_LABELS = {
  contains: "包含", "declares-dependency": "声明依赖", "resolves-dependency": "解析依赖",
  calls: "调用", references: "引用", implements: "实现", "uses-type": "使用类型"
};
export const AI_LABELS = {
  explain: "源码解读", architecture: "架构梳理", pattern: "模式分析",
  learn: "随读学习", summary: "阅读摘要", flow: "静态流程讲解"
};
export const REQUEST_LABELS = {
  pending: "等待处理", "handed-off": "已预填 · 等待回写", streaming: "正在生成",
  completed: "已回写", cancelled: "已停止接收", failed: "请求失败"
};
export const ACTIVE_REQUESTS = new Set(["pending", "handed-off", "streaming"]);
// 终态请求不接受同一 ID 的旧进度；重试必须由后端创建新的请求 ID。
export function canUpdateRequest(previous, incoming) {
  if (!previous) return true;
  if (previous.status === "cancelled") return incoming.status === "cancelled";
  if (["completed", "failed"].includes(previous.status) && ACTIVE_REQUESTS.has(incoming.status)) return false;
  return true;
}
export const ARRAY_FIELDS = ["notes", "readings", "analyses", "requests"];
export const GRAPH_LIMIT = 220;

export function text(value) { return value == null ? "" : String(value); }
export function array(value) { return Array.isArray(value) ? value : []; }
export function clamp(value, low, high) {
  return Math.min(high, Math.max(low, Number.isFinite(Number(value)) ? Number(value) : low));
}
export function shortHash(value, length = 10) { return text(value).slice(0, length) || "未记录"; }
export function label(kind, labels = NODE_LABELS) { return labels[kind] || text(kind) || "未知"; }
export function lines(value) { return text(value).split(/\r?\n/).map(s => s.trim()).filter(Boolean); }
export function prettyTime(value) {
  const d = new Date(value);
  return Number.isNaN(d.valueOf()) ? text(value) || "时间未记录" :
    d.toLocaleString("zh-CN", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
}
export function currentProject(state) {
  return text(state?.workspace?.config?.projectId || state?.graph?.project?.id);
}
export function snapshot(state) { return text(state?.graph?.snapshotId); }
export const SOURCE_BOUND_REQUESTS = new Set([
  "select-node", "open-source", "semantic", "expand-dependency", "save-note",
  "migrate-note", "save-reading", "save-view", "ai-request"
]);
export function boundPayload(type, state, payload = {}) {
  // 身份由发送瞬间的可信工作区捕获；调用方传入同名字段也不能覆盖它。
  const result = { ...payload };
  const projectId = currentProject(state);
  if (projectId || type !== "ready") result.projectId = projectId;
  else delete result.projectId;
  if (SOURCE_BOUND_REQUESTS.has(type)) result.expectedSnapshotId = snapshot(state);
  return result;
}
export function normalizeWorkspace(workspace) {
  const source = workspace || {};
  const result = { ...source, revision: Number(source.revision) || 0,
    config: { ...source.config, ai: { mode: "host-agent", providerId: "", endpoint: "", model: "",
      secretName: "atlas-model-key", ...source.config?.ai } }, view: { ...source.view } };
  for (const key of ARRAY_FIELDS) result[key] = array(source[key]);
  return result;
}
export function normalizeGraph(graph) {
  if (!graph || !Array.isArray(graph.nodes)) return null;
  const seen = new Set();
  const nodes = graph.nodes.filter(n => n && typeof n.id === "string" && !seen.has(n.id) && seen.add(n.id));
  return { ...graph, nodes, packages: array(graph.packages), edges: array(graph.edges)
    .filter(e => e && seen.has(e.from) && seen.has(e.to)), coverage: graph.coverage || {} };
}
export function indexGraph(graph) {
  const nodes = new Map(array(graph?.nodes).map(n => [n.id, n]));
  const children = new Map();
  const parents = new Map();
  for (const node of nodes.values()) {
    if (node.parentId && nodes.has(node.parentId)) parents.set(node.id, node.parentId);
  }
  for (const edge of array(graph?.edges)) {
    if (edge.kind === "contains" && !parents.has(edge.to) && edge.from !== edge.to) parents.set(edge.to, edge.from);
  }
  for (const [child, parent] of parents) {
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(child);
  }
  return { nodes, children, parents };
}
export function initialExpanded(graph) {
  return array(graph?.nodes).filter(n => !n.external && ["project", "package", "target"].includes(n.kind)).map(n => n.id);
}
export function ancestors(id, index) {
  const result = [];
  const seen = new Set([id]);
  while (index.parents.has(id)) {
    id = index.parents.get(id);
    if (seen.has(id)) break;
    seen.add(id);
    result.push(id);
  }
  return result;
}
export function descendants(id, index) {
  const result = new Set([id]);
  const queue = [id];
  for (let at = 0; at < queue.length; at++) {
    for (const child of index.children.get(queue[at]) || []) {
      if (!result.has(child)) { result.add(child); queue.push(child); }
    }
  }
  return result;
}
export function matchesQuery(node, query) {
  const hay = [node.name, node.qualifiedName, node.kind, node.source?.path,
    node.source?.package?.name, node.source?.package?.version].map(text).join(" ").toLocaleLowerCase();
  return text(query).trim().toLocaleLowerCase().split(/\s+/).filter(Boolean).every(term => hay.includes(term));
}
export function kindMatches(node, kind) {
  if (!kind || kind === "all") return true;
  if (kind === "entry") return Boolean(node.entryPoint);
  if (kind === "function") return ["function", "method"].includes(node.kind);
  if (kind === "type") return ["struct", "enum", "trait", "type", "union", "impl"].includes(node.kind);
  if (kind === "module") return ["module", "file", "target"].includes(node.kind);
  return node.kind === kind;
}
export function relations(graph, id, direction = "both", options = {}) {
  const result = new Set([id]);
  const queue = [id];
  const edges = array(graph?.edges).filter(e => (options.candidates !== false || e.confidence !== "candidate") &&
    (!options.edgeKind || options.edgeKind === "all" || e.kind === options.edgeKind));
  for (let at = 0; at < queue.length; at++) {
    const current = queue[at];
    for (const edge of edges) {
      const next = direction === "upstream" ? (edge.to === current ? edge.from : null) :
        direction === "downstream" ? (edge.from === current ? edge.to : null) :
          (edge.from === current ? edge.to : edge.to === current ? edge.from : null);
      if (next && !result.has(next)) {
        result.add(next);
        if (options.transitive !== false) queue.push(next);
      }
    }
  }
  return result;
}
export function shortestPath(graph, start, end, options = {}) {
  if (!start || !end) return [];
  const index = indexGraph(graph);
  if (!index.nodes.has(start) || !index.nodes.has(end)) return [];
  const adjacency = new Map();
  for (const edge of array(graph?.edges)) {
    if (options.candidates === false && edge.confidence === "candidate") continue;
    if (options.edgeKind && options.edgeKind !== "all" && edge.kind !== options.edgeKind) continue;
    if (!adjacency.has(edge.from)) adjacency.set(edge.from, []);
    adjacency.get(edge.from).push(edge.to);
    if (options.undirected) {
      if (!adjacency.has(edge.to)) adjacency.set(edge.to, []);
      adjacency.get(edge.to).push(edge.from);
    }
  }
  const queue = [start], previous = new Map([[start, null]]);
  for (let at = 0; at < queue.length; at++) {
    const current = queue[at];
    if (current === end) {
      const result = [];
      for (let node = end; node !== null; node = previous.get(node)) result.push(node);
      return result.reverse();
    }
    for (const next of adjacency.get(current) || []) {
      if (!previous.has(next)) { previous.set(next, current); queue.push(next); }
    }
  }
  return [];
}
export function findNode(graph, query) {
  const q = text(query).trim();
  const exact = array(graph?.nodes).filter(n => n.id === q || n.qualifiedName === q || n.name === q);
  return exact.length === 1 ? exact[0] : null;
}
export function visibleGraph(graph, view, options = {}) {
  const index = indexGraph(graph);
  const expanded = new Set(array(view.expanded));
  const hidden = new Set(array(view.hidden));
  const pinned = new Set(array(view.pinned));
  const path = new Set(array(view.path));
  const query = text(view.query).trim();
  const kind = options.kind || "all";
  const focused = view.focusedNode && index.nodes.has(view.focusedNode) ? view.focusedNode : null;
  const scope = focused ? (options.direction ? relations(graph, focused, options.direction, {
    candidates: options.candidates, edgeKind: options.edgeKind
  }) : descendants(focused, index)) : null;
  const matched = new Set();
  const searchContext = new Set();
  for (const node of index.nodes.values()) {
    if (matchesQuery(node, query) && kindMatches(node, kind)) {
      matched.add(node.id);
      if (query || kind !== "all") for (const id of ancestors(node.id, index)) searchContext.add(id);
    }
  }
  const nodes = [];
  for (const node of index.nodes.values()) {
    const lineage = ancestors(node.id, index);
    if (hidden.has(node.id) || lineage.some(id => hidden.has(id))) continue;
    const forced = pinned.has(node.id) || path.has(node.id);
    if (!forced && scope && !scope.has(node.id)) continue;
    if (!forced && (query || kind !== "all") && !matched.has(node.id) && !searchContext.has(node.id)) continue;
    if (!forced && !query && kind === "all") {
      // 按祖先逐层折叠；聚焦节点可独立显示，不受聚焦范围外的折叠状态阻断。
      const localLineage = focused ? lineage.slice(0, lineage.indexOf(focused) + 1) : lineage;
      if (node.id !== focused && localLineage.some(id => !expanded.has(id))) continue;
    }
    nodes.push(node);
  }
  // 达到画布预算时优先保留当前选择、阅读路径和固定节点，避免关键证据突然消失。
  const priority = n => (n.id === view.selectedNode ? 0 : path.has(n.id) ? 1 : pinned.has(n.id) ? 2 : 3);
  const displayed = nodes.slice().sort((a, b) => priority(a) - priority(b)).slice(0, options.limit || GRAPH_LIMIT);
  const ids = new Set(displayed.map(n => n.id));
  const edges = array(graph?.edges).filter(e => ids.has(e.from) && ids.has(e.to) &&
    (options.candidates !== false || e.confidence !== "candidate") &&
    (!options.edgeKind || options.edgeKind === "all" || e.kind === options.edgeKind));
  return { nodes: displayed, allNodes: nodes, edges, total: nodes.length, truncated: displayed.length < nodes.length, matched };
}
export function layoutGraph(nodes, graph) {
  const index = indexGraph(graph), positions = new Map(), groups = [];
  const width = 220, height = 66, stepX = 252, stepY = 102;
  const sorted = list => list.slice().sort((a, b) =>
    text(a.qualifiedName || a.name).localeCompare(text(b.qualifiedName || b.name)) || a.id.localeCompare(b.id));
  const columnsFor = count => Math.min(6, Math.max(1, Math.ceil(Math.sqrt(count))));
  const layersFor = list => {
    const ids = new Set(list.map(node => node.id)), layers = new Map();
    for (const node of list) {
      const depth = Math.min(10, ancestors(node.id, index).filter(id => ids.has(id)).length);
      if (!layers.has(depth)) layers.set(depth, []);
      layers.get(depth).push(node);
    }
    return [...layers.entries()].sort((a, b) => a[0] - b[0]).map(([, layer]) => sorted(layer));
  };
  const workspace = nodes.filter(node => !node.external), external = new Map();
  for (const node of nodes.filter(node => node.external)) {
    const key = node.packageId || node.id;
    if (!external.has(key)) external.set(key, []);
    external.get(key).push(node);
  }
  const packages = [...external.values()].sort((a, b) =>
    text(a.find(n => n.kind === "package")?.name || a[0].packageId).localeCompare(
      text(b.find(n => n.kind === "package")?.name || b[0].packageId)));
  const expanded = packages.filter(list => list.length > 1), collapsed = packages.filter(list => list.length === 1).flat();
  const workspaceLayers = layersFor(workspace), expandedLayers = expanded.map(layersFor);
  const maxLayer = Math.max(1, ...workspaceLayers.map(layer => layer.length),
    ...expandedLayers.flatMap(layers => layers.map(layer => layer.length)));
  const columns = Math.max(2, columnsFor(maxLayer), columnsFor(collapsed.length));
  const canvasWidth = Math.max(620, columns * stepX - (stepX - width) + 96);
  let cursorY = 20;
  const placeLayers = (layers, top) => {
    const maxColumns = columnsFor(Math.max(1, ...layers.map(layer => layer.length)));
    let y = top;
    for (const layer of layers) {
      const count = Math.min(maxColumns, layer.length);
      const startX = (canvasWidth - (count * stepX - (stepX - width))) / 2;
      layer.forEach((node, n) => positions.set(node.id, {
        x: startX + n % count * stepX, y: y + Math.floor(n / count) * stepY, width, height
      }));
      y += Math.ceil(layer.length / count) * stepY + 22;
    }
    return y - 22;
  };
  if (workspace.length) {
    const top = cursorY;
    cursorY = placeLayers(workspaceLayers, top + 54) + 14;
    groups.push({ kind: "workspace", label: "工作区 · " + workspace.length + " 个节点",
      x: 16, y: top, width: canvasWidth - 32, height: cursorY - top });
    cursorY += 28;
  }
  if (packages.length) {
    const top = cursorY;
    cursorY += 54;
    // 外部包单独分区；大量同层依赖排成网格，显式展开的包按局部层级排布。
    // 不创建伪造的图节点，分区标题只是阅读辅助，来源与关系仍使用原始 ID。
    for (const layers of expandedLayers) cursorY = placeLayers(layers, cursorY) + 26;
    if (collapsed.length) {
      const count = columnsFor(collapsed.length);
      const startX = (canvasWidth - (count * stepX - (stepX - width))) / 2;
      collapsed.forEach((node, n) => positions.set(node.id, {
        x: startX + n % count * stepX, y: cursorY + Math.floor(n / count) * stepY, width, height
      }));
      cursorY += Math.ceil(collapsed.length / count) * stepY;
    }
    cursorY += 14;
    groups.push({ kind: "external", label: "外部依赖 · " + packages.length + " 个包 · 按需展开",
      x: 16, y: top, width: canvasWidth - 32, height: cursorY - top });
    cursorY += 20;
  }
  return { positions, groups, width: canvasWidth, height: Math.max(300, cursorY) };
}
// 触控板普通滚动始终平移；只有浏览器 pinch 产生的 ctrlKey 或显式修饰键才缩放。
export function wheelIntent(event, viewport = { width: 800, height: 600 }) {
  const unitX = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? viewport.width : 1;
  const unitY = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? viewport.height : 1;
  const dx = (Number(event.deltaX) || 0) * unitX, dy = (Number(event.deltaY) || 0) * unitY;
  return event.ctrlKey || event.metaKey ? { kind: "zoom", factor: clamp(Math.exp(-dy * .005), .5, 2) } :
    { kind: "pan", dx: -dx, dy: -dy };
}
export function anchorKey(anchor) {
  if (!anchor) return "";
  return JSON.stringify([anchor.projectId, anchor.package?.id, anchor.package?.name, anchor.package?.version,
    anchor.package?.source, anchor.package?.checksum, anchor.path, anchor.symbol, anchor.kind,
    anchor.contentHash, anchor.snapshotId, anchor.unsaved === true, anchor.analysisConfig, anchor.gitCommit,
    anchor.package?.resolved, anchor.package?.workspace, [...new Set(array(anchor.package?.features))].sort()]);
}
export function sameAnchor(a, b) { return Boolean(a && b && anchorKey(a) === anchorKey(b)); }
function normalizedPath(value) {
  const input = text(value).replaceAll("\\", "/");
  const parts = [];
  for (const part of input.split("/")) {
    if (!part || part === ".") continue;
    if (part === ".." && parts.length && parts.at(-1) !== "..") parts.pop();
    else parts.push(part);
  }
  return (input.startsWith("/") ? "/" : "") + parts.join("/");
}
function packageLocalPath(anchor) {
  const path = normalizedPath(anchor.path), manifest = normalizedPath(anchor.package?.manifestPath);
  const slash = manifest.lastIndexOf("/");
  const prefix = slash >= 0 ? manifest.slice(0, slash) + "/" : "";
  return prefix && path.startsWith(prefix) ? path.slice(prefix.length) : path;
}
function portablePackage(pkg) {
  return Boolean(pkg && !pkg.workspace && pkg.resolved && /^(registry|git)\+/.test(pkg.source));
}
function sourceFamily(source) { return text(source).startsWith("git+") ? source.split("#")[0] : text(source); }
export function sameSourceFamily(a, b) {
  if (!a || !b) return false;
  const ap = a.package || {}, bp = b.package || {};
  return ap.name === bp.name && sourceFamily(ap.source) === sourceFamily(bp.source) &&
    ((portablePackage(ap) && portablePackage(bp)) || (a.projectId === b.projectId &&
      (ap.id === bp.id || Boolean(ap.manifestPath && normalizedPath(ap.manifestPath) === normalizedPath(bp.manifestPath))))) &&
    packageLocalPath(a) === packageLocalPath(b) && a.symbol === b.symbol && a.kind === b.kind;
}
// 与 notes.rs 保持同源判定：全图 snapshot/行号变化不使未变源码过期。
// 已解析第三方源码笔记可跨缓存目录；项目用法始终保留项目边界。
export function sameNoteSource(a, b, scope = "library-source") {
  if (!sameSourceFamily(a, b) || scope !== "library-source" && a.projectId !== b.projectId) return false;
  const ap = a.package || {}, bp = b.package || {};
  const features = pkg => JSON.stringify([...new Set(array(pkg.features))].sort());
  return ap.version === bp.version && ap.source === bp.source && (ap.checksum || null) === (bp.checksum || null) &&
    Boolean(ap.resolved) === Boolean(bp.resolved) && features(ap) === features(bp) &&
    Boolean(a.contentHash) && a.contentHash === b.contentHash && text(a.analysisConfig) === text(b.analysisConfig) &&
    ((!ap.workspace && !bp.workspace) || (a.gitCommit || null) === (b.gitCommit || null));
}
// AI 历史范围与 bridge.analysis_family 一致，不使用宽松的同名符号/路径匹配。
// 第三方库笔记可移植规则不适用于 AI 上下文：分析始终归属于原项目及精确包身份。
export function analysisFamily(a, b) {
  if (!a || !b) return false;
  const ap = a.package || {}, bp = b.package || {};
  return a.projectId === b.projectId && ap.id === bp.id && ap.source === bp.source &&
    ap.version === bp.version && (ap.checksum || null) === (bp.checksum || null) &&
    a.path === b.path && a.symbol === b.symbol && a.kind === b.kind;
}
export function recordsForSource(records, source) {
  return source ? array(records).filter(record => array(record.anchors).some(anchor => analysisFamily(source, anchor))) : [];
}
export function analysisIsCurrent(record, source, graphSnapshot, sourceHistorical = false) {
  return Boolean(source && !sourceHistorical && record.status !== "historical" &&
    record.graphSnapshotId === graphSnapshot && array(record.anchors).some(anchor =>
      analysisFamily(source, anchor) && sameNoteSource(source, anchor, "project-usage")));
}
export function relatedNote(note, node) {
  const source = node?.source;
  return Boolean(source && array(note.bindings).some(b => sameSourceFamily(b.anchor, source) &&
    (note.scope === "library-source" || b.anchor.projectId === source.projectId)));
}
export function matchingBinding(note, source) {
  return array(note?.bindings).slice().reverse().find(b => sameNoteSource(b.anchor, source, note.scope)) || null;
}
export function latestRevision(note) { return array(note?.revisions).at(-1) || null; }
export function noteBody(note, binding) {
  return array(note?.revisions).find(r => r.id === binding?.revisionId)?.body ?? latestRevision(note)?.body ?? "";
}
export function anchorSummary(anchor) {
  if (!anchor) return "此节点没有源码锚点";
  const pkg = anchor.package || {};
  return [pkg.name || "未知包", pkg.version || "版本未标注", pkg.source || "来源未标注",
    anchor.path, "L" + (Number(anchor.range?.start?.line || 0) + 1),
    "#" + shortHash(anchor.contentHash), anchor.unsaved ? "未保存快照" : ""].filter(Boolean).join(" · ");
}
export function anchorDetails(anchor) {
  if (!anchor) return "没有源码锚点";
  const pkg = anchor.package || {};
  return [text(pkg.name) + " @ " + text(pkg.version), "来源：" + text(pkg.source),
    "来源解析：" + (pkg.resolved ? "已解析" : "仅声明"),
    "包校验：" + (pkg.checksum || "未记录"),
    "Features：" + (array(pkg.features).join(", ") || "无"),
    "路径：" + text(anchor.path), "符号：" + text(anchor.symbol),
    "源码 SHA-256：" + text(anchor.contentHash), "快照：" + text(anchor.snapshotId),
    "提交：" + (anchor.gitCommit || "未记录"), "分析配置：" + (anchor.analysisConfig || "未记录"),
    "编辑器内容：" + (anchor.unsaved ? "未保存快照" : "已保存来源")].join("\n");
}
export function sourceLines(source, anchor, radius = 80) {
  const raw = text(source?.available ? source.text : source?.text || anchor?.excerpt);
  const all = raw.split("\n");
  const range = source?.range || anchor?.range;
  const start = Number(range?.start?.line || 0);
  const end = Math.max(start, Number(range?.end?.line ?? start));
  const isExcerpt = !source?.available;
  const begin = isExcerpt ? 0 : Math.max(0, start - radius);
  const finish = Math.min(all.length, isExcerpt ? 240 : Math.max(end + radius + 1, begin + 80));
  return { rows: all.slice(begin, Math.min(finish, begin + 600)).map((value, offset) => ({
    text: value, number: isExcerpt ? start + offset + 1 : begin + offset + 1,
    active: isExcerpt || begin + offset >= start && begin + offset <= end
  })), excerpt: isExcerpt, clipped: begin > 0 || finish < all.length || finish > begin + 600, total: all.length };
}
export function viewForSave(view, tab) {
  return {
    selectedNode: view.selectedNode || null, focusedNode: view.focusedNode || null,
    expanded: array(view.expanded), pinned: array(view.pinned), hidden: array(view.hidden),
    path: array(view.path), filters: array(view.filters), query: text(view.query),
    zoom: clamp(view.zoom || 1, 0.02, 3), panX: Number(view.panX) || 0, panY: Number(view.panY) || 0,
    tab: tab || "overview"
  };
}
export function restoreView(saved, graph) {
  const ids = new Set(array(graph?.nodes).map(n => n.id));
  const filter = value => array(value).filter(id => ids.has(id));
  const view = viewForSave(saved || {}, saved?.tab);
  return { ...view, expanded: saved?.expanded?.length ? filter(saved.expanded) : initialExpanded(graph),
    pinned: filter(view.pinned), hidden: filter(view.hidden), path: filter(view.path),
    selectedNode: ids.has(view.selectedNode) ? view.selectedNode : null,
    focusedNode: ids.has(view.focusedNode) ? view.focusedNode : null };
}
export function collectAnchors(graph, ids) {
  const index = indexGraph(graph), seen = new Set(), result = [];
  for (const id of ids) {
    const anchor = index.nodes.get(id)?.source;
    const key = anchorKey(anchor);
    if (anchor && !seen.has(key)) { result.push(anchor); seen.add(key); }
  }
  return result;
}
export function validateBundle(content) {
  if (new TextEncoder().encode(text(content)).byteLength > 8 * 1024 * 1024) throw new Error("导入文件超过 8 MiB，请拆分后再试。");
  let value;
  try { value = JSON.parse(content); } catch { throw new Error("文件不是有效的 JSON；未改变现有记录。"); }
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("导入内容必须是 Atlas 导出对象。");
  return value;
}

/** 请求绑定发送时的项目和源码快照，旧响应不能越过当前阅读上下文。 */
export class RequestGate {
  constructor() { this.pending = new Map(); this.sequence = 0; this.latestSnapshotRequest = null; }
  begin(type, state, payload = {}) {
    const id = "ui-" + Date.now().toString(36) + "-" + (++this.sequence).toString(36);
    if (type === "ready" || type === "refresh") this.latestSnapshotRequest = id;
    this.pending.set(id, { id, type, payload, projectId: currentProject(state),
      root: text(state?.projectRoot), snapshot: snapshot(state), startedAt: Date.now() });
    return id;
  }
  get(id) { return this.pending.get(id); }
  finish(id) { const entry = this.pending.get(id); this.pending.delete(id); return entry; }
  accepts(message, state, selectedNode) {
    if (!message || typeof message !== "object" || typeof message.type !== "string") return false;
    const entry = this.get(message.requestId);
    const projectId = currentProject(state), root = text(state?.projectRoot), currentSnapshot = snapshot(state);
    const data = message.data || {};
    if (entry && ["ready", "refresh"].includes(entry.type) && entry.id !== this.latestSnapshotRequest) return false;
    if (entry?.projectId && projectId && entry.projectId !== projectId) return false;
    if (entry?.root && root && entry.root !== root) return false;
    const messageProject = text(data.projectId || data.request?.projectId);
    const canRebind = message.type === "state" && data.workspace && (!entry || entry.type === "ready");
    if (!canRebind && messageProject && projectId && messageProject !== projectId) return false;
    if (entry && SOURCE_BOUND_REQUESTS.has(entry.type) && message.ok !== false && !message.error &&
      entry.snapshot && currentSnapshot && entry.snapshot !== currentSnapshot) return false;
    if (entry?.type === "select-node" && entry.payload.nodeId !== selectedNode) return false;
    if (message.type === "progress" && data.snapshotId && data.snapshotId !== currentSnapshot) return false;
    if (message.type === "state") {
      const incomingProject = currentProject(data);
      if (data.projectId && incomingProject && data.projectId !== incomingProject) return false;
      if (data.graph?.project?.id && data.workspace?.config?.projectId &&
        data.graph.project.id !== data.workspace.config.projectId) return false;
      if (entry?.type !== "ready" && entry?.projectId && incomingProject && entry.projectId !== incomingProject) return false;
      if (entry?.type !== "ready" && entry?.root && data.projectRoot && entry.root !== data.projectRoot) return false;
      if (projectId && incomingProject === projectId &&
        Number(data.workspace?.revision) < Number(state.workspace?.revision)) return false;
    }
    return true;
  }
}
