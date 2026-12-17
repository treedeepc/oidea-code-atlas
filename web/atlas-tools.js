import { anchorKey, label, EDGE_LABELS } from "./atlas-core.js";
import { businessRoutes, createReadingIndex, isReadingRelation } from "./atlas-reading.js";
import { responsibility } from "./atlas-tour.js";
import { colors, decodeGroups, encodeGroups, exploreQuestion, focusAllowed, focusSet, foldGroups,
  impact, linksFor, semanticCache, summaryQuestion, zoomBuckets } from "./atlas-explore.js";
import { traceData } from "./atlas-trace.js";

const $ = id => document.getElementById(id);
const el = (tag, cls, text) => {
  const item = document.createElement(tag);
  item.className = cls;
  if (text != null) item.textContent = text;
  return item;
};
const btn = (text, click, cls = "text-button") => {
  const item = el("button", cls, text);
  item.type = "button"; item.addEventListener("click", click);
  return item;
};
const location = node => node.source?.path || node.pendingSource?.path || node.qualifiedName || node.name;

export function createExplorer({ context, setTab, select, redraw, change, choose, explain, notify, center, openGuide }) {
  let graphIndex, links, candidateFlag, cache = new Map(), groups = [], badges = new Map(), focus = null;
  let history = [], cursor = -1, replay = false, root = null, path = [], matches = [], question = "", field = "", body = "";
  let lastBand = "", zoomFrame = 0, groupKey = "", boardKey = "", routes = [];
  const board = () => $("explore-board"), mode = () => $("explore-mode").value;
  const selected = () => context().view.selectedNode;
  const node = id => context().index.nodes.get(id);
  const role = n => {
    const ai = n.source && cache.get(anchorKey(n.source));
    return ai ? "AI 推断 · " + ai : responsibility(n);
  };
  const graphLinks = () => {
    const { state, ui, index } = context();
    if (!links || graphIndex !== index || candidateFlag !== ui.candidates) {
      links = linksFor(state.graph, index.nodes, ui.candidates);
      candidateFlag = ui.candidates; graphIndex = index;
    }
    return links;
  };
  function reset() {
    closeMenu();
    history = []; cursor = -1; groups = []; cache.clear(); links = graphIndex = null;
    root = null; path = []; routes = []; matches = []; question = field = body = boardKey = groupKey = "";
    $("project-question").value = $("group-name").value = $("trace-field").value = "";
    $("explore-mode").value = "map"; $("node-density").value = "original";
    board().replaceChildren(); $("group-list").replaceChildren();
    showTools(); updateHistory();
  }
  function showTools() {
    $("explore-tools").hidden = mode() === "map";
    for (const item of $("explore-tools").querySelectorAll("[id^='tools-']")) item.hidden = item.id !== "tools-" + mode();
  }
  function setMode(value, id = selected()) {
    root = id; boardKey = ""; field = body = ""; routes = [];
    path = value === "flow" ? [...context().view.path] : [];
    $("explore-mode").value = value;
    showTools(); redraw();
    if (value === "flow") $("path-panel").open = false;
    if (value === "trace") $("trace-field").focus();
    if (value === "ask") $("project-question").focus();
  }
  const menu = () => $("reading-menu");
  let trigger;
  function closeMenu(restore = false) {
    if (menu().hidden) return;
    menu().hidden = true;
    if (restore && trigger?.isConnected) trigger.focus({ preventScroll: true });
    trigger = null;
  }
  function updateHistory() {
    for (const [key, step] of [["prev",-1],["next",1]]) {
      const entry = history[cursor+step];
      const name = entry && (node(entry.id)?.name || document.querySelector('[data-tab="' + entry.tab + '"]')?.firstChild?.textContent);
      const control = $("history-" + key), item = $("reading-" + key);
      control.disabled = item.disabled = !entry;
      control.title = item.title = control.getAttribute("aria-label") + (name ? " · " + name : "");
    }
  }
  function record(id, tab = context().ui.tab) {
    if (tab !== "map") id = null;
    const current = history[cursor];
    if (replay || (current?.tab === tab && current.id === id)) return;
    history.splice(cursor+1); history.push({ tab, id });
    if (history.length > 120) history.shift();
    cursor = history.length - 1; updateHistory();
  }
  function recordTab() {
    const { tab } = context().ui;
    if (history[cursor]?.tab !== tab) record(selected(), tab);
  }
  function navigate(delta) {
    closeMenu(true);
    const next = history[cursor + delta];
    if (!next || document.querySelector("dialog[open]")) return;
    replay = true;
    try {
      cursor += delta;
      if (context().ui.tab !== next.tab) setTab(next.tab);
      if (next.id && next.id !== selected()) select(next.id);
    } finally { replay = false; updateHistory(); }
  }
  function installHistory() {
    for (const [key, step] of [["prev",-1],["next",1]]) {
      $("history-" + key).onclick = $("reading-" + key).onclick = () => navigate(step);
    }
    // The WebView's Back command can leave the plugin frame. Keep navigation inside Atlas.
    const editing = target => target.isContentEditable || target.closest?.("input,textarea,select");
    document.addEventListener("contextmenu", event => {
      if (event.defaultPrevented || editing(event.target)) return;
      const selection = window.getSelection();
      if (selection && !selection.isCollapsed && selection.containsNode(event.target, true)) return;
      event.preventDefault();
      if (document.querySelector("dialog[open]") || menu().contains(event.target)) return;
      trigger = document.activeElement;
      menu().hidden = false;
      const { width, height } = menu().getBoundingClientRect();
      menu().style.left = Math.max(6,Math.min(event.clientX,innerWidth-width-6)) + "px";
      menu().style.top = Math.max(6,Math.min(event.clientY,innerHeight-height-6)) + "px";
      (menu().querySelector("button:enabled") || menu()).focus({ preventScroll:true });
    });
    document.addEventListener("keydown", event => {
      const key = event.key;
      const step = key === "BrowserBack" || (event.altKey && key === "ArrowLeft") ? -1 :
        key === "BrowserForward" || (event.altKey && key === "ArrowRight") ? 1 : 0;
      if (step) {
        event.preventDefault(); event.stopPropagation();
        if (!event.repeat) navigate(step);
        return;
      }
      if (key === "Backspace" && !editing(event.target)) event.preventDefault();
      if (menu().hidden) return;
      if (key === "Escape" || key === "Tab") {
        if (key === "Escape") { event.preventDefault(); event.stopPropagation(); }
        closeMenu(true);
      } else if (["ArrowUp", "ArrowDown", "Home", "End"].includes(key)) {
        event.preventDefault(); event.stopPropagation();
        const items = [...menu().querySelectorAll("button:enabled")];
        const first = key === "Home" || (key !== "End" && document.activeElement !== items[0]);
        (first ? items[0] : items.at(-1))?.focus();
      }
    }, true);
    for (const type of ["mousedown","mouseup","auxclick"]) {
      document.addEventListener(type, event => {
        if (event.button !== 3 && event.button !== 4) return;
        event.preventDefault(); event.stopPropagation();
        if (type === "mouseup") navigate(event.button === 3 ? -1 : 1);
      }, true);
    }
    for (const type of ["pointerdown","focusin","wheel","scroll"]) {
      document.addEventListener(type, event => {
        if (!menu().hidden && !menu().contains(event.target)) closeMenu();
      }, true);
    }
    window.addEventListener("blur", () => closeMenu());
    window.addEventListener("resize", () => closeMenu());
  }
  function setGroups(next) {
    try {
      if (next.length > 64) throw Error("最多保存 64 个分组。");
      encodeGroups(next);
    } catch (error) { return notify(error.message); }
    groups = next; change(); redraw();
  }
  function renderGroups() {
    if (mode() !== "groups") return;
    const key = JSON.stringify(groups);
    if (key === groupKey) return;
    groupKey = key;
    $("group-list").replaceChildren(...groups.map(group => {
      const wrap = el("span", "reading-group");
      wrap.style.borderColor = group.color;
      const patch = values => setGroups(groups.map(g => g === group ? { ...g, ...values } : g));
      const pick = btn(group.name + " · " + group.ids.length, () => {
        if (group.folded) patch({ folded:false });
        const visible = group.ids.filter(id => context().ui.layout?.positions.has(id));
        choose(visible);
        if (visible.length) center(visible[0]);
        if (visible.length !== group.ids.length) notify("已选中 " + visible.length + " 个可见成员。其余成员尚未展开或未载入。");
      });
      pick.title = "选择可见组员，再拖动任一成员整体移动";
      wrap.append(pick, btn(group.folded ? "展开" : "折叠", () => patch({ folded: !group.folded })),
        btn("改色", () => patch({ color: colors[$("group-color").selectedIndex] })),
        btn("解散", () => setGroups(groups.filter(g => g !== group))));
      return wrap;
    }));
  }
  function batchNodes() {
    const { ui, index } = context();
    const ids = $("batch-range").value === "children" ? index.children.get(selected()) || [] : [...ui.graphSelection];
    const unique = new Map();
    for (const id of ids) {
      const n = node(id);
      if (n?.source && !n.external && !n.sourceEvidenceOnly) unique.set(anchorKey(n.source), n);
    }
    return [...unique.values()];
  }
  function selectionChanged() {
    if (mode() !== "batch") return;
    const nodes = batchNodes(), missing = nodes.filter(n => !cache.has(anchorKey(n.source)));
    $("batch-count").textContent = nodes.length + " 个项目源码节点 · 已缓存 " + (nodes.length-missing.length) + " · 每批最多 16 个";
    $("batch-submit").disabled = !missing.length;
    $("batch-refresh").disabled = !nodes.length;
  }
  function batch(refresh) {
    const nodes = batchNodes().filter(n => refresh || !cache.has(anchorKey(n.source))).slice(0,16);
    if (!nodes.length) return;
    $("node-density").value = "semantic";
    context().view.zoom = Math.max(.85, context().view.zoom);
    redraw(); center(selected()); change();
    explain("summary", { nodeIds:nodes.map(n => n.id), question:summaryQuestion });
  }
  function prepare(visible) {
    const { index, ui, state } = context();
    if (graphIndex !== index || candidateFlag !== ui.candidates) {
      links = null; graphIndex = index; candidateFlag = ui.candidates; boardKey = ""; routes = []; body = "";
      const valid = entry => !entry.id || index.nodes.has(entry.id);
      cursor = history.slice(0,cursor+1).filter(valid).length - 1;
      history = history.filter(valid);
    }
    if (cursor < 0) record(selected());
    updateHistory(); renderGroups();
    cache = semanticCache(state);
    const folded = foldGroups(visible, groups);
    badges = folded.badges;
    focus = mode() === "focus" && node(selected()) ? focusSet(graphLinks(), selected(), Number($("focus-depth").value),
      n => focusAllowed(n, { external:$("focus-external").checked, tests:$("focus-tests").checked, helpers:$("focus-helpers").checked })) : null;
    const result = folded.visible;
    if (!focus || !$("focus-hide").checked) return result;
    return { ...result, nodes:result.nodes.filter(n => focus.has(n.id)), edges:result.edges.filter(e => focus.has(e.from) && focus.has(e.to)) };
  }
  function decorate(group, id) {
    const badge = badges.get(id);
    if (badge) {
      group.style.setProperty("--group-color", badge.color);
      group.classList.add("reading-member");
      group.querySelector("title").textContent += "\n分组 · " + badge.name;
      if (badge.folded) group.classList.add("folded-member");
    }
    group.classList.toggle("reading-dim", !!focus && !focus.has(id));
  }
  function band() {
    if ($("node-density").value !== "auto") return "";
    const zoom = context().view.zoom;
    return zoom < .3 ? "子系统" : zoom < .5 ? "模块" : zoom < .8 ? "文件" : zoom < 1.2 ? "semantic" : "detail";
  }
  function zoomChanged() {
    if (band() === lastBand || zoomFrame) return;
    zoomFrame = requestAnimationFrame(() => {
      zoomFrame = 0;
      if (band() !== lastBand) redraw();
    });
  }
  function card(n, title, description, click = () => select(n.id)) {
    const action = btn("", click, "explore-card");
    action.dataset.exploreNode = n.id;
    action.append(el("strong","",title), el("span","",description), el("small","",location(n)));
    if (selected() === n.id) action.setAttribute("aria-current","step");
    return action;
  }
  function message(text) { board().append(el("p", "help-text", text)); }
  function heading(text) { board().append(el("h3", "", text)); }
  function renderFlow() {
    const { state, ui } = context();
    if (!path.length) {
      heading("业务流程 · " + (node(root)?.name || "选择起点"));
      if (!node(root)) return message("从源码导航选择起点，再点击「从当前节点找流程」。");
      routes = businessRoutes(state.graph, root, { index:createReadingIndex(state.graph), candidates:ui.candidates });
      for (const route of routes) board().append(card(node(route.nodeIds[0]), route.title,
        (route.confidence === "confirmed" ? "" : "含候选 · ") + route.description, () => {
          path = route.nodeIds; boardKey = ""; openGuide(route); $("path-panel").open = false; renderBoard();
        }));
      if (!routes.length) message("当前未找到调用分支。请解析相关文件或使用自定义阅读路线。");
      return;
    }
    heading("业务流程 · " + path.length + " 步");
    message("按静态关系阅读，右侧列出其他调用。候选目标与实际执行条件需核对源码。");
    const links = graphLinks();
    const steps = el("div","flow-steps");
    for (const [label,delta] of [["上一步",-1],["下一步",1]]) {
      const step = btn(label, () => {
        const target = path[path.indexOf(selected())+delta];
        if (node(target)) {
          select(target);
          board().querySelector("[aria-current]")?.scrollIntoView({block:"nearest"});
        }
      });
      step.dataset.flowDelta = delta; steps.append(step);
    }
    board().append(steps);
    const list = el("div","flow-lanes");
    path.forEach((id,i) => {
      const n = node(id), next = path[i+1], row = el("div","flow-row");
      if (!n) { row.append(el("p","", "步骤 " + (i+1) + " 待载入")); list.append(row); return; }
      const outgoing = (links.outgoing.get(id) || []).filter(isReadingRelation);
      const edge = outgoing.find(e => e.to === next && e.confidence === "confirmed") || outgoing.find(e => e.to === next);
      const main = el("div","flow-main");
      main.append(card(n, (i+1) + "  " + n.name, role(n)));
      if (next) main.append(el("small", "flow-link", edge ?
        "↓ " + (edge.confidence === "confirmed" ? "" : "候选 ") + label(edge.kind, EDGE_LABELS) + " · " + edge.evidence :
        "⋯ 无可见直接证据"));
      row.append(main);
      const others = outgoing.filter(e => e.to !== next && !path.includes(e.to));
      if (others.length) {
        const branch = el("details","flow-branches");
        branch.append(el("summary","","↳ 其他调用与渲染 · " + others.length));
        for (const other of others.slice(0,20)) {
          const dest = node(other.to);
          branch.append(card(dest,dest.name,(other.confidence === "confirmed" ? "" : "候选 · ") + other.evidence));
        }
        if (others.length > 20) branch.append(el("small","","仅显示前 20 条"));
        row.append(branch);
      }
      list.append(row);
    });
    board().append(list);
    syncSteps();
  }
  function syncSteps() {
    for (const button of board().querySelectorAll("[data-flow-delta]"))
      button.disabled = !node(path[path.indexOf(selected())+Number(button.dataset.flowDelta)]);
  }
  function renderBoard() {
    const { state, ui, view } = context();
    const zoom = band();
    const aggregate = ["子系统","模块","文件"].includes(zoom) && mode() === "map" && ui.visible.nodes.length > 0;
    const active = aggregate || ["impact","flow","trace","ask"].includes(mode());
    board().hidden = !active;
    $("graph-viewport").classList.toggle("behind-board",active);
    if (!active) { boardKey = ""; return; }
    const key = JSON.stringify([mode(), root, path, field, question, zoom, aggregate && ui.visible.nodes.map(n=>n.id)]);
    if (key === boardKey) {
      syncSteps();
      for (const card of board().querySelectorAll("[data-explore-node]")) {
        if (card.dataset.exploreNode === selected()) card.setAttribute("aria-current","step");
        else card.removeAttribute("aria-current");
      }
      return;
    }
    boardKey = key; board().replaceChildren(); board().scrollTop = 0;
    if (!state.graph) return message("请先载入项目。");
    if (aggregate) {
      const buckets = zoomBuckets(ui.visible.nodes, context().index, view.zoom);
      heading("语义缩放 · " + zoom + " · " + buckets.length + " 组");
      message("按当前可见节点聚合。点击进入具体节点，或用下方缩放按钮调整层级。");
      const grid = el("div","explore-grid");
      for (const { node:n, members } of buckets) grid.append(card(n,n.name + " · " + members.length,role(n),()=>{
        view.zoom = 1; select(n.id);
      }));
      board().append(grid); return;
    }
    if (mode() === "flow") return renderFlow();
    if (mode() === "ask") {
      heading(question || "你想了解项目的哪一部分？");
      matches = exploreQuestion(state.graph, question);
      message(question ? "按名称、路径、注释和中英文关键词匹配，最多 12 个。AI 仅在点击后使用下列项目源码。" :
        "例如「用户登录后如何校验权限」「订单保存在哪里」。本地查找无需模型。");
      if (question && !matches.length) message("未找到匹配，请换用具体功能名或符号。");
      for (const n of matches) {
        const row = el("div","explore-match");
        row.append(card(n,n.name,role(n)),btn("查看流程",()=>{ select(n.id); setMode("flow", n.id); path = []; renderBoard(); }));
        board().append(row);
      }
      return;
    }
    if (!node(root)) return message("请在源码导航中选择一个节点，再点击上方分析按钮。");
    if (mode() === "impact") {
      const { rows, truncated } = impact(graphLinks(),root);
      const direct = rows.filter(r=>r.distance===1).length;
      heading("修改影响 · " + node(root).name);
      message("直接 " + direct + " · 间接 " + (rows.length-direct) + " · 测试线索 " + rows.filter(r=>r.test).length +
        " · 仅沿已载入的反向静态关系查找，最多四层。候选和测试命名需核对。" + (truncated ? " 已达深度或数量上限。" : ""));
      if (!rows.length) message("未找到可见的使用者，覆盖不足时可能遗漏影响。");
      for (const row of rows) board().append(card(row.node,
        (row.candidate ? "候选 · " : "") + (row.test ? "测试 · " : "") + row.distance + " 层 · " + row.node.name,
        label(row.edge.kind,EDGE_LABELS) + " → " + node(row.edge.to).name + " · " + row.edge.evidence));
    }
    if (mode() === "trace") {
      heading("数据流 · " + node(root).name);
      message("基于源码片段和调用边的静态线索。参数按位置匹配，无法证明别名、分支、跨线程或运行时取值。");
      if (!field) return message("输入一个参数、局部变量或字段名后开始追踪。");
      const result = traceData(graphLinks(),root,field,body);
      if (result.error) return message(result.error);
      for (const row of result.rows) board().append(card(row.node,row.kind + " · " + row.node.name + " · " +
        (row.extra || row.field),row.evidence));
      if (!result.rows.length) message("当前片段未发现该字段。请核对拼写或载入对应函数。");
      if (result.clipped) message("达到追踪预算，结果仅覆盖部分片段。");
    }
  }
  function install() {
    installHistory();
    $("explore-mode").onchange = () => setMode(mode());
    $("explore-close").onclick = () => { setMode("map"); center(selected()); };
    $("tools-focus").onchange = redraw;
    $("group-add").onclick = () => {
      const name = $("group-name").value.trim(), ids = [...context().ui.graphSelection];
      if (!name || !ids.length) return notify("请先选择节点并填写分组名称。");
      if (groups.some(group => group.name === name || group.ids.some(id => ids.includes(id))))
        return notify("名称重复或节点已有分组，请先调整选区或解散原组。");
      setGroups([...groups,{ name, ids, folded:false, color:colors[$("group-color").selectedIndex] }]);
    };
    $("batch-range").onchange = selectionChanged;
    $("batch-submit").onclick = () => batch(false);
    $("batch-refresh").onclick = () => batch(true);
    $("flow-use-selected").onclick = () => { root = selected(); path = []; boardKey = ""; renderBoard(); };
    $("open-flow-board").onclick = $("flow-use-path").onclick = () => setMode("flow");
    $("impact-start").onclick = () => setMode("impact");
    $("tools-ask").onsubmit = event => {
      event.preventDefault(); question = $("project-question").value.trim(); boardKey = ""; renderBoard();
    };
    $("ask-ai").onclick = () => {
      if (!question || question !== $("project-question").value.trim()) return notify("请先查找并核对将要提交的源码。");
      const ids = matches.filter(n => n.source).map(n=>n.id);
      if (!ids.length) return notify("匹配项没有已解析的项目源码。");
      select(ids[0]); explain("explain", {nodeIds:ids, question});
    };
    $("tools-trace").onsubmit = event => {
      event.preventDefault(); root = selected(); field = $("trace-field").value.trim();
      const source = context().ui.detail?.source, anchor = node(root)?.source;
      body = "";
      if (anchor && source?.available && !source.historical && source.path === anchor.path && source.text && anchor.range?.end) {
        const lines = source.text.split("\n");
        const start = anchor.range.start.line - (source.startLine || 0);
        if (start >= 0 && start < lines.length) body = lines.slice(start,anchor.range.end.line - (source.startLine || 0) + 1).join("\n");
      }
      boardKey = ""; renderBoard();
    };
    board().addEventListener("wheel",event=>{
      if (mode() !== "map" || !event.ctrlKey) return;
      event.preventDefault();
      const view = context().view;
      view.zoom = Math.min(3,Math.max(.01,view.zoom * (event.deltaY < 0 ? 1.25 : .8)));
      change(); redraw();
    },{passive:false});
  }
  return { install, reset, record, recordTab, prepare, decorate, selectionChanged, setMode, role, zoomChanged,
    finish() { lastBand = band(); renderBoard(); },
    density: () => $("node-density").value === "auto" ? (band() === "detail" ? "detail" : "semantic") : $("node-density").value,
    badge: id => badges.get(id),
    dimEdge: edge => focus && (!focus.has(edge.from) || !focus.has(edge.to)),
    reveal(id) {
      const group = badges.get(id);
      if (group?.folded && !context().ui.graphNodes.has(id)) {
        group.folded = false;
        change();
      }
    },
    save: () => encodeGroups(groups),
    restore: filters => { groups = decodeGroups(filters); groupKey = ""; },
    refresh() { boardKey = ""; redraw(); }
  };
}
