/**
 * 项目架构总览：只读取后端已验证的数据，用 DOM/SVG 自绘，模型不能提供可执行标记。
 * 页面负责发送消息、配置与版本核验；本模块不访问网络、编辑器或项目文件。
 */
import { architectureAdvice } from "./atlas-explore.js";
import { renderMarkdownPreview } from "./atlas-markdown.js";
import { routeGraphEdge } from "./atlas-core.js";

const memory = new WeakMap(), SVG = "http://www.w3.org/2000/svg";
const KIND = "project-architecture";
const text = value => value == null ? "" : String(value);
const list = value => Array.isArray(value) ? value : [];
const element = (tag, className = "", content = "") => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (content !== "") node.textContent = text(content);
  return node;
};
const svg = (tag, attributes = {}, content = "") => {
  const node = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, text(value));
  if (content !== "") node.textContent = text(content);
  return node;
};
function action(name, label, handler, disabled = false) {
  const button = element("button", "architecture-button", label);
  button.type = "button"; button.dataset.overviewAction = name;
  button.disabled = disabled || typeof handler !== "function";
  if (handler) button.addEventListener("click", handler);
  return button;
}
function timeLabel(value, full = false) {
  const raw = text(value), date = new Date(/^\d+$/.test(raw) ? Number(raw) : raw);
  return Number.isFinite(date.valueOf()) ? date.toLocaleString("zh-CN", {
    ...(full ? { year: "numeric", second: "2-digit" } : {}),
    month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit"
  }) : raw || "时间未记录";
}
function shortLine(value, count) {
  const chars = Array.from(text(value));
  return chars.length <= count ? chars.join("") : chars.slice(0, count - 1).join("") + "…";
}
function wrap(value, width, lines) {
  const chars = Array.from(text(value).replace(/\s+/g, " "));
  return Array.from({ length: Math.min(lines, Math.ceil(chars.length / width)) }, (_, i) => {
    const row = chars.slice(i * width, (i + 1) * width).join("");
    return i === lines - 1 && chars.length > (i + 1) * width ? row.slice(0, -1) + "…" : row;
  });
}
function validDiagram(value) {
  if (!value || !Array.isArray(value.modules) || !Array.isArray(value.dependencies) ||
      !value.modules.length || value.modules.length > 16 || value.dependencies.length > 40) return false;
  const ids = new Set();
  for (const node of value.modules) {
    if (!node || !/^[\w-]{1,64}$/.test(node.id) || ids.has(node.id) ||
        typeof node.name !== "string" || typeof node.responsibility !== "string" ||
        ![0, 1, 2].includes(node.layer) || !Array.isArray(node.sourceIds)) return false;
    ids.add(node.id);
  }
  return value.dependencies.every(edge => edge && ids.has(edge.from) && ids.has(edge.to) &&
    edge.from !== edge.to && typeof edge.label === "string" && Array.isArray(edge.sourceIds));
}
function progressText(progress, requestId) {
  const current = progress instanceof Map ? progress.get(requestId) : progress;
  if (typeof current === "string") return current;
  if (!current) return "";
  const value = current[requestId] || current;
  return text(value.text ?? value.raw ?? value.delta ?? value.content ?? value.stream);
}
function trimmedTip(route, distance = 5) {
  const parts = [...route.matchAll(/([MLCQ])([^MLCQ]*)/g)];
  if (parts.length < 2 || parts.at(-1)[1] !== "L") return route;
  const previous = parts.at(-2)[2].trim().split(/[\s,]+/).map(Number);
  const end = parts.at(-1)[2].trim().split(/[\s,]+/).map(Number);
  const dx = end[0] - previous.at(-2), dy = end[1] - previous.at(-1), length = Math.hypot(dx, dy);
  if (!Number.isFinite(length) || length < distance + 1) return route;
  return route.slice(0, parts.at(-1).index) + "L" + (end[0] - dx / length * distance) + " " + (end[1] - dy / length * distance);
}
function drawDiagram(cache, record, detail, local, options, sourceStale) {
  const diagram = cache.diagram, modules = diagram.modules;
  const layers = [0, 1, 2].filter(layer => modules.some(node => node.layer === layer));
  const labels = ["入口与交互", "核心业务", "支撑与基础设施"], positions = new Map();
  const maxRows = Math.max(...layers.map(layer => modules.filter(node => node.layer === layer).length));
  const width = Math.max(320, layers.length * 304 + 36), height = Math.max(260, 84 + maxRows * 122);
  const canvas = svg("svg", { class: "architecture-svg", viewBox: "0 0 " + width + " " + height,
    width, height, role: "group", "aria-label": "AI 生成的当前项目架构图，依赖方向为使用方指向被使用方" });
  const markerId = "atlas-architecture-arrow-" + (++drawDiagram.serial);
  const defs = svg("defs"), marker = svg("marker", {
    id: markerId, viewBox: "0 -3.5 7 7", refX: 7, refY: 0, markerWidth: 7, markerHeight: 7, orient: "auto", class: "architecture-arrow"
  });
  marker.append(svg("path", { d: "M0 -3.5 L7 0 L0 3.5 Z" })); defs.append(marker); canvas.append(defs);
  layers.forEach((layer, column) => {
    const x = 28 + column * 304;
    canvas.append(svg("text", { x, y: 30, class: "architecture-layer-label" }, labels[layer]));
    modules.filter(node => node.layer === layer).forEach((node, row) => {
      positions.set(node.id, { x, y: 52 + row * 122, width: 248, height: 88 });
    });
  });
  const edgeGroup = svg("g", { class: "architecture-connections" });
  const bounds = { left: 0, top: 0, right: width, bottom: height };
  for (const edge of diagram.dependencies) {
    const route = routeGraphEdge(edge, positions);
    if (!route) continue;
    // 贝塞尔在控制点凸包内；把完整路径也计入画布，负坐标旁路不能被 viewBox 裁掉。
    for (const [, , values] of route.matchAll(/([MLCQ])([^MLCQ]*)/g)) {
      const coordinates = values.trim().split(/[\s,]+/).map(Number);
      for (let i = 0; i < coordinates.length; i += 2) {
        bounds.left = Math.min(bounds.left, coordinates[i]); bounds.right = Math.max(bounds.right, coordinates[i]);
        bounds.top = Math.min(bounds.top, coordinates[i + 1]); bounds.bottom = Math.max(bounds.bottom, coordinates[i + 1]);
      }
    }
    const group = svg("g", { class: "architecture-connection", "data-from": edge.from, "data-to": edge.to });
    group.append(svg("title", {}, edge.label),
      svg("path", { d: trimmedTip(route), class: "architecture-edge" }),
      svg("path", { d: route, fill: "none", stroke: "none", "stroke-width": 1.4, "marker-end": "url(#" + markerId + ")" }));
    edgeGroup.append(group);
  }
  // 额外 12px 容纳描边和箭头横向宽度，SVG 尺寸与实际 bounds 一致，仍由外层滚动。
  const canvasWidth = bounds.right - bounds.left + 24, canvasHeight = bounds.bottom - bounds.top + 24;
  canvas.setAttribute("viewBox", [bounds.left - 12, bounds.top - 12, canvasWidth, canvasHeight].join(" "));
  canvas.setAttribute("width", canvasWidth); canvas.setAttribute("height", canvasHeight);
  canvas.append(edgeGroup);
  const nodeGroup = svg("g", { class: "architecture-modules" }); canvas.append(nodeGroup);
  const select = id => {
    if (local.selected !== id) local.openEvidence = new Set();
    local.selected = id;
    for (const node of nodeGroup.children) {
      const selected = node.dataset.architectureModule === id;
      node.classList.toggle("selected", selected);
      node.setAttribute("aria-pressed", text(selected));
    }
    for (const edge of edgeGroup.children)
      edge.classList.toggle("related", edge.dataset.from === id || edge.dataset.to === id);
    const module = modules.find(node => node.id === id);
    renderEvidence(detail, module, cache, record, options, sourceStale, local);
  };
  for (const node of modules) {
    const box = positions.get(node.id), group = svg("g", {
      class: "architecture-module", transform: "translate(" + box.x + " " + box.y + ")",
      tabindex: 0, role: "button", "aria-label": node.name + "：" + node.responsibility,
      "data-architecture-module": node.id, "aria-pressed": "false"
    });
    // 216px 正文区按全角字预留：标题 15×14px，职责每行 19×11px；完整内容留在 title 与详情。
    group.append(svg("title", {}, node.name + "\n" + node.responsibility),
      svg("rect", { width: box.width, height: box.height, rx: 5 }),
      svg("text", { x: 16, y: 26, class: "architecture-module-title" }, shortLine(node.name, 15)));
    wrap(node.responsibility, 19, 2).forEach((line, index) =>
      group.append(svg("text", { x: 16, y: 49 + index * 18, class: "architecture-module-role" }, line)));
    group.addEventListener("click", () => select(node.id));
    group.addEventListener("keydown", event => {
      if (event.key === "Enter" || event.key === " ") { event.preventDefault(); select(node.id); }
    });
    nodeGroup.append(group);
  }
  select(modules.some(node => node.id === local.selected) ? local.selected : modules[0].id);
  return canvas;
}
drawDiagram.serial = 0;

function renderEvidence(container, module, cache, record, options, sourceStale, local) {
  container.replaceChildren();
  container.dataset.overviewEvidence = module.id;
  const heading = element("div", "architecture-detail-heading");
  heading.append(element("h3", "", module.name), element("span", "architecture-muted", "职责与源码依据"));
  container.append(heading, element("p", "architecture-responsibility", module.responsibility));
  const dependencies = cache.diagram.dependencies.filter(edge => edge.from === module.id || edge.to === module.id);
  if (dependencies.length) {
    const items = element("ul", "architecture-dependencies");
    for (const edge of dependencies) {
      const target = cache.diagram.modules.find(node => node.id === (edge.from === module.id ? edge.to : edge.from));
      items.append(element("li", "", (edge.from === module.id ? "依赖 " : "被 ") + target.name +
        (edge.from === module.id ? "：" : " 使用：") + edge.label));
    }
    container.append(items);
  }
  const sources = element("div", "architecture-evidence-list");
  for (const id of module.sourceIds) {
    const evidence = list(cache.evidence).find(item => item.sourceId === id);
    const anchor = evidence && list(record.anchors)[evidence.anchorIndex];
    if (!anchor) continue;
    const entry = element("details", "architecture-source"), summary = element("summary");
    entry.dataset.architectureSource = id;
    entry.open = local.openEvidence?.has(id) || false;
    entry.addEventListener("toggle", () => {
      // 旧 DOM 的异步 toggle 不能改写新缓存或另一个模块的阅读状态。
      if (!entry.isConnected || local.recordId !== record.id || local.selected !== module.id) return;
      if (entry.open) local.openEvidence.add(id); else local.openEvidence.delete(id);
    });
    summary.append(element("span", "architecture-source-path", anchor.path),
      element("span", "architecture-muted", "L" + ((Number(anchor.range?.start?.line) || 0) + 1)));
    entry.append(summary);
    const sourceBody = element("div", "architecture-source-body");
    sourceBody.append(element("p", "architecture-muted", (anchor.package?.name || "") + " " +
      (anchor.package?.version || "") + " · 源码版本 " + text(anchor.contentHash).slice(0, 10)));
    const preview = element("pre", "architecture-source-excerpt", text(anchor.excerpt).slice(0, 8192));
    sourceBody.append(preview);
    const locate = action("source", "在地图中查看", () => options.onSelectSource?.({
      nodeId: evidence.nodeId, sourceId: id, anchor, stale: sourceStale
    }), !options.connected || sourceStale);
    locate.title = sourceStale ? "当前尚未加载匹配的源码版本，暂不能定位；这里仍保留原版本证据。" : "只在 Atlas 中预览对应源码";
    sourceBody.append(locate); entry.append(sourceBody); sources.append(entry);
  }
  container.append(sources);
}

const FOCUSABLE = "[data-overview-action], [data-architecture-module], .architecture-source > summary, .architecture-explanation > summary";
function focusKey(node, recordId) {
  const source = node.closest("[data-architecture-source]");
  if (source) return JSON.stringify(["source", recordId, node.closest("[data-overview-evidence]")?.dataset.overviewEvidence,
    source.dataset.architectureSource, node.dataset.overviewAction || "summary"]);
  if (node.dataset.architectureModule) return JSON.stringify(["module", recordId, node.dataset.architectureModule]);
  if (node.matches(".architecture-explanation > summary")) return JSON.stringify(["explanation", recordId]);
  if (node.dataset.overviewDismissKey) return JSON.stringify(["failure", node.dataset.overviewDismissKey]);
  if (node.dataset.overviewAction) return JSON.stringify(["action",
    node.closest("[data-overview-request]")?.dataset.overviewRequest || "", node.dataset.overviewAction]);
  return null;
}
function preserveFocus(container, local, projectId, recordId) {
  const active = container.ownerDocument.activeElement;
  const key = local.projectId === projectId && container.contains(active) ? focusKey(active, local.recordId) : null;
  return () => {
    if (!key) return;
    const target = [...container.querySelectorAll(FOCUSABLE)].find(node => focusKey(node, recordId) === key);
    // 仅恢复仍然存在且可操作的同一语义控件；旧请求终止、换项目或缓存后不跳到其它操作。
    if (target && !target.disabled && target.getClientRects().length) target.focus({ preventScroll: true });
  };
}

export function renderProjectOverview(container, options = {}) {
  if (!container) return;
  const state = options.state || {}, workspace = state.workspace || {}, meta = state.overview || {};
  const projectId = workspace.config?.projectId || state.projectId || state.graph?.project?.id;
  const records = list(workspace.analyses).filter(record => record.kind === KIND &&
    ["saved", "historical"].includes(record.status) && record.overview?.projectId === projectId);
  const record = records.find(record => record.id === meta.analysisId) || records.at(-1);
  const cache = record?.overview, usable = Boolean(cache && validDiagram(cache.diagram));
  const request = list(workspace.requests).find(request => request.id === meta.requestId && request.kind === KIND &&
    request.projectId === projectId) || list(workspace.requests).filter(request => request.kind === KIND && request.projectId === projectId).at(-1);
  const pending = request && ["pending", "streaming"].includes(request.status);
  const permission = request?.status === "pending" && Boolean(request.apiAuthorization);
  const staleReasons = list(meta.staleReasons);
  const sourceStale = staleReasons.includes("source") || Boolean(cache && cache.graphSnapshotId !== state.graph?.snapshotId);
  options.onTourModules?.(usable && !sourceStale && !staleReasons.length && record.status === "saved"
    ? cache.diagram.modules : []);
  const configured = meta.configReady === true;
  const busy = Boolean(options.busy || pending);
  let local = memory.get(container);
  if (!local) { local = { dismissedFailures: new Set() }; memory.set(container, local); }
  const restoreFocus = preserveFocus(container, local, projectId, record?.id);
  local.projectId = projectId;
  if (local.streamRequestId !== request?.id) { local.streamRequestId = request?.id; local.streamOpen = true; }
  if (local.recordId !== record?.id) {
    local.recordId = record?.id; local.selected = null;
    local.scroll = { left: 0, top: 0 }; local.openEvidence = new Set(); local.explanationOpen = false;
  } else {
    // 流式进度只更新任务状态；同一份旧缓存仍应能横滚、展开证据并持续阅读。
    const previousViewport = container.querySelector("[data-overview-diagram]");
    if (previousViewport) local.scroll = { left: previousViewport.scrollLeft, top: previousViewport.scrollTop };
    local.openEvidence = new Set([...container.querySelectorAll("[data-architecture-source][open]")]
      .map(node => node.dataset.architectureSource));
    const previousExplanation = container.querySelector(".architecture-explanation");
    if (previousExplanation) local.explanationOpen = previousExplanation.open;
    const previousStream = container.querySelector("[data-overview-stream]");
    if (previousStream) local.streamOpen = previousStream.open;
  }
  container.classList.add("atlas-overview"); container.replaceChildren();

  const toolbar = element("div", "architecture-toolbar"), title = element("div", "architecture-heading");
  title.append(element("h2", "", "当前项目架构图"),
    element("p", "architecture-muted", "主要模块、职责边界与依赖方向"));
  const controls = element("div", "architecture-controls");
  if (!configured) controls.append(action("configure", "配置模型", options.onConfigure, !options.connected));
  const generate = action("generate", usable ? "刷新架构图" : "生成架构图", options.onGenerate,
    !options.connected || !configured || busy || !state.graph?.nodes?.length);
  generate.classList.add("architecture-primary");
  controls.append(generate); toolbar.append(title, controls); container.append(toolbar);

  if (!configured) {
    const note = element("p", "architecture-notice");
    note.dataset.overviewConfiguration = "";
    note.textContent = text(meta.configurationMessage) ||
      "请先配置 Atlas 工具自己的 API 地址、模型和密钥。项目架构图使用该 API；节点解读仍可使用 IDE Agent。";
    container.append(note);
  }
  if (pending) {
    const task = element("div", "architecture-task"); task.dataset.overviewRequest = request.id;
    task.setAttribute("role", "status");
    const streamed = progressText(options.progress, request.id);
    const received = streamed.length;
    task.append(element("strong", "", permission ? "等待网络授权" : "正在流式生成项目架构"),
      element("p", "architecture-muted", permission ?
        "请求尚未发送。点击 IDE 底部状态栏的“Atlas：授权并继续”，确认模型域名权限。" :
        received ? "已流式接收 " + received.toLocaleString("zh-CN") + " 个字符。实时输出仅供预览，完成校验后再生成架构图。" :
          "已请求模型流式输出，正在等待首段内容；已有架构图仍可查看。"));
    if (!permission) {
      const live = element("details", "architecture-live"), summary = element("summary", "", "Agent 实时输出");
      live.dataset.overviewStream = "";
      live.open = local.streamOpen !== false;
      const preview = element("pre", "architecture-live-text", received ? streamed.slice(-24000) : "等待模型返回内容…");
      preview.dataset.overviewStreamText = "";
      live.append(summary, preview); task.append(live);
    }
    const actions = element("div", "architecture-task-actions");
    if (permission) {
      actions.append(action("authorize", "通知中心", () => options.onAuthorize?.(request.id), !options.connected),
        action("resend-authorization", "重发通知", () => options.onResendAuthorization?.(request.id), !options.connected),
        action("permissions", "插件权限", options.onPermissions, !options.connected));
      task.append(element("p", "architecture-muted", "也可在 IDE 动作搜索执行“Atlas：授权并继续 AI 解读”。"));
    }
    actions.append(action("cancel", "取消生成", () => options.onCancel?.(request.id), !options.connected));
    task.append(actions); container.append(task);
  } else if (request && ["failed", "cancelled"].includes(request.status)) {
    // 失败记录仍持久保存；只在当前页面记住这条真实任务/错误的关闭状态。
    // 使用请求自己的快照，避免重新分析源码后又弹出同一个旧失败。
    const failureKey = JSON.stringify([text(projectId), text(state.projectRoot || state.graph?.project?.root),
      text(request.id), text(request.createdAt), text(request.graphSnapshotId), request.status, text(request.error)]);
    if (!local.dismissedFailures.has(failureKey)) {
      const failed = request.status === "failed";
      const message = element("div", "architecture-notice architecture-failure" + (failed ? " architecture-error" : ""));
      message.dataset.overviewFailure = "";
      const copy = element("p", "architecture-failure-message");
      const rawTime = text(request.createdAt), date = new Date(/^\d+$/.test(rawTime) ? Number(rawTime) : rawTime);
      const when = element("time", "architecture-muted", "请求时间：" + timeLabel(rawTime, true));
      if (Number.isFinite(date.valueOf())) when.dateTime = date.toISOString();
      copy.append(element("strong", "", failed ? "上次生成失败" : "上次生成已取消"),
        document.createTextNode(" · "), when, element("br"),
        element("span", "", (failed ? text(request.error) || "未记录具体错误。" : "此请求已停止。") +
          (usable ? " 上次保存的架构图已保留。" : "")));
      if (request.graphSnapshotId && state.graph?.snapshotId && request.graphSnapshotId !== state.graph.snapshotId) {
        const history = element("span", "architecture-muted", "此记录属于此前源码图；当前源码图已更新，可重新生成架构图。");
        history.dataset.overviewFailureHistorical = "";
        copy.append(element("br"), history);
      }
      if (failed) copy.append(element("br"), element("span", "architecture-muted", architectureAdvice(text(request.error))));
      message.append(copy);
      const dismiss = action("dismiss-failure", "×", () => {
        local.dismissedFailures.add(failureKey);
        const focused = container.ownerDocument.activeElement === dismiss;
        message.remove();
        if (focused) {
          const next = container.querySelector(".architecture-controls button:not(:disabled)") ||
            container.querySelector('[data-architecture-module][aria-pressed="true"]') || title.querySelector("h2");
          if (next?.tagName === "H2") next.tabIndex = -1;
          next?.focus({ preventScroll: true });
        }
      });
      dismiss.classList.add("architecture-dismiss");
      dismiss.dataset.overviewDismissKey = failureKey;
      dismiss.setAttribute("aria-label", failed ? "关闭架构生成错误提示" : "关闭架构生成取消提示");
      dismiss.title = "关闭此提示";
      message.append(dismiss); container.append(message);
    }
  }

  if (!usable) {
    const empty = element("div", "architecture-empty");
    empty.dataset.overviewEmpty = "";
    empty.append(element("h3", "", cache ? "架构缓存无法显示" : "从项目结构开始理解代码"),
      element("p", "", cache ? "已保留原记录，请刷新架构图重新生成可验证的结构。" :
        "Atlas 模型将按职责组织模块，说明主要依赖，并为每个结论附上源码依据。"));
    if (!configured) empty.append(action("configure-empty", "配置模型", options.onConfigure, !options.connected));
    if (options.onLocalDiagram) {
      const localView = element("section", "architecture-local");
      localView.hidden = true;
      const toggle = action("local", "查看本地依赖", () => {
        localView.hidden = !localView.hidden;
        toggle.textContent = localView.hidden ? "查看本地依赖" : "收起本地依赖";
        toggle.setAttribute("aria-expanded", String(!localView.hidden));
        if (!localView.hidden) options.onLocalDiagram(localView);
      });
      toggle.setAttribute("aria-expanded","false");
      empty.append(toggle,localView);
    }
    container.append(empty);
    restoreFocus();
    return;
  }

  const caption = element("div", "architecture-caption");
  caption.dataset.overviewCache = record.id;
  caption.append(element("strong", "", record.title), element("span", "", "AI 推断 · 待核对"),
    element("time", "", timeLabel(cache.generatedAt || record.createdAt)));
  container.append(caption);
  if (sourceStale || staleReasons.includes("configuration")) {
    const catalog = state.analysisMode === "on-demand" && state.status === "catalog";
    const notice = element("p", "architecture-notice", catalog ?
      "当前仅载入目录，尚未核对源码；显示上次保存的架构图。" +
        (staleReasons.includes("configuration") ? " API 配置与上次生成时不同。" : "") :
      "当前尚未加载匹配的源码版本或 API 配置；显示上次保存的架构图，明确刷新后可更新。");
    notice.dataset.overviewStale = ""; container.append(notice);
  }
  const coverage = cache.coverage || {};
  const coverageNode = element("div", "architecture-coverage");
  coverageNode.dataset.overviewCoverage = "";
  coverageNode.append(element("span", coverage.truncated || coverage.sampled || coverage.priorityScope ? "architecture-partial" : "",
    coverage.truncated || coverage.sampled || coverage.priorityScope ? "部分证据" : "当前已分析证据"),
    element("span", "", "静态覆盖 " + (coverage.filesAnalyzed || 0) + " / " + (coverage.filesDiscovered || 0) +
      " 个输入文件 · AI 取证 " + (coverage.evidenceFiles || 0) + " / " + (coverage.sourceFiles || 0) + " 个可取证源码文件"),
    element("span", "", "AI 取证的分母仅统计生成时已解析的可取证源码文件。AI 只使用有限源码摘录；未解析源码不在本次证据中。"));
  if (coverage.priorityScope) coverageNode.append(element("span", "", "优先分析范围：" + coverage.priorityScope));
  container.append(coverageNode);

  const detail = element("section", "architecture-detail");
  const viewport = element("div", "architecture-viewport"); viewport.dataset.overviewDiagram = "";
  viewport.append(drawDiagram(cache, record, detail, local, options, sourceStale));
  container.append(viewport, element("p", "architecture-legend", "箭头：使用方 → 被使用方。选择模块查看职责、依赖和原版本源码证据。"), detail);
  viewport.scrollLeft = local.scroll?.left || 0; viewport.scrollTop = local.scroll?.top || 0;
  const explanation = element("details", "architecture-explanation"), summary = element("summary", "", "架构说明与覆盖局限");
  explanation.open = Boolean(local.explanationOpen);
  explanation.append(summary);
  if (record.markdown) explanation.append(renderMarkdownPreview(text(record.markdown).slice(0, 16000)));
  for (const limitation of list(coverage.limitations).slice(0, 12))
    explanation.append(element("p", "architecture-muted", limitation));
  container.append(explanation);
  restoreFocus();
}
