/** 已归档单文件的关系分片导航；游标仅由宿主提供，不在浏览器推导。 */
import { analysisArchiveBudget } from "./atlas-budgets.js";

/** 正在解析的分片仅为暂存进度；文件计数与累计归档须等完整文件提交。 */
export function relationPageProgressText(progress) {
  const pages = progress?.relationPages;
  if (!Number.isSafeInteger(pages?.saved) || pages.saved < 0 ||
      !Number.isSafeInteger(pages?.pending) || pages.pending <= 0) return "";
  return "关系分片：已暂存 " + pages.saved.toLocaleString("zh-CN") + " 片，待处理 " +
    pages.pending.toLocaleString("zh-CN") + " 片";
}

export function archiveFilePage(state) {
  const page = analysisArchiveBudget(state)?.filePage;
  if (!page || typeof page.path !== "string" || !page.path || page.path.includes("\0") ||
      !Number.isSafeInteger(page.page) || !Number.isSafeInteger(page.totalPages) ||
      page.totalPages <= 1 || page.page < 1 || page.page > page.totalPages) return null;
  return { path: page.path, page: page.page, totalPages: page.totalPages,
    nextCursor: page.page < page.totalPages && typeof page.nextCursor === "string" && page.nextCursor.length ?
      page.nextCursor : null };
}

export function installArchiveFilePager({ root = document, onRequest }) {
  const byId = id => root.getElementById(id);
  const bar = byId("archive-file-pages"), label = byId("archive-file-page-label");
  const first = byId("archive-file-first"), next = byId("archive-file-next");
  let current = null, loading = false;
  const render = () => {
    bar.hidden = !current;
    bar.setAttribute("aria-busy", String(loading && Boolean(current)));
    label.textContent = current ? "关系分片 " + current.page + " / " + current.totalPages : "";
    label.title = current?.path || "";
    first.hidden = !current || current.page === 1;
    first.disabled = !current || loading || current.page === 1;
    next.disabled = !current || loading || !current.nextCursor;
    next.textContent = loading && current ? "读取中…" : "下一片";
  };
  const request = start => {
    if (!current || loading || (start ? current.page === 1 : !current.nextCursor)) return;
    const payload = { path: current.path, cursor: start ? null : current.nextCursor };
    // 先锁住控件，避免宿主往返期间连续点击产生重复分页请求。
    loading = true; render();
    let sent = false;
    try { sent = Boolean(onRequest(payload)); }
    finally { if (!sent) { loading = false; render(); } }
  };
  const requestFirst = () => request(true), requestNext = () => request(false);
  first.addEventListener("click", requestFirst);
  next.addEventListener("click", requestNext);
  render();
  return {
    update(state, options = {}) { current = archiveFilePage(state); loading = options.loading === true; render(); },
    destroy() {
      first.removeEventListener("click", requestFirst); next.removeEventListener("click", requestNext);
      current = null; loading = false; render();
    }
  };
}
