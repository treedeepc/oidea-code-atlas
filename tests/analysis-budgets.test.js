import { describe, test, expect } from "bun:test";
import { ANALYSIS_BUDGET_FIELDS, ANALYSIS_BUDGET_DEFAULTS, analysisBudgetDefaults,
  fillAnalysisBudgetFields, readAnalysisBudgetFields, validateAnalysisBudgetFields,
  analysisBudgetNotice, analysisBudgetUsage, AnalysisBudgetNoticeGate, installAnalysisBudgetUI } from "../web/atlas-budgets.js";

const MiB = 1024 * 1024;

/** 只模拟对话框事件时序；真实布局、键鼠与焦点由独立浏览器回归验证。 */
function dialogDocument() {
  class Element extends EventTarget {
    constructor(doc, tag = "div") { super(); this.ownerDocument = doc; this.tagName = tag; this.children = []; this.open = false; this.observers = []; this.showCount = 0; }
    append(child) { this.children.push(child); }
    replaceChildren(...children) { this.children = children; }
    focus() { this.ownerDocument.activeElement = this; }
    notify() { for (const observer of this.observers) queueMicrotask(() => observer.callback([])); }
    showModal() { this.open = true; this.showCount++; this.notify(); }
    close() { this.open = false; this.notify(); queueMicrotask(() => this.dispatchEvent(new Event("close"))); }
  }
  class Observer {
    constructor(callback) { this.callback = callback; this.targets = []; }
    observe(target) { target.observers.push(this); this.targets.push(target); }
    disconnect() { for (const target of this.targets) target.observers = target.observers.filter(value => value !== this); this.targets = []; }
  }
  class Document extends EventTarget {
    constructor() {
      super(); this.nodeType = 9; this.visibilityState = "visible"; this.defaultView = { MutationObserver: Observer };
      this.elements = new Map(["analysis-budget-dialog", "settings-dialog", "analysis-budget-title", "analysis-budget-summary", "analysis-budget-reasons",
        "analysis-budget-current", "analysis-budget-limits-title", "analysis-budget-details", "analysis-budget-raw",
        "analysis-budget-continue", "close-analysis-budget", "analysis-budget-adjust", "restore-analysis-budgets",
        "analysis-budget-pending", "analysis-budget-pending-message", "analysis-budget-review", "analysis-budget-settings-status",
        ...ANALYSIS_BUDGET_FIELDS.map(field => field.id)].map(id => [id, new Element(this, id.endsWith("dialog") ? "dialog" : "div")]));
    }
    getElementById(id) { return this.elements.get(id); }
    createElement(tag) { return new Element(this, tag); }
    querySelectorAll(selector) { return [...this.elements.values()].filter(element =>
      element.tagName === "dialog" && (selector === "dialog" || element.open)); }
  }
  return new Document();
}
const settle = () => new Promise(resolve => setTimeout(resolve, 0));

describe("预算弹窗延后与关闭时序", () => {
  test("其它dialog打开时延后；项目切换清理待提示来源", async () => {
    const root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    const settings = root.getElementById("settings-dialog"), dialog = root.getElementById("analysis-budget-dialog");
    settings.showModal(); ui.update(state());
    expect(dialog.open).toBe(false);
    const clean = state({ graph: null, status: "empty" });
    clean.workspace.config.projectId = "project-b";
    ui.update(clean);
    settings.close(); await settle();
    expect(dialog.open).toBe(false);
    ui.update(state());
    expect(dialog.open).toBe(true);
    ui.destroy();
  });
  test("来源替换后旧close事件不能清掉新弹窗的调整预算回调", async () => {
    const root = dialogDocument(), adjusted = [];
    const ui = installAnalysisBudgetUI({ root, onAdjust: (code, notice) => adjusted.push([code, notice.snapshotId]) });
    ui.update(state());
    const changed = state(); changed.graph.snapshotId = "snapshot-b";
    ui.update(changed);
    await settle();
    expect(root.getElementById("analysis-budget-dialog").open).toBe(true);
    root.getElementById("analysis-budget-adjust").dispatchEvent(new Event("click"));
    expect(adjusted).toEqual([["maxNodes", "snapshot-b"]]);
    ui.destroy();
  });
  test("立即失败回包和随后state共用一次提示；loading旧图不会抢先弹", async () => {
    const root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    const input = state({ status: "loading" }), dialog = root.getElementById("analysis-budget-dialog");
    ui.update(input);
    expect(dialog.showCount).toBe(0);
    const error = { code: "FILE_ANALYSIS_LIMIT", message: "node-limit: maxNodes=10; observed>=11",
      budgetExceeded: [{ code: "maxNodes", limit: 10, observed: 11, unit: "nodes" }] };
    ui.update(input, error);
    expect(dialog.showCount).toBe(1);
    root.getElementById("analysis-budget-continue").dispatchEvent(new Event("click"));
    await settle();
    ui.update({ ...input, status: "error", fileAnalysisError: error });
    expect(dialog.showCount).toBe(1);
    expect(dialog.open).toBe(false);
    ui.destroy();
  });
  test("恢复推荐预算只填八项数字并回调，不自动保存或分析", () => {
    const root = dialogDocument(), restored = [];
    const ui = installAnalysisBudgetUI({ root, onRestore: values => restored.push(values) });
    const input = state({ status: "ready", graph: null, analysisBudgetDefaults: { ...ANALYSIS_BUDGET_DEFAULTS, maxFiles: 2100 } });
    ui.update(input);
    fillAnalysisBudgetFields({ ...ANALYSIS_BUDGET_DEFAULTS, maxFiles: 800 }, root);
    root.getElementById("restore-analysis-budgets").dispatchEvent(new Event("click", { cancelable: true }));
    expect(readAnalysisBudgetFields({}, root).maxFiles).toBe(2100);
    expect(Object.keys(restored[0]).length).toBe(8);
    expect(root.getElementById("analysis-budget-dialog").showCount).toBe(0);
    ui.destroy();
  });
});

function form() {
  const inputs = new Map(ANALYSIS_BUDGET_FIELDS.map(field => [field.id, { value: "" }]));
  return { inputs, getElementById: id => inputs.get(id) || null };
}
function state(extra = {}) {
  return { projectRoot: "/workspace/atlas", status: "partial",
    workspace: { config: { projectId: "project-a", analysis: { ...ANALYSIS_BUDGET_DEFAULTS, maxNodes: 12000 } } },
    graph: { project: { id: "project-a" }, snapshotId: "snapshot-a", nodes: [{ id: "file-a" }],
      config: { ...ANALYSIS_BUDGET_DEFAULTS, maxNodes: 12000 }, coverage: { truncated: true, limitations: [], errors: [],
        budgetExceeded: [{ code: "maxNodes", limit: 12000, observed: 12001, unit: "nodes" }] } },
    ...extra };
}

describe("目录任务累计预算停止", () => {
  function stopped() {
    const s = state({ analysisMode: "scope", status: "paused" });
    s.graph.coverage.budgetExceeded = [];
    s.activeAnalysisConfig = { ...s.graph.config, maxNodes: 40 };
    s.analysisTask = { id: "scope-task", mode: "scope", status: "cancelled", reason: "budget-limit",
      scope: { kind: "directory", path: "src" },
      result: { completed: 16, attempted: 32, total: 80, retainedFiles: 16, unread: 64,
        budgetExceeded: [{ code: "maxNodes", limit: 12000, observed: 12010, unit: "nodes" }] } };
    s.analysisUsage = { projectId: "project-a", snapshotId: "snapshot-a", values: { maxFiles: 18, maxNodes: 1000 } };
    return s;
  }
  test("未纳入候选只提供停止证据，累计前缀usage与保存预算分别保留", () => {
    const s = stopped(), notice = analysisBudgetNotice(s);
    expect(notice.scopeStopped).toBe(true); expect(notice.onDemand).toBe(true);
    expect(notice.usage.maxNodes).toBe(1000); expect(notice.limits.maxNodes).toBe(12000);
    expect(notice.savedLimits.maxNodes).toBe(12000);
    expect(notice.entries[0].observed).toBe(12010);
    const gate = new AnalysisBudgetNoticeGate(); gate.update(s); expect(gate.pending).toBeNull();
  });
  test("零批纳入不能把此前片段用量冒充目录任务的实际用量", () => {
    const s = stopped(); s.analysisTask.result.completed = 0;
    expect(analysisBudgetNotice(s).usage.maxNodes).toBeNull();
    expect(analysisBudgetNotice(s).limits.maxNodes).toBe(12000);
  });
  test("未知单批预算code保留limit/observed与原始任务证据，不伪装成累计上限", () => {
    const s = stopped();
    s.analysisTask.result.budgetExceeded = [{ code: "batchMaxTotalBytes", limit: 8388608, observed: 8388700, unit: "bytes" }];
    const notice = analysisBudgetNotice(s);
    expect(notice.entries).toEqual([]);
    expect(notice.unknownEntries).toEqual(s.analysisTask.result.budgetExceeded);
    expect(notice.reasons.join(" ")).toContain("8388700");
    expect(notice.usage.maxNodes).toBe(1000);
    const gate = new AnalysisBudgetNoticeGate(); gate.update(s); expect(gate.pending).toBeNull();
  });
  test("候选缓冲停止没有伪造结构预算证据", () => {
    const s = stopped(); s.analysisTask.reason = "relation-buffer-limit"; s.analysisTask.result.budgetExceeded = [];
    expect(analysisBudgetNotice(s)).toBeNull();
  });
});

describe("分析预算设置", () => {
  test("推荐值满足所有范围与结构预算约束，只包含八项数字", () => {
    expect(validateAnalysisBudgetFields(ANALYSIS_BUDGET_DEFAULTS)).toBe("");
    expect(Object.keys(analysisBudgetDefaults({ useCargoMetadata: true, exclude: ["keep"] })).length).toBe(8);
    expect(analysisBudgetDefaults()).toEqual({
      maxFiles: 100000, maxFileBytes: 4 * MiB, maxTotalBytes: 512 * MiB,
      maxNodes: 500000, maxEdges: 2000000, maxNodeBytes: 256 * MiB,
      maxEdgeBytes: 256 * MiB, maxGraphBytes: 768 * MiB
    });
  });
  test("三项数量默认值就是允许上限，表单与静态范围接受边界并拒绝加一", async () => {
    const limits = { maxFiles: 100000, maxNodes: 500000, maxEdges: 2000000 };
    const root = form(), html = await Bun.file(new URL("../web/index.html", import.meta.url)).text();
    fillAnalysisBudgetFields({}, root);
    for (const [key, limit] of Object.entries(limits)) {
      const field = ANALYSIS_BUDGET_FIELDS.find(field => field.key === key), input = root.inputs.get(field.id);
      expect(field.max).toBe(limit);
      expect(field.recommended).toBe(limit);
      expect(input.value).toBe(String(limit));
      expect(input.max).toBe(String(limit));
      expect(validateAnalysisBudgetFields({ ...ANALYSIS_BUDGET_DEFAULTS, [key]: limit })).toBe("");
      expect(validateAnalysisBudgetFields({ ...ANALYSIS_BUDGET_DEFAULTS, [key]: limit + 1 })).toContain(field.label);
      const tag = html.match(new RegExp('<input id="' + field.id + '"[^>]*>'))?.[0];
      expect(tag).toContain('max="' + limit + '"');
      expect(html).toContain("<small>" + field.min + "–" + limit.toLocaleString("zh-CN") + " " + field.suffix + "</small>");
    }
    expect(readAnalysisBudgetFields({}, root)).toEqual(ANALYSIS_BUDGET_DEFAULTS);
  });
  test("保留旧默认与已有自定义值，仅为缺失字段采用服务器推荐值", () => {
    const root = form();
    fillAnalysisBudgetFields({ maxFiles: 800, maxNodes: 6000, maxEdges: 70000, maxFileBytes: 512 * 1024, maxNodeBytes: 32 * MiB }, root,
      { ...ANALYSIS_BUDGET_DEFAULTS, maxTotalBytes: 48 * MiB });
    const actual = readAnalysisBudgetFields({ exclude: ["target"], target: "custom-target", useCargoMetadata: true }, root);
    expect(actual.maxFiles).toBe(800);
    expect(actual.maxNodes).toBe(6000);
    expect(actual.maxEdges).toBe(70000);
    expect(actual.maxFileBytes).toBe(512 * 1024);
    expect(actual.maxTotalBytes).toBe(48 * MiB);
    expect(actual.maxNodeBytes).toBe(32 * MiB);
    expect(actual.exclude).toEqual(["target"]);
    expect(actual.target).toBe("custom-target");
    expect(actual.useCargoMetadata).toBe(true);
  });
  test("KiB/MiB往返保留单字节自定义值，不静默取整", () => {
    const root = form(), config = { ...ANALYSIS_BUDGET_DEFAULTS,
      maxFileBytes: MiB + 1, maxNodeBytes: 5 * MiB + 1, maxEdgeBytes: 2 * MiB, maxGraphBytes: 8 * MiB + 1 };
    fillAnalysisBudgetFields(config, root);
    const actual = readAnalysisBudgetFields({}, root);
    expect(actual).toEqual(config);
    expect(validateAnalysisBudgetFields(actual)).toBe("");
  });
  test("不把已存零值或空输入静默替换成推荐预算", () => {
    const root = form();
    fillAnalysisBudgetFields({ ...ANALYSIS_BUDGET_DEFAULTS, maxFiles: 0 }, root);
    expect(root.inputs.get("config-max-files").value).toBe("0");
    expect(validateAnalysisBudgetFields(readAnalysisBudgetFields({}, root))).toContain("最多读取文件");
    root.inputs.get("config-max-files").value = "";
    expect(Number.isNaN(readAnalysisBudgetFields({}, root).maxFiles)).toBe(true);
  });
  test("验证每项边界、计数整数与完整字节，并检查节点/关系总和", () => {
    for (const field of ANALYSIS_BUDGET_FIELDS) {
      for (const value of [field.min - 1, field.max + 1, NaN, Infinity, field.min + .1]) {
        expect(validateAnalysisBudgetFields({ ...ANALYSIS_BUDGET_DEFAULTS, [field.key]: value })).toContain(field.label);
      }
    }
    expect(validateAnalysisBudgetFields({ ...ANALYSIS_BUDGET_DEFAULTS, maxGraphBytes: 6 * MiB })).toContain("预算之和");
  });
});

describe("分析预算提示证据", () => {
  test("结构字段优先，展示实际触发上限，不用后来已增大的配置覆盖", () => {
    const input = state();
    input.workspace.config.analysis.maxNodes = 18000;
    input.graph.coverage.budgetExceeded[0] = { code: "maxNodes", limit: 6000, observed: 6001, unit: "nodes" };
    input.graph.coverage.limitations = ["graph-json-limit: graph reduced to 4 MiB compact JSON and 8 MiB pretty JSON",
      "graph-byte-limit: bounded graph construction; structure has a 2.5 MiB budget and relationships a 1 MiB budget"];
    const notice = analysisBudgetNotice(input);
    expect(notice.entries).toEqual([{ code: "maxNodes", limit: 6000, observed: 6001 }]);
    expect(notice.limits.maxNodes).toBe(6000);
    expect(notice.limits.maxGraphBytes).toBe(ANALYSIS_BUDGET_DEFAULTS.maxGraphBytes);
    expect(notice.limits.maxNodeBytes).toBe(ANALYSIS_BUDGET_DEFAULTS.maxNodeBytes);
    expect(notice.limits.maxEdgeBytes).toBe(ANALYSIS_BUDGET_DEFAULTS.maxEdgeBytes);
  });
  test("普通部分覆盖、解析错误、排除与摘录限制不会误报预算", () => {
    const input = state();
    input.graph.coverage = { truncated: true, limitations: ["preview-text-limit: source excerpts clipped", "module-depth-limit: 128"],
      errors: ["rust-parse: file.rs:1: unknown token", "excluded: skipped by user"] };
    expect(analysisBudgetNotice(input)).toBeNull();
    input.fileAnalysisError = { code: "FILE_ANALYSIS_LIMIT", message: "scope-focus-empty: directory has no supplied eligible Rust files" };
    expect(analysisBudgetNotice(input)).toBeNull();
  });
  test("旧缓存只解析明确预算码，并兼容file-size-limit原先在errors里", () => {
    const input = state();
    input.graph.coverage = { limitations: ["input-limit: maxTotalBytes=33554432; observed>=33554500"],
      errors: ["file-size-limit: maxFileBytes=1048576; observed=1048599; src/large.rs"] };
    const notice = analysisBudgetNotice(input);
    expect(notice.entries).toEqual([
      { code: "maxTotalBytes", limit: 33554432, observed: 33554500 },
      { code: "maxFileBytes", limit: 1048576, observed: 1048599 }
    ]);
  });
  test("老缓存经过Rust补新默认后，未记录的新预算仍未知，旧三项保留原值", () => {
    const saved = { maxFiles: 800, maxNodes: 6000, maxFileBytes: 524288 };
    for (const config of [saved, { ...ANALYSIS_BUDGET_DEFAULTS, ...saved }]) {
      const input = state();
      input.graph.config = config;
      input.graph.coverage = { budgetExceeded: [], limitations: ["graph-json-limit: graph exceeded historical serialization budget"] };
      const notice = analysisBudgetNotice(input);
      for (const key of ["maxTotalBytes", "maxEdges", "maxNodeBytes", "maxEdgeBytes", "maxGraphBytes"])
        expect(notice.limits[key]).toBeNull();
      for (const [key, value] of Object.entries(saved)) expect(notice.limits[key]).toBe(value);
      expect(notice.entries).toEqual([{ code: "maxGraphBytes" }]);
    }
  });
  test("旧诊断明确记载的4/2.5/1MiB预算优先，合并限制不伪称所有项都已触发", () => {
    const input = state();
    // 实际后端会先用新AnalysisConfig默认补齐旧缓存，再发送给前端。
    input.graph.config = { ...ANALYSIS_BUDGET_DEFAULTS, maxFiles: 800, maxNodes: 6000, maxFileBytes: 524288 };
    const limitations = [
      "graph-json-limit: graph reduced to 4 MiB compact JSON and 8 MiB pretty JSON; omitted edges/nodes are unknown",
      "graph-byte-limit: bounded graph construction; structure has a 2.5 MiB budget and relationships a 1 MiB budget",
      "input-limit: analyzing 10 of 20 supplied eligible files; total input capped at 16 MiB; excluded directories are not counted"
    ];
    input.graph.coverage = { budgetExceeded: [], limitations };
    const notice = analysisBudgetNotice(input);
    expect(notice.limits.maxGraphBytes).toBe(4 * MiB);
    expect(notice.limits.maxNodeBytes).toBe(2.5 * MiB);
    expect(notice.limits.maxEdgeBytes).toBe(MiB);
    expect(notice.limits.maxTotalBytes).toBe(16 * MiB);
    expect(notice.limits.maxEdges).toBeNull();
    expect(notice.entries).toEqual([{ code: "maxGraphBytes", limit: 4 * MiB }]);
    expect(notice.generic).toEqual(["graph-byte-limit", "input-limit"]);
    expect(notice.reasons).toEqual(limitations);
  });
  test("旧格式明确maxX数字优先于描述与补入默认，未声明的新字段不推断", () => {
    const input = state();
    input.graph.coverage = { budgetExceeded: [], limitations: [
      "graph-json-limit: maxGraphBytes=6291456; observed>=6291457; graph reduced to 4 MiB compact JSON"
    ] };
    const notice = analysisBudgetNotice(input);
    expect(notice.entries).toEqual([{ code: "maxGraphBytes", limit: 6 * MiB, observed: 6291457 }]);
    expect(notice.limits.maxGraphBytes).toBe(6 * MiB);
    expect(notice.limits.maxNodeBytes).toBeNull();
    expect(notice.limits.maxEdges).toBeNull();
  });
  test("没有图的旧预算失败也不以当前新配置冒充历史上限", () => {
    const input = state({ graph: null, status: "error", fileAnalysisError: { code: "FILE_ANALYSIS_LIMIT",
      message: "无法建立关系图：graph-json-limit: graph reduced to 4 MiB compact JSON and 8 MiB pretty JSON" } });
    const notice = analysisBudgetNotice(input);
    expect(notice.failed).toBe(true);
    expect(notice.limits.maxGraphBytes).toBe(4 * MiB);
    expect(notice.limits.maxNodeBytes).toBeNull();
    expect(notice.limits.maxTotalBytes).toBeNull();
  });
  test("仅识别明确可调的桥接LIMIT，目录深度与目录/文件混合上限不归到maxFiles", () => {
    const input = state();
    input.graph.coverage = { limitations: ["LIMIT: 跳过过深目录：dep/a", "LIMIT: 外部库目录或文件数量达到上限。"] };
    expect(analysisBudgetNotice(input)).toBeNull();
    input.graph.coverage.limitations.push("LIMIT: 文件超过大小上限：src/large.rs");
    expect(analysisBudgetNotice(input).entries[0].code).toBe("maxFileBytes");
  });
  test("真实预算硬失败可无graph提示；排除、空范围与源码过期不冒充预算", () => {
    const input = state({ graph: null, status: "error",
      fileAnalysisError: { code: "FILE_ANALYSIS_LIMIT", message: "node-limit: maxNodes=10; observed>=11",
        budgetExceeded: [{ code: "maxNodes", limit: 10, observed: 11, unit: "nodes" }] } });
    const notice = analysisBudgetNotice(input);
    expect(notice.failed).toBe(true);
    expect(notice.hasGraph).toBe(false);
    expect(notice.entries[0].limit).toBe(10);
    for (const error of [
      { code: "FILE_EXCLUDED", message: "所选范围已被项目分析规则排除" },
      { code: "STALE_SOURCE", message: "源码已更新" },
      { code: "FILE_ANALYSIS_LIMIT", message: "file-focus-limit: file was not supplied or is excluded" },
      { code: "FILE_ANALYSIS_LIMIT", message: "scope-focus-empty: no supplied eligible Rust files" }
    ]) expect(analysisBudgetNotice({ ...input, fileAnalysisError: error })).toBeNull();
  });
  test("立即error包中的结构证据也被识别，错误单位与未知code被忽略", () => {
    const input = state({ graph: null, status: "error", error: { code: "FILE_ANALYSIS_LIMIT",
      budgetExceeded: [{ code: "maxFileBytes", limit: MiB, observed: MiB + 1, unit: "bytes" }] } });
    expect(analysisBudgetNotice(input).entries[0].code).toBe("maxFileBytes");
    input.error.budgetExceeded = [{ code: "maxFiles", limit: 2, observed: 3, unit: "bytes" },
      { code: "exclude", limit: 2, observed: 3, unit: "files" }];
    expect(analysisBudgetNotice(input)).toBeNull();
  });
  test("refresh开始携带旧图、过期快照、跨项目旧graph都不弹", () => {
    for (const status of ["loading", "stale", "error", "disconnected"])
      expect(analysisBudgetNotice(state({ status }))).toBeNull();
    const mismatch = state();
    mismatch.graph.project.id = "old-project";
    expect(analysisBudgetNotice(mismatch)).toBeNull();
  });
});

describe("预算提示去重与来源切换", () => {
  test("重复state、选节点及observed变化不反复弹；新快照才重新提示", () => {
    const gate = new AnalysisBudgetNoticeGate(), input = state();
    const first = gate.update(input);
    expect(gate.pending.key).toBe(first.key);
    gate.shown(first.key);
    input.graph.coverage.budgetExceeded[0].observed = 15000;
    input.workspace.view = { selectedNode: "another-node" };
    expect(gate.update(input).key).toBe(first.key);
    expect(gate.pending).toBeNull();
    input.graph.snapshotId = "snapshot-b";
    expect(gate.update(input).key).not.toBe(first.key);
    expect(gate.pending).not.toBeNull();
  });
  test("来源清理与项目隔离；延迟提示不会跑到新的干净项目", () => {
    const gate = new AnalysisBudgetNoticeGate(), input = state();
    gate.update(input);
    gate.update({ ...input, status: "loading" });
    expect(gate.pending).toBeNull();
    gate.update(input);
    const old = gate.current.key;
    gate.shown(old);
    const other = state();
    other.workspace.config.projectId = other.graph.project.id = "project-b";
    other.projectRoot = "/workspace/another";
    gate.update(other);
    expect(gate.pending.key).not.toBe(old);
    gate.update({ ...other, graph: null, status: "empty" });
    expect(gate.pending).toBeNull();
    gate.update(input);
    expect(gate.pending).toBeNull();
  });
});




describe("真实用量与按需非模态限制提示", () => {

  test("全项目弹窗明确区分本批窗口和累计归档，并显示八项已记录用量", () => {
    const input = state({ analysisMode: "full", analysisUsage: null, analysisCounts: null });
    input.workspace.config.analysis = { ...ANALYSIS_BUDGET_DEFAULTS };
    input.graph.config = { ...ANALYSIS_BUDGET_DEFAULTS, maxFiles: 40, maxNodes: 6000, maxEdgeBytes: 4 * MiB };
    input.graph.coverage.budgetExceeded = [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 5326344, unit: "bytes" }];
    input.analysisTask = { id: "full-130", mode: "full", status: "completed", result: { completed: 130, total: 130 } };
    input.analysisArchive = { projectId: "project-a", projectRoot: input.projectRoot,
      runId: "run-130", taskId: "full-130", generation: 9, snapshotId: "archive-130",
      workingSnapshotId: input.graph.snapshotId, completed: 130, total: 130,
      limits: { ...ANALYSIS_BUDGET_DEFAULTS }, usage: { maxFiles: 130, maxFileBytes: 300 * 1024,
        maxTotalBytes: 5 * MiB, maxNodes: 6285, maxEdges: 22298, maxNodeBytes: 3 * MiB,
        maxEdgeBytes: 8 * MiB, maxGraphBytes: 11 * MiB } };
    const root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    ui.update(input);
    expect(root.getElementById("analysis-budget-dialog").open).toBe(true);
    const rows = root.getElementById("analysis-budget-current").children;
    expect(rows).toHaveLength(8);
    expect(rows.every(row => row.children[1].children[1].textContent !== "未记录")).toBe(true);
    const edge = rows.find(row => row.children[0].textContent === "关系数据");
    expect(edge.children[1].children[0].textContent).toBe("累计已保留用量");
    expect(edge.children[1].children[1].textContent).toBe("8 MiB");
    expect(edge.children[2].children[0].textContent).toBe("归档累计上限");
    expect(edge.children[2].children[1].textContent).toBe("256 MiB");
    const reason = root.getElementById("analysis-budget-reasons").children[0];
    expect(reason.textContent).toContain("本批工作窗口");
    expect(reason.children[0].textContent).toContain("本批上限 4 MiB");
    expect(root.getElementById("analysis-budget-title").textContent).toBe("本批工作窗口达到上限");
    expect(root.getElementById("analysis-budget-summary").textContent).toContain("触发时的观测量单独列出");
    expect(root.getElementById("analysis-budget-summary").textContent).not.toContain("预算已提高");
    expect(root.getElementById("analysis-budget-pending").hidden).toBe(true);
    expect(root.getElementById("analysis-budget-adjust").textContent).toBe("查看累计预算");
    ui.destroy();
  });

  const demandState = () => {
    const input = state({ analysisMode: "on-demand" });
    input.activeAnalysisConfig = { ...ANALYSIS_BUDGET_DEFAULTS, maxFiles: 40, maxNodes: 6000,
      maxNodeBytes: 6 * MiB, maxEdgeBytes: 2 * MiB, maxGraphBytes: 8 * MiB };
    input.graph.config = { ...input.activeAnalysisConfig };
    input.graph.coverage.budgetExceeded = [{ code: "maxEdgeBytes", limit: 2 * MiB, observed: 2 * MiB + 567, unit: "bytes" }];
    return input;
  };
  const usageFor = (input, values) => ({ projectId: input.workspace.config.projectId,
    snapshotId: input.graph.snapshotId, values });
  const rowFor = (root, label) => root.getElementById("analysis-budget-current").children
    .find(row => row.children[0].textContent === label);
  const cellValue = (root, label, className) => rowFor(root, label).children
    .find(cell => cell.className?.split(" ").includes(className)).children[1].textContent;

  test("只读取同项目同快照的宿主用量，真实0有效，不从图清单数量、limit或observed推算", () => {
    const input = demandState();
    input.analysisUsage = usageFor(input, { maxFiles: 8, maxNodes: 240, maxEdges: 0,
      maxNodeBytes: 1.5 * MiB, maxEdgeBytes: MiB, maxGraphBytes: 2.5 * MiB });
    const notice = analysisBudgetNotice(input);
    expect(notice.usage.maxFiles).toBe(8);
    expect(notice.usage.maxNodes).toBe(240);
    expect(notice.usage.maxNodes).not.toBe(input.graph.nodes.length);
    expect(notice.usage.maxEdges).toBe(0);
    expect(notice.usage.maxEdgeBytes).toBe(MiB);
    expect(notice.usage.maxFileBytes).toBeNull();
    expect(notice.limits.maxEdgeBytes).toBe(2 * MiB);
    expect(notice.entries[0].observed).toBe(2 * MiB + 567);
    expect(notice.savedLimits.maxEdgeBytes).toBe(2 * MiB);
  });

  test("旧数据、错项目、错快照和非法数值保持未知；完整字节与安全整数逐项检查", () => {
    const input = demandState();
    expect(Object.values(analysisBudgetUsage(input)).every(value => value === null)).toBe(true);
    input.analysisUsage = usageFor(input, { maxFiles: 0, maxNodes: -1, maxEdges: 0.5,
      maxNodeBytes: "1234", maxEdgeBytes: Number.MAX_SAFE_INTEGER + 1, maxGraphBytes: Infinity });
    const usage = analysisBudgetUsage(input);
    expect(usage.maxFiles).toBe(0);
    for (const key of ["maxNodes", "maxEdges", "maxNodeBytes", "maxEdgeBytes", "maxGraphBytes"]) expect(usage[key]).toBeNull();
    input.analysisUsage = { ...usageFor(input, { maxFiles: 8 }), projectId: "wrong-project" };
    expect(analysisBudgetUsage(input).maxFiles).toBeNull();
    input.analysisUsage = { ...usageFor(input, { maxFiles: 8 }), snapshotId: "old-snapshot" };
    expect(analysisBudgetUsage(input).maxFiles).toBeNull();
    input.analysisUsage = usageFor(input, { maxFiles: 8 });
    input.graph.project.id = "another-project";
    expect(analysisBudgetUsage(input).maxFiles).toBeNull();
  });

  test("失败范围不套用保留旧图的用量，按需当前上限缺失也不套用更大全量设置", () => {
    const input = demandState();
    input.analysisUsage = usageFor(input, { maxFiles: 8, maxNodes: 240, maxEdgeBytes: MiB });
    input.fileAnalysisError = { code: "FILE_ANALYSIS_LIMIT", message: "本次所选范围未生成图",
      budgetExceeded: [{ code: "maxEdgeBytes", limit: 2 * MiB, observed: 2 * MiB + 1, unit: "bytes" }] };
    delete input.activeAnalysisConfig;
    const notice = analysisBudgetNotice(input);
    expect(notice.onDemand).toBe(true);
    expect(notice.failed).toBe(true);
    expect(Object.values(notice.usage).every(value => value === null)).toBe(true);
    expect(notice.savedLimits.maxEdgeBytes).toBeNull();
    expect(notice.limits.maxEdgeBytes).toBe(2 * MiB);
    expect(new AnalysisBudgetNoticeGate().update(input).onDemand).toBe(true);
  });

  test("按需每次新快照及新限制只更新当前证据，不排队自动弹窗；手动全量仍按原规则提示", () => {
    const gate = new AnalysisBudgetNoticeGate(), input = demandState();
    for (const id of ["scope-a", "scope-b", "scope-c"]) {
      input.graph.snapshotId = id;
      input.analysisUsage = usageFor(input, { maxFiles: 8 });
      expect(gate.update(input).snapshotId).toBe(id);
      expect(gate.current.usage.maxFiles).toBe(8);
      expect(gate.pending).toBeNull();
    }
    input.analysisMode = "full";
    input.workspace.config.analysis = { ...input.graph.config };
    expect(gate.update(input).onDemand).toBe(false);
    expect(gate.pending).not.toBeNull();
  });

  test("持续提示不抢焦点，手动详情三栏分别显示；新按需快照更新详情但不关闭重开", async () => {
    const input = demandState(), root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    const dialog = root.getElementById("analysis-budget-dialog"), pending = root.getElementById("analysis-budget-pending");
    const focused = root.getElementById("config-max-files");
    focused.focus();
    input.analysisUsage = usageFor(input, { maxFiles: 8, maxNodes: 240, maxEdgeBytes: 1.5 * MiB });
    ui.update(input);
    expect(dialog.showCount).toBe(0);
    expect(pending.hidden).toBe(false);
    expect(root.activeElement).toBe(focused);
    expect(root.getElementById("analysis-budget-pending-message").textContent).toContain("关系数据上限 2 MiB");
    expect(root.getElementById("analysis-budget-review").textContent).toBe("查看限制详情");
    root.getElementById("analysis-budget-review").dispatchEvent(new Event("click"));
    expect(dialog.showCount).toBe(1);
    expect(cellValue(root, "关系数据", "analysis-budget-usage")).toBe("1.5 MiB");
    expect(cellValue(root, "关系数据", "analysis-budget-limit")).toBe("2 MiB");
    expect(cellValue(root, "关系数据", "analysis-budget-saved")).toBe("2 MiB");
    expect(cellValue(root, "单文件大小", "analysis-budget-usage")).toBe("未记录");
    const details = root.getElementById("analysis-budget-details");
    details.open = true;
    input.graph.snapshotId = "next-demand";
    input.analysisUsage = usageFor(input, { maxFiles: 9, maxEdgeBytes: 1.75 * MiB });
    ui.update(input);
    await settle();
    expect(dialog.open).toBe(true);
    expect(dialog.showCount).toBe(1);
    expect(details.open).toBe(true);
    expect(cellValue(root, "关系数据", "analysis-budget-usage")).toBe("1.75 MiB");
    root.getElementById("analysis-budget-continue").dispatchEvent(new Event("click"));
    await settle();
    input.graph.snapshotId = "another-demand";
    ui.update(input);
    expect(dialog.open).toBe(false);
    expect(dialog.showCount).toBe(1);
    expect(pending.hidden).toBe(false);
    ui.destroy();
  });

  test("没有新图的按需预算失败也持续可见，可手动查真实错误而不自动阻断", () => {
    const root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    const input = demandState();
    input.graph = null; input.status = "error";
    input.fileAnalysisError = { code: "FILE_ANALYSIS_LIMIT", message: "所选目录关系数据超过本次2MiB限制",
      budgetExceeded: [{ code: "maxEdgeBytes", limit: 2 * MiB, observed: 2 * MiB + 10, unit: "bytes" }] };
    ui.update(input);
    expect(root.getElementById("analysis-budget-dialog").showCount).toBe(0);
    expect(root.getElementById("analysis-budget-pending").hidden).toBe(false);
    expect(root.getElementById("analysis-budget-pending-message").textContent).toContain("按需范围分析未完成");
    root.getElementById("analysis-budget-review").dispatchEvent(new Event("click"));
    expect(root.getElementById("analysis-budget-raw").textContent).toBe(input.fileAnalysisError.message);
    expect(cellValue(root, "关系数据", "analysis-budget-usage")).toBe("未记录");
    expect(root.getElementById("analysis-budget-continue").textContent).toBe("暂时关闭");
    ui.update({ ...input, fileAnalysisError: null, status: "empty" });
    expect(root.getElementById("analysis-budget-pending").hidden).toBe(true);
    expect(root.getElementById("analysis-budget-dialog").open).toBe(false);
    ui.destroy();
  });
});


describe("旧图预算与当前设置分别呈现", () => {
  test("按需有效上限不会被更大的全项目预算误标为已调高", () => {
    const input = state();
    input.analysisMode = "on-demand";
    input.workspace.config.analysis = { ...ANALYSIS_BUDGET_DEFAULTS };
    input.activeAnalysisConfig = { ...input.workspace.config.analysis, maxNodes: 6000, maxEdges: 24000,
      maxNodeBytes: 6 * MiB, maxEdgeBytes: 2 * MiB, maxGraphBytes: 8 * MiB };
    input.graph.config = { ...input.activeAnalysisConfig };
    input.graph.coverage.budgetExceeded = [{ code: "maxNodeBytes", limit: 6 * MiB, observed: 6 * MiB + 1, unit: "bytes" }];
    input.graph.coverage.limitations = [];
    const notice = analysisBudgetNotice(input);
    expect(notice.onDemand).toBe(true);
    expect(notice.savedLimits.maxNodeBytes).toBe(6 * MiB);
    expect(notice.superseded).toBe(false);
    expect(notice.settingsChanged).toBe(false);
    expect(new AnalysisBudgetNoticeGate().update(input).onDemand).toBe(true);
    expect(input.workspace.config.analysis.maxNodeBytes).toBe(256 * MiB);
  });
  test("截图中的历史运行预算与混合当前设置独立保留，未提高的实际触发项仍提示", () => {
    const input = state();
    input.graph.config = { maxFiles: 800, maxFileBytes: 512 * 1024, maxTotalBytes: 32 * MiB,
      maxNodes: 6000, maxEdges: 60000, maxNodeBytes: 5 * MiB, maxEdgeBytes: 2 * MiB, maxGraphBytes: 8 * MiB };
    input.workspace.config.analysis = { ...input.graph.config, maxTotalBytes: 64 * MiB,
      maxEdges: 100000, maxNodeBytes: 12 * MiB, maxEdgeBytes: 6 * MiB, maxGraphBytes: 24 * MiB };
    input.graph.coverage.budgetExceeded = [
      { code: "maxNodes", limit: 6000, observed: 6001, unit: "nodes" },
      { code: "maxNodeBytes", limit: 5 * MiB, observed: 5 * MiB + 100, unit: "bytes" }
    ];
    const original = JSON.stringify(input.graph);
    const notice = analysisBudgetNotice(input);
    expect(notice.limits).toEqual(input.graph.config);
    expect(notice.savedLimits).toEqual(input.workspace.config.analysis);
    expect(notice.changedFields).toEqual(["maxTotalBytes", "maxEdges", "maxNodeBytes", "maxEdgeBytes", "maxGraphBytes"]);
    expect(notice.settingsChanged).toBe(true);
    expect(notice.superseded).toBe(false);
    const gate = new AnalysisBudgetNoticeGate();
    gate.update(input);
    expect(gate.pending).not.toBeNull();
    input.workspace.config.analysis.maxNodes = 50000;
    expect(analysisBudgetNotice(input).superseded).toBe(true);
    expect(JSON.stringify(input.graph)).toBe(original);
  });
  test("所有已知触发项提高后不自动弹旧图，新结果的真实新上限仍提示", () => {
    const input = state(), gate = new AnalysisBudgetNoticeGate();
    const old = gate.update(input);
    input.workspace.config.analysis.maxNodes = 50000;
    const raised = gate.update(input);
    expect(raised.key).toBe(old.key);
    expect(raised.limits.maxNodes).toBe(12000);
    expect(raised.savedLimits.maxNodes).toBe(50000);
    expect(raised.superseded).toBe(true);
    expect(gate.pending).toBeNull();
    input.graph.snapshotId = "new-budget-run";
    input.graph.config.maxNodes = 50000;
    input.graph.coverage.budgetExceeded[0] = { code: "maxNodes", limit: 50000, observed: 50001, unit: "nodes" };
    const fresh = gate.update(input);
    expect(fresh.superseded).toBe(false);
    expect(gate.pending.key).toBe(fresh.key);
  });
  test("未知限制或仍未提高的触发项不能被其它较高设置隐藏", () => {
    const input = state();
    input.workspace.config.analysis.maxNodes = 50000;
    input.graph.coverage.limitations = ["graph-byte-limit: historical graph budget exceeded"];
    expect(analysisBudgetNotice(input).superseded).toBe(false);
    input.graph.coverage.limitations = [];
    input.workspace.config.analysis.maxEdges = 250000;
    input.graph.coverage.budgetExceeded.push({ code: "maxEdges", limit: 250000, observed: 250001, unit: "edges" });
    expect(analysisBudgetNotice(input).superseded).toBe(false);
  });
  test("失败回包只报告已记录的实际参数，当前设置不会填成运行事实", () => {
    const input = state({ graph: null, status: "error", fileAnalysisError: {
      code: "FILE_ANALYSIS_LIMIT", message: "旧请求触发节点限制",
      budgetExceeded: [{ code: "maxNodes", limit: 6000, observed: 6001, unit: "nodes" }]
    } });
    input.workspace.config.analysis.maxNodes = 50000;
    const notice = analysisBudgetNotice(input);
    expect(notice.limits.maxNodes).toBe(6000);
    expect(notice.limits.maxTotalBytes).toBeNull();
    expect(notice.limits.maxFileBytes).toBeNull();
    expect(notice.savedLimits.maxNodes).toBe(50000);
    expect(notice.superseded).toBe(false);
  });
  test("旧提示可从非模态入口查看，当前值更新不会重开或改写历史值", async () => {
    const input = state(), root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    input.workspace.config.analysis.maxNodes = 50000;
    ui.update(input);
    const dialog = root.getElementById("analysis-budget-dialog");
    expect(dialog.showCount).toBe(0);
    expect(root.getElementById("analysis-budget-pending").hidden).toBe(false);
    root.getElementById("analysis-budget-review").dispatchEvent(new Event("click"));
    expect(dialog.showCount).toBe(1);
    expect(dialog.open).toBe(true);
    const row = () => root.getElementById("analysis-budget-current").children.find(item => item.children[0].textContent === "最多图节点");
    expect(row().children[1].children[1].textContent).toBe("未记录");
    expect(row().children[2].children[1].textContent).toBe("12,000 个节点");
    expect(row().children[3].children[1].textContent).toBe("50,000 个节点");
    input.workspace.config.analysis.maxNodes = 60000;
    ui.update(input);
    expect(dialog.showCount).toBe(1);
    expect(row().children[1].children[1].textContent).toBe("未记录");
    expect(row().children[2].children[1].textContent).toBe("12,000 个节点");
    expect(row().children[3].children[1].textContent).toBe("60,000 个节点");
    root.getElementById("analysis-budget-continue").dispatchEvent(new Event("click"));
    await settle();
    ui.update(input);
    expect(dialog.showCount).toBe(1);
    expect(dialog.open).toBe(false);
    ui.destroy();
  });
  test("恢复推荐只改草稿；保存后只更新目录且全项目分析由用户启动", () => {
    const input = state(), root = dialogDocument(), restored = [];
    input.graph.coverage.budgetExceeded = [];
    input.workspace.config.analysis.maxFiles = 800;
    const ui = installAnalysisBudgetUI({ root, onRestore: value => restored.push(value) });
    fillAnalysisBudgetFields(input.workspace.config.analysis, root);
    root.getElementById("settings-dialog").showModal();
    ui.update(input);
    root.getElementById("restore-analysis-budgets").dispatchEvent(new Event("click"));
    expect(readAnalysisBudgetFields({}, root)).toEqual(ANALYSIS_BUDGET_DEFAULTS);
    expect(input.workspace.config.analysis.maxFiles).toBe(800);
    expect(restored).toEqual([ANALYSIS_BUDGET_DEFAULTS]);
    expect(root.getElementById("analysis-budget-settings-status").textContent).toContain("未保存");
    expect(root.getElementById("analysis-budget-settings-status").textContent).toContain("保存后更新目录");
    ui.destroy();
  });
  test("分批进度期间保留旧预算对照，但不自动弹旧图超限", () => {
    const input = state(), root = dialogDocument(), ui = installAnalysisBudgetUI({ root });
    input.workspace.config.analysis.maxNodes = 50000;
    input.analysisProgress = { completed: 32, total: 1400 };
    ui.update(input);
    expect(root.getElementById("analysis-budget-dialog").showCount).toBe(0);
    expect(root.getElementById("analysis-budget-pending").hidden).toBe(false);
    expect(root.getElementById("analysis-budget-pending-message").textContent).toContain("正在按当前预算重新分析");
    ui.destroy();
  });
});
