// pendingSource 表示当前图没有加载详情。只对同一归档的完整递归任务标记覆盖。
export function archivedDirectory(task, archive) {
  const result = task?.result, path = task?.scope?.path;
  if (!archive || !task?.id || task.id !== archive.taskId || task.mode !== "scope" ||
      task.scope?.kind !== "directory" || task.status !== "completed" || typeof path !== "string" ||
      archive.discoveryLimited || !(result?.total > 0) || result.unread !== 0 ||
      result.completed !== result.total || result.retainedFiles !== result.total ||
      archive.completed !== result.total || archive.total !== result.total || archive.retainedFiles !== result.total)
    return null;
  const root = path.replace(/\/+$/, "");
  return node => {
    const target = node?.pendingSource?.path;
    return !node?.external && typeof target === "string" && (!root || target === root || target.startsWith(root + "/"));
  };
}

// 内部单批工作窗口与用户配置的累计归档容量是两种边界。
export function analysisWorkingSetNotice(state) {
  const task = state?.analysisTask;
  if (task?.status !== "cancelled" || task.reason !== "working-set-limit") return null;
  const result = task.result || {};
  const labels = { maxEdgeBytes: "关系数据", maxNodeBytes: "节点数据", maxGraphBytes: "关系图",
    maxTotalBytes: "源码", maxEdges: "关系数", maxNodes: "节点数" };
  const evidence = (Array.isArray(result.budgetExceeded) ? result.budgetExceeded : [])
    .filter(item => labels[item.code] && Number.isFinite(item.limit) && item.limit > 0)
    .map(item => labels[item.code] + " " + (item.unit === "bytes" ?
      (item.limit / 1048576).toLocaleString("zh-CN", { maximumFractionDigits: 2 }) + " MiB" :
      item.limit.toLocaleString("zh-CN")));
  const completed = Number.isInteger(result.completed) ? result.completed : 0;
  const total = Number.isInteger(result.total) && result.total >= completed ? result.total : null;
  const progress = total == null ? "" : " · " + completed + " / " + total + " 文件";
  return { label: "工作窗口受限" + progress,
    message: "本批分析超过内部工作窗口" + (evidence.length ? "（" + evidence.join("、") + "）" : "") +
      "；已保留" + (total == null ? "此前进度" : " " + completed + " / " + total + " 个文件的进度") +
      "。这不是累计归档容量用尽，调大累计容量不会扩大本批工作窗口。" };
}
