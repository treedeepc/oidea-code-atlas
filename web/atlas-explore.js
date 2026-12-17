import { anchorKey } from "./atlas-core.js";
import { roleHint } from "./atlas-tour.js";

const reading = new Set(["calls", "renders", "references", "uses-type", "implements", "extends", "imports", "exports"]);
const testName = /(^|[\\/._-])(tests?|specs?|__tests__)([\\/._-]|$)|Test(s)?\b/;
export function isTest(node) {
  return testName.test(node.source?.path || "") || testName.test(node.name);
}
export function linksFor(graph, nodes, candidates) {
  const incoming = new Map(), outgoing = new Map();
  function add(map, id, edge) {
    if (!map.has(id)) map.set(id, []);
    map.get(id).push(edge);
  }
  for (const edge of graph?.edges || []) {
    if (!reading.has(edge.kind) || !nodes.has(edge.from) || !nodes.has(edge.to) ||
      (!candidates && edge.confidence !== "confirmed")) continue;
    add(incoming, edge.to, edge); add(outgoing, edge.from, edge);
  }
  return { incoming, outgoing, nodes };
}
export function impact(links, root, depth = 4, limit = 300) {
  const rows = [], seen = new Set([root]), queue = [{ id: root, distance: 0, candidate: false }];
  let truncated = false;
  for (const item of queue) {
    for (const edge of links.incoming.get(item.id) || []) {
      if (seen.has(edge.from)) continue;
      if (item.distance >= depth || rows.length >= limit) { truncated = true; continue; }
      seen.add(edge.from);
      const node = links.nodes.get(edge.from);
      const row = { id: edge.from, node, edge, distance: item.distance + 1, test: isTest(node),
        candidate: item.candidate || edge.confidence !== "confirmed" };
      rows.push(row); queue.push(row);
    }
  }
  return { rows, truncated };
}
export function focusSet(links, root, depth, allow) {
  const seen = new Set([root]), queue = [[root, 0]];
  for (const [id, at] of queue) {
    if (at >= depth || seen.size >= 5000) continue;
    for (const map of [links.incoming, links.outgoing]) {
      for (const edge of map.get(id) || []) {
        const next = edge.from === id ? edge.to : edge.from;
        if (seen.has(next) || !allow(links.nodes.get(next))) continue;
        seen.add(next); queue.push([next, at + 1]);
        if (seen.size >= 5000) break;
      }
    }
  }
  return seen;
}
const terms = [
  ["用户", "user account"], ["登录", "login signin authenticate auth"], ["注册", "register signup"],
  ["权限", "permission authorize acl auth"], ["订单", "order purchase"], ["支付", "pay payment checkout"],
  ["上传", "upload import"], ["下载", "download export"], ["文档", "document doc"], ["文件", "file"],
  ["解析", "parse parser analyze"], ["保存", "save persist write insert"], ["数据库", "repository database sql dao"],
  ["启动", "main bootstrap start init"], ["模型", "model llm"], ["架构图", "overview architecture"],
  ["消息", "message event"], ["搜索", "search query"], ["请求", "request handler"], ["删除", "remove delete"],
  ["对话", "chat conversation"], ["缓存", "cache"], ["校验", "verify validate"], ["创建", "create new"]
];
export function exploreQuestion(graph, query) {
  const q = query.trim().toLowerCase().slice(0, 240);
  if (!q) return [];
  const groups = terms.filter(([word]) => q.includes(word)).map(([word, synonyms]) => [word, ...synonyms.split(" ")]);
  for (const token of q.match(/[a-z0-9_.$-]{2,}|[\u4e00-\u9fff]{2,}/g) || [])
    if (!["how","does","the","what","where","when","from","into","this","and"].includes(token)) groups.push([token]);
  const best = [];
  for (const node of graph.nodes) {
    if (node.external) continue;
    const name = (node.name || "").toLowerCase(), path = (node.source?.path || node.pendingSource?.path || "").toLowerCase();
    const doc = (node.documentation || "").slice(0, 500).toLowerCase();
    let score = 0;
    for (const words of groups.slice(0, 12)) {
      const matches = field => words.some(word => field.includes(word));
      score += matches(name) ? 8 : matches(doc) ? 4 : matches(path) ? 2 : 0;
    }
    if (!score) continue;
    score += (node.entryPoint ? 3 : 0) + (node.source ? 1 : 0) - (isTest(node) ? 2 : 0);
    if (best.length === 12 && best.at(-1).score >= score) continue;
    best.push({ node, score });
    best.sort((a,b) => b.score - a.score);
    if (best.length > 12) best.pop();
  }
  return best.map(item => item.node);
}

// 分组随视图往返；每条过滤项小于宿主的 4096 字节限制。
export const groupPrefix = "atlas-groups-v1:";
export function encodeGroups(groups) {
  if (!groups.length) return [];
  const parts = JSON.stringify(groups).match(/.{1,960}/gsu);
  if (parts.length > 40) throw Error("分组数据已达视图上限，请减少成员。");
  return parts.map(part => groupPrefix + part);
}
export const colors = ["#2876d0", "#259365", "#ae65db", "#d47c23", "#dc5361"];
export function decodeGroups(filters) {
  try {
    const raw = filters.filter(s => s.startsWith(groupPrefix)).slice(0,40).map(s => s.slice(groupPrefix.length)).join("");
    if (!raw) return [];
    const groups = JSON.parse(raw), used = new Set();
    const valid = groups.slice(0, 64).filter(g => {
      if (!g || typeof g.name !== "string" || !g.name.trim() || g.name.length > 60 ||
          !colors.includes(g.color) || typeof g.folded !== "boolean" || !Array.isArray(g.ids) ||
          !g.ids.length || !g.ids.every(id => typeof id === "string" && id && !used.has(id))) return false;
      g.ids = [...new Set(g.ids)];
      for (const id of g.ids) used.add(id);
      return true;
    }).map(({ name, ids, color, folded }) => ({ name, ids, color, folded }));
    encodeGroups(valid);
    return valid;
  } catch { return []; }
}
export function foldGroups(visible, groups) {
  const shown = new Set(visible.nodes.map(n => n.id)), aliases = new Map(), badges = new Map();
  for (const group of groups) {
    const members = group.ids.filter(id => shown.has(id));
    if (!members.length) continue;
    if (group.folded) for (const id of members.slice(1)) aliases.set(id, members[0]);
    for (const id of members) badges.set(id, group);
  }
  if (!aliases.size) return { visible, badges };
  const edges = [], pairs = new Map();
  for (const edge of visible.edges) {
    const from = aliases.get(edge.from) || edge.from, to = aliases.get(edge.to) || edge.to;
    if (from === to) continue;
    if (from === edge.from && to === edge.to) { edges.push(edge); continue; }
    const key = JSON.stringify([from,to,edge.kind,edge.confidence]);
    if (!pairs.has(key)) {
      const proxy = { ...edge, from, to, projected: true, sourceEdges: [] };
      pairs.set(key, proxy); edges.push(proxy);
    }
    pairs.get(key).sourceEdges.push(...(edge.sourceEdges?.length ? edge.sourceEdges : [edge]));
  }
  return { visible: { ...visible, nodes: visible.nodes.filter(n => !aliases.has(n.id)), edges }, badges };
}

export const summaryTag = "[Atlas 节点职责 v1]";
export const summaryQuestion = summaryTag + " 按 sources 的原始顺序逐个解释节点。markdown 中每行严格写 @1 空格 职责说明（序号从1开始，每条不超过60字），每条都必须有对应源码，citations 列出使用的全部来源。最后另起一段概括协作关系。";
export function semanticCache(state) {
  const cache = new Map(), requests = new Map(state.workspace.requests.map(r => [r.id,r]));
  for (const record of state.workspace.analyses) {
    const request = requests.get(record.requestId);
    if (record.status !== "saved" || request?.status !== "completed" || request.question !== summaryQuestion ||
      request.projectId !== state.graph?.project.id || request.graphSnapshotId !== state.graph?.snapshotId ||
      record.graphSnapshotId !== request.graphSnapshotId) continue;
    const cited = new Set(record.anchors.map(anchorKey));
    for (const line of record.markdown.split("\n")) {
      const row = line.trim().match(/^@(\d{1,2})\s+(.{1,240})$/);
      const anchor = row && request.anchors[Number(row[1])-1];
      if (anchor && anchor.projectId === request.projectId && cited.has(anchorKey(anchor)))
        cache.set(anchorKey(anchor), row[2]);
    }
  }
  return cache;
}
export function zoomBuckets(nodes, index, zoom) {
  const groups = new Map();
  for (const node of nodes) {
    let current = node;
    for (let step = 0; step < 32; step++) {
      if ((zoom >= .5 && current.kind === "file") || (zoom >= .3 && ["module","directory"].includes(current.kind)) ||
        ["package", "project"].includes(current.kind)) break;
      const parent = index.nodes.get(index.parents.get(current.id));
      if (!parent || parent.kind === "project") break;
      current = parent;
    }
    if (!groups.has(current.id)) groups.set(current.id, { node: current, members: [] });
    groups.get(current.id).members.push(node.id);
  }
  return [...groups.values()].sort((a,b) => b.members.length - a.members.length);
}
export function focusAllowed(node, flags) {
  return (flags.external || !node.external) && (flags.tests || !isTest(node)) &&
    (flags.helpers || roleHint(node)?.[2] !== 0 && !/^(get|set)(_|[A-Z])/.test(node.name));
}

// 可选的声明式阅读顺序；仅允许本次请求中实际引用的源码，模型不能提供 URL 或样式。
export function readingLayout(record, request) {
  const anchors = record.anchors || [];
  const fallback = { style:"cards", anchors:anchors.slice(0,16), markdown:record.markdown };
  if (request?.id !== record.requestId || request.graphSnapshotId !== record.graphSnapshotId ||
      !Array.isArray(request.anchors)) return fallback;
  const line = record.markdown.match(/^@atlas (flow|compare|cards) (\d{1,2}(?:,\d{1,2}){1,15})\s*$/m);
  if (!line) return fallback;
  const order = line[2].split(",").map(id => request.anchors[Number(id)-1]);
  const cited = new Set(anchors.map(anchorKey));
  if (order.some(a=>!a || !cited.has(anchorKey(a))) || new Set(order.map(anchorKey)).size !== order.length) return fallback;
  return { style:line[1], anchors:order, markdown:record.markdown.replace(line[0],"").trim() };
}

export function architectureAdvice(error) {
  if (/401|403|密钥|unauthorized/i.test(error)) return "检查模型端点、密钥及访问权限，保存设置后重试。";
  if (/429|限流/.test(error)) return "服务正在限流，请稍后再试。不会自动重复提交。";
  if (/SSE|流式|stream_required/i.test(error)) return "此端点需要支持 stream=true 和 text/event-stream。可切换到支持流式输出的模型端点。";
  if (/截断|未完整|token|长度|context_limit/i.test(error)) return "检查模型上下文和输出长度限制，或使用支持较长输出的模型。";
  if (/证据|引用|JSON|模块|sourceIds/i.test(error)) return "模型返回的结构或源码编号未通过校验。可重试或更换支持 JSON 输出的模型。";
  if (/快照|STALE/.test(error)) return "源码已更新，待分析完成后按当前快照重新生成。";
  return "请检查模型连接和项目分析范围。可先通过项目导读查看本地结构。";
}

// 模型未生成架构时，按文件聚合已有静态关系。仅在用户打开本地视图时计算。
export function fileDependencies(graph, index) {
  const pairs = new Map();
  for (const edge of graph.edges) {
    if (!reading.has(edge.kind)) continue;
    const from = index.nodes.get(edge.from), to = index.nodes.get(edge.to);
    if (!from?.source?.path || !to?.source?.path || from.external || to.external ||
        from.source.path === to.source.path) continue;
    const key = JSON.stringify([from.source.path,to.source.path,edge.confidence]);
    let pair = pairs.get(key);
    if (!pair) {
      if (pairs.size >= 2000) continue;
      pair = { from, to, candidate:edge.confidence !== "confirmed", count:0, evidence:edge.evidence };
      pairs.set(key,pair);
    }
    pair.count++;
  }
  return [...pairs.values()].sort((a,b) => Number(a.candidate)-Number(b.candidate) || b.count-a.count).slice(0,12);
}
