/** 分析预算的设置与结果提示；只处理数字和已报告的预算，不读取密钥或自动发起分析。 */
export const ANALYSIS_BUDGET_FIELDS = Object.freeze([
  { key: "maxFiles", id: "config-max-files", label: "最多读取文件", unit: "files", suffix: "个文件", scale: 1, min: 1, max: 100000, recommended: 100000 },
  { key: "maxFileBytes", id: "config-max-file-kib", label: "单文件大小", unit: "bytes", suffix: "KiB", scale: 1024, min: 1024, max: 8388608, recommended: 4194304 },
  { key: "maxTotalBytes", id: "config-max-total-mib", label: "源码总量", unit: "bytes", suffix: "MiB", scale: 1048576, min: 1048576, max: 1073741824, recommended: 536870912 },
  { key: "maxNodes", id: "config-max-nodes", label: "最多图节点", unit: "nodes", suffix: "个节点", scale: 1, min: 10, max: 500000, recommended: 500000 },
  { key: "maxEdges", id: "config-max-edges", label: "最多关系", unit: "edges", suffix: "条关系", scale: 1, min: 1, max: 2000000, recommended: 2000000 },
  { key: "maxNodeBytes", id: "config-max-node-mib", label: "节点数据", unit: "bytes", suffix: "MiB", scale: 1048576, min: 524288, max: 629145600, recommended: 268435456 },
  { key: "maxEdgeBytes", id: "config-max-edge-mib", label: "关系数据", unit: "bytes", suffix: "MiB", scale: 1048576, min: 262144, max: 524288000, recommended: 268435456 },
  { key: "maxGraphBytes", id: "config-max-graph-mib", label: "关系图总量", unit: "bytes", suffix: "MiB", scale: 1048576, min: 1048576, max: 1610612736, recommended: 805306368 }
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

function budgetDetails(coverage, archivedPreview = false) {
  const raw = [...list(coverage?.limitations), ...list(coverage?.errors)]
    .filter(line => !archivedPreview || !/^(node-limit|edge-limit|graph-byte-limit|graph-json-limit):/.test(string(line).trim()))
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

function savedAnalysisBudgetLimits(state) {
  const analysis = state?.workspace?.config?.analysis;
  const defaults = analysisBudgetDefaults(state?.analysisBudgetDefaults);
  return Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
    analysis ? own(analysis, field.key) ?
      positiveInteger(analysis[field.key]) ? analysis[field.key] : null : defaults[field.key] : null]));
}

const normalizedRoot = value => {
  const root = string(value).replace(/\\/g, "/").replace(/\/+$/, "");
  return /^[A-Za-z]:\//.test(root) ? root.toLowerCase() : root;
};

/** 累计归档与工作图分别绑定；迟到的任务或其它项目摘要不能充当当前用量。 */
export function analysisArchiveBudget(state) {
  const archive = state?.analysisArchive, graph = state?.graph, task = state?.analysisTask;
  const projectId = string(state?.workspace?.config?.projectId || state?.projectId || graph?.project?.id);
  const root = normalizedRoot(state?.projectRoot || graph?.project?.root);
  if (!archive || !projectId || archive.projectId !== projectId || graph?.project?.id !== projectId ||
      !root || normalizedRoot(archive.projectRoot) !== root ||
      !string(graph?.snapshotId) || archive.workingSnapshotId !== graph.snapshotId ||
      !string(archive.runId) || !string(archive.snapshotId) || !positiveInteger(archive.generation) ||
      !Number.isSafeInteger(archive.completed) || archive.completed < 0 ||
      !Number.isSafeInteger(archive.total) || archive.total < archive.completed ||
      (archive.retainedFiles !== undefined && (!Number.isSafeInteger(archive.retainedFiles) ||
        archive.retainedFiles < 0 || archive.retainedFiles > archive.completed))) return null;
  const boundTask = string(task?.id) && archive.taskId === task.id;
  const activeTask = ["queued", "running", "cancelling"].includes(task?.status);
  if (!boundTask && (archive.loadedForReading !== true || activeTask)) return null;
  return { ...archive,
    usage: Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
      Number.isSafeInteger(archive.usage?.[field.key]) && archive.usage[field.key] >= 0 ? archive.usage[field.key] : null])),
    limits: Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
      positiveInteger(archive.limits?.[field.key]) ? archive.limits[field.key] : null])) };
}

/** 用量只接受宿主随当前快照记录的实际值，不从上限、尝试下界或附加目录节点推算。 */
export function analysisBudgetUsage(state, useArchive = true) {
  const archive = useArchive ? analysisArchiveBudget(state) : null;
  if (archive) return archive.usage;
  const unknown = Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key, null]));
  const projectId = string(state?.workspace?.config?.projectId || state?.projectId || state?.graph?.project?.id);
  const snapshotId = string(state?.graph?.snapshotId), usage = state?.analysisUsage;
  if (!projectId || !snapshotId || usage?.projectId !== projectId || usage.snapshotId !== snapshotId ||
      state?.graph?.project?.id && state.graph.project.id !== projectId) return unknown;
  return Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
    Number.isSafeInteger(usage.values?.[field.key]) && usage.values[field.key] >= 0 ? usage.values[field.key] : null]));
}

/** 严格依据预算证据；普通 truncated、语法错误、exclude 和短摘录限制不触发。 */
export function analysisBudgetNotice(state) {
  const projectId = string(state?.workspace?.config?.projectId || state?.projectId || state?.graph?.project?.id);
  if (!projectId) return null;
  const graph = state?.graph, error = state?.fileAnalysisError || state?.error, task = state?.analysisTask;
  const archive = analysisArchiveBudget(state);
  const scope = state?.analysisMode === "scope", taskLimits = Array.isArray(task?.result?.budgetExceeded) ? task.result.budgetExceeded : [];
  const scopeStopped = scope && task?.mode === "scope" && task.status === "cancelled" && task.reason === "budget-limit" && taskLimits.length > 0;
  const fullStopped = task?.mode === "full" && task.status === "cancelled" && task.reason === "budget-limit" && taskLimits.length > 0;
  const archiveStopped = Boolean(archive && archive.taskId === task?.id && task?.status === "cancelled" && task.reason === "budget-limit" && taskLimits.length > 0);
  const workingStopped = Boolean(archive && archive.taskId === task?.id && task?.status === "cancelled" &&
    task.reason === "working-set-limit" && taskLimits.length > 0);
  const taskStopped = scopeStopped || fullStopped || archiveStopped || workingStopped;
  // 全项目工作图只是归档的阅读窗口。表格使用同一任务的累计读数；
  // 窗口触限仍单独保留在 entries，不能拿累计用量去比较单批上限。
  const cumulativeArchive = archive?.taskId === task?.id &&
    (taskStopped || state?.analysisMode === "full" && task?.mode === "full" ||
      task?.mode === "scope" && task.status === "completed" && !archive?.loadedForReading) ? archive : null;
  const archivedWindow = Boolean(cumulativeArchive && !scopeStopped && !fullStopped && !archiveStopped);
  const unknownEntries = taskStopped ? taskLimits.filter(entry => entry && typeof entry.code === "string" && !FIELDS.has(entry.code)) : [];
  const scopeDetails = taskStopped ? { entries: structuredBudgetEntries(taskLimits), structured: true,
    generic: unknownEntries.map(entry => entry.code), reasons: [
      (scopeStopped ? "目录任务" : "项目归档任务") + (workingStopped ?
        "因内部工作窗口停止；被拒批次未纳入，累计归档用量与本批触限观测量分别记录。" :
        "因预算停止；被拒批次未纳入，下面的实际使用量只对应已保留的累计结果。"),
      JSON.stringify({ taskId: task.id, scope: task.scope, result: task.result }, null, 2)] } : null;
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
  if (state?.status === "loading" || !failure && state?.analysisProgress && !taskStopped) return null;
  if (!failure && (["stale", "error", "empty", "disconnected"].includes(state?.status) ||
      graph?.project?.id && graph.project.id !== projectId)) return null;
  // Completed archive previews may retain historical compaction diagnostics in old caches.
  // Only a bound archive with explicit empty current evidence can supersede those graph limits.
  const archivedPreview = archivedWindow && task?.status === "completed" && !failure && !taskStopped &&
    cumulativeArchive.completed === cumulativeArchive.total && task.result?.completed === cumulativeArchive.completed &&
    task.result?.total === cumulativeArchive.total && !taskLimits.length &&
    Array.isArray(graph?.coverage?.budgetExceeded) && graph.coverage.budgetExceeded.length === 0;
  const details = failure || scopeDetails || budgetDetails(graph?.coverage, archivedPreview);
  if (!details.entries.length && !details.reasons.length && !details.generic.length) return null;
  // 失败回包可能晚于设置修改；未随错误记录的预算不能用当前配置冒充本次实际值。
  const source = failure ? error?.analysisConfig || error?.config :
    taskStopped && !task.result.completed ? null : fullStopped ? cumulativeArchive?.limits :
      !archivedWindow && cumulativeArchive ? cumulativeArchive.limits : graph?.config;
  const triggerLimits = Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field => [field.key,
    (details.structured || LEGACY_SAVED_FIELDS.has(field.key)) && positiveInteger(source?.[field.key]) ? source[field.key] : null]));
  // 旧诊断明确记载的历史预算可显示；同时提到多个预算不能证明它们都触发了限制。
  for (const [key, limit] of Object.entries(details.recordedLimits || {})) if (positiveInteger(limit)) triggerLimits[key] = limit;
  // 结构化或 maxX 数字证据中的 limit 是本次实际触发值，优先于配置与旧格式回退。
  for (const entry of details.entries) if (positiveInteger(entry.limit)) triggerLimits[entry.code] = entry.limit;
  const entries = details.entries.map(entry => ({ ...entry,
    ...(positiveInteger(entry.limit) ? {} : positiveInteger(triggerLimits[entry.code]) ? { limit: triggerLimits[entry.code] } : {}) }));
  const limits = archivedWindow && !failure ? cumulativeArchive.limits : triggerLimits;
  const workingWindow = Boolean(archivedWindow && !failure && (workingStopped || entries.some(entry =>
    positiveInteger(entry.limit) && positiveInteger(cumulativeArchive.limits[entry.code]) &&
    entry.limit < cumulativeArchive.limits[entry.code])));
  const identity = [projectId, string(state?.projectRoot || graph?.project?.root), string(graph?.snapshotId),
    failure ? "failure" : taskStopped ? "task-stop:" + task.id : "graph", archive?.snapshotId || "", ANALYSIS_BUDGET_FIELDS.map(field => limits[field.key]),
    [...new Set(entries.map(entry => entry.code + ":" + (entry.limit || "")))].sort(), details.generic.slice().sort(),
    failure ? errorMessage : ""];
  const onDemand = ["on-demand", "scope"].includes(state?.analysisMode), demandBudget = state?.activeAnalysisConfig;
  // 按需有效上限未知时仍显示未知，不能把较高的全项目设置填入按需上限。
  const savedLimits = onDemand && !scope && !taskStopped ? Object.fromEntries(ANALYSIS_BUDGET_FIELDS.map(field =>
    [field.key, positiveInteger(demandBudget?.[field.key]) ? demandBudget[field.key] : null])) : savedAnalysisBudgetLimits(state);
  // 失败可能保留此前图；其 usage 不能冒充本次失败范围的实际使用量。
  const usage = failure || taskStopped && (!task.result.completed || fullStopped && !cumulativeArchive) ?
    analysisBudgetUsage(null) : analysisBudgetUsage(state, Boolean(cumulativeArchive));
  const changedFields = ANALYSIS_BUDGET_FIELDS.filter(field =>
    positiveInteger(limits[field.key]) && positiveInteger(savedLimits[field.key]) &&
    limits[field.key] !== savedLimits[field.key]).map(field => field.key);
  // 只有全部已知触发项都已提高才停止自动弹旧提示；未改上限和不明确的限制仍需提示。
  const superseded = !failure && !workingWindow && changedFields.length > 0 && entries.length > 0 &&
    details.generic.length === 0 && entries.every(entry =>
      positiveInteger(entry.limit) && positiveInteger(savedLimits[entry.code]) &&
      savedLimits[entry.code] > entry.limit);
  return { key: JSON.stringify(identity), projectId, projectRoot: string(state?.projectRoot || graph?.project?.root), snapshotId: string(graph?.snapshotId),
    entries, usage, limits, savedLimits, changedFields, settingsChanged: changedFields.length > 0, superseded,
    onDemand, scope, scopeStopped, taskStopped, workingWindow,
    archived: Boolean(cumulativeArchive && !failure), triggerLimits, unknownEntries,
    reasons: details.reasons, generic: details.generic, failed: Boolean(failure),
    hasGraph: Boolean(graph?.nodes?.length) };
}

/** 按需结果通过持续提示提供详情；全量结果仍按来源去重自动提示。 */
export class AnalysisBudgetNoticeGate {
  constructor() { this.seen = new Set(); this.pending = null; this.current = null; }
  update(state) {
    this.current = analysisBudgetNotice(state);
    this.pending = this.current && !this.current.onDemand && !this.current.superseded && !this.seen.has(this.current.key) ? this.current : null;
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
  const guidance = dialog.querySelector?.("p.help-text"), defaultGuidance = guidance?.textContent;
  let active = null, manuallyOpened = false, currentNotice = null, lastState = null;
  let defaults = analysisBudgetDefaults(), disposed = false;
  const cleanup = [];
  const listen = (target, event, handler) => {
    target?.addEventListener(event, handler);
    cleanup.push(() => target?.removeEventListener(event, handler));
  };
  const close = () => {
    active = null; manuallyOpened = false;
    if (dialog.open) dialog.close();
  };
  const render = notice => {
    const title = byId("analysis-budget-title");
    if (title) title.textContent = notice.workingWindow ? "本批工作窗口达到上限" : "分析达到预算上限";
    const summary = notice.workingWindow ?
      "本次提示对应内部工作窗口。下表按已保留归档累计，累计用量和累计上限属于同一范围；触发时的观测量单独列出。" : notice.taskStopped ?
      "分析任务尝试后续批次时达到限制，该批次未纳入。实际使用量仅对应已经保留的累计结果，触发时的尝试下界不等于使用量。" : notice.failed ?
      "本次分析在已报告的限制处停止。上限是配置值，实际使用量仅显示宿主记录，缺少记录时显示“未记录”。" :
      "本次达到下列已报告的上限，当前结果为部分覆盖。未显示的内容不代表不存在。实际使用量仅显示已记录值。";
    byId("analysis-budget-summary").textContent = summary + (notice.archived ?
      " 用量按已提交的分片归档累计，当前画布只加载其中的阅读范围。" : notice.scope ?
      " 当前为显式目录任务：使用已保存的累计预算，图用量不含附加目录清单。" : notice.onDemand ?
      " 当前为按需范围分析：用量对应本次有效输入和解析片段，图数据不含附加目录清单。" : "") + (notice.settingsChanged ?
      notice.superseded ? " 此前触发项的预算已提高；当前仍是旧图，重新分析后才使用当前的新预算。" :
        " 当前设置与该图使用的预算不同；重新分析后应用新设置，并需核对尚未调高的触发项。" : "");
    const reasons = byId("analysis-budget-reasons");
    reasons.replaceChildren();
    for (const entry of notice.entries) {
      const field = FIELDS.get(entry.code);
      const item = appendText(doc, reasons, "li", "", field.label + (notice.workingWindow ? "达到本批工作窗口上限" : "达到预算"));
      const actual = (entry.limit ? (notice.workingWindow ? "本批上限 " : "本次上限 ") +
        formatAnalysisBudgetValue(entry.code, entry.limit) : "本次上限未记录") +
        (entry.observed != null ? "；触发时已发现或尝试至少 " + formatAnalysisBudgetValue(entry.code, entry.observed) + "（不代表最终保留用量）" : "；触发时观测量未记录");
      appendText(doc, item, "span", "analysis-budget-observed", actual);
    }
    for (const entry of notice.unknownEntries || []) {
      const suffix = entry.unit === "bytes" ? " 字节" : "";
      appendText(doc, reasons, "li", "", entry.code + "：已报告上限 " + entry.limit + suffix +
        (entry.observed != null ? "；发现或尝试至少 " + entry.observed + suffix : "") + "；该批次未纳入。");
    }
    if (!notice.entries.length && !notice.unknownEntries?.length)
      appendText(doc, reasons, "li", "", "源码或关系图数据达到本次分析的限制；具体原因见下方记录。");
    const values = byId("analysis-budget-current");
    values.replaceChildren();
    for (const field of ANALYSIS_BUDGET_FIELDS) {
      const row = doc.createElement("div");
      if (!notice.workingWindow && notice.entries.some(entry => entry.code === field.key)) row.className = "analysis-budget-reached";
      appendText(doc, row, "dt", "", field.label);
      if (notice.changedFields.includes(field.key)) row.className += " analysis-budget-changed";
      for (const [label, amount, className] of [
        [notice.archived ? "累计已保留用量" : "实际使用量", notice.usage[field.key], "analysis-budget-usage"],
        [notice.archived ? "归档累计上限" : "本次上限", notice.limits[field.key], "analysis-budget-limit analysis-budget-used"],
        [notice.archived ? "当前累计设置" : notice.scope ? "当前目录设置" : notice.onDemand ? "当前按需上限" : "当前设置（下次分析使用）", notice.savedLimits[field.key], "analysis-budget-saved"]
      ]) {
        const value = appendText(doc, row, "dd", className, "");
        appendText(doc, value, "span", "analysis-budget-value-label", label);
        appendText(doc, value, "strong", "", formatAnalysisBudgetValue(field.key, amount));
        if (field.unit === "bytes" && Number.isSafeInteger(amount) && amount >= 0) value.title = formatNumber(amount) + " 字节";
      }
      values.append(row);
    }
    byId("analysis-budget-limits-title").textContent = notice.archived ?
      "累计已保留用量、归档上限与当前设置" : "实际使用量、本次上限与当前设置";
    byId("analysis-budget-adjust").textContent = notice.workingWindow ? "查看累计预算" :
      notice.scope ? "调整目录累计预算" : notice.onDemand ? "查看目录与全项目预算" : "调整预算";
    if (guidance) guidance.textContent = notice.workingWindow ?
      "本批工作窗口与累计预算分别计量，调高累计预算不会扩大内部工作窗口。已保留结果可继续阅读。" : notice.scope ?
      "可选择较小目录，或调整累计预算后重新分析此目录。已保留结果仍可阅读。" : notice.onDemand ?
      "可选择更小的文件范围；需要连续分析更多文件时，明确选择“分析此目录”。目录与全项目任务使用保存的累计预算。" : defaultGuidance;
    const details = byId("analysis-budget-details");
    details.hidden = !notice.reasons.length;
    if (!manuallyOpened || active?.projectId !== notice.projectId || active?.projectRoot !== notice.projectRoot) details.open = false;
    byId("analysis-budget-raw").textContent = notice.reasons.join("\n\n");
    byId("analysis-budget-continue").textContent = notice.hasGraph ?
      notice.failed ? "继续查看已有结果" : "继续查看部分结果" : "暂时关闭";
  };
  const renderSettingsStatus = () => {
    const target = byId("analysis-budget-settings-status");
    if (!target) return;
    const saved = savedAnalysisBudgetLimits(lastState);
    const draftChanged = Boolean(byId("settings-dialog")?.open) && ANALYSIS_BUDGET_FIELDS.some(field => {
      const input = fieldElement(root, field);
      return input && positiveInteger(saved[field.key]) &&
        (String(input.value).trim() === "" || Number(input.value) * field.scale !== saved[field.key]);
    });
    target.textContent = draftChanged ?
      "预算有未保存的修改。保存后更新目录，后续按需读取或手动全项目分析时使用。" :
      lastState?.status === "loading" || lastState?.analysisProgress ?
        "正在按当前预算重新分析，完成前仍可查看此前结果。" :
      currentNotice?.settingsChanged ?
        "当前预算与这张图使用的预算不同；后续按需读取或手动全项目分析时生效。" :
        "源码和关系图按任务累计，分批保存；画布按当前阅读范围加载。实际用量与触限原因见预算详情。";
  };
  const renderPending = () => {
    const pending = byId("analysis-budget-pending");
    if (pending) {
      const demand = currentNotice?.onDemand;
      pending.hidden = !currentNotice || !demand && (!currentNotice.settingsChanged || currentNotice.failed || !currentNotice.hasGraph);
      pending.className = "analysis-budget-pending" + (demand ? " analysis-budget-warning" : "");
      const message = byId("analysis-budget-pending-message");
      if (message && demand) {
        const limits = currentNotice.entries.slice(0, 2).map(entry =>
          FIELDS.get(entry.code).label + "上限 " + formatAnalysisBudgetValue(entry.code, entry.limit)).join("、");
        const evidence = limits ? "（" + limits + (currentNotice.entries.length > 2 ? "等" : "") + "）" : "";
        message.textContent = currentNotice.workingWindow && !currentNotice.taskStopped ?
          "本批工作窗口达到上限" + evidence + "。归档文件数见地图，部分关系可能不完整。" :
          currentNotice.scopeStopped ?
          "目录分析因预算停止" + evidence + "。被拒批次未纳入，已保留结果仍可阅读。" : currentNotice.failed ?
          "按需范围分析未完成" + evidence + "。" + (currentNotice.hasGraph ? "已有地图仍可阅读，" : "") + "请查看限制详情。" :
          lastState?.status === "loading" || lastState?.analysisProgress ?
            "正在读取所选范围；此前范围的预算限制仍可查看。" :
            "按需范围已达到上限" + evidence + "。已保留部分结果，可继续阅读或选择更小范围。";
      } else if (message) message.textContent = lastState?.status === "loading" || lastState?.analysisProgress ?
        "正在按当前预算重新分析，当前地图暂时保留此前预算下的结果。" :
        currentNotice?.superseded ?
          "此前触发项的预算已提高。当前地图仍按旧预算生成，设置更新后需重新分析生效。" :
          "当前地图与当前设置使用不同预算。重新分析后生效，原图的实际限制仍可查看。";
    }
    const review = byId("analysis-budget-review");
    if (review) {
      review.disabled = !currentNotice;
      review.textContent = currentNotice?.onDemand ? "查看限制详情" : "查看预算差异";
    }
    renderSettingsStatus();
  };
  const showNotice = (notice, manual = false) => {
    if (disposed || dialog.open || !notice || doc.visibilityState === "hidden" || !canOpen()) return;
    if ([...doc.querySelectorAll("dialog[open]")].some(other => other !== dialog)) return;
    render(notice);
    try { dialog.showModal(); } catch { return; }
    active = notice; manuallyOpened = manual; gate.shown(notice.key);
    byId("analysis-budget-continue")?.focus({ preventScroll: true });
  };
  const flush = () => { renderSettingsStatus(); showNotice(gate.pending); };
  listen(byId("analysis-budget-review"), "click", () => showNotice(currentNotice, true));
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
    renderSettingsStatus();
  });
  for (const field of ANALYSIS_BUDGET_FIELDS) listen(fieldElement(root, field), "input", renderSettingsStatus);
  listen(doc, "visibilitychange", flush);
  const Observer = doc.defaultView?.MutationObserver;
  const observer = Observer ? new Observer(flush) : null;
  for (const other of doc.querySelectorAll("dialog")) observer?.observe(other, { attributes: true, attributeFilter: ["open"] });
  return {
    // 即时错误包已结束本次分析；可传第二参 error，随后完整 state 使用同一证据去重。
    update(state, error = null) {
      lastState = state;
      defaults = analysisBudgetDefaults(state?.analysisBudgetDefaults);
      const notice = gate.update(error ? { ...state, status: "error", fileAnalysisError: error } : state);
      // 正在重算或源码待更新时保留旧图预算对照，但不据此自动弹出旧超限结果。
      currentNotice = notice || (state?.graph ? analysisBudgetNotice({
        ...state, status: "cached", analysisProgress: null, fileAnalysisError: null, error: null
      }) : null);
      const visibleNotice = manuallyOpened ? currentNotice : notice;
      const sameContext = active?.projectId === visibleNotice?.projectId && active?.projectRoot === visibleNotice?.projectRoot;
      if (dialog.open && (!visibleNotice || !sameContext || !manuallyOpened &&
        (active?.key !== visibleNotice.key || visibleNotice.superseded))) close();
      else if (dialog.open && visibleNotice) { render(visibleNotice); active = visibleNotice; }
      renderPending(); flush();
    },
    reset() { gate.reset(); lastState = currentNotice = null; close(); renderPending(); },
    destroy() {
      disposed = true; observer?.disconnect();
      for (const remove of cleanup) remove();
      gate.reset(); lastState = currentNotice = null; close(); renderPending();
    }
  };
}
