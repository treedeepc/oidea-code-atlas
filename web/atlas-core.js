/**
 * Atlas 阅读域的纯函数：不访问 DOM、存储、网络或宿主。
 * JSON 字段与 model.rs 一致；未知节点类型仍可显示，避免扩展语法导致空白页。
 */
import { analysisArchiveBudget } from "./atlas-budgets.js";

export const NODE_LABELS = {
  project: "项目", package: "包", target: "目标", directory: "目录", module: "模块", file: "文件", tag: "标签", configuration: "配置文件",
  struct: "结构体", enum: "枚举", trait: "Trait", impl: "实现", function: "函数",
  method: "方法", constructor: "构造器", field: "字段", property: "属性", object: "单例对象", record: "记录类", annotation: "注解",
  component: "组件", class: "类", interface: "接口", element: "元素", selector: "选择器",
  "style-variable": "样式变量", constant: "常量 / 变量", type: "类型", macro: "宏", union: "联合",
  mixin: "混入", extension: "扩展", "type-alias": "类型别名"
};
export const EDGE_LABELS = {
  contains: "包含", "declares-dependency": "声明依赖", "resolves-dependency": "解析依赖",
  "locks-dependency": "锁文件依赖", calls: "调用", renders: "组件渲染", imports: "导入", exports: "导出",
  references: "引用", implements: "实现", extends: "继承", "uses-type": "使用类型"
};
/** 图例颜色互斥：候选关系优先着色，避免同一条线同时匹配两种图例。 */
export function relationLegendType(edge) {
  if (edge?.confidence === "candidate") return "candidate";
  if (edge?.kind === "contains") return "structure";
  if (["calls", "renders"].includes(edge?.kind)) return "call";
  if (String(edge?.kind || "").endsWith("dependency")) return "dependency";
  return "reference";
}

// 关系方向严格采用 graph.edges[].from → .to。候选关系不等于运行时事实；
// 投影线的端点可能是折叠祖先，必须同时展示原始源码关系。
const EDGE_DIRECTIONS = {
  contains: ["包含方", "被包含方", "包含 → 成员"],
  calls: ["调用方", "被调用方", "调用方 → 被调用方"],
  references: ["引用方", "被引用方", "引用方 → 被引用方"],
  implements: ["实现方", "接口 / Trait", "实现方 → 被实现对象"],
  "uses-type": ["使用方", "被使用类型", "使用方 → 类型"],
  renders: ["渲染方", "被渲染方", "渲染方 → 组件"],
  imports: ["导入方", "被导入模块 / 资源", "导入方 → 模块 / 资源"],
  exports: ["导出方", "被导出符号 / 模块", "导出方 → 符号 / 模块"],
  extends: ["派生类型", "基类型", "派生类型 → 基类型"],
  "declares-dependency": ["声明方", "依赖项", "声明方 → 依赖项"],
  "resolves-dependency": ["解析方", "依赖项", "解析方 → 依赖项"],
  "locks-dependency": ["锁定方", "依赖项", "锁定方 → 依赖项"]
};
export function describeGraphRelation(edge, nodes) {
  if (!edge) return null;
  const lookup = id => nodes instanceof Map ? nodes.get(id) : nodes?.find?.(node => node.id === id);
  const endpoint = id => {
    const node = lookup(id);
    return { id, name: node?.name || id, qualifiedName: node?.qualifiedName || node?.name || id,
      kind: node?.kind || "unknown", path: node?.source?.path || node?.pendingSource?.path || "" };
  };
  const [fromRole, toRole, direction] = EDGE_DIRECTIONS[edge.kind] || ["起点", "终点", "起点 → 终点"];
  const sourceEdges = Array.isArray(edge.sourceEdges) && edge.sourceEdges.length ? edge.sourceEdges : [edge];
  const projected = Boolean(edge.projected || sourceEdges.some(source => source.from !== edge.from || source.to !== edge.to));
  return {
    id: edge.id, kind: edge.kind, kindLabel: label(edge.kind, EDGE_LABELS),
    from: endpoint(edge.from), to: endpoint(edge.to), fromRole, toRole, direction,
    confidence: edge.confidence === "confirmed" ? "confirmed" : "candidate",
    confidenceLabel: edge.confidence === "confirmed" ? "已确认的静态关系" : "候选关系 · 尚需核验",
    projected, sourceCount: sourceEdges.length,
    evidence: edge.evidence || "当前关系未附带文字证据", conditions: array(edge.conditions).map(text),
    source: edge.source || null,
    // 对折叠关系有界展示；原始关系可能很多，不能把全部条目一次灌进 DOM。
    originalRelations: sourceEdges.slice(0, 60).map(source => ({
      id: source.id, from: endpoint(source.from), to: endpoint(source.to),
      kindLabel: label(source.kind, EDGE_LABELS), evidence: source.evidence || "未记录文字证据",
      confidence: source.confidence === "confirmed" ? "已确认" : "候选", source: source.source || null
    }))
  };
}

export const AI_LABELS = {
  explain: "源码解读", architecture: "架构梳理", pattern: "模式分析",
  learn: "随读学习", summary: "阅读摘要", flow: "静态流程讲解"
};
export const REQUEST_LABELS = {
  pending: "等待处理", "handed-off": "已交给 IDE Agent", streaming: "正在生成",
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
export const MIN_GRAPH_ZOOM = 0.000001;
export const NODE_POSITION_LIMIT = 10000000;
export const MAX_NODE_POSITIONS = 20000;
export const PANEL_WIDTH_LIMITS = {
  navigation: { min: 220, max: 440, default: 260 },
  // 存储边界与 Rust 一致，实际拖动上限由工作区剩余宽度决定。
  inspector: { min: 300, max: 16384, default: 380 }
};
export function sanitizePanelWidths(value) {
  return Object.fromEntries(Object.entries(PANEL_WIDTH_LIMITS).map(([name, limit]) => {
    const width = value?.[name];
    return [name, typeof width === "number" && Number.isFinite(width) ? clamp(width, limit.min, limit.max) : limit.default];
  }));
}
/** 窄窗口只收敛本次显示宽度，绝不把响应式结果写回用户保存的偏好。 */
export function fittedPanelWidths(preferred, available, navigationVisible = true) {
  const widths = sanitizePanelWidths(preferred);
  const handles = navigationVisible ? 12 : 6;
  const mapWidth = Math.min(320, Math.max(190, available - (navigationVisible ? 220 : 0) - 300 - handles));
  const budget = Math.max(0, available - handles - mapWidth);
  if (!navigationVisible) return { ...widths, inspector: Math.min(widths.inspector, Math.max(300, budget)) };
  const excess = Math.max(0, widths.navigation + widths.inspector - budget);
  const navFlex = widths.navigation - 220, inspectorFlex = widths.inspector - 300;
  const totalFlex = navFlex + inspectorFlex;
  if (excess && totalFlex) {
    widths.navigation -= Math.min(navFlex, excess * navFlex / totalFlex);
    widths.inspector -= Math.min(inspectorFlex, excess * inspectorFlex / totalFlex);
  }
  return widths;
}
const validPosition = value => value && !Array.isArray(value) &&
  typeof value.x === "number" && typeof value.y === "number" &&
  Number.isFinite(value.x) && Number.isFinite(value.y) &&
  Math.abs(value.x) <= NODE_POSITION_LIMIT && Math.abs(value.y) <= NODE_POSITION_LIMIT;
export function sanitizeNodePositions(value) {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const result = [], encoder = new TextEncoder();
  // 图可能处于 loading、部分分析或外库惰性加载阶段，缺席不代表删除；仅格式化明确清空位置。
  for (const [id, position] of Object.entries(value)) {
    if (!id || encoder.encode(id).byteLength > 256 || !validPosition(position)) continue;
    result.push([id, { x: position.x, y: position.y }]);
    if (result.length >= MAX_NODE_POSITIONS) break;
  }
  return Object.fromEntries(result);
}
export function graphPoint(point, view) {
  const zoom = clamp(view.zoom || 1, MIN_GRAPH_ZOOM, 3);
  return { x: (point.x - (Number(view.panX) || 0)) / zoom, y: (point.y - (Number(view.panY) || 0)) / zoom };
}
export function draggedNodePosition(point, offset, view) {
  const location = graphPoint(point, view);
  return { x: clamp(location.x - offset.x, -NODE_POSITION_LIMIT, NODE_POSITION_LIMIT),
    y: clamp(location.y - offset.y, -NODE_POSITION_LIMIT, NODE_POSITION_LIMIT) };
}
export function translatedNodePositions(positions, delta) {
  const entries = Object.entries(positions || {}).filter(([, position]) => validPosition(position));
  if (!entries.length || !Number.isFinite(delta?.x) || !Number.isFinite(delta?.y)) return {};
  // 在整组选中节点的交集边界内限制同一个位移，触边时也不能压缩节点之间的间距。
  const dx = clamp(delta.x, Math.max(...entries.map(([, p]) => -NODE_POSITION_LIMIT - p.x)),
    Math.min(...entries.map(([, p]) => NODE_POSITION_LIMIT - p.x)));
  const dy = clamp(delta.y, Math.max(...entries.map(([, p]) => -NODE_POSITION_LIMIT - p.y)),
    Math.min(...entries.map(([, p]) => NODE_POSITION_LIMIT - p.y)));
  return Object.fromEntries(entries.map(([id, p]) => [id, { x: p.x + dx, y: p.y + dy }]));
}
export function nodesInSelectionRect(positions, start, end) {
  if (![start?.x, start?.y, end?.x, end?.y].every(Number.isFinite)) return [];
  const left = Math.min(start.x, end.x), right = Math.max(start.x, end.x);
  const top = Math.min(start.y, end.y), bottom = Math.max(start.y, end.y);
  if (left === right || top === bottom) return [];
  return [...positions].filter(([, p]) => p.x < right && p.x + p.width > left &&
    p.y < bottom && p.y + p.height > top).map(([id]) => id);
}
// 最大描边 3.5 × 原有 7 单位箭头 = 24.5；末段保留 32 世界单位，让线从箭尾中心接入。
const EDGE_TIP_GAP = 3, EDGE_END_STRAIGHT = 32, EDGE_START_STRAIGHT = 12, EDGE_CORNER = 28;
function edgeRouteBox(value) {
  if (!value || !["x", "y", "width", "height"].every(key => Number.isFinite(value[key])) ||
      value.width <= 0 || value.height <= 0) return null;
  const box = { x: value.x, y: value.y, width: value.width, height: value.height,
    right: value.x + value.width, bottom: value.y + value.height,
    cx: value.x + value.width / 2, cy: value.y + value.height / 2 };
  return Object.values(box).every(Number.isFinite) ? box : null;
}
function edgeRoutePort(box, side) {
  if (side === "top") return { x: box.cx, y: box.y - EDGE_TIP_GAP, nx: 0, ny: -1 };
  if (side === "bottom") return { x: box.cx, y: box.bottom + EDGE_TIP_GAP, nx: 0, ny: 1 };
  if (side === "left") return { x: box.x - EDGE_TIP_GAP, y: box.cy, nx: -1, ny: 0 };
  return { x: box.right + EDGE_TIP_GAP, y: box.cy, nx: 1, ny: 0 };
}
function directEdgeRoute(start, end) {
  const first = { x: start.x + start.nx * EDGE_START_STRAIGHT, y: start.y + start.ny * EDGE_START_STRAIGHT };
  const last = { x: end.x + end.nx * EDGE_END_STRAIGHT, y: end.y + end.ny * EDGE_END_STRAIGHT };
  const pull = ((last.x - first.x) * start.nx + (last.y - first.y) * start.ny) / 2;
  const points = [start, first,
    { x: first.x + start.nx * pull, y: first.y + start.ny * pull },
    { x: last.x + end.nx * pull, y: last.y + end.ny * pull }, last, end];
  if (!points.every(point => Number.isFinite(point.x) && Number.isFinite(point.y)) || pull <= 0) return "";
  const transverse = Math.abs((last.x - first.x) * start.ny - (last.y - first.y) * start.nx);
  if (transverse > pull * 4) {
    // 很长的横跨不能共用一个纵深很小的贝塞尔：它虽在端点相切，转弯却几乎挤成尖角。
    // 在真实行间空隙内分别转弯，中间保持直线；圆角只占局部空间，不随横跨长度退化。
    return roundedEdgeRoute([start,
      { x: first.x + start.nx * pull, y: first.y + start.ny * pull },
      { x: last.x + end.nx * pull, y: last.y + end.ny * pull }, end]);
  }
  // 贝塞尔末端切线与最后直线同向；箭头区域内没有弯曲，放大描边也不会显得偏心。
  const at = point => point.x + " " + point.y;
  return "M" + at(start) + " L" + at(first) + " C" + points.slice(2, 5).map(at).join(" ") + " L" + at(end);
}
function roundedEdgeRoute(points) {
  const path = points.filter((point, index) => !index || point.x !== points[index - 1].x || point.y !== points[index - 1].y);
  if (path.length < 2 || !path.every(point => Number.isFinite(point.x) && Number.isFinite(point.y))) return "";
  const at = point => point.x + " " + point.y;
  let route = "M" + at(path[0]);
  for (let i = 1; i < path.length - 1; i++) {
    const before = path[i - 1], corner = path[i], after = path[i + 1];
    const dx = corner.x - before.x, dy = corner.y - before.y;
    const ex = after.x - corner.x, ey = after.y - corner.y;
    const incoming = Math.hypot(dx, dy), outgoing = Math.hypot(ex, ey);
    // 首尾直线另留预算，圆角变大也不能侵入箭头占用的 32 单位末段。
    const radius = Math.min(EDGE_CORNER,
      i === 1 ? incoming - EDGE_START_STRAIGHT : incoming / 2,
      i === path.length - 2 ? outgoing - EDGE_END_STRAIGHT : outgoing / 2);
    if (!Number.isFinite(incoming + outgoing) || radius <= 0) return "";
    if (dx * ey === dy * ex) { route += " L" + at(corner); continue; }
    const enter = { x: corner.x - dx / incoming * radius, y: corner.y - dy / incoming * radius };
    const leave = { x: corner.x + ex / outgoing * radius, y: corner.y + ey / outgoing * radius };
    // 四分之一圆的三次近似，让直线以同一切线进入缓弯，避免小二次曲线的紧促拐角。
    const pull = radius * 0.5522847498307936;
    const first = { x: enter.x + dx / incoming * pull, y: enter.y + dy / incoming * pull };
    const last = { x: leave.x - ex / outgoing * pull, y: leave.y - ey / outgoing * pull };
    route += " L" + at(enter) + " C" + [first, last, leave].map(at).join(" ");
  }
  return route + " L" + at(path.at(-1));
}
/**
 * 只计算一条可见关系的局部路线，不改节点或布局。
 * 起止点在真实卡片边界外 3 单位；缺失/非法端点返回空串，由渲染器跳过。
 * 短间距改用外侧通道，不把固定长度的箭尾直线倒折进节点。
 */
export function routeGraphEdge(edge, positions) {
  if (!edge || typeof positions?.get !== "function" || typeof positions?.[Symbol.iterator] !== "function") return "";
  const a = edgeRouteBox(positions.get(edge.from)), b = edgeRouteBox(positions.get(edge.to));
  if (!a || !b) return "";
  const clearance = EDGE_TIP_GAP + EDGE_END_STRAIGHT + EDGE_CORNER;
  const left = Math.min(a.x, b.x) - clearance, right = Math.max(a.right, b.right) + clearance;
  const top = Math.min(a.y, b.y) - clearance, bottom = Math.max(a.bottom, b.bottom) + clearance;
  const selfRoute = () => {
    const start = { ...edgeRoutePort(a, "top"), x: a.x + a.width * 0.75 }, end = edgeRoutePort(b, "right");
    return roundedEdgeRoute([start, { x: start.x, y: top }, { x: right, y: top }, { x: right, y: end.y }, end]);
  };
  if (edge.from === edge.to) return selfRoute();
  const dx = b.cx - a.cx, dy = b.cy - a.cy;
  const gapX = dx >= 0 ? b.x - a.right : a.x - b.right;
  const gapY = dy >= 0 ? b.y - a.bottom : a.y - b.bottom;
  const minimumGap = EDGE_TIP_GAP * 2 + EDGE_START_STRAIGHT + EDGE_END_STRAIGHT + 8;
  const sameRow = Math.max(a.y, b.y) < Math.min(a.bottom, b.bottom);
  const horizontalObstacles = () => [...positions].filter(([id, value]) => {
    if (id === edge.from || id === edge.to) return false;
    const box = edgeRouteBox(value);
    return box && box.x < Math.max(a.cx, b.cx) && box.right > Math.min(a.cx, b.cx) &&
      box.y <= Math.max(a.cy, b.cy) + EDGE_TIP_GAP && box.bottom >= Math.min(a.cy, b.cy) - EDGE_TIP_GAP;
  }).map(([, value]) => edgeRouteBox(value));
  const above = obstacles => {
    // 同排跨节点仍走上方，但通道同时让开较高的中间卡片。
    const lane = obstacles.reduce((y, box) => Math.min(y, box.y - clearance), top);
    const start = edgeRoutePort(a, "top"), end = edgeRoutePort(b, "top");
    return roundedEdgeRoute([start, { x: start.x, y: lane }, { x: end.x, y: lane }, end]);
  };
  if ((sameRow || gapY < minimumGap) && gapX >= minimumGap) {
    const obstacles = horizontalObstacles();
    return obstacles.length ? above(obstacles) : directEdgeRoute(
      edgeRoutePort(a, dx >= 0 ? "right" : "left"), edgeRoutePort(b, dx >= 0 ? "left" : "right"));
  }
  if (gapY >= minimumGap) {
    const start = edgeRoutePort(a, dy >= 0 ? "bottom" : "top"), end = edgeRoutePort(b, dy >= 0 ? "top" : "bottom");
    if (gapX >= minimumGap && Math.abs(dx) > gapY * 2 && !horizontalObstacles().length) {
      // 邻近两行横向相隔很远时，从源节点侧边平顺出线，仍沿目标上下边的法线入箭。
      // 有中间卡片时保留行间走廊，不为圆角大小把连线改成穿过源节点所在行。
      const side = edgeRoutePort(a, dx >= 0 ? "right" : "left");
      return roundedEdgeRoute([side, { x: end.x, y: side.y }, end]);
    }
    return directEdgeRoute(start, end);
  }
  if (gapX >= 0) return above(horizontalObstacles());
  if (gapY >= 0) {
    const start = edgeRoutePort(a, "right"), end = edgeRoutePort(b, "right");
    return roundedEdgeRoute([start, { x: right, y: start.y }, { x: right, y: end.y }, end]);
  }
  // 手工拖到重叠处时，使用两端向外的边绕过整体包围框，避免在重叠区反向折返。
  // 完全包含的卡片不存在同时外露的端口，仍保留真实边界；被遮住的部分由卡片自身覆盖。
  if (!dx && !dy) return selfRoute();
  if (Math.abs(dx) / Math.max(a.width, b.width) >= Math.abs(dy) / Math.max(a.height, b.height)) {
    const start = edgeRoutePort(a, dx >= 0 ? "left" : "right"), end = edgeRoutePort(b, dx >= 0 ? "right" : "left");
    const startLane = dx >= 0 ? left : right, endLane = dx >= 0 ? right : left;
    return roundedEdgeRoute([start, { x: startLane, y: start.y }, { x: startLane, y: top },
      { x: endLane, y: top }, { x: endLane, y: end.y }, end]);
  }
  const start = edgeRoutePort(a, dy >= 0 ? "top" : "bottom"), end = edgeRoutePort(b, dy >= 0 ? "bottom" : "top");
  const startLane = dy >= 0 ? top : bottom, endLane = dy >= 0 ? bottom : top;
  return roundedEdgeRoute([start, { x: start.x, y: startLane }, { x: right, y: startLane },
    { x: right, y: endLane }, { x: end.x, y: endLane }, end]);
}

export function canOpenSource(node) {
  // Cargo workspace 成员与 IDE 项目内源码不是同一概念：仓库可把独立 crate 放在 backend/。
  // 原生打开以分析器的 external 边界判断，后端仍校验当前项目路径、快照和源码指纹。
  return Boolean(node && !node.external && text(node.source?.path).trim());
}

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
// 任务成功完成与项目覆盖率是两种不同语义。全项目已处理全部目标后
// 不应因后端历史 `status=partial` 显示“部分覆盖”；受限证据明确写明原因。
export function fullAnalysisCompletion(state) {
  if (state?.analysisMode !== "full" || state?.analysisTask?.mode !== "full" ||
      state.analysisTask.status !== "completed" || !state?.graph?.coverage) return null;
  const coverage = state.graph.coverage;
  const result = state.analysisTask.result;
  const archive = analysisArchiveBudget(state);
  const summary = Array.isArray(coverage.limitations) &&
    coverage.limitations.some(item => typeof item === "string" && item.startsWith("full-scan-memory-"));
  const discoveryLimited = archive?.discoveryLimited === true || array(coverage.limitations).some(item => typeof item === "string" &&
    (item.startsWith("discovery-page-limit:") || item.startsWith("discovery-branch-limit:")));
  // 增量扫描的覆盖记录始终设置 truncated=true：这只是静态证据边界，
  // 不代表目标文件未处理。filesDiscovered 还包含 Cargo/上下文输入，
  // 不可直接和 Rust 目标完成数比较并宣告“部分覆盖”。
  const incomplete = Number.isInteger(result?.total) && result.total > 0 &&
    Number(result?.completed) !== result.total;
  const retainedTargets = archive ? archive.retainedFiles ?? archive.completed : coverage.filesAnalyzed;
  const missingTargets = Number.isInteger(result?.completed) &&
    Number.isInteger(retainedTargets) && retainedTargets < result.completed;
  const restricted = discoveryLimited || incomplete || missingTargets || archive?.hasErrors === true || archive?.sourceLimited === true ||
    (Array.isArray(coverage.budgetExceeded) && coverage.budgetExceeded.length > 0) ||
    (Array.isArray(coverage.errors) && coverage.errors.length > 0);
  const count = Number.isInteger(result?.completed) && Number.isInteger(result?.total) && result.total >= result.completed ?
    `${result.completed} / ${result.total} 个目标文件` : "已完成当前清单";
  if (restricted) return {status:"limited", label:"分析完成·结果受限",
    footer:`已处理 ${count} · ${discoveryLimited ? "文件发现受限，项目总量未知" : "有未纳入的目标或解析错误"}`,
    tooltip:discoveryLimited ? "扫描任务已经结束，但文件发现触及宿主枚举或分支上限，已处理数量只覆盖已发现清单，项目文件总量仍未知；请检查覆盖详情。" :
      "扫描任务已经结束，但存在明确的目标缺失、解析错误或预算上限，无法将结果标记为完整；请检查预算和错误详情。"};
  if (archive) return {status:"ready", label:"已发现源码分析完成", footer:`已处理 ${count} · 结果已保存，按范围加载`,
    tooltip:"已处理本次发现清单并保存分析结果，当前只载入阅读范围；跨范围关系仍以已经核验的静态证据为准。"};
  if (summary) return {status:"ready", label:"结构分析完成", footer:`已处理 ${count} · 部分符号细节按需解析`,
    tooltip:"已处理全项目目标清单。受 Wasm 内存限制，部分函数或调用细节被简化，右键“解析当前”可查看具体源码。"};
  return {status:"ready", label:"全项目分析完成", footer:`已处理 ${count} · 静态源码关系已生成`,
    tooltip:"本次全项目扫描的目标文件已全部处理；静态代码地图不代表所有动态调用或运行时行为都可识别。"};
}

export function currentProject(state) {
  return text(state?.workspace?.config?.projectId || state?.graph?.project?.id);
}
export function snapshot(state) { return text(state?.graph?.snapshotId); }
export const SOURCE_BOUND_REQUESTS = new Set([
  "select-node", "search-source", "open-source", "semantic", "expand-dependency", "save-note",
  "migrate-note", "save-reading", "save-view", "ai-request", "overview-request", "analyze-scope", "analyze-current", "archive-file-page"
]);
export const GLOBAL_SETTINGS_REQUESTS = new Set(["get-ai-config", "save-ai-config"]);
export function boundPayload(type, state, payload = {}) {
  if (GLOBAL_SETTINGS_REQUESTS.has(type)) {
    const global = { ...payload };
    for (const key of ["projectId", "projectRoot", "expectedRevision", "expectedSnapshotId"]) delete global[key];
    return global;
  }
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
      secretName: "atlas-model-key", ...source.config?.ai } }, view: { ...source.view, nodePositions: sanitizeNodePositions(source.view?.nodePositions) } };
  for (const key of ARRAY_FIELDS) result[key] = array(source[key]);
  return result;
}
export function normalizeGraph(graph) {
  if (!graph || !Array.isArray(graph.nodes)) return null;
  const seen = new Set();
  const nodes = graph.nodes.filter(n => n && typeof n.id === "string" && !seen.has(n.id) && seen.add(n.id));
  const nodeMap = new Map(nodes.map(node => [node.id, node]));
  return { ...graph, nodes, packages: array(graph.packages), edges: array(graph.edges)
    .filter(e => e && seen.has(e.from) && seen.has(e.to) && !legacyDependencyContainment(e, nodeMap)),
    coverage: graph.coverage || {} };
}
/** 仅合并已经通过任务门禁的宿主增量；源码哈希/范围不变，快照统一跟随可信累计图。 */
export function applyGraphDelta(graph, delta, context) {
  const object = value => value && typeof value === "object" && !Array.isArray(value);
  const projectId = text(context?.projectId), root = text(context?.projectRoot);
  if (!graph || !object(delta) || !projectId || !root || graph.project?.id !== projectId ||
      graph.project?.root !== root || delta.project?.id !== projectId || delta.project?.root !== root)
    return { error: "project" };
  if (delta.baseSnapshotId !== graph.snapshotId) return { error: "base-snapshot" };
  if (typeof delta.snapshotId !== "string" || !delta.snapshotId ||
      !["upsertNodes", "upsertEdges", "removeNodeIds", "removeEdgeIds", "packages"].every(key => Array.isArray(delta[key])) ||
      !object(delta.coverage) || !object(delta.config)) return { error: "invalid" };
  const validId = value => typeof value === "string" && value.length > 0;
  const validSource = row => !row.source || row.source.projectId === projectId;
  if (!delta.upsertNodes.every(row => object(row) && validId(row.id) && validSource(row)) ||
      !delta.upsertEdges.every(row => object(row) && validId(row.id) && validId(row.from) && validId(row.to) && validSource(row)) ||
      !delta.removeNodeIds.every(validId) || !delta.removeEdgeIds.every(validId)) return { error: "invalid" };
  const nodes = new Map(array(graph.nodes).map(node => [node.id, node]));
  const edges = new Map(array(graph.edges).map(edge => [edge.id, edge]));
  for (const id of delta.removeNodeIds) nodes.delete(id);
  for (const id of delta.removeEdgeIds) edges.delete(id);
  for (const node of delta.upsertNodes) nodes.set(node.id, node);
  for (const edge of delta.upsertEdges) edges.set(edge.id, edge);
  if ([...edges.values()].some(edge => !nodes.has(edge.from) || !nodes.has(edge.to))) return { error: "invalid" };
  const rebind = row => ({ ...row, ...(row.source ? { source: { ...row.source, snapshotId: delta.snapshotId } } : {}) });
  return { graph: normalizeGraph({ ...graph, schemaVersion: delta.schemaVersion ?? graph.schemaVersion,
    snapshotId: delta.snapshotId, project: delta.project, config: delta.config, packages: delta.packages,
    coverage: delta.coverage, nodes: [...nodes.values()].map(rebind), edges: [...edges.values()].map(rebind) }) };
}

function legacyDependencyContainment(edge, nodes) {
  const from = nodes.get(edge.from), to = nodes.get(edge.to);
  // 旧缓存用根 contains 做外包目录分组；它不是依赖来源，不能作为结构或路径证据。
  return edge.kind === "contains" && from && !from.external && to?.external && to.kind === "package";
}
export function indexGraph(graph, options = {}) {
  const nodes = new Map(array(graph?.nodes).map(n => [n.id, n]));
  const children = new Map();
  const parents = new Map();
  for (const node of nodes.values()) {
    if (node.parentId && nodes.has(node.parentId) &&
      !legacyDependencyContainment({ from: node.parentId, to: node.id, kind: "contains" }, nodes)) parents.set(node.id, node.parentId);
  }
  for (const edge of array(graph?.edges)) {
    if (edge.kind === "contains" && !legacyDependencyContainment(edge, nodes) &&
      !parents.has(edge.to) && edge.from !== edge.to) parents.set(edge.to, edge.from);
  }
  if (!options.semantic) for (const edge of array(graph?.edges)) {
    const parent = nodes.get(edge.from), child = nodes.get(edge.to);
    if (edge.kind !== "contains" || !parent || child?.kind !== "file" || child.external ||
        !["project", "directory"].includes(parent.kind)) continue;
    const directory = parent.kind === "project" ? "" : parent.pendingSource?.path || parent.qualifiedName;
    const path = projectRelativePath(child.source?.path || child.pendingSource?.path, graph);
    // 已解析文件同时有 Rust 模块父边和真实目录清单边；目录视图只沿已验证的物理父目录。
    // 不改原始 parentId，单文件/包/模块阅读仍可恢复语义父链。
    if (path !== null && path.slice(0, Math.max(0, path.lastIndexOf("/"))) === normalizedPath(directory))
      parents.set(child.id, parent.id);
  }
  for (const [child, parent] of parents) {
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(child);
  }
  return { nodes, children, parents };
}
/**
 * 导航使用真实父链整理可见节点，和输入数组/画布坐标顺序无关。
 * 项目源码与外库分区仅用于阅读；不会生成 contains 或依赖关系。
 */
export function navigationSections(graph, visibleNodes, options = {}) {
  const index = indexGraph(graph, options);
  const packages = new Map(array(graph?.packages).map(pkg => [pkg.id, pkg]));
  const category = node => node.external ? "dependencies" : "workspace";
  const rank = { project: 0, package: 1, target: 2, directory: 2, file: 3, module: 4 };
  const compare = (a, b) => (rank[a.kind] ?? 5) - (rank[b.kind] ?? 5) ||
    text(a.name).localeCompare(text(b.name), "zh-CN", { numeric: true }) || text(a.id).localeCompare(text(b.id));
  return [
    { id: "workspace", title: "项目源码", hint: "按包、文件和符号展开", icon: "code" },
    { id: "dependencies", title: "第三方依赖", hint: "按需展开，查看版本与来源", icon: "package" }
  ].map(section => {
    const nodes = array(visibleNodes).filter(node => category(node) === section.id);
    const visible = new Set(nodes.map(node => node.id)), children = new Map(), roots = [];
    for (const node of nodes) {
      // 搜索与聚焦可能略去中间层，缩进只计算仍在列表中的祖先。
      const parent = ancestors(node.id, index).find(id => visible.has(id));
      if (!parent) roots.push(node);
      else { if (!children.has(parent)) children.set(parent, []); children.get(parent).push(node); }
    }
    const rows = [], seen = new Set();
    const append = (node, depth) => {
      if (seen.has(node.id)) return;
      seen.add(node.id);
      const pkg = node.source?.package || packages.get(node.packageId);
      const location = text(node.source?.path || node.pendingSource?.path || (node.kind === "package" ? pkg?.manifestPath : ""));
      const line = node.source?.range?.start?.line;
      const sourceType = text(pkg?.source);
      const origin = sourceType.startsWith("registry") ? "包仓库" : sourceType.startsWith("git") ? "Git 源" :
        sourceType.startsWith("path") ? "本地路径" : pkg?.workspace ? "工作区" : "外部来源";
      const detail = node.external && node.kind === "package" ?
        [text(pkg?.version), origin].filter(Boolean).join(" · ") :
        location ? location + (node.kind !== "file" && Number.isInteger(line) ? ":" + (line + 1) : "") :
          node.kind === "project" ? "工作区根节点" : text(node.qualifiedName);
      rows.push({ node, depth, detail, version: text(pkg?.version), typeLabel:
        node.external && node.kind === "package" ? "外部包" : label(node.kind) });
      for (const child of (children.get(node.id) || []).sort(compare)) append(child, depth + 1);
    };
    for (const node of roots.sort(compare)) append(node, 0);
    // 异常循环/局部图仍可浏览，每个节点只显示一次。
    for (const node of nodes.slice().sort(compare)) append(node, 0);
    return { ...section, rows, total: rows.length };
  });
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
  if (kind === "function") return ["function", "method", "constructor", "component"].includes(node.kind);
  if (kind === "type") return ["struct", "enum", "trait", "type", "union", "impl", "class", "interface", "record", "annotation", "object", "mixin", "extension", "type-alias"].includes(node.kind);
  if (kind === "module") return ["directory", "module", "file", "target", "configuration"].includes(node.kind);
  if (kind === "field") return ["field", "property"].includes(node.kind);
  if (kind === "style") return ["selector", "style-variable"].includes(node.kind);
  return node.kind === kind;
}
export function relations(graph, id, direction = "both", options = {}) {
  const result = new Set([id]);
  const queue = [id], index = indexGraph(graph, options);
  const edges = array(graph?.edges).filter(e => !legacyDependencyContainment(e, index.nodes) &&
    (e.kind !== "contains" || index.parents.get(e.to) === e.from) &&
    (options.candidates !== false || e.confidence !== "candidate") &&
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
    if (legacyDependencyContainment(edge, index.nodes)) continue;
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

function projectRelativePath(value, graph) {
  if (typeof value !== "string") return null;
  const path = normalizedPath(value), root = normalizedPath(graph?.project?.root);
  if (/^(?:\/|[A-Za-z]:\/)/.test(path)) {
    if (path === root) return "";
    return root && path.startsWith(root + "/") ? path.slice(root.length + 1) : null;
  }
  return path.split("/").some(part => part === "..") ? null : path;
}
function validAnalysisScope(scope) {
  return scope && ["directory", "package"].includes(scope.kind) && typeof scope.path === "string" &&
    !/^(?:\/|[A-Za-z]:)/.test(scope.path) && !scope.path.replaceAll("\\", "/").split("/").includes("..");
}
function inPathScope(path, scope, includeRoot = false) {
  if (!validAnalysisScope(scope) || path === null) return false;
  const prefix = normalizedPath(scope.path);
  return includeRoot && path === prefix || (prefix ? path.startsWith(prefix + "/") : path !== "");
}
/** 当前范围使用已经存在的目录/包节点作根；没有目录骨架的旧缓存仍可按文件阅读。 */
export function analysisScopeRoot(graph, scope) {
  if (!validAnalysisScope(scope)) return null;
  const nodes = array(graph?.nodes), path = normalizedPath(scope.path);
  if (scope.kind === "package") {
    const packages = new Map(array(graph?.packages).map(pkg => [pkg.id, pkg]));
    return nodes.find(node => {
      if (node.external || node.kind !== "package") return false;
      const manifest = projectRelativePath(packages.get(node.packageId || node.id)?.manifestPath || node.source?.package?.manifestPath, graph);
      return manifest !== null && manifest.slice(0, Math.max(0, manifest.lastIndexOf("/"))) === path;
    }) || null;
  }
  return nodes.find(node => !node.external && ["project", "directory"].includes(node.kind) &&
    (node.kind === "project" ? "" : projectRelativePath(node.pendingSource?.path || node.qualifiedName, graph)) === path) || null;
}
function hierarchySlice(nodes, index, priority, limit) {
  if (nodes.length <= limit) return nodes.slice().sort((a, b) => priority(a) - priority(b));
  const available = new Map(nodes.map(node => [node.id, node])), chosen = new Map();
  const rank = { project: 0, package: 1, target: 2, directory: 2, module: 3, file: 4 };
  const ordered = nodes.slice().sort((a, b) => priority(a) - priority(b) ||
    ancestors(a.id, index).filter(id => available.has(id)).length - ancestors(b.id, index).filter(id => available.has(id)).length ||
    (rank[a.kind] ?? 5) - (rank[b.kind] ?? 5) ||
    text(a.qualifiedName || a.name).localeCompare(text(b.qualifiedName || b.name)) || text(a.id).localeCompare(text(b.id)));
  for (const node of ordered) {
    const lineage = [...ancestors(node.id, index)].reverse().filter(id => available.has(id));
    for (const id of [...lineage, node.id]) {
      if (chosen.has(id)) continue;
      if (chosen.size === limit) break;
      chosen.set(id, available.get(id));
    }
    if (chosen.size === limit) break;
  }
  return [...chosen.values()];
}


/**
 * 文件阅读只沿当前文件符号的实际关系取一跳邻居。
 * contains 仅恢复显示层级，不参与上下游遍历，避免经包/项目祖先扩散到整棵树。
 */
function visibleFileRelations(graph, view, options, index, centerId) {
  const center = index.nodes.get(centerId), pathScope = options.scopeMode === "path-relations" ? options.analysisScope : null;
  if (!center || !pathScope && (center.kind !== "file" || !center.source?.path)) return null;
  const scopeRoot = pathScope ? analysisScopeRoot(graph, pathScope) : null;
  const physicalPath = value => {
    const path = normalizedPath(value);
    return /^(?:\/|[A-Za-z]:\/)/.test(path) ? path :
      normalizedPath(text(graph?.project?.root) + "/" + path);
  };
  const packageKey = node => {
    const source = node.source || {}, pkg = source.package || {};
    return JSON.stringify([source.projectId, node.packageId || pkg.id, pkg.id,
      pkg.source, pkg.version, pkg.checksum || null, Boolean(node.external)]);
  };
  const ownPackage = packageKey(center), ownPath = physicalPath(center.source?.path);
  // 一个物理文件可被多个 target / module 上下文编译；真实 ID 保留，不能按文件名合并。
  const seeds = new Set([...index.nodes.values()].filter(node =>
    !node.external && !["project", "package", "target"].includes(node.kind) && node.source?.path &&
    (!scopeRoot || pathScope.kind !== "package" ||
      (node.packageId || node.source.package?.id) === (scopeRoot.packageId || scopeRoot.id)) &&
    (pathScope ? nodeInAnalysisScope(node, graph, pathScope) :
      packageKey(node) === ownPackage && physicalPath(node.source.path) === ownPath)).map(node => node.id));
  seeds.add(centerId);
  const structureIds = new Set(seeds);
  if (scopeRoot) {
    structureIds.add(scopeRoot.id);
    for (const node of index.nodes.values()) {
      if (node.external) continue;
      if (pathScope.kind === "directory" && ["directory", "file"].includes(node.kind) &&
          inPathScope(projectRelativePath(node.pendingSource?.path || node.source?.path ||
            (node.kind === "directory" ? node.qualifiedName : undefined), graph), pathScope, true)) structureIds.add(node.id);
    }
    for (const id of [...structureIds]) {
      const chain = ancestors(id, index), stop = chain.indexOf(scopeRoot.id);
      if (stop >= 0) for (const parent of chain.slice(0, stop + 1)) structureIds.add(parent);
    }
  }
  const scopeIds = new Set(structureIds), branches = new Map(), relationEdges = [];
  const boundaryRoots = scopeRoot ? new Set([...structureIds].filter(id => !structureIds.has(index.parents.get(id)))) :
    new Set([...seeds].filter(id => index.nodes.get(id)?.kind === "file"));
  const hidden = new Set(array(view.hidden)), expanded = new Set(array(view.expanded));
  const blocked = id => hidden.has(id) || ancestors(id, index).some(parent => hidden.has(parent));
  const structuralChildren = new Map();
  const childrenForExpansion = id => {
    if (structuralChildren.has(id)) return structuralChildren.get(id);
    const parent = index.nodes.get(id);
    const children = (index.children.get(id) || []).filter(childId => {
      const child = index.nodes.get(childId);
      if (scopeRoot) return structureIds.has(childId) && !blocked(childId);
      if (!parent?.source?.path || !child?.source?.path || child.external || blocked(childId) ||
        ["project", "package", "target"].includes(child.kind) || packageKey(parent) !== packageKey(child)) return false;
      if (pathScope && !nodeInAnalysisScope(child, graph, pathScope)) return false;
      return ["module", "file"].includes(parent.kind) || physicalPath(parent.source.path) === physicalPath(child.source.path);
    });
    structuralChildren.set(id, children);
    return children;
  };
  // 默认仍是原文件/目录的一跳关系；只有用户展开中心结构时才逐层加入真实子节点。
  // 新增结构不成为一跳关系种子，避免展开模块后把其调用邻居再扩散到整个项目。
  const centerScopeIds = new Set(structureIds), structureQueue = [...structureIds];
  for (let at = 0; at < structureQueue.length; at++) {
    const id = structureQueue[at];
    if (!expanded.has(id) || blocked(id)) continue;
    for (const childId of childrenForExpansion(id)) {
      if (centerScopeIds.has(childId)) continue;
      centerScopeIds.add(childId); scopeIds.add(childId); structureQueue.push(childId);
    }
  }
  const externalUsersEnabled = options.showExternalUsers !== false, externalUsers = new Set();
  const usageKinds = new Set(["calls", "renders", "imports", "exports", "extends", "references", "uses-type", "implements"]);
  const direction = options.direction || "both";
  const accepts = edge => !legacyDependencyContainment(edge, index.nodes) &&
    (options.candidates !== false || edge.confidence !== "candidate") &&
    (!options.edgeKind || options.edgeKind === "all" || edge.kind === options.edgeKind);
  const addNeighbor = (id, direction) => {
    const endpoint = index.nodes.get(id);
    if (!endpoint || centerScopeIds.has(id) || endpoint.kind === "project") return;
    const chain = [id, ...ancestors(id, index)];
    // 外库默认以包折叠；工作区只补到最近所属文件，不补项目/target 祖先。
    const boundary = endpoint.external ?
      chain.find(value => index.nodes.get(value)?.kind === "package" && index.nodes.get(value)?.external) ||
        chain.find(value => index.nodes.get(value)?.kind === "file") || id :
      chain.find(value => index.nodes.get(value)?.kind === "file") || id;
    const members = chain.slice(0, chain.indexOf(boundary) + 1);
    let branch = branches.get(boundary);
    if (!branch) { branch = { ids: new Set(), upstream: false, downstream: false }; branches.set(boundary, branch); }
    branch[direction] = true;
    boundaryRoots.add(boundary);
    for (const member of members) { scopeIds.add(member); branch.ids.add(member); }
  };
  for (const edge of array(graph?.edges)) {
    if (edge.kind === "contains" || !accepts(edge) ||
      !index.nodes.has(edge.from) || !index.nodes.has(edge.to)) continue;
    const fromOwn = seeds.has(edge.from), toOwn = seeds.has(edge.to);
    if (!fromOwn && !toOwn) continue;
    const caller = index.nodes.get(edge.from);
    if (caller.kind === "project" || index.nodes.get(edge.to)?.kind === "project") continue;
    // “范围外”相对当前文件/目录/包，不是 external 外库标记；只收已存在的源码使用关系。
    // 关闭时只去掉入边，双向关联的同一节点仍可按其真实出边保留为下游。
    const externalUser = !fromOwn && toOwn && !caller.external && usageKinds.has(edge.kind);
    if (externalUser) {
      if (!blocked(edge.from) && !blocked(edge.to)) {
        const sourceFile = caller.source?.path ? caller :
          ancestors(caller.id, index).map(id => index.nodes.get(id)).find(node => node?.kind === "file" && node.source?.path);
        externalUsers.add(sourceFile ? JSON.stringify([packageKey(sourceFile), physicalPath(sourceFile.source.path)]) : caller.id);
      }
      if (!externalUsersEnabled) continue;
    }
    const internal = fromOwn && toOwn;
    const upstream = toOwn && !fromOwn && direction !== "downstream";
    const downstream = fromOwn && !toOwn && direction !== "upstream";
    if (!internal && !upstream && !downstream) continue;
    relationEdges.push(edge);
    if (upstream) addNeighbor(edge.from, "upstream");
    if (downstream) addNeighbor(edge.to, "downstream");
  }
  const roles = new Map([...centerScopeIds].map(id => [id, "center"])), shared = new Set();
  for (const branch of branches.values()) {
    const role = branch.upstream ? "upstream" : "downstream";
    for (const id of branch.ids) {
      if (centerScopeIds.has(id)) continue;
      roles.set(id, role);
      if (branch.upstream && branch.downstream) shared.add(id);
    }
  }
  // 按钮和数量使用同一可展开集合：中心允许显式结构扩展，邻居仅允许本次实际端点链。
  const expandableChildren = new Map();
  for (const id of scopeIds) {
    if (blocked(id)) continue;
    const candidates = new Set(centerScopeIds.has(id) ? childrenForExpansion(id) : []);
    for (const childId of index.children.get(id) || []) {
      if (scopeIds.has(childId) && index.nodes.has(childId) && !blocked(childId)) candidates.add(childId);
    }
    if (candidates.size) expandableChildren.set(id, [...candidates]);
  }
  const pinned = new Set(array(view.pinned)), path = new Set(array(view.path));
  const query = text(view.query).trim(), kind = options.kind || "all";
  const matched = new Set(), context = new Set();
  const localLineage = id => {
    if (boundaryRoots.has(id)) return [];
    const chain = ancestors(id, index), boundary = chain.findIndex(parent => boundaryRoots.has(parent));
    return (boundary < 0 ? chain : chain.slice(0, boundary + 1)).filter(parent => scopeIds.has(parent));
  };
  for (const id of scopeIds) {
    const node = index.nodes.get(id);
    if (node && (options.search ? options.search.match(node) : matchesQuery(node, query)) && kindMatches(node, kind)) {
      matched.add(id);
      if (query || kind !== "all") for (const parent of localLineage(id)) context.add(parent);
    }
  }
  const keptContext = new Set();
  for (const id of [...pinned, ...path]) if (scopeIds.has(id))
    for (const parent of localLineage(id)) keptContext.add(parent);
  let nodes = [...index.nodes.values()].filter(node => {
    if (!scopeIds.has(node.id) || blocked(node.id)) return false;
    // 旧视图的路径和固定项只能在本次关联范围内生效，不能重新拉入无关文件。
    const forced = node.id === centerId || pinned.has(node.id) || path.has(node.id) || keptContext.has(node.id);
    if (!forced && (query || kind !== "all") && !matched.has(node.id) && !context.has(node.id)) return false;
    if (!options.unfold && !forced && !query && kind === "all" && localLineage(node.id).some(parent => !expanded.has(parent))) return false;
    return true;
  });
  if (options.search) nodes = options.search.refine(nodes, graph, index, options,
    id => scopeIds.has(id) && !blocked(id));
  const endpoints = new Set(relationEdges.flatMap(edge => [edge.from, edge.to]));
  const priority = node => node.id === centerId ? 0 : node.id === view.selectedNode ? 1 :
    path.has(node.id) ? 2 : pinned.has(node.id) ? 3 :
      (boundaryRoots.has(node.id) || centerScopeIds.has(node.id) && node.kind === "file") ? 4 : endpoints.has(node.id) ? 5 : 6;
  const displayed = options.search ? options.search.slice(nodes, view.selectedNode, options.limit || GRAPH_LIMIT) :
    hierarchySlice(nodes, index, priority, options.limit || GRAPH_LIMIT);
  const structure = array(graph?.edges).filter(edge => edge.kind === "contains" &&
    scopeIds.has(edge.from) && scopeIds.has(edge.to) && accepts(edge));
  const edges = visibleEdges(graph, displayed, view, options, index,
    { edges: [...structure, ...relationEdges], projectRelations: true });
  const groupIds = role => displayed.filter(node => roles.get(node.id) === role).map(node => node.id);
  const fileScope = {
    hierarchy: options.hierarchy,
    kind: pathScope?.kind || "file", label: pathScope?.label || pathScope?.path || center.name,
    centerId, centerIds: groupIds("center"), upstreamIds: groupIds("upstream"), downstreamIds: groupIds("downstream"),
    sharedIds: displayed.filter(node => shared.has(node.id)).map(node => node.id),
    scopeIds: [...scopeIds], expandableChildren,
    // 统计已分析到的来源文件，遵守关系/候选/隐藏过滤；开关、方向、折叠和画布预算不改变计数。
    externalUsersEnabled, externalUserCount: externalUsers.size,
    relationCount: relationEdges.filter(edge => !blocked(edge.from) && !blocked(edge.to)).length
  };
  return { nodes: displayed, allNodes: nodes, edges, total: nodes.length, hierarchy: options.hierarchy,
    truncated: displayed.length < nodes.length, matched, fileScope };
}

/** 目录与包范围按路径段匹配；不从 contains 祖先扩散到整个项目，也不混入同名前缀目录。 */
export function nodeInAnalysisScope(node, graph, scope) {
  if (!scope || !["directory", "package"].includes(scope.kind) || typeof scope.path !== "string" ||
    /^(?:\/|[A-Za-z]:)/.test(scope.path) || scope.path.replaceAll("\\", "/").split("/").some(part => part === "..")) return false;
  if (node?.external || !node?.source?.path) return false;
  const root = normalizedPath(graph?.project?.root);
  const scopePath = normalizedPath(scope.path), prefix = root + (scopePath ? "/" + scopePath : "");
  const rawPath = normalizedPath(node.source.path);
  const path = /^(?:\/|[A-Za-z]:\/)/.test(rawPath) ? rawPath : root + "/" + rawPath;
  return path.startsWith(prefix + "/");
}

export function visibleGraph(graph, view, options = {}) {
  const focusKind = array(graph?.nodes).find(node => node.id === view.focusedNode)?.kind;
  const semantic = options.scopeMode === "file-relations" || options.analysisScope?.kind === "package" ||
    ["package", "target", "module"].includes(focusKind);
  const hierarchy = semantic ? "semantic" : "catalog";
  options = { ...options, hierarchy };
  const index = indexGraph(graph, { semantic });
  const expanded = new Set(array(view.expanded));
  const hidden = new Set(array(view.hidden));
  const pinned = new Set(array(view.pinned));
  const path = new Set(array(view.path));
  const query = text(view.query).trim();
  const kind = options.kind || "all";
  const focused = view.focusedNode && index.nodes.has(view.focusedNode) ? view.focusedNode : null;
  if (options.scopeMode === "path-relations") {
    const center = index.nodes.get(focused);
    const root = analysisScopeRoot(graph, options.analysisScope);
    const centerId = root?.id || (center?.kind === "file" && nodeInAnalysisScope(center, graph, options.analysisScope) ? focused :
      [...index.nodes.values()].find(node => node.kind === "file" && nodeInAnalysisScope(node, graph, options.analysisScope))?.id);
    if (centerId) return visibleFileRelations(graph, view, options, index, centerId);
    // 新快照可能尚未覆盖当前目录；空范围不能退回全图而让用户误以为分析成功。
    return { nodes: [], allNodes: [], edges: [], total: 0, truncated: false, matched: new Set(), hierarchy,
      fileScope: { kind: options.analysisScope?.kind || "directory", label: options.analysisScope?.label || options.analysisScope?.path || "当前范围",
        centerId: null, centerIds: [], upstreamIds: [], downstreamIds: [], sharedIds: [], scopeIds: [],
        externalUsersEnabled: options.showExternalUsers !== false, externalUserCount: 0, relationCount: 0 } };
  }
  if (options.scopeMode === "file-relations" && focused) {
    const fileView = visibleFileRelations(graph, view, options, index, focused);
    if (fileView) return fileView;
  }
  const scope = focused ? (options.direction ? relations(graph, focused, options.direction, {
    candidates: options.candidates, edgeKind: options.edgeKind, semantic
  }) : descendants(focused, index)) : null;
  // 方向过滤也保留端点的真实容器。contains 使用所选父树，不从另一套语义父边越过目录折叠。
  if (scope) for (const id of [...scope]) {
    if (id === focused) continue;
    const lineage = ancestors(id, index), boundary = lineage.indexOf(focused);
    const context = boundary >= 0 ? lineage.slice(0, boundary + 1) :
      lineage.filter(parent => index.nodes.get(parent)?.kind !== "project");
    for (const parent of context) scope.add(parent);
  }
  const matched = new Set();
  const searchContext = new Set();
  const keptContext = new Set();
  for (const id of [...pinned, ...path]) {
    const lineage = ancestors(id, index), boundary = lineage.indexOf(focused);
    for (const parent of focused && boundary >= 0 ? lineage.slice(0, boundary + 1) : lineage) keptContext.add(parent);
  }
  for (const node of index.nodes.values()) {
    if ((options.search ? options.search.match(node) : matchesQuery(node, query)) && kindMatches(node, kind)) {
      matched.add(node.id);
      if (query || kind !== "all") for (const id of ancestors(node.id, index)) searchContext.add(id);
    }
  }
  let nodes = [];
  for (const node of index.nodes.values()) {
    const lineage = ancestors(node.id, index);
    if (hidden.has(node.id) || lineage.some(id => hidden.has(id))) continue;
    const forced = pinned.has(node.id) || path.has(node.id) || keptContext.has(node.id);
    if (!forced && scope && !scope.has(node.id)) continue;
    if (!forced && (query || kind !== "all") && !matched.has(node.id) && !searchContext.has(node.id)) continue;
    if (!options.unfold && !forced && !query && kind === "all") {
      // 按祖先逐层折叠；聚焦节点可独立显示，不受聚焦范围外的折叠状态阻断。
      const boundary = lineage.indexOf(focused);
      const localLineage = focused ? (boundary >= 0 ? lineage.slice(0, boundary + 1) :
        lineage.filter(id => scope.has(id))) : lineage;
      if (node.id !== focused && localLineage.some(id => !expanded.has(id))) continue;
    }
    nodes.push(node);
  }
  if (options.search) nodes = options.search.refine(nodes, graph, index, options,
    id => (!scope || scope.has(id)) && !hidden.has(id) && !ancestors(id,index).some(parent=>hidden.has(parent)));
  // 达到画布预算时优先保留当前选择、阅读路径和固定节点，避免关键证据突然消失。
  const priority = n => (n.id === focused ? 0 : n.id === view.selectedNode ? 1 : path.has(n.id) ? 2 : pinned.has(n.id) ? 3 : 4);
  const displayed = options.search ? options.search.slice(nodes, view.selectedNode, options.limit || GRAPH_LIMIT) :
    hierarchySlice(nodes, index, priority, options.limit || GRAPH_LIMIT);
  const edges = visibleEdges(graph, displayed, view, options, index, { projectRelations: true });
  const expandableChildren = new Map([...index.children].map(([id, children]) => [id, children.filter(child =>
    (!scope || scope.has(child)) && !hidden.has(child) && !ancestors(child, index).some(parent => hidden.has(parent)))]));
  if (!semantic) {
    const semanticIndex = indexGraph(graph, { semantic: true });
    for (const node of nodes) if (["package", "target", "module"].includes(node.kind)) {
      // 分组在目录视图仍保留入口；显式展开该组时由交互层切入其语义层级。
      const children = (semanticIndex.children.get(node.id) || []).filter(child =>
        !hidden.has(child) && !ancestors(child, semanticIndex).some(parent => hidden.has(parent)));
      if (children.length) expandableChildren.set(node.id, children);
    }
  }
  return { nodes: displayed, allNodes: nodes, edges, total: nodes.length, truncated: displayed.length < nodes.length,
    matched, hierarchy, expandableChildren };
}
function visibleEdges(graph, displayed, view, options, index, scope = null) {
  const ids = new Set(displayed.map(node => node.id)), hidden = new Set(array(view.hidden));
  const blocked = id => hidden.has(id) || ancestors(id, index).some(parent => hidden.has(parent));
  const nearest = id => {
    if (blocked(id)) return null;
    if (ids.has(id)) return id;
    // 只沿真实父链投影，绝不兜底到项目根；原始端点与证据一并保留，投影不是新发现的关系。
    return ancestors(id, index).find(parent => ids.has(parent) && index.nodes.get(parent)?.kind !== "project") || null;
  };
  const edges = [], grouped = new Map();
  for (const edge of scope?.edges || array(graph?.edges)) {
    if (legacyDependencyContainment(edge, index.nodes) ||
      edge.kind === "contains" && index.parents.get(edge.to) !== edge.from ||
      options.candidates === false && edge.confidence === "candidate" ||
      options.edgeKind && options.edgeKind !== "all" && edge.kind !== options.edgeKind) continue;
    const fromNode = index.nodes.get(edge.from), toNode = index.nodes.get(edge.to);
    if (!fromNode || !toNode) continue;
    if (options.hideExternalEdges && Boolean(fromNode.external) !== Boolean(toNode.external)) continue;
    const projectEndpoints = edge.kind !== "contains" &&
      (scope?.projectRelations || fromNode.external || toNode.external);
    const from = projectEndpoints ? nearest(edge.from) : ids.has(edge.from) ? edge.from : null;
    const to = projectEndpoints ? nearest(edge.to) : ids.has(edge.to) ? edge.to : null;
    if (!from || !to || from === to && edge.from !== edge.to) continue;
    if (!projectEndpoints) { edges.push(edge); continue; }
    const key = JSON.stringify([from, to, edge.kind, edge.confidence]);
    const existing = grouped.get(key), projected = from !== edge.from || to !== edge.to;
    if (existing) {
      existing.sourceEdges.push(edge);
      existing.projected ||= projected;
    } else {
      const item = { ...edge, from, to, projected, originalFrom: edge.from, originalTo: edge.to, sourceEdges: [edge] };
      grouped.set(key, item); edges.push(item);
    }
  }
  return edges;
}
function sameLocalScope(from, to, index) {
  if (!from || !to || from.external !== to.external) return false;
  const a = from.source, b = to.source;
  if (a?.path && b?.path) return a.path === b.path && a.package?.id === b.package?.id;
  const container = node => [node.id, ...ancestors(node.id, index)].find(id =>
    ["file", "module"].includes(index.nodes.get(id)?.kind));
  const local = container(from);
  return Boolean(local && local === container(to));
}
export function edgeVisibleByDefault(edge, index, options = {}) {
  if (options.allEdges || options.nodeCount <= 18) return true;
  const inPath = array(options.path).some((id, n) => id === edge.from && options.path[n + 1] === edge.to);
  if (inPath || edge.from === options.selectedNode || edge.to === options.selectedNode) return true;
  const from = index.nodes.get(edge.from), to = index.nodes.get(edge.to);
  if (["calls", "renders"].includes(edge.kind) && (["function", "method", "constructor", "component", "class", "record"].includes(from?.kind) &&
    ["function", "method", "constructor", "component", "class", "record"].includes(to?.kind) || sameLocalScope(from, to, index))) return true;
  return Boolean(edge.kind === "contains" && from && to && from.external === to.external &&
    (!from.external || from.packageId === to.packageId) && (index.children.get(edge.from)?.length || 0) <= 6);
}
/** 卡片来源只取已记录的包身份与路径；同名文件不能靠 qualifiedName 推测所属包。 */
export function graphNodeContext(node, graph) {
  const source = node?.source, identity = source?.package;
  const packageId = identity?.id || node?.packageId;
  const recorded = array(graph?.packages).find(pkg => packageId && pkg.id === packageId);
  const packageName = text(identity?.name || recorded?.name);
  const packageVersion = text(identity?.version || recorded?.version);
  const packageLabel = packageName + (packageName && packageVersion ? "@" + packageVersion : "");
  const normalize = value => text(value).replace(/\\/g, "/").replace(/\/+$/, "");
  const isAbsolute = value => value.startsWith("/") || /^[A-Za-z]:\//.test(value);
  const relativeTo = (path, root) => root ? path.startsWith(root + "/") ? path.slice(root.length + 1) : null :
    isAbsolute(path) ? null : path;
  const parent = path => path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
  const path = normalize(source?.path || node?.pendingSource?.path), projectRoot = normalize(graph?.project?.root);
  const manifest = normalize(identity?.manifestPath || recorded?.manifestPath);
  let directory = "", directoryScope = "";
  if (path) {
    const fullPath = !isAbsolute(path) && projectRoot ? projectRoot + "/" + path : path;
    const fullManifest = manifest && !isAbsolute(manifest) && projectRoot ? projectRoot + "/" + manifest : manifest;
    const packagePath = manifest ? relativeTo(fullPath, parent(fullManifest)) : null;
    const projectPath = isAbsolute(path) ? projectRoot ? relativeTo(path, projectRoot) : null : path;
    const displayPath = packagePath ?? projectPath ?? path;
    directory = parent(displayPath) || ".";
    directoryScope = packagePath !== null ? "package" : projectPath !== null ? "project" : "source";
  }
  return { packageName, packageVersion, packageLabel, directory, directoryScope };
}
/** 源码注释是只读来源信息；不使用摘要、AI 解读或阅读笔记补全。 */
export function sourceCommentPreview(node) {
  const content = typeof node?.documentation === "string" ? node.documentation.replace(/\r\n?/g, "\n").trim() : "";
  let summary = "";
  for (const raw of content.split("\n")) {
    let line = raw.trim();
    if (!line || /^(?:\x60{3,}|~{3,})/.test(line) || /^[\s#>*_=\-|\/]+$/.test(line) ||
      /^\[[^\]]+\]:\s/.test(line)) continue;
    line = line.replace(/^#{1,6}\s+/, "").replace(/^(?:>\s*)+/, "")
      .replace(/^(?:[-*+]|\d+[.)])\s+/, "")
      .replace(/!?\[([^\]]+)\]\([^)]*\)/g, "$1")
      .replace(/(\x60+)(.*?)\1/g, "$2").replace(/(\*\*|__)(.*?)\1/g, "$2")
      .replace(/\s+/g, " ").trim();
    if (line) { summary = line; break; }
  }
  return { text: content, summary };
}
function nodeCardHeight(node) { return (node.kind === "file" ? 84 : 66) + (sourceCommentPreview(node).summary ? 18 : 0); }
function placeNodeRows(list, columns, startX, top, positions, width, stepX, heightFor = nodeCardHeight) {
  let y = top;
  for (let offset = 0; offset < list.length; offset += columns) {
    const row = list.slice(offset, offset + columns);
    row.forEach((node, column) => positions.set(node.id, {
      x: startX + column * stepX, y, width, height: heightFor(node)
    }));
    // 文件目录和源码注释按需增加行；同行取最高卡片，后续节点与连线使用真实高度。
    y += Math.max(...row.map(heightFor)) + 36;
  }
  return y;
}
export function layoutGraph(nodes, graph, nodePositions = {}, options = {}) {
  if (options.fileScope) return layoutFileRelations(nodes, graph, nodePositions, options.fileScope, options.heightFor);
  const index = indexGraph(graph, { semantic: options.hierarchy === "semantic" }), positions = new Map(), groups = [];
  const width = 220, stepX = 252;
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
      y = placeNodeRows(layer, count, startX, y, positions, width, stepX, options.heightFor) + 22;
    }
    return y - 22;
  };
  if (workspace.length) {
    const top = cursorY;
    cursorY = placeLayers(workspaceLayers, top + 54) + 14;
    groups.push({ kind: "workspace", label: "工作区 · " + workspace.length + " 个节点",
      x: 16, y: top, width: canvasWidth - 32, height: cursorY - top, nodeIds: workspace.map(node => node.id) });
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
      cursorY = placeNodeRows(collapsed, count, startX, cursorY, positions, width, stepX, options.heightFor);
    }
    cursorY += 14;
    groups.push({ kind: "external", label: "外部依赖 · " + packages.length + " 个包 · 按需展开",
      x: 16, y: top, width: canvasWidth - 32, height: cursorY - top, nodeIds: packages.flat().map(node => node.id) });
    cursorY += 20;
  }
  return positionLayout({ positions, groups, width: canvasWidth, height: Math.max(300, cursorY) }, nodePositions);
}

/** 文件阅读按关系方向排布；分区只是阅读辅助，图中仍使用原始节点和边。 */
function layoutFileRelations(nodes, graph, nodePositions, scope, heightFor) {
  const index = indexGraph(graph, { semantic: scope.hierarchy === "semantic" }), positions = new Map(), groups = [];
  const width = 220, stepX = 252;
  const visible = new Map(nodes.map(node => [node.id, node]));
  const sorted = values => values.slice().sort((a, b) =>
    text(a.qualifiedName || a.name).localeCompare(text(b.qualifiedName || b.name)) || a.id.localeCompare(b.id));
  const take = ids => array(ids).map(id => visible.get(id)).filter(Boolean);
  const partitions = [
    { kind: "file-upstream", label: "上游 · 调用与引用方" + (array(scope.sharedIds).length ? " · 含双向关联" : ""),
      nodes: take(scope.upstreamIds) },
    { kind: "file-center", label: (scope.kind === "package" ? "当前包" : scope.kind === "directory" ? "当前目录" : "当前文件") +
      " · " + (scope.label || index.nodes.get(scope.centerId)?.name || "源码"),
      nodes: take(scope.centerIds) },
    { kind: "file-downstream", label: "下游 · 调用与依赖", nodes: take(scope.downstreamIds) }
  ];
  const columnsFor = count => Math.min(6, Math.max(1, Math.ceil(Math.sqrt(count))));
  const columns = Math.max(2, ...partitions.map(part => columnsFor(part.nodes.length)));
  const canvasWidth = Math.max(620, columns * stepX - (stepX - width) + 96);
  let cursorY = 20;
  const place = (list, top) => {
    const count = Math.min(columns, columnsFor(list.length));
    const startX = (canvasWidth - (Math.min(count, list.length) * stepX - (stepX - width))) / 2;
    return placeNodeRows(list, count, startX, top, positions, width, stepX, heightFor);
  };
  for (const part of partitions) {
    if (!part.nodes.length) continue;
    const top = cursorY, ids = new Set(part.nodes.map(node => node.id));
    cursorY += 54;
    // 目录/包沿真实容器逐层排布；历史代表文件只负责阅读选择，不充当其它文件的父节点。
    const singleFileCenter = part.kind === "file-center" && !["directory", "package"].includes(scope.kind);
    if (singleFileCenter) {
      const center = visible.get(scope.centerId);
      if (center) cursorY = place([center], cursorY);
    }
    const layers = new Map();
    for (const node of part.nodes) {
      if (singleFileCenter && node.id === scope.centerId) continue;
      const depth = Math.min(10, ancestors(node.id, index).filter(id => ids.has(id)).length);
      if (!layers.has(depth)) layers.set(depth, []);
      layers.get(depth).push(node);
    }
    for (const [, layer] of [...layers.entries()].sort((a, b) => a[0] - b[0])) cursorY = place(sorted(layer), cursorY);
    cursorY += 4;
    groups.push({ kind: part.kind, label: part.label + " · " + part.nodes.length + " 个节点",
      x: 16, y: top, width: canvasWidth - 32, height: cursorY - top, nodeIds: [...ids] });
    cursorY += 28;
  }
  return positionLayout({ positions, groups, width: canvasWidth, height: Math.max(300, cursorY) }, nodePositions);
}

export function positionLayout(layout, nodePositions) {
  const positions = new Map([...layout.positions].map(([id, position]) => {
    const custom = Object.hasOwn(nodePositions, id) ? nodePositions[id] : null;
    return [id, validPosition(custom) ? { ...position, x: custom.x, y: custom.y } : position];
  }));
  const baseGroups = layout.baseGroups || layout.groups;
  const baseBounds = layout.baseBounds || { x: 0, y: 0, width: layout.width, height: layout.height };
  const groups = baseGroups.map(zone => {
    const members = array(zone.nodeIds).map(id => positions.get(id)).filter(Boolean);
    if (!members.length) return { ...zone };
    const left = Math.min(zone.x, ...members.map(p => p.x - 24));
    const top = Math.min(zone.y, ...members.map(p => p.y - 54));
    const right = Math.max(zone.x + zone.width, ...members.map(p => p.x + p.width + 24));
    const bottom = Math.max(zone.y + zone.height, ...members.map(p => p.y + p.height + 24));
    return { ...zone, x: left, y: top, width: right - left, height: bottom - top };
  });
  // 手工拖动允许负坐标；适应视图必须按完整边界计算，不能假定图从 (0, 0) 开始。
  const boxes = [baseBounds, ...groups, ...positions.values()];
  const left = Math.min(...boxes.map(p => p.x)), top = Math.min(...boxes.map(p => p.y));
  const right = Math.max(...boxes.map(p => p.x + p.width)), bottom = Math.max(...boxes.map(p => p.y + p.height));
  const bounds = { x: left, y: top, width: right - left, height: bottom - top };
  return { ...layout, positions, groups, baseGroups, baseBounds, bounds, width: bounds.width, height: bounds.height };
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
    nodePositions: sanitizeNodePositions(view.nodePositions), panelWidths: sanitizePanelWidths(view.panelWidths),
    zoom: clamp(view.zoom || 1, MIN_GRAPH_ZOOM, 3), panX: Number(view.panX) || 0, panY: Number(view.panY) || 0,
    tab: tab || "overview"
  };
}
export function restoreView(saved, graph) {
  const encoder = new TextEncoder();
  const validId = id => typeof id === "string" && id.length > 0 && encoder.encode(id).byteLength <= 256;
  const keep = value => array(value).filter(validId).slice(0, MAX_NODE_POSITIONS);
  const view = viewForSave(saved || {}, saved?.tab);
  // loading/partial 和外库按需读取都可能暂缺节点；保留合法阅读状态，渲染与操作只消费当前索引。
  // 用户主动保存过的空展开集合代表“全部折叠”，不能在恢复时擅自重新展开。
  const explicitExpansion = saved?.expanded?.length || array(saved?.filters).includes("layout:compact-v2");
  return { ...view, expanded: explicitExpansion ? keep(view.expanded) : initialExpanded(graph),
    pinned: keep(view.pinned), hidden: keep(view.hidden), path: keep(view.path),
    nodePositions: sanitizeNodePositions(view.nodePositions),
    selectedNode: validId(view.selectedNode) ? view.selectedNode : null,
    focusedNode: validId(view.focusedNode) ? view.focusedNode : null };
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
/** 手动接收只做文本预算检查，任务、JSON 和源码归属仍由后端统一验证。 */
export function validateAiResultText(content) {
  if (typeof content !== "string" || !content.trim()) throw new Error("请粘贴 Agent 输出的 JSON 结果。");
  if (new TextEncoder().encode(content).byteLength > 1024 * 1024) throw new Error("结果超过 1 MiB，请仅粘贴本次任务的最终 JSON。");
  return content;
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
  constructor() { this.pending = new Map(); this.sequence = 0; this.latestSnapshotRequest = null; this.latestSelectionRequest = null; this.latestOverviewRequest = null; this.latestSettingsRequest = null; this.globalSettingsGeneration = 0; this.latestGlobalSave = null; this.latestGlobalRead = null; }
  begin(type, state, payload = {}) {
    const id = "ui-" + Date.now().toString(36) + "-" + (++this.sequence).toString(36);
    if (["ready", "refresh", "analyze-project", "analysis-resume", "analyze-scope", "analyze-current", "archive-file-page"].includes(type)) this.latestSnapshotRequest = id;
    if (type === "select-node") this.latestSelectionRequest = id;
    if (type === "overview-request") this.latestOverviewRequest = id;
    if (type === "save-config") this.latestSettingsRequest = id;
    if (type === "save-ai-config" || type === "save-config" && payload.analysisOnly !== true) {
      this.latestGlobalSave = id; this.globalSettingsGeneration++;
    }
    if (type === "get-ai-config") this.latestGlobalRead = id;
    // 传输使用调用方原值；关联队列不留存密钥，后续回执只需要公开设置与提交版本。
    const retainedPayload = { ...payload };
    if (type === "save-config" || type === "save-ai-config") delete retainedPayload.secretValue;
    if (type === "set-secret") delete retainedPayload.value;
    const global = GLOBAL_SETTINGS_REQUESTS.has(type);
    this.pending.set(id, { id, type, payload: retainedPayload, projectId: global ? "" : currentProject(state),
      root: global ? "" : text(state?.projectRoot), snapshot: global ? "" : snapshot(state),
      globalSettingsGeneration: this.globalSettingsGeneration, startedAt: Date.now() });
    if (type === "archive-file-page") this.pending.get(id).pageSelectionRequest = this.latestSelectionRequest;
    return id;
  }
  get(id) { return this.pending.get(id); }
  finish(id) { const entry = this.pending.get(id); this.pending.delete(id); return entry; }
  accepts(message, state, selectedNode) {
    if (!message || typeof message !== "object" || typeof message.type !== "string") return false;
    const entry = this.get(message.requestId);
    const projectId = currentProject(state), root = text(state?.projectRoot), currentSnapshot = snapshot(state);
    const data = message.data || {};
    if (message.type === "global-ai-config" && !message.requestId) {
      return data.globalAiUpdate?.scope === "global" &&
        ![...this.pending.values()].some(entry => entry.type === "save-ai-config" ||
          entry.type === "save-config" && entry.payload.analysisOnly !== true);
    }
    if (GLOBAL_SETTINGS_REQUESTS.has(entry?.type)) {
      return (message.responseType || message.type) === entry.type &&
        entry.globalSettingsGeneration === this.globalSettingsGeneration &&
        entry.id === (entry.type === "save-ai-config" ? this.latestGlobalSave : this.latestGlobalRead);
    }
    if (GLOBAL_SETTINGS_REQUESTS.has(message.type) || message.type === "global-ai-config") return false;
    if (entry && ["ready", "refresh", "analyze-project", "analysis-resume", "analyze-scope", "analyze-current", "archive-file-page"].includes(entry.type) && entry.id !== this.latestSnapshotRequest) return false;
    // 同节点与同快照也会重取预览，只接受最近一次请求，避免旧历史摘录晚到覆盖。
    if (entry?.type === "select-node" && entry.id !== this.latestSelectionRequest) return false;
    if (entry?.type === "archive-file-page" && (entry.pageSelectionRequest !== this.latestSelectionRequest ||
      state?.analysisArchive?.filePage?.path !== entry.payload.path)) return false;
    if (entry?.type === "overview-request" && entry.id !== this.latestOverviewRequest) return false;
    if (entry?.type === "save-config" && (entry.id !== this.latestSettingsRequest ||
        entry.projectId !== projectId || entry.root !== root)) return false;
    if (entry?.type === "save-config" && entry.payload.analysisOnly !== true &&
        (entry.globalSettingsGeneration !== this.globalSettingsGeneration || entry.id !== this.latestGlobalSave)) return false;
    if (!entry && message.requestId && ["select-node", "analyze-project", "analysis-resume", "analyze-scope", "analyze-current", "archive-file-page", "overview-request", "ai-request", "save-config", "set-secret"]
      .includes(message.responseType || message.type)) return false;
    if (entry?.projectId && projectId && entry.projectId !== projectId) return false;
    if (entry?.root && root && entry.root !== root) return false;
    const messageProject = text(data.projectId || data.request?.projectId);
    const canRebind = message.type === "state" && data.workspace && (!entry || entry.type === "ready");
    if (!canRebind && messageProject && projectId && messageProject !== projectId) return false;
    const preparedOverview = entry?.type === "overview-request" && data.request?.kind === "project-architecture" &&
      data.snapshotId === currentSnapshot && data.request.graphSnapshotId === currentSnapshot && data.projectId === projectId;
    const preparedScope = entry?.type === "analyze-scope" && message.type === "state" &&
      data.graph?.snapshotId === currentSnapshot && typeof data.selectedNodeId === "string";
    // 目录 AI 准备会先发布真实文件证据快照；仅原范围的明确回执可越过旧发送快照。
    const requestedScopes = new Set(array(entry?.payload.nodeIds));
    const returnedScopes = array(data.request?.scopeBinding?.scopes);
    const preparedAiScope = entry?.type === "ai-request" && requestedScopes.size > 0 &&
      returnedScopes.length === requestedScopes.size && returnedScopes.every(scope => requestedScopes.has(scope.nodeId)) &&
      new Set(returnedScopes.map(scope => scope.nodeId)).size === requestedScopes.size &&
      data.request?.kind === entry.payload.kind && data.snapshotId === currentSnapshot &&
      data.request.graphSnapshotId === currentSnapshot && data.projectId === projectId &&
      data.request.projectId === projectId && array(data.request.anchors).length > 0 &&
      array(data.request.anchors).every(anchor => anchor.projectId === projectId && anchor.snapshotId === currentSnapshot);
    if (entry && SOURCE_BOUND_REQUESTS.has(entry.type) && message.ok !== false && !message.error &&
      entry.snapshot && currentSnapshot && entry.snapshot !== currentSnapshot && !preparedOverview && !preparedScope && !preparedAiScope) return false;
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
