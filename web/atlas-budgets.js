/** 分析预算的设置与结果提示；只处理数字和已报告的预算，不读取密钥或自动发起分析。 */
export const ANALYSIS_BUDGET_FIELDS = Object.freeze([
  { key: "maxFiles", id: "config-max-files", label: "最多读取文件", unit: "files", suffix: "个文件", scale: 1, min: 1, max: 50000, recommended: 5000 },
  { key: "maxFileBytes", id: "config-max-file-kib", label: "单文件大小", unit: "bytes", suffix: "KiB", scale: 1024, min: 1024, max: 8388608, recommended: 6291456 },
  { key: "maxTotalBytes", id: "config-max-total-mib", label: "源码总量", unit: "bytes", suffix: "MiB", scale: 1048576, min: 1048576, max: 268435456, recommended: 67108864 },
  { key: "maxNodes", id: "config-max-nodes", label: "最多图节点", unit: "nodes", suffix: "个节点", scale: 1, min: 10, max: 100000, recommended: 25000 },
  { key: "maxEdges", id: "config-max-edges", label: "最多关系", unit: "edges", suffix: "条关系", scale: 1, min: 1, max: 1000000, recommended: 100000 },
  { key: "maxNodeBytes", id: "config-max-node-mib", label: "节点数据", unit: "bytes", suffix: "MiB", scale: 1048576, min: 524288, max: 50331648, recommended: 12582912 },
  { key: "maxEdgeBytes", id: "config-max-edge-mib", label: "关系数据", unit: "bytes", suffix: "MiB", scale: 1048576, min: 262144, max: 33554432, recommended: 2097152 },
  { key: "maxGraphBytes", id: "config-max-graph-mib", label: "关系图总量", unit: "bytes", suffix: "MiB", scale: 1048576, min: 1048576, max: 67108864, recommended: 25165824 }
].map(field => Object.freeze(field)));

export const ANALYSIS_BUDGET_DEFAULTS = Object.freeze(Object.fromEntries(
  ANALYSIS_BUDGET_FIELDS.map(field => [field.key, field.recommended])));
const FIELDS = new Map(ANALYSIS_BUDGET_FIELDS.map(field => [field.key, field]));
const list = value => Array.isArray(value) ? value : [];
const string = value => typeof value === "string" ? value : "";
const positiveInteger = value => Number.isSafeInteger(value) && value > 0;
const own = (value, key) => value != null && Object.hasOwn(value, key);
const fieldElement = (root, field) => root.getElementById ? root.getElementById(field.id) : root.querySelector("#" + field.id);
const formatNumber = value => Number(value).toLocaleString("zh-CN", { maximumFractionDigits: 6 });

export function analysisBudgetDefaults(defaults = {}) {
  return Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
    positiveInteger(defaults?.[field.key]) ? defaults[field.key] : field.recommended]));
}

export function formatAnalysisBudgetValue(key, value) {
  const field = FIELDS.get(key);
  return field && Number.isSafeInteger(value) && value >= 0 ? formatNumber(value / field.scale) + " " + field.suffix : "未记录";
}

/** 仅缺字段时采用推荐值；已有自定义值和旧默认值原样保留。 */
export function fillAnalysisBudgetFields(analysis = {}, root = document, defaults = {}) {
  const recommended = analysisBudgetDefaults(defaults);
  for (const field of ANALYSIS_BUDGET_FIELDS) {
    const input = fieldElement(root, field);
    if (!input) continue;
    const value = own(analysis, field.key) ? analysis[field.key] : recommended[field.key];
    input.value = value == null ? "" : String(Number(value) / field.scale);
    input.min = String(field.min / field.scale);
    input.max = String(field.max / field.scale);
    // 旧配置可能精确到单字节；允许小数单位，避免无编辑保存时悄悄取整。
    input.step = field.scale === 1 ? "1" : "any";
  }
}

/** 只覆盖八项预算，保留 features、exclude、target 等其它分析设置。 */
export function readAnalysisBudgetFields(base = {}, root = document) {
  const analysis = { ...base };
  for (const field of ANALYSIS_BUDGET_FIELDS) {
    const input = fieldElement(root, field);
    const value = input ? String(input.value).trim() : "";
    analysis[field.key] = value === "" ? NaN : Number(value) * field.scale;
  }
  return analysis;
}

/** 返回可直接显示的错误；空字符串表示通过。 */
export function validateAnalysisBudgetFields(analysis) {
  for (const field of ANALYSIS_BUDGET_FIELDS) {
    const value = analysis?.[field.key];
    if (!Number.isSafeInteger(value) || value < field.min || value > field.max) {
      const range = formatNumber(field.min / field.scale) + "–" + formatNumber(field.max / field.scale) + " " + field.suffix;
      return field.label + "需为 " + range + (field.scale === 1 ? "内的整数。" : "，且换算后为完整字节。");
    }
  }
  if (analysis.maxNodeBytes + analysis.maxEdgeBytes > analysis.maxGraphBytes)
    return "节点数据与关系数据的预算之和不能超过关系图总量，请调整这三项预算。";
  return "";
}

const LEGACY_PREFIX = /^(input-limit|file-size-limit|node-limit|edge-limit|graph-byte-limit|graph-json-limit):/;
const LEGACY_DEFAULT = { "file-size-limit": "maxFileBytes", "node-limit": "maxNodes",
  "edge-limit": "maxEdges", "graph-json-limit": "maxGraphBytes" };
// 旧 AnalysisConfig 仅保存这三项；其它字段可能只是 Rust 反序列化时注入的新默认。
const LEGACY_SAVED_FIELDS = new Set(["maxFiles", "maxFileBytes", "maxNodes"]);
function legacyRecordedLimits(text, prefix) {
  const patterns = prefix === "graph-json-limit" ?
    [["maxGraphBytes", /graph reduced to (\d+(?:\.\d+)?) MiB compact JSON/]] :
    prefix === "graph-byte-limit" ? [
      ["maxNodeBytes", /structure has a (\d+(?:\.\d+)?) MiB budget/],
      ["maxEdgeBytes", /relationships a (\d+(?:\.\d+)?) MiB budget/]
    ] : prefix === "input-limit" ? [["maxTotalBytes", /total input capped at (\d+(?:\.\d+)?) MiB/]] : [];
  const recorded = {};
  for (const [key, pattern] of patterns) {
    const match = text.match(pattern), bytes = match ? Number(match[1]) * 1048576 : null;
    if (positiveInteger(bytes)) recorded[key] = bytes;
  }
  return recorded;
}

function legacyBudgetReason(raw) {
  const text = string(raw).trim();
  const match = text.match(LEGACY_PREFIX);
  let code = null;
  if (!match) {
    if (!text.startsWith("LIMIT:")) return null;
    if (/文件超过大小上限|编辑器内容超过大小上限|跳过大文件/.test(text)) code = "maxFileBytes";
    else if (/源码总量/.test(text)) code = "maxTotalBytes";
    else if (!text.includes("目录或文件") && /文件发现达到上限|仅读取前\s*\d+\s*个文件|文件数量达到上限/.test(text)) code = "maxFiles";
    else return null; // 不将目录深度、宿主目录列表限制等冒充可调的这八项预算。
  } else code = LEGACY_DEFAULT[match[1]] || null;
  const explicit = [];
  for (const field of ANALYSIS_BUDGET_FIELDS) {
    const found = text.match(new RegExp("\\b" + field.key + "\\s*=\\s*(\\d+)"));
    if (found) explicit.push({ code: field.key, limit: Number(found[1]) });
  }
  const observed = text.match(/\bobserved\s*(?:>=|=)\s*(\d+)/);
  if (explicit.length) return { text, entries: explicit.map(entry => ({ ...entry,
    ...(observed ? { observed: Number(observed[1]) } : {}) })) };
  const recordedLimits = legacyRecordedLimits(text, match?.[1]);
  return { text, entries: code ? [{ code, ...(recordedLimits[code] ? { limit: recordedLimits[code] } : {}) }] : [],
    generic: match?.[1] || "source-limit", recordedLimits };
}

function structuredBudgetEntries(value) {
  return list(value).filter(entry => {
    const field = FIELDS.get(entry?.code);
    return field && positiveInteger(entry.limit) && (!entry.unit || entry.unit === field.unit);
  }).map(entry => ({ code: entry.code, limit: entry.limit,
    ...(Number.isSafeInteger(entry.observed) && entry.observed >= 0 ? { observed: entry.observed } : {}) }));
}

function budgetDetails(coverage) {
  const raw = [...list(coverage?.limitations), ...list(coverage?.errors)]
    .map(legacyBudgetReason).filter(Boolean);
  const structured = structuredBudgetEntries(coverage?.budgetExceeded);
  const entries = structured.length ? structured : raw.flatMap(reason => reason.entries);
  const merged = new Map();
  for (const entry of entries) {
    const id = entry.code + ":" + (entry.limit || "");
    const previous = merged.get(id);
    merged.set(id, previous ? { ...entry,
      ...(previous.observed != null || entry.observed != null ?
        { observed: Math.max(previous.observed || 0, entry.observed || 0) } : {}) } : entry);
  }
  return { entries: [...merged.values()], reasons: [...new Set(raw.map(reason => reason.text))],
    generic: [...new Set(raw.filter(reason => !reason.entries.length).map(reason => reason.generic))],
    structured: structured.length > 0,
    recordedLimits: structured.length ? {} : Object.assign({}, ...raw.map(reason => reason.recordedLimits)) };
}

/** 严格依据预算证据；普通 truncated、语法错误、exclude 和短摘录限制不触发。 */
export function analysisBudgetNotice(state) {
  const projectId = string(state?.workspace?.config?.projectId || state?.projectId || state?.graph?.project?.id);
  if (!projectId) return null;
  const graph = state?.graph, error = state?.fileAnalysisError || state?.error;
  const errorMessage = string(error?.message);
  const errorEntries = structuredBudgetEntries(error?.budgetExceeded);
  let failure = errorEntries.length ? { entries: errorEntries, reasons: errorMessage ? [errorMessage] : [],
    generic: [], structured: true } : null;
  if (!failure && error?.code === "FILE_ANALYSIS_LIMIT" &&
      !/scope-focus-empty|not supplied|excluded|已被.*排除|没有可展示|没有.*eligible/i.test(errorMessage)) {
    const at = errorMessage.search(/(?:input-limit|file-size-limit|node-limit|edge-limit|graph-byte-limit|graph-json-limit):/);
    const parsed = at >= 0 ? legacyBudgetReason(errorMessage.slice(at)) : null;
    if (parsed) failure = { entries: parsed.entries, reasons: [errorMessage],
      generic: parsed.generic ? [parsed.generic] : [], recordedLimits: parsed.recordedLimits };
    else if (/(?:file-focus-limit|scope-focus-limit):.*(?:exceed|budget|预算|上限)/i.test(errorMessage))
      failure = { entries: [], reasons: [errorMessage], generic: ["scope-budget"] };
  }
  if (state?.status === "loading") return null;
  if (!failure && (["stale", "error", "empty", "disconnected"].includes(state?.status) ||
      graph?.project?.id && graph.project.id !== projectId)) return null;
  const details = failure || budgetDetails(graph?.coverage);
  if (!details.entries.length && !details.reasons.length && !details.generic.length) return null;
  const source = failure ? state?.workspace?.config?.analysis : graph?.config;
  const limits = Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
    (details.structured || LEGACY_SAVED_FIELDS.has(field.key)) && positiveInteger(source?.[field.key]) ? source[field.key] : null]));
  // 旧诊断明确记载的历史预算可显示；同时提到多个预算不能证明它们都触发了限制。
  for (const [key, limit] of Object.entries(details.recordedLimits || {})) if (positiveInteger(limit)) limits[key] = limit;
  // 结构化或 maxX 数字证据中的 limit 是本次实际触发值，优先于配置与旧格式回退。
  for (const entry of details.entries) if (positiveInteger(entry.limit)) limits[entry.code] = entry.limit;
  const entries = details.entries.map(entry => ({ ...entry,
    ...(positiveInteger(entry.limit) ? {} : positiveInteger(limits[entry.code]) ? { limit: limits[entry.code] } : {}) }));
  const identity = [projectId, string(state?.projectRoot || graph?.project?.root), string(graph?.snapshotId),
    failure ? "failure" : "graph", ANALYSIS_BUDGET_FIELDS.map(field => limits[field.key]),
    [...new Set(entries.map(entry => entry.code + ":" + (entry.limit || "")))].sort(), details.generic.slice().sort(),
    failure ? errorMessage : ""];
  return { key: JSON.stringify(identity), projectId, snapshotId: string(graph?.snapshotId),
    entries, limits, reasons: details.reasons, generic: details.generic, failed: Boolean(failure),
    hasGraph: Boolean(graph?.nodes?.length) };
}

/** 同一来源与实际预算只提示一次；进度数量变化、选节点和重复 state 不重新提示。 */
export class AnalysisBudgetNoticeGate {
  constructor() { this.seen = new Set(); this.pending = null; this.current = null; }
  update(state) {
    this.current = analysisBudgetNotice(state);
    this.pending = this.current && !this.seen.has(this.current.key) ? this.current : null;
    return this.current;
  }
  shown(key) {
    this.seen.add(key);
    if (this.seen.size > 100) this.seen.delete(this.seen.values().next().value);
    if (this.pending?.key === key) this.pending = null;
  }
  reset() { this.pending = this.current = null; }
}

function appendText(doc, parent, tag, className, value) {
  const element = doc.createElement(tag);
  if (className) element.className = className;
  element.textContent = value;
  parent.append(element);
  return element;
}

/**
 * root 接线：acceptState/renderAll 后调用 update(state)；onAdjust 打开设置并展开预算区；
 * onRestore 标记设置草稿。模块本身不保存配置、不刷新项目、不调用模型。
 */
export function installAnalysisBudgetUI({ root = document, onAdjust = () => {}, onRestore = () => {},
  canOpen = () => true } = {}) {
  const doc = root.nodeType === 9 ? root : root.ownerDocument;
  const byId = id => root.getElementById ? root.getElementById(id) : root.querySelector("#" + id);
  const dialog = byId("analysis-budget-dialog"), gate = new AnalysisBudgetNoticeGate();
  if (!dialog) throw new Error("缺少 analysis-budget-dialog");
  let active = null, defaults = analysisBudgetDefaults(), disposed = false;
  const cleanup = [];
  const listen = (target, event, handler) => {
    target?.addEventListener(event, handler);
    cleanup.push(() => target?.removeEventListener(event, handler));
  };
  const close = () => {
    active = null;
    if (dialog.open) dialog.close();
  };
  const render = notice => {
    byId("analysis-budget-summary").textContent = notice.failed ?
      "当前预算不足以建立所选范围的完整关系图。可以调整预算后重新分析。" :
      "本次分析已达到预算，当前关系图只包含部分已取得的源码与关系。未显示的内容不代表不存在。";
    const reasons = byId("analysis-budget-reasons");
    reasons.replaceChildren();
    for (const entry of notice.entries) {
      const field = FIELDS.get(entry.code);
      const item = appendText(doc, reasons, "li", "", field.label + "达到预算");
      const actual = (entry.limit ? "本次上限 " + formatAnalysisBudgetValue(entry.code, entry.limit) : "本次上限未记录") +
        (entry.observed != null ? "；已发现或尝试至少 " + formatAnalysisBudgetValue(entry.code, entry.observed) : "");
      appendText(doc, item, "span", "analysis-budget-observed", actual);
    }
    if (!notice.entries.length) appendText(doc, reasons, "li", "", "源码或关系图数据达到本次分析的限制；具体原因见下方记录。");
    const values = byId("analysis-budget-current");
    values.replaceChildren();
    for (const field of ANALYSIS_BUDGET_FIELDS) {
      const row = doc.createElement("div");
      if (notice.entries.some(entry => entry.code === field.key)) row.className = "analysis-budget-reached";
      appendText(doc, row, "dt", "", field.label);
      const value = appendText(doc, row, "dd", "", formatAnalysisBudgetValue(field.key, notice.limits[field.key]));
      if (field.unit === "bytes" && positiveInteger(notice.limits[field.key]))
        value.title = formatNumber(notice.limits[field.key]) + " 字节";
      values.append(row);
    }
    byId("analysis-budget-limits-title").textContent = notice.failed ? "本次使用的配置预算" : "本次分析预算";
    const details = byId("analysis-budget-details");
    details.hidden = !notice.reasons.length;
    details.open = false;
    byId("analysis-budget-raw").textContent = notice.reasons.join("\n\n");
    byId("analysis-budget-continue").textContent = notice.hasGraph ?
      notice.failed ? "继续查看已有结果" : "继续查看部分结果" : "暂时关闭";
  };
  const flush = () => {
    if (disposed || dialog.open || !gate.pending || doc.visibilityState === "hidden" || !canOpen()) return;
    if ([...doc.querySelectorAll("dialog[open]")].some(other => other !== dialog)) return;
    const notice = gate.pending;
    render(notice);
    try { dialog.showModal(); } catch { return; }
    active = notice; gate.shown(notice.key);
    byId("analysis-budget-continue")?.focus({ preventScroll: true });
  };
  listen(byId("close-analysis-budget"), "click", close);
  listen(byId("analysis-budget-continue"), "click", close);
  listen(byId("analysis-budget-adjust"), "click", () => {
    const notice = active;
    close();
    if (notice) onAdjust(notice.entries[0]?.code || null, notice);
  });
  listen(dialog, "cancel", event => { event.preventDefault(); event.stopPropagation(); close(); });
  listen(dialog, "close", () => {
    // 来源更新可同步关闭旧提示并打开新提示；旧 close 事件稍后到达时不能清掉新状态。
    if (dialog.open) return;
    active = null; queueMicrotask(flush);
  });
  listen(byId("restore-analysis-budgets"), "click", event => {
    event.preventDefault();
    fillAnalysisBudgetFields(defaults, root, defaults);
    onRestore({ ...defaults });
  });
  listen(doc, "visibilitychange", flush);
  const Observer = doc.defaultView?.MutationObserver;
  const observer = Observer ? new Observer(flush) : null;
  for (const other of doc.querySelectorAll("dialog")) observer?.observe(other, { attributes: true, attributeFilter: ["open"] });
  return {
    // 即时错误包已结束本次分析；可传第二参 error，随后完整 state 使用同一证据去重。
    update(state, error = null) {
      defaults = analysisBudgetDefaults(state?.analysisBudgetDefaults);
      const notice = gate.update(error ? { ...state, status: "error", fileAnalysisError: error } : state);
      if (dialog.open && active?.key !== notice?.key) close();
      flush();
    },
    reset() { gate.reset(); close(); },
    destroy() {
      disposed = true; observer?.disconnect();
      for (const remove of cleanup) remove();
      gate.reset(); close();
    }
  };
}
