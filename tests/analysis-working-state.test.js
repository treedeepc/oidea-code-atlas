import { test, expect } from "bun:test";
import { analysisWorkingSetNotice } from "../web/atlas-analysis-state.js";
const stopped = () => ({ analysisTask: { mode: "full", status: "cancelled", reason: "working-set-limit",
  result: { completed: 2, attempted: 4, total: 104,
    budgetExceeded: [{code:"maxEdgeBytes", limit:4194304, observed:4195530, unit:"bytes"}] } } });
test("工作窗口停因有具体额度和已提交进度，不冒充累计容量用尽", () => {
  const notice = analysisWorkingSetNotice(stopped());
  expect(notice.label).toBe("工作窗口受限 · 2 / 104 文件");
  expect(notice.message).toContain("关系数据 4 MiB");
  expect(notice.message).toContain("2 / 104");
  expect(notice.message).toContain("这不是累计归档容量用尽");
});
test("运行恢复、手动停止和累计预算使用各自状态", () => {
  for (const task of [{status:"running", reason:"working-set-limit"}, {status:"completed", reason:null},
      {status:"cancelled", reason:"cancelled"}, {status:"cancelled", reason:"budget-limit"}, {status:"failed",reason:null}]) {
    const state = stopped(); Object.assign(state.analysisTask, task);
    expect(analysisWorkingSetNotice(state)).toBeNull();
  }
  expect(analysisWorkingSetNotice({})).toBeNull();
});
test("目录工作窗口保留相同准确边界，缺少证据不会编造额度", () => {
  const state = stopped(); state.analysisTask.mode = "scope"; state.analysisTask.result.budgetExceeded = [];
  const notice = analysisWorkingSetNotice(state);
  expect(notice.message).toContain("内部工作窗口");
  expect(notice.message).not.toContain("MiB");
});
