// Store only anchors and user labels. Derive short previews from the open book.
export function setupBookmarks(get, current, at, go, save) {
  const open = get("bookmarks"), dialog = get("marks"), body = get("body");
  const label = get("mark-label"), list = get("mark-list"), add = get("mark-add");
  const status = get("mark-status");
  let marks, target, busy;
  function caption({chapter, paragraph}) {
    const entry = at(chapter);
    const line = entry.lines[paragraph - 1];
    const location = line ? "第 " + paragraph + " 段" : entry.lines.length ? "补充资料" : "章首";
    return chapter + " · " + entry.title + " · " + location + (line ? "　" + line.trim().slice(0, 48) + (line.length > 48 ? "…" : "") : "");
  }
  function draw() {
    get("mark-count").textContent = "我的书签 · " + marks.length;
    get("mark-empty").hidden = marks.length>0;
    open.querySelector('span').textContent = marks.length ? "书签 " + marks.length : "书签";
    const existing = marks.find(m => m.chapter === target.chapter && m.paragraph === target.paragraph);
    label.value = existing?.label || "";
    add.textContent = existing ? "更新书签" : "添加书签";
    list.replaceChildren();
    for (const mark of marks) {
      const row = document.createElement("div");
      if (mark===existing) row.className="mark-current";
      const visit = document.createElement("button"), remove = document.createElement("button");
      if (mark.label) {
        const name = document.createElement("strong");
        name.textContent = mark.label;
        visit.append(name);
      }
      visit.append(caption(mark));
      visit.onclick = () => { dialog.close(); go(mark.chapter, mark.paragraph); };
      remove.textContent = "删除";
      remove.className = "text-button";
      remove.disabled = !!busy;
      remove.onclick = () => change({action:"remove", chapter:mark.chapter, paragraph:mark.paragraph});
      row.append(visit, remove);
      list.append(row);
    }
  }
  async function change(request) {
    if (busy) return;
    const token = busy = {};
    add.disabled = true;
    list.querySelectorAll(".text-button").forEach(b=>b.disabled=true);
    status.dataset.kind="pending";
    status.textContent = "保存中…";
    try {
      const result = await save(request);
      if (busy !== token) return;
      const removed = request.action==="remove";
      if (!Array.isArray(result?.bookmarks)) throw Error("插件未返回书签列表，请检查插件版本。");
      const stored = result.bookmarks.find(m=>m.chapter===request.chapter && m.paragraph===request.paragraph);
      if (removed ? stored : !stored || stored.label!==request.label) throw Error("保存结果未核实，请重试。");
      marks = result.bookmarks;
      draw();
      status.dataset.kind="ok";
      status.textContent = removed ? "已删除书签" : "✓ 书签已保存 · 第 "+request.paragraph+" 段";
      if (!removed) list.querySelector(".mark-current")?.scrollIntoView({block:"nearest"});
    } catch (error) {
      if (busy === token) {
        status.dataset.kind="error";
        status.textContent = "保存失败 · " + error.message;
      }
    } finally {
      if (busy === token) {
        busy = add.disabled = false;
        list.querySelectorAll(".text-button").forEach(b=>b.disabled=false);
      }
    }
  }
  function anchor() {
    const selection = window.getSelection();
    const start = selection?.rangeCount && !selection.isCollapsed ? selection.getRangeAt(0).startContainer : null;
    const lines = [...body.querySelectorAll(":scope > p, :scope > .reading-supplement")];
    const top = body.getBoundingClientRect().top;
    const selected = start ? lines.findIndex(line => line.contains(start)) : -1;
    const visible = lines.findIndex(line => line.getBoundingClientRect().bottom > top + 8);
    return { chapter:current(), paragraph:1 + (selected >= 0 ? selected : visible >= 0 ? visible : Math.max(0, lines.length - 1)) };
  }
  // Capture the selection before the toolbar button takes focus.
  let pressed;
  open.onpointerdown = () => { pressed = anchor(); };
  open.onclick = event => {
    target = event.detail && pressed ? pressed : anchor();
    pressed = null;
    get("mark-target").textContent = caption(target);
    status.dataset.kind="";
    status.textContent = "默认收藏首个可见段落，也可先在正文选中文字。";
    draw();
    dialog.showModal();
    label.focus();
  };
  get("marks-close").onclick = () => dialog.close();
  // The OpenIDEA sandbox allows scripts but blocks HTML form submission.
  add.onclick = () => change({...target, action:"set", label:label.value.trim()});
  label.onkeydown = event => {
    if (event.key !== "Enter" || event.isComposing || event.keyCode === 229) return;
    event.preventDefault();
    add.click();
  };
  return entries => {
    dialog.close();
    busy = add.disabled = false;
    marks = entries?.filter(m => at(m.chapter) && m.paragraph >= 1 && m.paragraph <= at(m.chapter).lines.length + 1);
    open.disabled = !marks;
    open.querySelector('span').textContent = marks?.length ? "书签 " + marks.length : "书签";
  };
}
