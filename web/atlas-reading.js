/**
 * 代码阅读向导的纯函数。路线只消费分析图中已记录的 calls / renders 关系：
 * contains 仅用于找到文件/模块里的候选符号，不能作为调用路径的一步。
 * 推荐用于组织源码阅读，不代表真实运行轨迹、分支顺序或完整业务流程。
 */
import { roleHint } from "./atlas-tour.js";

const list = value => Array.isArray(value) ? value : [];
const text = value => typeof value === "string" ? value : "";
const compare = (a, b) => a < b ? -1 : a > b ? 1 : 0;
const limitNumber = (value, fallback, min, max) =>
  Number.isFinite(value) ? Math.min(max, Math.max(min, Math.floor(value))) : fallback;
const callable = node => ["function", "method", "constructor", "macro", "component"].includes(node?.kind);
// JSX / Vue 模板中的组件使用是有向阅读关系，保留 renders 身份，不改写成函数调用。
export const isReadingRelation = edge => ["calls", "renders"].includes(edge?.kind);
export const readingEdgeLabel = edge => edge?.kind === "renders" ? "组件渲染" : "调用";
const nodeLabel = node => text(node?.qualifiedName) || text(node?.name) || text(node?.id);
const packageId = node => text(node?.packageId) || text(node?.source?.package?.id);
const filePath = node => text(node?.source?.path).replaceAll("\\", "/");
const incompleteCoverage = graph => Boolean(graph?.coverage?.truncated ||
  Number.isFinite(graph?.coverage?.filesDiscovered) && Number.isFinite(graph?.coverage?.filesAnalyzed) &&
  graph.coverage.filesAnalyzed < graph.coverage.filesDiscovered);
const nodeOrder = (a, b) => compare(nodeLabel(a), nodeLabel(b)) ||
  compare(filePath(a), filePath(b)) ||
  (a?.source?.range?.start?.line ?? 0) - (b?.source?.range?.start?.line ?? 0) ||
  compare(text(a?.id), text(b?.id));

function callIndex(graph, sortAdjacency = true) {
  const nodes = new Map(list(graph?.nodes).filter(node => node && text(node.id)).map(node => [node.id, node]));
  const forward = new Map(), reverse = new Map(), children = new Map(), edges = new Map();
  const add = (map, key, item) => { if (!map.has(key)) map.set(key, []); map.get(key).push(item); };
  for (const node of nodes.values()) if (nodes.has(node.parentId)) add(children, node.parentId, node.id);
  for (const edge of list(graph?.edges)) {
    if (!edge || !nodes.has(edge.from) || !nodes.has(edge.to)) continue;
    if (edge.kind === "contains") { add(children, edge.from, edge.to); continue; }
    if (!isReadingRelation(edge) || !text(edge.id)) continue;
    edges.set(edge.id, edge);
    add(forward, edge.from, { id: edge.to, edge });
    add(reverse, edge.to, { id: edge.from, edge });
  }
  const order = (a, b) => Number(a.edge.confidence !== "confirmed") - Number(b.edge.confidence !== "confirmed") ||
    nodeOrder(nodes.get(a.id), nodes.get(b.id)) || compare(a.edge.id, b.edge.id);
  if (sortAdjacency) {
    for (const links of forward.values()) links.sort(order);
    for (const links of reverse.values()) links.sort(order);
  }
  const confirmedLinks = map => new Map([...map].map(([id, links]) =>
    [id, links.filter(link => link.edge.confidence === "confirmed")]).filter(([, links]) => links.length));
  const confirmed = { nodes, children,
    edges: new Map([...edges].filter(([, edge]) => edge.confidence === "confirmed")),
    forward: confirmedLinks(forward), reverse: confirmedLinks(reverse) };
  return { sourceGraph: graph, nodes, forward, reverse, children, edges, confirmed };
}

/** 显式索引属于创建时的图；替换或原地修改图后由调用者重建，不做隐式 WeakMap 缓存。 */
export function createReadingIndex(graph) { return callIndex(graph); }

function useIndex(graph, options = {}, sortAdjacency = true) {
  const supplied = options.index;
  const index = supplied?.sourceGraph === graph && supplied.nodes instanceof Map && supplied.confirmed ?
    supplied : callIndex(graph, sortAdjacency);
  return options.candidates === false ? index.confirmed : index;
}

function scopeMembers(index, scopeId) {
  if (!scopeId) return null;
  const scope = index.nodes.get(scopeId);
  if (!scope) return new Set();
  const members = new Set([scopeId]), queue = [scopeId];
  for (let at = 0; at < queue.length; at++) {
    for (const id of index.children.get(queue[at]) || []) if (!members.has(id)) {
      members.add(id); queue.push(id);
    }
  }
  // 文件节点是显示层级，符号也可能直接以 module 为父级；只接受同包同文件的真实成员。
  if (scope.kind === "file" && filePath(scope)) for (const node of index.nodes.values()) {
    if (packageId(scope) === packageId(node) && filePath(node) === filePath(scope)) members.add(node.id);
  }
  return members;
}

function readable(index, node) {
  return callable(node) || index.forward.has(node.id) || index.reverse.has(node.id);
}

function searchNodes(index, query, options) {
  const q = text(query).trim().toLowerCase().replaceAll("\\", "/");
  const words = q.split(/\s+/).filter(Boolean), members = scopeMembers(index, options.scopeId);
  const results = [];
  for (const node of index.nodes.values()) {
    if (!readable(index, node) || options.external === false && node.external || members && !members.has(node.id)) continue;
    const name = text(node.name).toLowerCase(), qualified = nodeLabel(node).toLowerCase();
    const path = filePath(node).toLowerCase(), id = node.id.toLowerCase();
    const haystack = [name, qualified, path, id].join(" ");
    if (!words.every(word => haystack.includes(word))) continue;
    const rank = !q ? (node.entryPoint ? 0 : 1) : id === q || qualified === q ? 0 : name === q ? 1 :
      name.startsWith(q) ? 2 : qualified.startsWith(q) ? 3 : name.includes(q) ? 4 :
        qualified.includes(q) ? 5 : path.includes(q) ? 6 : 7;
    results.push({ node, rank });
  }
  results.sort((a, b) => a.rank - b.rank || Number(Boolean(a.node.external)) - Number(Boolean(b.node.external)) ||
    nodeOrder(a.node, b.node));
  return results.slice(0, limitNumber(options.limit, 12, 0, 100)).map(item => item.node);
}

/** 返回原始节点，保留同名函数的独立 ID；UI 应同时显示完整符号和源码位置。 */
export function searchReadingNodes(graph, query = "", options = {}) {
  return searchNodes(useIndex(graph, options, false), query, options);
}

function walk(index, seedId, direction, options = {}, targetId = null) {
  const links = direction === "upstream" ? index.reverse : index.forward;
  const maxDepth = limitNumber(options.maxDepth, 16, 0, 64);
  const maxVisits = limitNumber(options.maxVisits, 5000, 1, 20000);
  const previous = new Map([[seedId, null]]), depths = new Map([[seedId, 0]]);
  const via = new Map(), queue = [seedId];
  let truncated = false;
  for (let at = 0; at < queue.length; at++) {
    const id = queue[at], depth = depths.get(id);
    if (targetId && id === targetId) break;
    for (const link of links.get(id) || []) {
      if (previous.has(link.id)) continue;
      if (depth >= maxDepth || previous.size >= maxVisits) { truncated = true; continue; }
      previous.set(link.id, id); via.set(link.id, link.edge); depths.set(link.id, depth + 1);
      queue.push(link.id);
    }
  }
  return { previous, depths, via, queue, truncated, direction };
}

function walkedPath(walked, endId) {
  const nodeIds = [], edgeIds = [];
  for (let id = endId; id != null; id = walked.previous.get(id)) {
    nodeIds.push(id);
    if (walked.via.has(id)) edgeIds.push(walked.via.get(id).id);
  }
  nodeIds.reverse(); edgeIds.reverse();
  // 上游搜索倒着走，但交付路线始终按调用方 -> 被调用方阅读。
  if (walked.direction === "upstream") { nodeIds.reverse(); edgeIds.reverse(); }
  return { nodeIds, edgeIds };
}

function routeId(kind, nodeIds) {
  let hash = 2166136261;
  for (const char of JSON.stringify(nodeIds)) hash = Math.imul(hash ^ char.charCodeAt(0), 16777619) >>> 0;
  return "reading-" + kind + "-" + hash.toString(36);
}

function makeRoute(index, graph, kind, path, detail, walked, scopeId, seedId) {
  const edges = path.edgeIds.map(id => index.edges.get(id)).filter(Boolean);
  const candidate = edges.some(edge => edge.confidence !== "confirmed");
  const hasRenders = edges.some(edge => edge.kind === "renders");
  const warnings = [];
  if (candidate) warnings.push(hasRenders ? "包含静态调用或组件渲染候选，目标和条件需要结合源码核对。" :
    "包含静态调用候选，具体分派与分支条件需要结合源码核对。");
  if (hasRenders) warnings.push("组件渲染关系来自 JSX 或模板中的使用，不能据此推断运行时的渲染顺序。");
  if (edges.some(edge => list(edge.conditions).includes("target-scope=external-package")))
    warnings.push("外部关系仅定位到包边界，具体目标符号尚未解析。");
  if (edges.some(edge => list(edge.conditions).length > 0))
    warnings.push("部分调用带有条件或解析限制，请查看关系证据。");
  if (incompleteCoverage(graph)) warnings.push("当前分析图未完整覆盖项目，未显示的路径仍可能存在。");
  if (walked?.truncated) warnings.push("已达到阅读搜索范围，仅展示范围内找到的路线。");
  if (detail.heuristic) warnings.push("路线分类依据符号或文件命名线索，请结合源码确认。");
  const describe = value => hasRenders ? value.replaceAll("函数", "符号").replaceAll("调用", "调用或渲染") : value;
  return { id: routeId(kind, path.nodeIds), kind, title: describe(detail.title), description: describe(detail.description),
    nodeIds: path.nodeIds, edgeIds: path.edgeIds, seedId, scopeId,
    confidence: candidate ? "candidate" : "confirmed", heuristic: Boolean(detail.heuristic),
    warnings, truncated: Boolean(walked?.truncated || incompleteCoverage(graph)) };
}

/** 自定义路线严格按 start -> end 的 calls / renders 方向查找，不混入包含、引用或依赖关系。 */
export function findReadingRoute(graph, startId, endId, options = {}) {
  const index = useIndex(graph, options);
  if (!index.nodes.has(startId) || !index.nodes.has(endId)) return null;
  const walked = walk(index, startId, "downstream", options, endId);
  if (!walked.previous.has(endId)) return null;
  const path = walkedPath(walked, endId);
  return makeRoute(index, graph, "custom", path, {
    title: startId === endId ? "单点阅读" : "自定义阅读路线",
    description: startId === endId ? "从当前符号的源码、签名和注释开始阅读。" :
      "沿已记录的有向调用关系，从起点逐步阅读到终点。"
  }, walked, startId, startId);
}

// 分类只用于推荐，不能据此宣称某个函数实际访问了数据库。
function dataClue(node) {
  const value = [nodeLabel(node), filePath(node), text(node?.source?.package?.name)].join(" ").toLowerCase();
  return /(?:^|[\s/_.:\\-])(?:repository|repositories|database|db|storage|persistence|dao|sql|sqlx|rusqlite|diesel|sea_orm|mongodb)(?:$|[\s/_.:\\-])/.test(value);
}

function recommendationsFrom(index, graph, seedId, scopeId, options) {
  const seed = index.nodes.get(seedId), routes = [];
  const upstream = walk(index, seedId, "upstream", options);
  const downstream = walk(index, seedId, "downstream", options);
  const upstreamIds = upstream.queue.filter(id => id !== seedId);
  const entries = upstreamIds.filter(id => index.nodes.get(id)?.entryPoint);
  const roots = upstreamIds.filter(id => !(index.reverse.get(id) || []).length);
  const upstreamChoices = (entries.length ? entries : roots.length ? roots : upstreamIds.slice(-1)).slice(0, 2);
  for (const id of upstreamChoices) {
    const entry = index.nodes.get(id)?.entryPoint;
    routes.push(makeRoute(index, graph, "upstream", walkedPath(upstream, id), {
      title: entry ? "从入口理解当前函数" : "追溯上游调用",
      description: entry ? "从已标记的入口符号出发，了解调用如何到达当前函数。" :
        "沿已记录的上游调用阅读；图中最上游的符号不一定是程序运行入口。"
    }, upstream, scopeId, seedId));
  }
  const downIds = downstream.queue.filter(id => id !== seedId);
  const localIds = downIds.filter(id => !index.nodes.get(id)?.external);
  const endpoints = localIds.filter(id => !(index.forward.get(id) || []).some(link => !index.nodes.get(link.id)?.external));
  const coreChoices = (endpoints.length ? endpoints : localIds).sort((a, b) =>
    downstream.depths.get(b) - downstream.depths.get(a) || nodeOrder(index.nodes.get(a), index.nodes.get(b))).slice(0, 2);
  for (const id of coreChoices) routes.push(makeRoute(index, graph, "downstream", walkedPath(downstream, id), {
    title: "逐步理解下游调用",
    description: "从当前函数沿一条静态调用链向下阅读，核对职责、参数与错误处理。"
  }, downstream, scopeId, seedId));
  const dataIds = downIds.filter(id => dataClue(index.nodes.get(id)));
  for (const id of dataIds.slice(0, 2)) routes.push(makeRoute(index, graph, "data", walkedPath(downstream, id), {
    title: "数据访问线索",
    description: "调用链到达带有数据存储命名线索的符号；是否真正读写数据，需要查看源码。",
    heuristic: true
  }, downstream, scopeId, seedId));
  // 到第一处已记录的外部边界即止，不将同一外部包内更多符号重复推荐。
  const externalIds = downIds.filter(id => {
    if (!index.nodes.get(id)?.external) return false;
    const path = walkedPath(downstream, id).nodeIds;
    return !path.slice(0, -1).some(value => index.nodes.get(value)?.external);
  });
  for (const id of externalIds.slice(0, 2)) {
    const boundary = index.nodes.get(id)?.kind === "package";
    routes.push(makeRoute(index, graph, "external", walkedPath(downstream, id), {
      title: boundary ? "读到外部包边界" : "了解外部依赖调用",
      description: boundary ? "沿实际记录的调用关系阅读到依赖包，具体函数仍需展开外部源码确认。" :
        "从项目内的调用方出发，阅读已记录的外部依赖符号。"
    }, downstream, scopeId, seedId));
  }
  if (!routes.length && seed?.source) routes.push(makeRoute(index, graph, "downstream", {
    nodeIds: [seedId], edgeIds: []
  }, {
    title: "先读当前符号",
    description: upstream.truncated || downstream.truncated ?
      "已达到当前搜索范围，可先阅读此符号的源码、签名和注释。" :
      "当前图没有可用的调用链，可先阅读此符号的源码、签名和注释。"
  }, { truncated: upstream.truncated || downstream.truncated }, scopeId, seedId));
  return routes;
}

/** 文件/模块只用来选择真实函数或组件种子；路线仅由 calls / renders 边连接。 */
function readingSeeds(index, startId) {
  const start = index.nodes.get(startId);
  if (!start) return [];
  let seeds;
  if (readable(index, start)) seeds = [startId];
  else {
    const members = scopeMembers(index, startId);
    // 种子排序覆盖整个已分析范围，不能先截断搜索结果而漏掉名字靠后的真实入口。
    const candidates = [...index.nodes.values()].filter(node => members.has(node.id) &&
      readable(index, node) && (start.external || !node.external));
    candidates.sort((a, b) => Number(Boolean(b.entryPoint)) - Number(Boolean(a.entryPoint)) ||
      Number(index.forward.has(b.id) || index.reverse.has(b.id)) - Number(index.forward.has(a.id) || index.reverse.has(a.id)) ||
      nodeOrder(a, b));
    seeds = candidates.slice(0, 3).map(node => node.id);
  }
  return seeds;
}

// 优先展示有业务线索的分支，保留每一条实际边，避免拼接并列调用。
export function businessRoutes(graph, startId, options = {}) {
  const index = useIndex(graph, options), choices = [], ranked = [];
  const maxDepth = limitNumber(options.maxDepth, 15, 0, 15);
  for (const seed of readingSeeds(index, startId)) {
    const up = walk(index, seed, "upstream", { ...options, maxDepth });
    const entry = up.queue.find(id => index.nodes.get(id).entryPoint && !index.nodes.get(id).external);
    const prefix = walkedPath(up, entry || seed);
    const down = walk(index, seed, "downstream", { ...options, maxDepth: maxDepth + 1 - prefix.nodeIds.length });
    for (const id of down.queue) {
      const node = index.nodes.get(id), hint = roleHint(node);
      const leaf = !index.forward.has(id);
      if (id === seed && (prefix.nodeIds.length < 2 || down.queue.length > 1)) continue;
      if (!leaf && !node.external && !hint) continue;
      const weight = hint?.[2] === 0 ? 0 : node.external ? 7 : hint?.[2] ?? 2;
      if (!weight) continue;
      const suffix = walkedPath(down, id);
      const nodeIds = [...prefix.nodeIds, ...suffix.nodeIds.slice(1)];
      if (new Set(nodeIds).size !== nodeIds.length || nodeIds.length > 16) continue;
      const edgeIds = [...prefix.edgeIds, ...suffix.edgeIds];
      const candidate = edgeIds.some(key => index.edges.get(key)?.confidence !== "confirmed");
      const score = weight + Number(leaf) + Number(!!entry) - (candidate ? 10 : 0);
      ranked.push({ nodeIds, edgeIds, score, seed, truncated: up.truncated || down.truncated });
    }
  }
  ranked.sort((a, b) => b.score - a.score || a.nodeIds.length - b.nodeIds.length);
  for (const item of ranked) {
    if (choices.some(other => item.edgeIds.every((id, i) => other.edgeIds[i] === id))) continue;
    choices.push(item);
    if (choices.length === 4) break;
  }
  return choices.map(item => {
    const first = index.nodes.get(item.nodeIds[0]), last = index.nodes.get(item.nodeIds.at(-1));
    return makeRoute(index, graph, "business", item, {
      title: first.name + " → " + last.name,
      description: "静态业务分支 · " + item.nodeIds.map(id => index.nodes.get(id).name).join(" → ") +
        "。仅展示源码关系，请核对实际执行条件。", heuristic: true
    }, item, startId, item.seed);
  });
}

export function recommendReadingRoutes(graph, startId, options = {}) {
  const index = useIndex(graph, options), seeds = readingSeeds(index, startId);
  const groups = new Map([["upstream", []], ["downstream", []], ["data", []], ["external", []]]);
  for (const id of seeds) for (const route of recommendationsFrom(index, graph, id, startId, options)) groups.get(route.kind).push(route);
  const routes = [], seen = new Set();
  // 先让各阅读目标都有一个候选，再补充其它路线，避免一个分叉占满推荐卡片。
  for (let round = 0; round < 6; round++) for (const group of groups.values()) {
    const route = group[round];
    if (route && !seen.has(route.id)) { seen.add(route.id); routes.push(route); }
  }
  return routes.slice(0, limitNumber(options.limit, 6, 0, 12));
}

function stepEdge(index, route, from, to, position) {
  if (!from || !to) return null;
  const requested = list(route?.edgeIds)[position];
  const edge = requested ? index.edges.get(requested) : null;
  if (edge?.from === from && edge?.to === to) return edge;
  return (index.forward.get(from) || []).filter(link => link.id === to).sort((a, b) =>
    Number(a.edge.confidence !== "confirmed") - Number(b.edge.confidence !== "confirmed") ||
    compare(a.edge.id, b.edge.id))[0]?.edge || null;
}

/** 步骤讲解素材仅来自真实源码与关系；questions 是阅读提示，不替代 AI 或源码结论。 */
export function describeReadingStep(graph, pathOrRoute, position, options = {}) {
  const route = Array.isArray(pathOrRoute) ? { nodeIds: pathOrRoute } : pathOrRoute;
  const path = list(route?.nodeIds);
  if (!Number.isInteger(position) || position < 0 || position >= path.length) return null;
  const index = useIndex(graph, options, false), node = index.nodes.get(path[position]);
  if (!node) return null;
  const previousNode = index.nodes.get(path[position - 1]) || null;
  const nextNode = index.nodes.get(path[position + 1]) || null;
  const incomingEdge = stepEdge(index, route, previousNode?.id, node.id, position - 1);
  const outgoingEdge = stepEdge(index, route, node.id, nextNode?.id, position);
  const warnings = [];
  if (position > 0 && !incomingEdge || position < path.length - 1 && !outgoingEdge)
    warnings.push("相邻步骤在当前快照中没有可核对的有向调用或渲染关系，请重新选择路线。");
  if ([incomingEdge, outgoingEdge].some(edge => edge && edge.confidence !== "confirmed"))
    warnings.push("相邻源码关系包含静态候选，请核对实际目标与分支条件。");
  if (node.external && node.kind === "package") warnings.push("当前步骤是外部包边界，尚未定位具体源码符号。");
  const questions = [node.kind === "component" ? "这个组件负责什么？props、状态和事件怎样影响显示内容？" :
    "这个符号负责什么？输入、返回值和错误如何处理？"];
  if (previousNode) questions.push(incomingEdge?.kind === "renders" ?
    "上一步在什么条件下使用这个组件，传入哪些 props？" : "上一步在什么条件下调用这里，传入哪些关键数据？");
  if (nextNode) questions.push(outgoingEdge?.kind === "renders" ?
    "当前组件怎样组合下一组件，向下传递哪些 props 或回调？" : "当前步骤怎样把参数或结果传给下一步？");
  if ([incomingEdge, outgoingEdge].some(edge => edge?.kind === "renders"))
    warnings.push("组件渲染关系表示 JSX 或模板中的使用，不是已经发生的运行时渲染。");
  if (node.conditions?.length) questions.push("条件编译或其它限制是否影响这段源码？");
  const line = node.source?.range?.start?.line;
  return { node, index: position, total: path.length, title: nodeLabel(node),
    location: filePath(node) + (Number.isInteger(line) && line >= 0 ? ":" + (line + 1) : ""),
    documentation: text(node.documentation), signature: text(node.signature),
    previousNode, nextNode, incomingEdge, outgoingEdge, questions, warnings };
}
