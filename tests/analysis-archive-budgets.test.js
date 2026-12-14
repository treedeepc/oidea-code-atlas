import { describe, test, expect } from "bun:test";
import { ANALYSIS_BUDGET_DEFAULTS, analysisArchiveBudget, analysisBudgetUsage,
  analysisBudgetNotice, AnalysisBudgetNoticeGate } from "../web/atlas-budgets.js";
import { fullAnalysisCompletion } from "../web/atlas-core.js";

const MiB = 1024 * 1024;
const saved = { ...ANALYSIS_BUDGET_DEFAULTS };
const working = { ...saved, maxFiles: 40, maxTotalBytes: 8 * MiB, maxNodes: 6000,
  maxEdges: 24000, maxNodeBytes: 6 * MiB, maxEdgeBytes: 2 * MiB, maxGraphBytes: 8 * MiB };

function state() {
  return {
    projectRoot: "C:/project/atlas", status: "ready", analysisMode: "full",
    workspace: { config: { projectId: "project-a", analysis: { ...saved } } },
    graph: { project: { id: "project-a", root: "C:/project/atlas" }, snapshotId: "window-4",
      config: { ...working }, nodes: [{ id: "visible-file" }],
      coverage: { truncated: true, limitations: ["archive-window: remaining records are stored"], budgetExceeded: [] } },
    analysisTask: { id: "task-resumed", mode: "full", status: "completed",
      result: { completed: 400, total: 400, budgetExceeded: [] } },
    analysisUsage: { projectId: "project-a", snapshotId: "window-4",
      values: { maxFiles: 16, maxNodes: 100, maxEdges: 250, maxGraphBytes: 2 * MiB } },
    analysisArchive: { projectId: "project-a", projectRoot: "C:/project/atlas",
      runId: "original-run", taskId: "task-resumed", generation: 25,
      snapshotId: "archive-25", workingSnapshotId: "window-4", status: "completed",
      completed: 400, total: 400, shardCount: 25, limits: { ...saved },
      usage: { maxFiles: 412, maxFileBytes: 3 * MiB, maxTotalBytes: 180 * MiB,
        maxNodes: 40000, maxEdges: 120000, maxNodeBytes: 80 * MiB,
        maxEdgeBytes: 120 * MiB, maxGraphBytes: 210 * MiB } }
  };
}

describe("分片归档预算与当前工作图", () => {
  test("完成状态按已提交的目标清单判断，不把工作图移出内存当作丢失", () => {
    const s = state(); s.graph.coverage.filesAnalyzed = 16;
    expect(fullAnalysisCompletion(s)).toMatchObject({ status: "ready", label: "已发现源码分析完成" });
    expect(fullAnalysisCompletion(s).footer).toContain("按范围加载");
    s.analysisArchive.retainedFiles = 399;
    expect(fullAnalysisCompletion(s).status).toBe("limited");
    s.analysisArchive.retainedFiles = 400;
    expect(fullAnalysisCompletion(s).status).toBe("ready");
    for (const flag of ["discoveryLimited", "hasErrors", "sourceLimited"]) {
      s.analysisArchive[flag] = true;
      expect(fullAnalysisCompletion(s).status).toBe("limited");
      delete s.analysisArchive[flag];
    }
    s.analysisArchive.workingSnapshotId = "old-window";
    expect(fullAnalysisCompletion(s).status).toBe("limited");
  });

  test("累计用量绑定项目、目录、工作图快照和续扫任务，run ID 可以保持不变", () => {
    const s = state();
    expect(analysisArchiveBudget(s)?.runId).toBe("original-run");
    expect(analysisBudgetUsage(s).maxEdges).toBe(120000);
    expect(analysisBudgetUsage(s, false).maxEdges).toBe(250);
    s.analysisArchive.projectRoot = "c:\\PROJECT\\ATLAS\\";
    expect(analysisArchiveBudget(s)).not.toBeNull();
    for (const [key, value] of [
      ["projectId", "project-b"], ["projectRoot", "C:/different"],
      ["workingSnapshotId", "old-window"], ["generation", 0], ["taskId", "old-task"],
      ["completed", -1], ["total", 399], ["retainedFiles", 401], ["retainedFiles", "400"]
    ]) {
      const changed = state(); changed.analysisArchive[key] = value;
      expect(analysisArchiveBudget(changed)).toBeNull();
      expect(analysisBudgetUsage(changed).maxEdges).toBe(250);
    }
  });

  test("显式打开归档可在没有任务时阅读，迟到摘要不能跟随新任务", () => {
    const s = state(); s.analysisTask = null;
    expect(analysisArchiveBudget(s)).toBeNull();
    s.analysisArchive.loadedForReading = true;
    expect(analysisArchiveBudget(s)).not.toBeNull();
    s.analysisTask = { id: "new-task", status: "running" };
    expect(analysisArchiveBudget(s)).toBeNull();
    s.analysisTask.status = "completed";
    expect(analysisArchiveBudget(s)).not.toBeNull();
    s.graph.project.id = "project-b";
    expect(analysisArchiveBudget(s)).toBeNull();
  });

  test("画布只载入部分归档不产生预算警告或自动弹窗", () => {
    const s = state(), gate = new AnalysisBudgetNoticeGate();
    expect(analysisBudgetNotice(s)).toBeNull();
    gate.update(s);
    expect(gate.current).toBeNull();
    expect(gate.pending).toBeNull();
  });

  test("完成归档的历史预览触限不重新弹窗，真实覆盖说明仍保留", () => {
    for (const mode of ["full", "scope"]) {
      const s = state(), gate = new AnalysisBudgetNoticeGate();
      s.analysisMode = s.analysisTask.mode = mode;
      s.analysisArchive.completed = s.analysisArchive.total = 169;
      s.analysisTask.result = { completed: 169, total: 169, unread: 0, budgetExceeded: [] };
      Object.assign(s.analysisArchive.usage, { maxFiles: 174, maxNodes: 8735, maxEdges: 27893,
        maxEdgeBytes: 30704650, maxGraphBytes: 60663934 });
      s.graph.coverage.limitations = [
        "archive-working-set: current map is a bounded preview of committed records",
        "graph-byte-limit: maxEdgeBytes=4194304; observed>=5156617; budget exceeded (bytes)",
        "cross-batch-backfill-limit: some older callers remain outside the current window"
      ];
      s.graph.coverage.errors = ["rust-parse: src/bad.rs: invalid syntax"];
      s.analysisArchive.hasErrors = true;
      expect(gate.update(s)).toBeNull();
      expect(gate.pending).toBeNull();
      expect(s.graph.coverage.errors).toEqual(["rust-parse: src/bad.rs: invalid syntax"]);
      expect(s.graph.coverage.limitations).toHaveLength(3);
      if (mode === "full") expect(fullAnalysisCompletion(s).status).toBe("limited");
    }
  });

  test("归档预览的空预算证据只抑制匹配窗口的图限制，不掩盖输入或当前失败", () => {
    const historical = "graph-byte-limit: maxEdgeBytes=4194304; observed>=5156617; budget exceeded (bytes)";
    const preview = () => {
      const s = state(); s.graph.coverage.limitations = [historical]; return s;
    };
    for (const key of ["projectId", "projectRoot", "taskId", "workingSnapshotId"]) {
      const s = preview(); s.analysisArchive[key] = "unrelated";
      expect(analysisBudgetNotice(s).entries[0].observed).toBe(5156617);
    }
    for (const status of ["failed", "cancelled"]) {
      const s = preview(); s.analysisTask.status = status;
      expect(analysisBudgetNotice(s).entries[0].observed).toBe(5156617);
    }
    for (const value of [399, 401]) {
      const s = preview(); s.analysisTask.result.completed = value;
      expect(analysisBudgetNotice(s).entries[0].observed).toBe(5156617);
    }
    const legacy = preview(); delete legacy.graph.coverage.budgetExceeded;
    expect(analysisBudgetNotice(legacy).entries[0].observed).toBe(5156617);
    const inputLimited = preview();
    inputLimited.graph.coverage.limitations.push("input-limit: maxFiles=100; observed>=101");
    expect(analysisBudgetNotice(inputLimited).entries).toEqual([{ code: "maxFiles", limit: 100, observed: 101 }]);
    const failed = preview();
    failed.fileAnalysisError = { code: "FILE_ANALYSIS_LIMIT", message: "current request exceeded its graph budget",
      budgetExceeded: [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 6 * MiB, unit: "bytes" }] };
    expect(analysisBudgetNotice(failed)).toMatchObject({ failed: true,
      entries: [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 6 * MiB }] });
    const current = preview();
    current.graph.coverage.budgetExceeded = [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 6 * MiB, unit: "bytes" }];
    expect(analysisBudgetNotice(current).entries[0].observed).toBe(6 * MiB);
    const stopped = preview();
    stopped.analysisTask.status = "cancelled"; stopped.analysisTask.reason = "working-set-limit";
    stopped.analysisTask.result.budgetExceeded = [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 7 * MiB, unit: "bytes" }];
    expect(analysisBudgetNotice(stopped)).toMatchObject({ taskStopped: true,
      entries: [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 7 * MiB }] });
  });

  test("全项目累计触限显示归档用量，保留续扫游标时仍可查看停止证据", () => {
    const s = state();
    s.status = "paused";
    s.analysisProgress = { cursor: 400, total: 450 };
    s.analysisTask.status = "cancelled"; s.analysisTask.reason = "budget-limit";
    s.analysisTask.result.budgetExceeded = [
      { code: "maxEdgeBytes", unit: "bytes", limit: 256 * MiB, observed: 257 * MiB }
    ];
    const notice = analysisBudgetNotice(s);
    expect(notice.taskStopped).toBe(true);
    expect(notice.archived).toBe(true);
    expect(notice.usage.maxEdgeBytes).toBe(120 * MiB);
    expect(notice.limits.maxGraphBytes).toBe(768 * MiB);
    expect(notice.entries[0].observed).toBe(257 * MiB);
    expect(notice.usage.maxGraphBytes).not.toBe(s.analysisUsage.values.maxGraphBytes);
  });

  test("首批未归档的全项目预算停止仍有证据，不拿旧工作图或其它归档冒充用量", () => {
    const s = state(), gate = new AnalysisBudgetNoticeGate();
    s.workspace.config.analysis.maxTotalBytes = MiB;
    delete s.analysisArchive;
    s.status = "paused";
    s.analysisTask.status = "cancelled"; s.analysisTask.reason = "budget-limit";
    s.analysisTask.result.completed = 0;
    s.analysisTask.result.budgetExceeded = [{ code: "maxTotalBytes", unit: "bytes", limit: MiB, observed: MiB + 1 }];
    const notice = gate.update(s);
    expect(notice.taskStopped).toBe(true);
    expect(notice.archived).toBe(false);
    expect(notice.entries[0]).toMatchObject({ code: "maxTotalBytes", limit: MiB, observed: MiB + 1 });
    expect(notice.limits.maxGraphBytes).toBeNull();
    expect(notice.usage.maxEdges).toBeNull();
    expect(notice.savedLimits.maxTotalBytes).toBe(MiB);
    expect(gate.pending).not.toBeNull();
    s.analysisTask.result.completed = 8;
    s.analysisMode = "on-demand"; s.activeAnalysisConfig = working;
    s.analysisArchive = { ...state().analysisArchive, taskId: "different-task", loadedForReading: true };
    expect(analysisArchiveBudget(s)).not.toBeNull();
    const unmatched = analysisBudgetNotice(s);
    expect(unmatched.archived).toBe(false);
    expect(unmatched.usage.maxEdges).toBeNull();
    expect(unmatched.limits.maxGraphBytes).toBeNull();
    expect(unmatched.savedLimits.maxTotalBytes).toBe(MiB);
    s.analysisTask.reason = "working-set-limit";
    expect(analysisBudgetNotice(s)).toBeNull();
  });

  test("单次阅读范围触限不拿整个归档的容量或用量冒充", () => {
    const s = state(); s.analysisMode = "on-demand"; s.activeAnalysisConfig = working;
    s.graph.coverage.budgetExceeded = [{ code: "maxEdges", unit: "edges", limit: 24000, observed: 24001 }];
    const notice = analysisBudgetNotice(s);
    expect(notice.archived).toBe(false);
    expect(notice.limits.maxGraphBytes).toBe(8 * MiB);
    expect(notice.usage.maxEdges).toBe(250);
    expect(notice.savedLimits.maxEdges).toBe(24000);
    expect(notice.superseded).toBe(false);
  });

  test("已调高的旧归档触限保留历史证据，不再次自动弹旧限制", () => {
    const s = state();
    s.analysisArchive.limits.maxEdgeBytes = 16 * MiB;
    s.analysisArchive.usage.maxEdgeBytes = 12 * MiB;
    s.analysisTask.status = "cancelled"; s.analysisTask.reason = "budget-limit";
    s.analysisTask.result.budgetExceeded = [{ code: "maxEdgeBytes", unit: "bytes", limit: 16 * MiB, observed: 17 * MiB }];
    const notice = analysisBudgetNotice(s);
    expect(notice.limits.maxEdgeBytes).toBe(16 * MiB);
    expect(notice.savedLimits.maxEdgeBytes).toBe(256 * MiB);
    expect(notice.superseded).toBe(true);
    const gate = new AnalysisBudgetNoticeGate(); gate.update(s);
    expect(gate.pending).toBeNull();
  });
  test("全项目工作图触限时用量来自归档，八项累计值不再误报未记录", () => {
    const s = state();
    // 宿主全项目回包没有片段 analysisUsage；顶部与预算详情应读取同一份归档。
    s.analysisUsage = null;
    s.analysisCounts = null;
    s.analysisArchive.completed = s.analysisTask.result.completed = 130;
    Object.assign(s.analysisArchive.usage, { maxFiles: 130, maxNodes: 6285, maxEdges: 22298 });
    const evidence = { code: "maxEdgeBytes", unit: "bytes", limit: 4 * MiB, observed: 5326344 };
    s.graph.coverage.budgetExceeded = [evidence];
    const notice = analysisBudgetNotice(s);
    expect(notice.archived).toBe(true);
    expect(notice.workingWindow).toBe(true);
    expect(notice.usage).toEqual(s.analysisArchive.usage);
    expect(notice.usage.maxNodes).toBe(6285);
    expect(notice.usage.maxEdges).toBe(22298);
    expect(notice.limits.maxEdgeBytes).toBe(256 * MiB);
    expect(notice.limits.maxNodes).toBe(500000);
    expect(notice.entries).toEqual([{ code: evidence.code, limit: evidence.limit, observed: evidence.observed }]);
    expect(notice.triggerLimits.maxEdgeBytes).toBe(4 * MiB);
    expect(notice.settingsChanged).toBe(false);
    expect(notice.superseded).toBe(false);
    // 触发时试图生成的 5.08 MiB 不是已归档用量。
    expect(notice.usage.maxEdgeBytes).not.toBe(evidence.observed);
    const gate = new AnalysisBudgetNoticeGate(); gate.update(s);
    expect(gate.pending).not.toBeNull();
  });

  test("内部窗口停止展示本任务触限证据和已提交用量，不沿用旧工作图诊断", () => {
    const s = state();
    s.status = "paused"; s.analysisUsage = null;
    s.analysisProgress = { cursor: 400, total: 450 };
    s.analysisTask.status = "cancelled"; s.analysisTask.reason = "working-set-limit";
    const evidence = { code: "maxEdgeBytes", unit: "bytes", limit: 4 * MiB, observed: 5326344 };
    s.analysisTask.result.budgetExceeded = [evidence];
    s.graph.coverage.budgetExceeded = [{ code: "maxNodes", limit: 6000, observed: 6001, unit: "nodes" }];
    const notice = analysisBudgetNotice(s);
    expect(notice.taskStopped).toBe(true);
    expect(notice.workingWindow).toBe(true);
    expect(notice.entries).toEqual([{ code: evidence.code, limit: evidence.limit, observed: evidence.observed }]);
    expect(notice.usage).toEqual(s.analysisArchive.usage);
    expect(notice.limits.maxEdgeBytes).toBe(256 * MiB);
    expect(notice.reasons.join(" ")).toContain("被拒批次未纳入");
  });

  test("全项目窗口缺失或错配归档仍保留未知，不借用观测量填零", () => {
    for (const key of ["projectId", "taskId", "workingSnapshotId"]) {
      const s = state(); s.analysisUsage = null;
      s.analysisArchive[key] = "unrelated";
      s.graph.coverage.budgetExceeded = [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 5326344, unit: "bytes" }];
      const notice = analysisBudgetNotice(s);
      expect(notice.archived).toBe(false);
      expect(Object.values(notice.usage).every(value => value === null)).toBe(true);
    }
    const s = state(); s.analysisUsage = null;
    s.graph.coverage.budgetExceeded = [{ code: "maxEdgeBytes", limit: 4 * MiB, observed: 5326344, unit: "bytes" }];
    s.analysisArchive.usage.maxEdgeBytes = 0;
    expect(analysisBudgetNotice(s).usage.maxEdgeBytes).toBe(0);
  });

});
