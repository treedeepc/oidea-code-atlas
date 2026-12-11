import { describe, test, expect } from "bun:test";
import { ANALYSIS_BUDGET_FIELDS, ANALYSIS_BUDGET_DEFAULTS, analysisBudgetDefaults,
  fillAnalysisBudgetFields, readAnalysisBudgetFields, validateAnalysisBudgetFields,
  analysisBudgetNotice, AnalysisBudgetNoticeGate, installAnalysisBudgetUI } from "../web/atlas-budgets.js";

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
      this.elements = new Map(["analysis-budget-dialog", "settings-dialog", "analysis-budget-summary", "analysis-budget-reasons",
        "analysis-budget-current", "analysis-budget-limits-title", "analysis-budget-details", "analysis-budget-raw",
        "analysis-budget-continue", "close-analysis-budget", "analysis-budget-adjust", "restore-analysis-budgets",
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
    workspace: { config: { projectId: "project-a", analysis: { ...ANALYSIS_BUDGET_DEFAULTS } } },
    graph: { project: { id: "project-a" }, snapshotId: "snapshot-a", nodes: [{ id: "file-a" }],
      config: { ...ANALYSIS_BUDGET_DEFAULTS }, coverage: { truncated: true, limitations: [], errors: [],
        budgetExceeded: [{ code: "maxNodes", limit: 12000, observed: 12001, unit: "nodes" }] } },
    ...extra };
}

describe("分析预算设置", () => {
  test("推荐值满足所有范围与结构预算约束，只包含八项数字", () => {
    expect(validateAnalysisBudgetFields(ANALYSIS_BUDGET_DEFAULTS)).toBe("");
    expect(Object.keys(analysisBudgetDefaults({ useCargoMetadata: true, exclude: ["keep"] })).length).toBe(8);
    expect(analysisBudgetDefaults().maxFiles).toBe(5000);
    expect(analysisBudgetDefaults().maxNodes).toBe(25000);
  });
  test("保留旧默认与已有自定义值，仅为缺失字段采用服务器推荐值", () => {
    const root = form();
    fillAnalysisBudgetFields({ maxFiles: 800, maxNodes: 6000, maxFileBytes: 512 * 1024 }, root,
      { ...ANALYSIS_BUDGET_DEFAULTS, maxTotalBytes: 48 * MiB });
    const actual = readAnalysisBudgetFields({ exclude: ["target"], target: "custom-target", useCargoMetadata: true }, root);
    expect(actual.maxFiles).toBe(800);
    expect(actual.maxNodes).toBe(6000);
    expect(actual.maxFileBytes).toBe(512 * 1024);
    expect(actual.maxTotalBytes).toBe(48 * MiB);
    expect(actual.exclude).toEqual(["target"]);
    expect(actual.target).toBe("custom-target");
    expect(actual.useCargoMetadata).toBe(true);
  });
  test("KiB/MiB往返保留单字节自定义值，不静默取整", () => {
    const root = form(), config = { ...ANALYSIS_BUDGET_DEFAULTS,
      maxFileBytes: MiB + 1, maxNodeBytes: 5 * MiB + 1, maxGraphBytes: 8 * MiB + 1 };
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
