import { plausibleName } from "./atlas-person.js";
import { setupReflections } from "./atlas-reflections.js";
import { renderMarkdownPreview } from "./atlas-markdown.js";

const fiction = { relation: "人物图谱", event: "故事时间线", thread: "伏笔与呼应", growth: "成长轨迹", world: "世界观" };

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (className) node.className = className;
  return node;
}
function button(parent, title, click, active) {
  const node = element("button", title, "button");
  node.type = "button";
  node.onclick = click;
  if (active != null) node.setAttribute("aria-pressed", String(active));
  parent.append(node);
  return node;
}

// Hash normalized text identically in secure windows and sandboxed frames without WebCrypto.
export async function bookId(text, rpc) {
  async function digest(value) {
    if (!globalThis.crypto?.subtle) return (await rpc("hash", { text: value })).hash;
    const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
    return Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, "0")).join("");
  }
  const hashes = [];
  for (const chunk of text.replace(/\r\n?/g, "\n").trim().match(/.{1,45000}/gsu)) hashes.push(await digest(chunk));
  return digest("atlas-novel-v1/" + hashes.join(""));
}

export function visibleItems(notes, chapter, kind) {
  return [...notes].filter(([n]) => n <= chapter).sort(([a],[b]) => a - b)
    .flatMap(([n, result]) => result.items.filter(i => i.kind === kind)
      .map(i => ({ ...i, chapter: n })).sort((a,b) => a.paragraph - b.paragraph));
}

export function relationshipGraph(parent, rows, center, choose) {
  const peers = new Map();
  for (const row of rows) {
    const name = row.subject === center ? row.target : row.subject;
    if (!peers.has(name) || peers.get(name) === "同句出现") peers.set(name, row.detail);
  }
  const entries = [...peers].slice(0, 8);
  const height = Math.max(128, entries.length * 52);
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.classList.add("reading-graph");
  svg.setAttribute("viewBox", "0 0 310 " + height);
  svg.setAttribute("aria-label", center + " 的人物关系，点击人物切换中心");
  parent.append(svg);
  const add = (tag, attrs, text) => {
    const node = document.createElementNS(ns, tag);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
    if (text) node.textContent = text;
    svg.append(node);
    return node;
  };
  function person(x, y, name) {
    const group = add("g", {role:"button", tabindex:0, "aria-label":name, class:name === center ? "graph-center" : "graph-peer"});
    const rect = add("rect", { x, y: y - 16, width: 84, height: 32, rx: 16 });
    const label = add("text", { x: x + 42, y: y + 4 }, name.length > 6 ? name.slice(0,5) + "…" : name);
    group.append(rect, label);
    group.onclick = () => choose(name);
    group.onkeydown = event => {
      if (event.key === "Enter" || event.key === " ") { event.preventDefault(); choose(name); }
    };
  }
  entries.forEach(([name, detail], index) => {
    const y = (index + .5) * height / entries.length;
    const line = add("path", { d: "M 86 " + height/2 + " C 120 " + height/2 + ", 105 " + y + ", 138 " + y + " H 222" });
    if (detail === "同句出现") line.setAttribute("stroke-dasharray","4 4");
    add("text", { x: 171, y: y - 7 }, detail.length > 7 ? detail.slice(0,6) + "…" : detail);
    person(223, y, name);
  });
  person(2, height/2, center);
  if (peers.size > 8) parent.append(element("p", "图中显示前 8 人，完整关系见下方。"));
}

export function createNovelAI(host, uid, get, mode, reader) {
  const history = mode === "history", study = mode === "study";
  const prefix = "novel-" + mode;
  const openLink = url => {
    if (!host) { state.textContent = url; return; }
    rpc("source",{ url }).catch(error => state.textContent = error.message);
  };
  function link(parent, source) {
    const node = button(parent, source.title + " ↗", () => openLink(source.url));
    node.title = source.url;
    node.classList.add("reading-link");
  }
  let renderedSupplement;
  function supplementArticle(extra, chapter) {
    const article = element("section", null, "reading-supplement");
    article.dataset.chapter = chapter;
    const meta = element("div", null, "reading-supplement-meta");
    const label = extra.evidence === "text" ? "模型链接 · 未确认联网" :
      extra.evidence === "search-results" ? "搜索结果 · 未标注逐条引用" : "补充阅读";
    meta.append(element("span",label + (extra.truncated ? " · 摘要已截短" : "")));
    const refs = element("footer", null, "reading-sources");
    refs.append(element("h3","参考来源"));
    for (const ref of extra.sources) link(refs, ref);
    const jump = button(meta, extra.sources.length + " 条来源 ↓", () => {
      refs.scrollIntoView({block:"nearest"});
      refs.querySelector("button")?.focus({preventScroll:true});
    });
    jump.className = "text-button";
    const markdown = renderMarkdownPreview(extra.text, { openLink });
    const first = markdown.firstElementChild;
    const heading = element("h2", null, "reading-supplement-title");
    if (first?.matches("h1,h2,h3,h4,h5,h6") && first.textContent.trim()) {
      heading.append(...first.childNodes);
      first.remove();
    } else {
      heading.textContent = extra.query;
    }
    article.append(meta, heading, markdown, refs);
    renderedSupplement = extra;
    return article;
  }
  const auth = element("div", null, "novel-bar");
  auth.hidden = true;
  get("state").after(auth);
  function showAuthActions(code) {
    auth.replaceChildren();
    auth.hidden = false;
    button(auth,"更新 API 密钥",() => {
      document.getElementById("settings-open").click();
      const input = document.getElementById("config-secret-value");
      if (input.getClientRects().length) input.focus();
    });
    if (code !== "DEEPSEEK_AUTH") return;
    const check = button(auth,"检查已保存密钥",async () => {
      check.disabled = true;
      const previous = session;
      state.textContent = "正在检查 DeepSeek 模型列表接口…";
      try {
        const reply = await rpc("check-key",{});
        if (session !== previous || auth.hidden) return;
        if (!reply?.accepted) throw Error("未收到模型列表接口的确认。");
        state.textContent = "已保存密钥通过 DeepSeek 模型列表认证。可重新开始补充，已保存的条目会跳过。";
        auth.hidden = true;
      } catch (error) {
        if (session === previous && !auth.hidden) state.textContent = error.message;
      } finally {check.disabled = false;}
    });
    check.title = "仅请求 DeepSeek 官方模型列表，不发送正文或搜索词";
  }
  const pending = new Map();
  let allRelations = false;
  let session, task, queue, category = "relation", selected = "", limit = 24;
  const state = get("state"), saved = get("saved"), panel = get("ai");
  const reflections = mode === "novel" ? setupReflections(get, rpc) : null;
  function rpc(method, payload) {
    return new Promise((resolve, reject) => {
      const requestId = uid(prefix);
      const timer = setTimeout(() => {
        pending.delete(requestId);
        reject(Error("宿主响应超时，请重试。"));
      }, 60000);
      pending.set(requestId, { resolve, reject, timer });
      try { host.postMessage(JSON.stringify({ requestId, type: "novel-" + method, payload })); }
      catch (error) { clearTimeout(timer); pending.delete(requestId); reject(error); }
    });
  }
  function receive(message) {
    if (!message?.requestId?.startsWith?.(prefix+"-")) return false;
    const call = pending.get(message.requestId);
    if (call) {
      clearTimeout(call.timer);
      pending.delete(message.requestId);
      if (message.error || message.ok === false) call.reject(Object.assign(Error(message.error?.message || "请求失败"), { code:message.error?.code }));
      else call.resolve(message.data);
    }
    return true;
  }
  function render() {
    panel.replaceChildren();
    if (!session) return;
    const { chapter, notes, initial } = session;
    const labels = history ? {event:"事件年表",relation:"人物与组织",cause:"背景与成因",impact:"事件影响",debate:"争议与局限"} :
      study ? (reader.track() === "rust" ? {grammar:"语法关系",word:"类型与机制",reading:"代码走读",writing:"编写练习",evolution:"版本演进"} :
      {grammar:"句法关系",word:"单词演变",reading:"阅读理解",writing:"写作",speaking:"口语",evolution:"英语发展"}) : fiction;
    const current = notes.get(chapter);
    const extraBody = get("body").querySelector(".reading-supplement");
    if (extraBody && extraBody.dataset.chapter !== String(chapter)) extraBody.remove();
    const relations = !history && !study && category === "relation";
    const through = history || (relations && allRelations) ? Infinity : chapter;
    const count = [...notes.keys()].filter(n => n <= through).length;
    get("analyze").textContent = (current && !current.builtin ? "重新分析" : "AI 分析") + (study ? "本课" : "本章");
    if (current) {
      const pending = current.analysisError;
      const summary = current.summary || initial.get(chapter)?.summary;
      if (summary) panel.append(element("h3", current.builtin || !current.summary ? "学习要点" : "本章 AI 笔记"), renderMarkdownPreview(summary, { openLink }));
      if (pending) panel.append(element("p", "补充资料已保存，笔记待分析。" + pending));
      const source = initial.get(chapter)?.source;
      if (source) link(panel, source);
      if (current.supplement) {
        if (current.supplement.evidence === "text") panel.append(element("p","仅有回答中的链接，未确认联网，请核对原始来源。"));
        button(panel, "查看补充资料与来源", () => reader.go(chapter, current.webParagraph || reader.current().lines.length+1));
        if (!extraBody || renderedSupplement !== current.supplement) {
          extraBody?.remove();
          get("body").append(supplementArticle(current.supplement,chapter));
        }
      }
      if (current.omitted) panel.append(element("p", "已略去 " + current.omitted + " 条格式或引文不符的线索。"));
    }
    if (!current?.supplement) extraBody?.remove();
    if (!notes.size) return;
    const scope = history ? "全部史料" : relations && allRelations ? "全文已分析章节" : "截至当前章";
    panel.append(element("p", scope + " · " + count + " 章有笔记 · 请核对引文"));
    const tabs = element("div", null, "reading-tabs");
    tabs.setAttribute("role","group");
    tabs.setAttribute("aria-label","笔记分类");
    panel.append(tabs);
    for (const [key, label] of Object.entries(labels)) button(tabs, label, () => {
      category = key; selected = ""; limit = 24; render();
    }, category === key);
    if (relations) {
      const range = element("div",null,"reading-range");
      const switcher = element("div", null, "reading-segment");
      switcher.setAttribute("role","group");
      switcher.setAttribute("aria-label","人物笔记范围");
      range.append(element("span","范围"),switcher);
      for (const full of [false, true]) {
        button(switcher, full ? "全文（含后续）" : "截至本章", () => {
          allRelations = full; selected = ""; limit = 24; render();
        }, allRelations === full);
      }
      panel.append(range);
    }
    let rows = visibleItems(notes, through, category);
    if (relations) {
      const cast = reader.names().split("、").filter(Boolean);
      rows = rows.filter(r=>[r.subject,r.target].every(n=>!session.excluded.has(n) && (cast.length ? cast.includes(n) : plausibleName(n))));
    }
    if (study) rows = rows.filter(row => row.chapter === chapter);
    if (history && category === "event") rows.sort((a,b) => (a.year ?? initial.get(a.chapter)?.year ?? Infinity)-(b.year ?? initial.get(b.chapter)?.year ?? Infinity));
    if (!rows.length) { panel.append(element("p", "已分析章节暂无此类证据。")); return; }
    const choose = value => { selected = value; limit = 24; render(); };
    if (category !== "event" && !study) {
      const options = [...new Set(rows.flatMap(r => r.target ? [r.subject, r.target] : [r.subject]))];
      if (!options.includes(selected)) selected = category === "relation" || category === "growth" ? (rows.find(r => r.chapter === chapter)?.subject || options[0]) : "";
      const select = element("select");
      select.setAttribute("aria-label", labels[category] + "筛选");
      if (category !== "relation" && category !== "growth") select.add(new Option("全部主题", ""));
      for (const name of options) select.add(new Option(name, name));
      select.value = selected;
      select.onchange = () => choose(select.value);
      panel.append(select);
      if (selected) rows = rows.filter(r => r.subject === selected || r.target === selected);
      if (relations) {
        const full = allRelations || !rows.some(r=>r.chapter===chapter);
        button(panel,full ? "查看全文关系图（含后续）" : "在全书图上高亮本章",()=>reader.showMap(full)).className="text-button map-link";
      }
      else if (category === "relation") relationshipGraph(panel, rows, selected, choose);
    }
    const list = element("div", null, "novel-sequence");
    panel.append(list);
    for (const row of rows.slice(0, limit)) {
      const title = relations && row.relationship
        ? row.subject + " ─ " + row.relationship + " ─ " + row.target
        : row.subject + (row.target ? " → " + row.target : "");
      const web = notes.get(row.chapter).webParagraph === row.paragraph;
      const date = history && category === "event" && row.year ? (row.date || (row.year<0 ? "公元前" + -row.year : row.year) + " 年") + " · " : "";
      const badge = notes.get(row.chapter).supplement?.evidence === "text" ? " · 待核实" : " · 补充资料";
      const item = button(list, date + "第 " + row.chapter + " 章 · " + title + (web ? badge : row.inferred ? " · AI" : ""), () => {
        reader.go(row.chapter, row.paragraph);
      });
      item.append(element("strong", row.detail));
      if (row.detail !== row.quote && !study) item.append(element("span", "“" + row.quote + "”"));
      if (row.origin && row.origin < row.chapter) {
        const original = notes.get(row.origin)?.items.find(r => r.kind === "thread" && r.subject === row.subject);
        button(list, "追溯第 " + row.origin + " 章", () => reader.go(row.origin, original?.paragraph || 1));
      }
    }
    if (rows.length > limit) button(panel, "更多记录（余 " + (rows.length - limit) + " 条）", () => { limit += 24; render(); });
  }

  function storeNote(n, result) {
    const base = session.initial.get(n);
    const items = base ? [...base.items, ...result.items.map(item => ({...item, inferred:true}))] : result.items;
    session.notes.set(n, { ...result, items });
  }
  function pendingUnits() {
    const {initial,chapter,notes} = session;
    const stage = initial.get(chapter)?.stage;
    return [...initial.keys()].filter(n => (get("range").value === "all" || initial.get(n).stage === stage)
      && (!notes.get(n)?.supplement || notes.get(n)?.analysisError));
  }
  function controls() {
    get("batch").hidden = !session?.initial.size;
    if (session?.initial.size) {
      const pending = pendingUnits();
      const count = pending.length;
      const cached = pending.filter(n => session.notes.get(n)?.analysisError && session.notes.get(n).supplement?.query === reader.topic(n).trim()).length;
      const scope = get("range").value === "all" ? "全册" : session.initial.get(session.chapter).stage;
      get("estimate").textContent = !session.loaded ? (host ? "正在核对已存资料…" : "请在 OpenIDEA 中运行。") :
        scope + " · 待补 " + count + " 条，预计 " + (2*count-cached) + " 次模型请求。" + (cached ? "其中 " + cached + " 条复用已存资料。" : "");
      get("fill").disabled = !session.loaded || !count || !!queue || !!task;
      get("range").disabled = !!queue;
    }
    get("analyze").disabled = !session?.loaded || !!queue || !!task || !reader.current().lines.length;
    const mapUpdate = get("results").querySelector(".map-update");
    if (mapUpdate) mapUpdate.disabled = !canReview();
    if (mode === "novel") {
      get("names").disabled = !!queue;
      get("cast").querySelector("button").disabled = !!queue;
    }
    get("save").disabled = !session?.ready;
    get("stop").hidden = !task && !queue;
    get("change").disabled = !!task || !!queue;
  }
  function save() {
    const s = session;
    if (!s?.ready) return;
    clearTimeout(s.timer);
    const sequence = ++s.sequence;
    saved.textContent = "保存中…";
    return rpc("progress", { book: s.book, chapter: s.chapter, ratio: s.ratio, names: reader.names() })
      .then(() => { if (session === s && sequence === s.sequence) saved.textContent = "进度已保存"; })
      .catch(e => { if (session === s && sequence === s.sequence) saved.textContent = "保存失败 · " + e.message; });
  }
  function move(chapter, ratio = 0, restore = false) {
    if (!session) return;
    reflections?.move(session.ready ? session.book : "", chapter, reader.at(chapter).title);
    session.chapter = chapter;
    session.ratio = ratio;
    selected = "";
    limit = 24;
    render();
    controls();
    if (!restore) save();
  }
  const body = get("body");
  body.addEventListener("scroll", () => {
    if (!session?.ready || !body.clientHeight) return;
    const max = body.scrollHeight - body.clientHeight;
    if (max <= 0) return;
    session.ratio = Math.min(1, Math.max(0, body.scrollTop / max));
    clearTimeout(session.timer);
    session.timer = setTimeout(save, 500);
  });
  get("save").onclick = save;
  window.addEventListener("pagehide", () => { stop(); save(); });
  document.addEventListener("visibilitychange", () => { if (document.hidden) save(); });
  function stop() {
    queue = null;
    if (!task) { controls(); return; }
    const active = task;
    task = null;
    rpc("cancel", active).catch(() => {});
    state.textContent = "已停止接收本次分析。";
    controls();
  }
  get("stop").onclick = stop;
  get("range").onchange = controls;
  get("fill").onclick = async () => {
    if (!session?.loaded || task || queue) return;
    const plan = queue = pendingUnits();
    let done = 0;
    const incomplete = [];
    try {
      for (const chapter of plan) {
        if (queue !== plan) return;
        const ok = await analyze(chapter, "自动补充 " + (done+1) + "/" + plan.length + " · ");
        if (queue !== plan) return;
        if (ok === "pending") {
          incomplete.push(chapter);
          continue;
        }
        if (!ok) {
          if (done > incomplete.length) state.textContent += " 已完成 " + (done - incomplete.length) + " 条，重新开始时会跳过。";
          if (incomplete.length) state.textContent += " 另有 " + incomplete.length + " 条待分析。";
          return;
        }
        done++;
      }
      const unverified = plan.filter(n => session.notes.get(n)?.supplement?.evidence === "text").length;
      state.textContent = "已补充并保存 " + done + " 条资料。" + (unverified ? unverified + " 条仅有模型链接，未确认联网。" : "");
      if (incomplete.length) {
        const first = incomplete[0];
        state.textContent += "其中 " + incomplete.length + " 条笔记待分析。「" + reader.at(first).title + "」" + session.notes.get(first).analysisError + " 重新开始将复用已存资料。";
      }
    } finally {
      if (queue === plan) { queue = null; controls(); }
    }
  };
  const reviewNames = () => reader.names().split("、").filter(name=>!session.excluded.has(name)).join("、");
  async function excludePerson(name, exclude, expanded) {
    const s = session;
    if (s.updatingPeople) throw Error("正在保存，请稍后再试。");
    s.updatingPeople = true;
    try {
      if (host) {
        if (!s.ready) throw Error("本书记录尚未载入，请重新打开。");
        const data = await rpc("exclude-person", {book:s.book,name,exclude});
        if (s!==session) return;
        if (!Array.isArray(data?.excludedPeople)) throw Error("未能保存人物排除记录。");
        s.excluded = new Set(data.excludedPeople);
      } else if (exclude) s.excluded.add(name);
      else s.excluded.delete(name);
      render();
      reader.exclusionsChanged(name, expanded);
    } finally { s.updatingPeople = false; }
  }
  function canReview() { return mode==="novel" && session?.loaded && !queue && !task; }
  function reviewBook() {
    if (!canReview()) return;
    const s = session;
    const all = Array.from({length:s.length},(_,i)=>i+1).filter(n=>reader.at(n).lines.length);
    const pending = all.filter(n=>s.notes.get(n)?.reviewedCast!==reviewNames());
    const dialog = element("dialog",null,"review-book");
    dialog.setAttribute("aria-label","AI 分析全文");
    const estimate = element("p");
    const label = element("label","重新分析已完成的章节");
    const repeat = element("input");
    repeat.type = "checkbox";
    label.prepend(repeat);
    dialog.append(element("h3","AI 分析全文"),estimate,
      element("p","按章发送原文、候选关系、指定人物和最多 12 个前章的笔记节选。会更新章节笔记和全书关系图，可能产生费用。此操作不联网检索，不发送读后感和书签。"),
      label);
    const actions = element("div",null,"novel-bar");
    dialog.append(actions);
    const start = button(actions,"开始分析",async ()=>{
      dialog.close();
      if (s!==session || !canReview()) return;
      const plan = queue = repeat.checked ? all : pending;
      get("notes").scrollTop = 0;
      try {
        for (const [i,n] of plan.entries()) {
          const ok = await analyze(n,"全文分析 "+(i+1)+"/"+plan.length+" · ",true);
          if (queue!==plan || s!==session) return;
          if (ok!==true) {
            state.textContent += " 本次已保存 "+i+" 章，可继续分析。";
            return;
          }
        }
        state.textContent = "全文分析完成 · 已更新 "+plan.length+" 章笔记和人物关系图。";
      } finally {
        if (queue===plan) { queue=null; controls(); }
      }
    });
    start.classList.add("primary");
    button(actions,"取消",()=>dialog.close());
    repeat.onchange = () => {
      const count = repeat.checked ? all.length : pending.length;
      estimate.textContent = "共 "+all.length+" 个有正文的章节，已分析 "+(all.length-pending.length)+" 章。本次预计 "+count+" 次模型请求。";
      start.disabled = !count;
    };
    repeat.onchange();
    dialog.onclose = () => dialog.remove();
    get("notes").append(dialog);
    dialog.showModal();
  }
  get("analyze").onclick = () => analyze(session.chapter, "");
  async function analyze(chapter, progress, fullBook = false) {
    if (!session?.loaded || task) return false;
    const { book } = session;
    const requested = !fullBook && (Boolean(progress) || get("search").checked);
    const query = (progress ? "" : get("query").value.trim()) || reader.topic(chapter).trim().slice(0,160);
    const search = requested && Boolean(query);
    const skipped = requested && !search ? "未识别到书名或明确标题，仅分析本章。" : "";
    const { title, lines } = reader.at(chapter);
    auth.hidden = true;
    const active = task = { book, chapter, token: uid("chapter") };
    controls();
    state.textContent = progress + skipped + (search ? "正在联网检索…" : "正在连接模型…");
    try {
      const localGraph = mode === "novel" ? reader.review(chapter) : undefined;
      let data = await rpc("analyze", { ...active, history, track:reader.track(), draft:progress ? "" : reader.at(chapter).draft || "", search, query: search ? query : "", lines, title, localGraph, names: progress && !fullBook ? "" : reviewNames() });
      let searching = search;
      while (task === active && !data.result) {
        if (data.searched) searching = false;
        state.textContent = progress + (data.waiting ? "请在 IDE 通知中选择“授权并继续”，或检查插件网络权限。" : searching ? "正在检索公开资料…" : "正在分析第 " + chapter + " 章…");
        await new Promise(resolve => setTimeout(resolve, data.waiting ? 1000 : 300));
        if (task !== active) return;
        data = await rpc("poll", active);
      }
      if (task !== active) return;
      session.updated.add(chapter);
      storeNote(chapter, data.result);
      reader.relationsChanged?.(chapter);
      state.textContent = skipped + "第 " + chapter + " 章分析已保存。" + (data.result.supplement?.evidence === "text" ? "仅有模型链接，未确认联网。" : "");
      if (chapter === session.chapter || history) render();
      if (data.result.analysisError) {
        state.textContent = progress + "补充资料已保存。" + data.result.analysisError + " 同一主题可直接重试分析。";
        return "pending";
      }
      return true;
    } catch (error) {
      if (task === active) {
        state.textContent = (progress ? progress + "「" + title + "」" : "") + error.message;
        if (["AI_AUTH","DEEPSEEK_AUTH"].includes(error.code)) showAuthActions(error.code);
        else rpc("cancel", active).catch(() => {});
      }
    } finally {
      if (task === active) { task = null; controls(); }
    }
  };
  async function open(text, length, initial = new Map()) {
    reflections?.flush();
    auth.hidden = true;
    clearTimeout(session?.timer);
    get("batch").open = false;
    get("range").value = "stage";
    const s = session = { initial, length, excluded:new Set(), updated:new Set(), chapter: 1, ratio: 0, notes: new Map(initial), sequence: 0 };
    state.textContent = "";
    category = history ? "event" : study ? "grammar" : "relation";
    controls();
    allRelations = false;
    reader.bookmarks?.(null);
    saved.textContent = host ? "读取进度…" : "请在 Atlas 插件中保存和调用 AI";
    try {
      let position;
      if (host) {
        s.book = await bookId(mode + "/" + reader.track() + "/" + text, rpc);
        const data = await rpc("load", { book: s.book });
        if (s !== session) return;
        position = data.position;
        if (mode==="novel" && Array.isArray(data.excludedPeople)) s.excluded = new Set(data.excludedPeople);
        reader.bookmarks?.(data.bookmarks || []);
        s.ready = true;
        s.ids = data.chapters;
      }
      const chapter = Math.min(length, position?.chapter || 1);
      reader.restore(chapter, position?.ratio || 0, position?.names || "");
      if (!host) return;
      saved.textContent = position ? "进度已恢复" : "已启用自动保存";
      if (!position) save();
      const ids = s.ids.filter(n => n <= length).reverse();
      while (ids.length && s === session) {
        const data = await rpc("notes", { book: s.book, chapters: ids.splice(0,12) });
        if (s !== session) return;
        for (const {chapter, result} of data.notes) {
          if (result && !s.updated.has(chapter)) storeNote(chapter, result);
        }
      }
      if (s === session) {
        s.loaded = true;
        if (s.ids.length) reader.relationsChanged?.();
        controls();
        render();
        if (s.chapter === chapter && s.sequence === 0 && position) body.scrollTop = position.ratio * (body.scrollHeight - body.clientHeight);
      }
    } catch (error) {
      if (s !== session) return;
      if (!s.ready) reader.restore(1, 0, "");
      controls();
      saved.textContent = "读取失败 · " + error.message;
    }
  }
  function lookup() {
    if (session.loaded && !session.notes.size) get("analyze").click();
  }
  return { open, receive, move, save, stop, lookup, link, reviewBook, canReview,
    excludePerson, excludedPeople: () => session.excluded,
    relations: chapter => {
      const rows = [];
      for (const [n,note] of session.notes) {
        if (chapter != null && n !== chapter) continue;
        for (const item of note.items) {
          if (["relation","notPerson","unlink"].includes(item.kind) && item.paragraph !== note.webParagraph
            && !session.excluded.has(item.subject) && !session.excluded.has(item.target))
            rows.push({...item,chapter:n});
        }
      }
      return rows;
    },
    bookmark: change => rpc("bookmark", { book: session.book, ...change }),
    readDocument: token => rpc("document", { token }) };
}
