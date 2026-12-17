import { responsibility } from "./atlas-tour.js";
import { businessRoutes, createReadingIndex, searchReadingNodes, recommendReadingRoutes, findReadingRoute, describeReadingStep, isReadingRelation, readingEdgeLabel } from "./atlas-reading.js";
import { canOpenSource } from "./atlas-core.js";

const ROUTE_KINDS = { upstream: "追溯入口", downstream: "核心调用", data: "数据访问线索", external: "外部调用", custom: "自定义" };
const OPTIONS = { maxDepth: 15, maxVisits: 5000, limit: 6 };
const samePath = (a, b) => a?.length === b?.length && a.every((id, i) => id === b[i]);
const short = (value, length = 120) => {
  const chars = Array.from(String(value || ""));
  return chars.length > length ? chars.slice(0, length - 1).join("") + "…" : chars.join("");
};
const bytes = value => new TextEncoder().encode(value).length;
const boundedText = (value, maxBytes) => {
  const chars = Array.from(String(value || ""));
  if (bytes(value) <= maxBytes) return value;
  let start = 0, end = chars.length;
  while (start < end) {
    const mid = Math.ceil((start + end) / 2);
    if (bytes(chars.slice(0, mid).join("")) <= maxBytes - 3) start = mid;
    else end = mid - 1;
  }
  return chars.slice(0, start).join("") + "…";
};

/** DOM 控制器只持有临时搜索/推荐状态；源码、路径、成果继续由原工作区管理。 */
export function createReadingGuide({ getContext, onApplyRoute, onSelectStep, onClearRoute,
  onOpenSource, onExplain, onWriteSummary }) {
  const $ = id => document.getElementById(id);
  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text != null) node.textContent = text;
    return node;
  };
  const button = (cls, text, action) => {
    const node = el("button", cls, text); node.type = "button";
    node.addEventListener("click", action); return node;
  };
  let projectId, snapshotId, graph, nodes = new Map(), calls = new Map(), relationEdges = new Map(), readingIndex = null, stepCache = null;
  const searchTimers = new Map();
  const index = () => readingIndex || (readingIndex = createReadingIndex(graph));
  let mode = "recommended", startId = null, activeRoute = null, recommendations = [], recommendationKey = null;
  let status = "", statusError = false, installed = false, sourceInitialized = false;
  const endpoints = {
    source: { id: null, matches: [], active: -1 },
    target: { id: null, matches: [], active: -1 }
  };
  const identity = node => [node?.qualifiedName || node?.name, node?.source?.path,
    node?.source ? "L" + (Number(node.source.range?.start?.line || 0) + 1) : "源码边界"].filter(Boolean).join(" · ");
  const setStatus = (message, error = false) => {
    status = message; statusError = error;
    $("guide-status").textContent = status;
    $("guide-status").classList.toggle("error", error);
  };
  function closeSearch(which) {
    clearTimeout(searchTimers.get(which)); searchTimers.delete(which);
    const input = $("path-" + which);
    $("path-" + which + "-results").hidden = true;
    input.setAttribute("aria-expanded", "false"); input.removeAttribute("aria-activedescendant");
    endpoints[which].active = -1;
  }
  function selectEndpoint(which, node) {
    endpoints[which].id = node?.id || null;
    $("path-" + which).value = node?.qualifiedName || node?.name || "";
    closeSearch(which); renderEndpoint(which); renderControls();
  }
  function sync(context) {
    const changedProject = context.projectId !== projectId;
    const changedSnapshot = !changedProject && context.snapshotId !== snapshotId;
    if (changedProject) {
      projectId = context.projectId; mode = "recommended"; startId = null; activeRoute = null;
      recommendationKey = null; recommendations = []; status = ""; statusError = false; sourceInitialized = false;
      showBusiness(false);
      selectEndpoint("source", null); selectEndpoint("target", null);
      $("path-panel").open = Boolean(context.path.length);
    }
    snapshotId = context.snapshotId;
    const changedGraph = graph !== context.graph;
    if (changedGraph) {
      graph = context.graph; readingIndex = null; stepCache = null;
      nodes = new Map((graph?.nodes || []).map(node => [node.id, node]));
      calls = new Map(); relationEdges = new Map();
      for (const edge of graph?.edges || []) {
        if (!isReadingRelation(edge) || !nodes.has(edge.from) || !nodes.has(edge.to)) continue;
        relationEdges.set(edge.id, edge);
        const key = edge.from + "\0" + edge.to, previous = calls.get(key);
        if (!previous || previous.confidence !== "confirmed" && edge.confidence === "confirmed" ||
          (previous.confidence === "confirmed") === (edge.confidence === "confirmed") && edge.id < previous.id) calls.set(key, edge);
      }
      recommendationKey = null;
    }
    if (changedSnapshot) {
      activeRoute = null;
      setStatus("源码快照已更新，推荐路线已重新计算；请核对保留路线中的源码关系证据。");
    }
    if (!startId) startId = nodes.has(context.selectedNodeId) ? context.selectedNodeId :
      context.path.find(id => nodes.has(id)) || null;
    if (!sourceInitialized && nodes.has(startId)) { sourceInitialized = true; selectEndpoint("source", nodes.get(startId)); }
    if (activeRoute && !samePath(activeRoute.nodeIds, context.path)) activeRoute = null;
    return changedGraph;
  }
  function renderEndpoint(which) {
    const node = nodes.get(endpoints[which].id), selection = $("path-" + which + "-selection");
    selection.textContent = node ? "已选择：" + identity(node) : endpoints[which].id ? "已选符号待载入，原选择已保留" : "从搜索结果中选择一个符号";
    selection.classList.toggle("selected", Boolean(node));
  }
  function renderControls() {
    $("find-path").disabled = !nodes.has(endpoints.source.id) || !nodes.has(endpoints.target.id);
  }
  function setMode(next, focus = false) {
    mode = next;
    for (const value of ["recommended", "custom"]) {
      const active = value === mode, tab = $("guide-" + value + "-tab");
      tab.setAttribute("aria-selected", String(active)); tab.tabIndex = active ? 0 : -1;
      $("guide-" + value + "-panel").hidden = !active;
    }
    if (focus) $("guide-" + mode + "-tab").focus();
  }
  function useSelected() {
    const context = getContext(); sync(context);
    if (!nodes.has(context.selectedNodeId)) return setStatus("先在地图中选择文件、函数或组件，也可以在自定义路线中搜索起点。");
    startId = context.selectedNodeId; recommendationKey = null; sourceInitialized = true;
    selectEndpoint("source", nodes.get(startId));
    setStatus(""); render();
  }
  function applyRoute(route) {
    activeRoute = route; setStatus(route.warnings?.join(" ") || "");
    closeSearch("source"); closeSearch("target");
    $("path-panel").open = true;
    onApplyRoute(route);
    $("guide-active-route").scrollIntoView({ block: "nearest" });
  }
  function showBusiness(open) {
    $("business-panel").hidden = !open;
    $("guide-routes").hidden = open;
    $("guide-default-help").hidden = open;
    $("business-toggle").textContent = open ? "业务流程 · 返回推荐路线" : "业务流程";
    $("business-toggle").setAttribute("aria-expanded", String(open));
    recommendationKey = null;
  }
  function openBusiness() {
    sync(getContext());
    $("path-panel").open = true;
    setMode("recommended");
    showBusiness(true);
    useSelected();
    $("business-toggle").focus();
  }
  function renderBusiness(context) {
    const routes = startId ? businessRoutes(graph, startId, { ...OPTIONS, candidates: context.candidates, index: index() }) : [];
    const container = $("business-routes");
    container.replaceChildren(...routes.map(route => {
      const card = button("guide-route-card", null, () => applyRoute(route));
      card.dataset.routeId = route.id;
      const last = nodes.get(route.nodeIds.at(-1));
      card.append(el("strong", "guide-route-heading", route.title),
        el("span", "guide-route-description", route.nodeIds.map(id => short(responsibility(nodes.get(id)), 32)).join(" → ")),
        el("span", "guide-route-meta", route.nodeIds.length + " 步 · " +
          (route.confidence === "confirmed" ? "静态关系" : "含候选关系") + " · " + identity(last)));
      return card;
    }));
    if (!routes.length) container.append(el("p", "guide-empty",
      "尚无可追踪的业务分支。选择入口函数或解析相关文件后刷新，或用自定义路线指定起点和终点。" +
      (context.candidates ? "" : " 当前已隐藏候选关系。")));
  }
  function renderRecommendations(context) {
    const start = nodes.get(startId);
    $("guide-start-label").textContent = start ? identity(start) : startId ? "推荐起点暂未载入，原选择已保留" : "先选择一个文件、函数或组件";
    $("guide-use-selected").disabled = !nodes.has(context.selectedNodeId);
    $("guide-refresh").disabled = !start;
    const key = JSON.stringify([startId, context.candidates]);
    if (recommendationKey !== key) {
      recommendations = start && $("business-panel").hidden ? recommendReadingRoutes(graph, startId, { ...OPTIONS, candidates: context.candidates, index: index() }) : [];
      if (!$("business-panel").hidden) renderBusiness(context);
      recommendationKey = key;
    }
    for (const card of $("business-routes").children)
      if (card.dataset.routeId) card.setAttribute("aria-pressed", String(card.dataset.routeId === activeRoute?.id));
    $("guide-routes").replaceChildren(...recommendations.map(route => {
      const card = button("guide-route-card", null, () => applyRoute(route));
      card.dataset.routeId = route.id; card.setAttribute("aria-pressed", String(activeRoute?.id === route.id));
      const heading = el("span", "guide-route-heading");
      heading.append(el("span", "", route.title), el("span", "guide-route-kind", ROUTE_KINDS[route.kind] || "阅读路线"));
      const first = nodes.get(route.nodeIds[0]), last = nodes.get(route.nodeIds.at(-1));
      card.append(heading, el("span", "guide-route-description", route.description),
        el("span", "guide-route-meta", route.nodeIds.length + " 步 · " +
          (route.confidence !== "confirmed" ?  "含候选关系 · " : "") + (first?.name || "起点") + " → " + (last?.name || "终点")),
        el("span", "guide-route-meta", last?.source?.path ? last.source.path + ":" + (Number(last.source.range?.start?.line || 0) + 1) : last?.qualifiedName || "外部依赖边界"));
      return card;
    }));
    $("guide-routes-empty").hidden = !$("business-panel").hidden || recommendations.length > 0;
    $("guide-routes-empty").textContent = !start ? "在地图中选一个文件、函数或组件后打开向导，或切换到自定义路线搜索起点。" :
      "当前分析范围内没有可推荐的调用或渲染路线。可以选择其他函数或组件、搜索起点与终点，或继续分析项目；未解析的关系不会补成路线。" +
      (!context.candidates ? " 当前已隐藏候选关系。" : "");
  }
  function pathState(context) {
    const path = context.path, missing = path.some(id => !nodes.has(id));
    const edges = path.slice(1).map((id, index) => {
      const chosen = relationEdges.get(activeRoute?.edgeIds?.[index]);
      return chosen?.from === path[index] && chosen.to === id ? chosen : calls.get(path[index] + "\0" + id) || null;
    });
    const disconnected = edges.some(edge => !edge);
    const sourceIds = path.filter(id => nodes.get(id)?.source);
    return { path, edges, missing, disconnected, sourceIds,
      explainable: !missing && !disconnected && sourceIds.length > 0 && sourceIds.length <= 16 };
  }
  function renderPath(context) {
    const info = pathState(context), stepIndex = context.path.indexOf(context.selectedNodeId);
    $("path-count").textContent = context.path.length;
    $("guide-active-route").hidden = !context.path.length;
    $("clear-path").disabled = !context.path.length;
    $("guide-route-title").textContent = activeRoute?.title || "保留的阅读路线";
    $("guide-route-description").textContent = info.missing ? "部分节点尚未载入，保留原路线；等待分析完成后再继续。" :
      info.disconnected ? "这是保留的阅读顺序；其中部分步骤没有直接源码关系证据。请选择新的推荐路线或重新查找。" :
      activeRoute?.description || "沿源码中的调用或渲染关系逐步阅读。步骤顺序不代表运行时的全部执行过程。";
    $("reading-path").replaceChildren(...context.path.map((id, index) => {
      const node = nodes.get(id), item = el("li");
      const step = button("path-step" + (index === stepIndex ? " active" : ""), null, () => onSelectStep(id));
      step.disabled = !node; step.dataset.nodeId = id;
      step.title = node ? identity(node) : "此节点尚未载入，原阅读位置已保留";
      if (index === stepIndex) step.setAttribute("aria-current", "step");
      step.append(el("span", "subtle", String(index + 1).padStart(2, "0")), el("span", "", node?.name || "待载入节点"));
      item.append(step);
      if (index < context.path.length - 1) {
        const edge = info.edges[index], relation = edge?.kind === "renders" ? "渲染 " : "";
        const label = el("span", "subtle", edge ? (edge.confidence !== "confirmed" ? "候选 " : "") + relation + "→" : "·");
        label.title = edge ? readingEdgeLabel(edge) + "：" + (edge.evidence || "静态源码关系") : "没有直接源码关系证据"; item.append(label);
      }
      return item;
    }));
    $("flow-position").textContent = context.path.length ? (stepIndex >= 0 ? stepIndex + 1 : "—") + " / " + context.path.length + " · 静态阅读" : "选择一条路线开始";
    $("flow-prev").disabled = stepIndex <= 0 || !nodes.has(context.path[stepIndex - 1]);
    $("flow-next").disabled = !context.path.length || stepIndex >= context.path.length - 1 || !nodes.has(context.path[stepIndex + 1]);
    const stepKey = JSON.stringify([context.path, activeRoute?.edgeIds, stepIndex]);
    if (stepCache?.key !== stepKey) stepCache = { key: stepKey,
      value: stepIndex >= 0 ? describeReadingStep(graph, activeRoute || context.path, stepIndex, { index: index() }) : null };
    const step = stepCache.value;
    $("guide-step-title").textContent = step?.node ? "第 " + (stepIndex + 1) + " 步 · " + (step.node.qualifiedName || step.node.name) : "选择一个步骤继续阅读";
    $("guide-step-role").textContent = step?.node ? [
      responsibility(step.node), step.location,
      step.signature && !responsibility(step.node).includes(step.signature) ? step.signature : "",
      step.incomingEdge ? "来自 " + step.previousNode.name : "",
      step.outgoingEdge ? "接下来读 " + step.nextNode.name + "（" + responsibility(step.nextNode) + "）" : "",
      ...[step.incomingEdge, step.outgoingEdge].flatMap(edge => edge?.conditions || []).map(value => "条件 · " + value)
    ].filter(Boolean).join("\n") : "";
    $("guide-step-purpose").textContent = step && activeRoute?.kind === "business" ?
      (step.node.external ? "已到外部依赖，核对返回值和失败时的处理。" :
        step.outgoingEdge ? "查看 " + step.node.name + " 在什么条件下" + readingEdgeLabel(step.outgoingEdge) +
          " " + step.nextNode.name + "，传入了哪些数据。" : "核对本分支的返回值、错误及可能产生的副作用。") :
      step ? (step.questions || []).join(" ") : "点击上方步骤，或使用“下一步”从头开始。";
    $("guide-step-evidence").textContent = step ? [...(step.warnings || []),
      step.incomingEdge ? "进入本步：" + short(step.incomingEdge.evidence || "静态源码关系", 220) : "",
      step.outgoingEdge ? "下一步：" + short(step.outgoingEdge.evidence || "静态源码关系", 220) : ""
    ].filter(Boolean).join(" ") : "";
    $("flow-open-source").disabled = !context.connected || !canOpenSource(step?.node);
    $("flow-open-source").title = step?.node?.external ? "外部源码可在右侧源码面板阅读" : "在编辑器中打开当前步骤的源码";
    updateActions(context, info);
    $("path-to-reading").disabled = !info.sourceIds.length || info.missing;
  }
  function updateActions(context = getContext(), info = pathState(context)) {
    const aiDisabled = context.aiEnabled === false;
    const disabledReason = "AI 已关闭，请在分析与 AI 设置中启用后再讲解。";
    $("flow-explain-step").disabled = aiDisabled || !context.connected || context.aiBusy ||
      !context.path.includes(context.selectedNodeId) || !nodes.get(context.selectedNodeId)?.source;
    $("flow-explain").disabled = aiDisabled || !context.connected || context.aiBusy || !info.explainable;
    $("flow-explain-step").title = aiDisabled ? disabledReason : "讲解当前阅读步骤及其源码关系";
    $("flow-explain").title = aiDisabled ? disabledReason : info.sourceIds.length > 16 ?
      "整条路线讲解最多支持 16 处源码，请先选择较短路线" :
      !info.explainable ? "需先获得完整路线与源码关系证据" : "按路线顺序讲解各步职责、调用或渲染关系";
    $("flow-explain-step").setAttribute("aria-label", "AI 讲解本步" + (aiDisabled ? "，AI 已关闭" : ""));
    $("flow-explain").setAttribute("aria-label", "AI 讲解整条路线" + (aiDisabled ? "，AI 已关闭" : ""));
  }
  function render() {
    const context = getContext(), changedGraph = sync(context); setMode(mode);
    for (const which of ["source", "target"]) renderEndpoint(which);
    renderControls();
    if ($("path-panel").open) { renderRecommendations(context); renderPath(context); }
    else $("path-count").textContent = context.path.length;
    $("guide-status").textContent = status; $("guide-status").classList.toggle("error", statusError);
    if (changedGraph) for (const which of ["source", "target"]) {
      if (document.activeElement === $("path-" + which) && !$("path-" + which + "-results").hidden) renderSearch(which);
    }
  }
  function renderSearch(which) {
    clearTimeout(searchTimers.get(which)); searchTimers.delete(which);
    const context = getContext(); sync(context);
    const input = $("path-" + which), results = $("path-" + which + "-results"), endpoint = endpoints[which];
    const activeId = endpoint.matches[endpoint.active]?.id;
    endpoint.matches = searchReadingNodes(graph, input.value, { limit: 12, index: index() });
    endpoint.active = endpoint.matches.findIndex(node => node.id === activeId);
    results.replaceChildren(...endpoint.matches.map((node, index) => {
      const item = el("li"), option = button("guide-search-option", null, () => selectEndpoint(which, node));
      option.id = "guide-" + which + "-option-" + index; option.tabIndex = -1;
      option.dataset.nodeId = node.id; option.setAttribute("role", "option"); option.setAttribute("aria-selected", String(index === endpoint.active));
      option.append(el("span", "guide-search-name", node.qualifiedName || node.name),
        el("span", "guide-search-location", identity(node)));
      option.addEventListener("mousedown", event => event.preventDefault());
      item.append(option); return item;
    }));
    if (!endpoint.matches.length) results.append(el("li", "guide-empty", "没有匹配的符号，可尝试函数名或文件路径。"));
    results.hidden = false; input.setAttribute("aria-expanded", "true");
    if (endpoint.active >= 0) input.setAttribute("aria-activedescendant", "guide-" + which + "-option-" + endpoint.active);
    else input.removeAttribute("aria-activedescendant");
  }
  function searchKeydown(which, event) {
    const input = $("path-" + which), endpoint = endpoints[which], results = $("path-" + which + "-results");
    if (["ArrowDown", "ArrowUp"].includes(event.key)) {
      event.preventDefault();
      if (results.hidden) renderSearch(which);
      if (!endpoint.matches.length) return;
      endpoint.active = (endpoint.active + (event.key === "ArrowDown" ? 1 : -1) + endpoint.matches.length) % endpoint.matches.length;
      for (const [index, option] of [...results.querySelectorAll('[role="option"]')].entries()) {
        option.setAttribute("aria-selected", String(index === endpoint.active));
        if (index === endpoint.active) {
          input.setAttribute("aria-activedescendant", option.id); option.scrollIntoView({ block: "nearest" });
        }
      }
    } else if (event.key === "Escape") {
      event.preventDefault(); closeSearch(which);
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (!results.hidden && endpoint.active >= 0) selectEndpoint(which, endpoint.matches[endpoint.active]);
      else if (endpoint.id) findPath();
      else {
        if (results.hidden) renderSearch(which);
        if (endpoint.matches.length === 1) selectEndpoint(which, endpoint.matches[0]);
        else setStatus("请从搜索结果中选择具体符号；同名函数需要核对所属包和文件。");
      }
    }
  }
  function findPath() {
    const context = getContext(); sync(context);
    if (!nodes.has(endpoints.source.id) || !nodes.has(endpoints.target.id)) return setStatus("请先从搜索结果中分别选择起点和终点。", true);
    const route = findReadingRoute(graph, endpoints.source.id, endpoints.target.id, { ...OPTIONS, candidates: context.candidates, index: index() });
    if (!route) return setStatus("当前分析范围和候选关系设置下未找到有向调用或渲染路线。可尝试交换起终点、继续分析，或选择更近的目标；查找最多覆盖 15 步关系和 5,000 个节点。");
    startId = endpoints.source.id; recommendationKey = null; applyRoute(route);
  }
  function explain(currentOnly) {
    const context = getContext(); sync(context);
    const info = pathState(context), index = context.path.indexOf(context.selectedNodeId);
    if (currentOnly ? !nodes.get(context.selectedNodeId)?.source || index < 0 : !info.explainable) return;
    const path = currentOnly ? [context.selectedNodeId] : context.path;
    const steps = path.map((id, i) => {
      const node = nodes.get(id);
      return (i + 1) + ". " + boundedText(node?.qualifiedName || node?.name || id, 80) + " {nodeId=" + id + "}" +
        " [" + boundedText(node?.source?.path || "无源码的包边界", 60) + (node?.source ? ":" + (Number(node.source.range?.start?.line || 0) + 1) : "") + "]";
    });
    const evidence = currentOnly ? [] : info.edges.map((edge, i) => (i + 1) + "→" + (i + 2) + " " +
      (edge?.confidence !== "confirmed" ? "候选" : "静态") + readingEdgeLabel(edge) + "：" + boundedText(edge?.evidence || "", 100));
    const requestQuestion = [
      currentOnly ? "代码阅读向导：讲解当前第 " + (index + 1) + " / " + context.path.length + " 步。" : "代码阅读向导：请严格按下列顺序讲解整条路线。",
      "这是静态源码阅读路线。候选关系须说明待核验，renders 表示 JSX 或 Vue 模板中的组件使用。不能表述为已经发生的调用、运行时渲染或完整执行顺序。只据所附来源解释，未解析的包边界不得补出具体 API。",
      currentOnly ? "说明本步职责、关键逻辑、输入输出和下一步应核对的问题。" : "逐步说明职责、关键逻辑、输入输出、相邻调用或组件渲染如何衔接，并指出证据缺口。",
      ...steps, ...evidence,
      context.question?.trim() ? "用户补充问题：" + boundedText(context.question.trim(), 500) : ""
    ].filter(Boolean).join("\n");
    onExplain({ kind: currentOnly ? "explain" : "flow",
      nodeIds: path.filter(id => nodes.get(id)?.source), question: boundedText(requestQuestion, 7900) });
  }
  function writeSummary() {
    const context = getContext(); sync(context);
    const info = pathState(context);
    if (!info.sourceIds.length || info.missing) return;
    const title = activeRoute?.title || "代码阅读路线";
    const steps = context.path.map((id, i) => (i + 1) + ". " + identity(nodes.get(id)));
    const uncertainties = [...new Set([...(activeRoute?.warnings || []),
      ...info.edges.filter(edge => !edge || edge.confidence !== "confirmed").map(edge =>
        edge ? "候选" + readingEdgeLabel(edge) + "待核验：" + short(edge.evidence || edge.from + " → " + edge.to, 240) : "部分相邻步骤没有直接源码关系证据。")])];
    onWriteSummary({
      title: short(title + " · " + (nodes.get(context.path[0])?.name || "源码"), 80),
      question: context.question?.trim() || "这条路线中，各步骤承担什么职责，数据、调用和组件渲染如何衔接？",
      summary: "## 阅读路线\n\n" + steps.join("\n") + "\n\n## 阅读结论\n\n待补充：记录已从源码核对的职责、输入输出与源码关系。",
      constraints: ["路线来自当前静态分析，步骤不代表运行时的全部执行顺序。", ...uncertainties],
      verificationClues: info.edges.filter(Boolean).map(edge => short(edge.evidence || "核对 " + edge.from + " → " + edge.to, 240)),
      questions: ["是否存在尚未解析的动态分派、组件选择、条件分支或外部调用？"]
    });
  }
  function install() {
    if (installed) return; installed = true;
    $("add-path").addEventListener("click", () => {
      const panel = $("path-panel");
      if (panel.open) {
        panel.open = false;
        // 收起只改变可见性；已选路线、阅读步骤和草稿保留。
        $("add-path").focus();
        return;
      }
      sync(getContext()); panel.open = true; showBusiness(false); setMode("recommended"); useSelected();
      $("guide-recommended-tab").focus();
    });
    $("path-panel").addEventListener("toggle", () => { if ($("path-panel").open) render(); });
    for (const value of ["recommended", "custom"]) {
      const tab = $("guide-" + value + "-tab");
      tab.addEventListener("click", () => setMode(value));
      tab.addEventListener("keydown", event => {
        if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
        event.preventDefault();
        setMode(event.key === "Home" ? "recommended" : event.key === "End" ? "custom" : mode === "recommended" ? "custom" : "recommended", true);
      });
    }
    $("business-toggle").addEventListener("click", () => {
      showBusiness($("business-panel").hidden);
      if (!$("business-panel").hidden && getContext().selectedNodeId) useSelected();
      else render();
    });
    $("guide-use-selected").addEventListener("click", useSelected);
    $("guide-refresh").addEventListener("click", () => { recommendationKey = null; setStatus(""); render(); });
    for (const which of ["source", "target"]) {
      const input = $("path-" + which);
      input.addEventListener("input", () => {
        if (which === "source") sourceInitialized = true;
        endpoints[which].id = null; renderEndpoint(which); renderControls(); closeSearch(which);
        // 立即使旧选择失效，再合并连续输入；键盘选择会即时查询，不等待计时器。
        searchTimers.set(which, setTimeout(() => { if (document.activeElement === input) renderSearch(which); }, 90));
      });
      input.addEventListener("focus", () => renderSearch(which));
      input.addEventListener("blur", () => closeSearch(which));
      input.addEventListener("keydown", event => searchKeydown(which, event));
    }
    $("find-path").addEventListener("click", findPath);
    $("clear-path").addEventListener("click", () => { activeRoute = null; setStatus("路线已清空，可以重新选择推荐路线或搜索起终点。"); onClearRoute(); });
    for (const [id, delta] of [["flow-prev", -1], ["flow-next", 1]]) $(id).addEventListener("click", () => {
      const context = getContext(), index = context.path.indexOf(context.selectedNodeId);
      const target = context.path[Math.max(0, index + delta)];
      if (nodes.has(target)) onSelectStep(target);
    });
    $("flow-open-source").addEventListener("click", () => {
      const context = getContext(), node = nodes.get(context.selectedNodeId);
      if (context.path.includes(node?.id) && context.connected && canOpenSource(node)) onOpenSource(node.id);
    });
    $("flow-explain-step").addEventListener("click", () => explain(true));
    $("flow-explain").addEventListener("click", () => explain(false));
    $("path-to-reading").addEventListener("click", writeSummary);
  }
  return { render, install, applyRoute, openBusiness, updateActions, reset() { projectId = undefined; snapshotId = undefined; graph = undefined; } };
}
