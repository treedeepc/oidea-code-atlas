import { sourceCommentPreview } from "./atlas-core.js";

// 仅匹配完整词段。命名提示不能充当已核验的源码行为。
const roles = [
  [/\b(log|logger|debug|trace|format|serialize|util|utils|helper)\b/, "辅助处理", 0],
  [/\b(repository|repo|dao|storage|database|db|sql|persistence)\b/, "数据访问", 6],
  [/\b(save|insert|persist|write|store|delete|update)\b/, "写入或变更数据", 5],
  [/\b(query|find|fetch|read|load|search)\b/, "查询或读取数据", 5],
  [/\b(auth|login|token|permission|authorize|authenticate)\b/, "身份与权限", 5],
  [/\b(validate|verify|check|validator)\b/, "校验", 4],
  [/\b(client|gateway|rpc|http)\b/, "服务通信", 5],
  [/\b(publish|send|emit|notify|event)\b/, "事件与消息", 5],
  [/\b(controller|handler|handle|router|routes|api)\b/, "请求处理", 4],
  [/\b(service|services|usecase|create|process|submit)\b/, "业务处理", 4],
  [/\b(view|views|render|components|pages)\b/, "界面展示", 3],
  [/\b(main|bootstrap|startup)\b/, "启动逻辑", 2],
  [/\b(config|settings)\b/, "配置管理", 2],
  [/\b(test|tests|spec)\b/, "测试", 0]
];
const topics = new Map(Object.entries({
  order: "订单", payment: "支付", auth: "身份认证", login: "登录", user: "用户", account: "账户",
  document: "文档", chat: "对话", message: "消息", product: "商品", inventory: "库存", permission: "权限",
  workspace: "工作区", project: "项目", graph: "图谱", search: "检索", upload: "上传", export: "导出"
}));
function wordsOf(name) {
  return (name || "").replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/_/g, " ").toLowerCase();
}
function matchRole(name) {
  const words = wordsOf(name);
  return roles.find(([pattern]) => pattern.test(words));
}
export function roleHint(node) {
  return matchRole(node.name) || matchRole(node.source?.path?.split(/[\\/]/).slice(-2).join("/"));
}
export function responsibility(node) {
  const doc = sourceCommentPreview(node).summary;
  if (doc) return "注释 · " + doc;
  const hint = roleHint(node);
  if (hint) return "推测 · " + hint[1];
  if (node.entryPoint) return "源码标记的入口";
  if (node.external) return "外部依赖";
  if (node.kind === "component") return "界面组件";
  if (node.signature) return "签名 · " + node.signature;
  return node.pendingSource ? "目录清单 · 待核对源码" : "暂无职责说明";
}

export function projectTour(graph, index) {
  const entries = [], modules = [], counts = new Map(), outgoing = new Set();
  for (const edge of graph.edges) if (edge.kind === "calls" || edge.kind === "renders") outgoing.add(edge.from);
  const keep = (items, node, score, reason) => {
    if (items.length === 5 && items.at(-1).score >= score) return;
    items.push({ node, score, reason });
    items.sort((a, b) => b.score - a.score);
    if (items.length > 5) items.pop();
  };
  let intro = "", fallback = null;
  for (const node of graph.nodes) {
    if (node.external) continue;
    if (["directory", "file", "module"].includes(node.kind) || node.entryPoint) {
      for (const part of wordsOf(node.name).split(/[^a-z]+/)) {
        const topic = topics.get(part) || topics.get(part.replace(/s$/, ""));
        if (topic) counts.set(topic, (counts.get(topic) || 0) + 1);
      }
    }
    if (node.kind === "project") intro = sourceCommentPreview(node).summary;
    if (["directory", "module", "package", "target", "file"].includes(node.kind)) {
      const size = index.children.get(node.id)?.length || 0;
      if (size) keep(modules, node, (node.kind === "file" ? -30 : 0) + Math.min(size, 20) + (roleHint(node) ? 10 : 0) +
        (index.nodes.get(index.parents.get(node.id))?.kind === "project" ? 15 : 0), size + " 个直接子节点");
    }
    const linked = outgoing.has(node.id);
    if (node.entryPoint && node.source) keep(entries, node, linked ? 100 : 80, "源码入口");
    else if (linked && node.source) {
      const hint = roleHint(node);
      if (hint?.[2] !== 0) keep(entries, node, hint?.[1] === "请求处理" ? 70 : 40, "可追踪调用或渲染");
    } else if (node.kind === "file" && /^(main|app|index|lib|program|server|application)\./i.test(node.name))
      keep(entries, node, 30, "按文件名推测的入口");
    else if (node.kind === "file" && !fallback) fallback = node;
  }
  if (!entries.length && fallback) keep(entries, fallback, 1, "从文件开始");
  return { intro, modules, entries, topics: [...counts].sort((a, b) => b[1] - a[1]).slice(0, 4).map(pair => pair[0]) };
}
