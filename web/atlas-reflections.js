// Personal writing stays separate from progress and from AI chapter notes.
export function setupReflections(get, rpc) {
  const toggle = get("reflect"), pane = get("reflection"), text = get("reflect-text");
  const status = get("reflect-status"), save = get("reflect-save");
  const drafts = new Map();
  let current, timer;
  toggle.hidden = false;
  toggle.setAttribute("aria-controls", pane.id);

  function show(message) {
    status.textContent = message;
    save.disabled = !current?.dirty && !current?.failed;
    save.textContent = current?.failed ? "重新读取" : "保存";
  }
  async function load() {
    const record = current;
    text.disabled = true;
    text.value = "";
    if (!record) return;
    if (!record.book) { show("请在 Atlas 中使用读后感"); return; }
    if (record.value === undefined) {
      if (record.loading) return;
      record.loading = true;
      record.failed = false;
      show("读取中…");
      try {
        const result = await rpc("reflection", {book:record.book, chapter:record.chapter});
        if (record !== current) return;
        record.value = result.text || "";
      } catch (error) {
        if (record !== current) return;
        record.failed = true;
        show("读取失败 · " + error.message);
        return;
      } finally { record.loading = false; }
    }
    text.disabled = false;
    text.value = record.value;
    show(record.dirty ? "尚未保存" : record.value ? "已保存到本地" : "自动保存 · 仅本地可见");
  }
  function flush() {
    clearTimeout(timer);
    return flushRecord(current);
  }
  async function flushRecord(record) {
    if (!record?.dirty || record.saving) return;
    const {book,chapter,value} = record;
    record.saving = true;
    if (record === current) show("保存中…");
    try {
      await rpc("reflection", {book,chapter,text:value});
      if (value === record.value) {
        record.dirty = false;
        drafts.delete(record.key);
        if (record === current) show("已保存到本地");
      }
    } catch (error) {
      if (record === current) show("保存失败 · " + error.message);
    } finally {
      record.saving = false;
      if (value !== record.value) flushRecord(record);
    }
  }
  function move(book, chapter, title) {
    flush();
    const key = book + "/" + chapter;
    current = drafts.get(key) || {book,chapter,key};
    get("reflect-title").textContent = chapter + " · " + title;
    if (!pane.hidden) load();
  }
  function expand(open) {
    // Preserve the visible paragraph when the text wraps to a different width.
    const body = get("body"), top = body.getBoundingClientRect().top;
    const anchor = [...body.children].find(el => el.getBoundingClientRect().bottom > top);
    const before = anchor?.getBoundingClientRect();
    pane.hidden = !open;
    if (before) {
      const after = anchor.getBoundingClientRect();
      const scale = before.top < top ? after.height / before.height : 1;
      body.scrollTop += after.top - top - (before.top - top) * scale;
    }
    toggle.setAttribute("aria-expanded", String(open));
    if (open) load();
    else { flush(); toggle.focus(); }
  }
  toggle.onclick = () => expand(pane.hidden);
  get("reflect-close").onclick = () => expand(false);
  text.oninput = () => {
    current.value = text.value;
    current.dirty = true;
    drafts.set(current.key, current);
    show("待保存");
    clearTimeout(timer);
    timer = setTimeout(flush, 500);
  };
  text.onblur = flush;
  save.onclick = () => current.failed ? load() : flush();
  window.addEventListener("pagehide", flush);
  document.addEventListener("visibilitychange", () => { if (document.hidden) flush(); });
  return {move,flush};
}
