import { createNovelAI } from "./atlas-novel-ai.js";
import { historyBook, importData, nearbyEvents } from "./atlas-history.js";
import { course, practice, reviewStage } from "./atlas-lessons.js";
const heading = /^(?:#{1,6}\s+.{1,100}|第[零〇一二三四五六七八九十百千万两\d０-９]+[章回卷节部篇]\s*.{0,60}|chapter\s+(?:\d+|[ivxlcdm]+)\b.{0,60}|(?:序章|楔子|尾声|后记)(?:\s+.{1,60})?)$/i;

export function chapters(text, code = false) {
  const result = [];
  let chapter;
  for (const raw of text.split(/\r\n?|\n/)) {
    const line = code ? raw.trimEnd() : raw.trim();
    if (!line) continue;
    const title = heading.test(line);
    if (!chapter || title || chapter.size >= 30000 || chapter.lines.length >= 800) {
      chapter = { title: title ? line.replace(/^#+\s+/, "") : result.length ? "续读 " + (result.length + 1) : "正文", size: 0, lines: [] };
      result.push(chapter);
      if (result.length > 10000) throw Error("章节过多，请分卷打开。");
    }
    if (title) continue;
    // Bound analysis and rendering even for books exported without line breaks.
    for (const part of line.match(/.{1,4000}/gsu)) {
      if (chapter.size >= 30000) {
        chapter = { title: "续读 " + (result.length + 1), size: 0, lines: [] };
        result.push(chapter);
      }
      chapter.lines.push(part);
      chapter.size += part.length;
    }
  }
  return result;
}

const surname = "赵钱孙李周吴郑王冯陈褚卫蒋沈韩杨朱秦尤许何吕施张孔曹严华金魏陶姜谢邹苏潘葛范彭郎鲁韦马苗方俞任袁柳唐罗薛伍余米林钟徐邱骆高夏蔡田胡霍程陆白穆萧尹姚顾孟黄叶江宋楚肖梁杜傅闻温段洛云莫宁石乔许凌齐许贺邵丁韩邓郭蓝冷龙殷付阮裴季向许黎卓易燕谢";
const relations = [
  ["师徒", /师父|师傅|徒弟|拜师|为师|弟子/],
  ["亲属", /父亲|母亲|兄妹|姐妹|哥哥|姐姐|弟弟|妹妹|兄弟|父子|母女|儿子|女儿/],
  ["情感", /爱上|暗恋|喜欢|表白|恋人|妻子|丈夫|成亲|夫妻/],
  ["背叛", /背叛|出卖|反目/],
  ["冲突", /追杀|刺杀|袭击|决斗|争吵|仇人|敌人|对峙|杀死|击败/],
  ["救助", /救下|救了|营救|保护|帮助|救出|救起/],
  ["同行", /联手|结盟|好友|朋友|同伴|一起|同行|并肩/],
  ["相遇", /遇见|遇到|重逢|相识|邂逅/],
];
const events = [
  ["因果", /因为.+所以|由于.+因此|导致|以至于|于是|因此|为了/],
  ["转折", /却|突然|忽然|不料|没想到|竟然|原来|然而/],
  ["发现", /发现|得知|揭开|真相|意识到|找到|认出|线索/],
  ["抉择", /决定|发誓|答应|拒绝|选择|计划|立志/],
  ["变故", /失踪|死去|离世|被捕|遇害|消失|受伤|逃脱|被困/],
  ["行踪", /出发|来到|抵达|离开|返回|回到|逃离|前往/],
];
const speaker = new RegExp("(?:^|[，。！？；：、‘“”’\\s]|于是|这时|突然|遇见|救下|背叛|发现|遇到|救了|帮助|喜欢|爱上|追杀|保护|来到|和|与|对|向|是|了|被)((?:欧阳|慕容|上官|司马|诸葛|[" + surname + "阿小])[\\u4e00-\\u9fff]{1,2}?)(?=说道|问道|说|问|道|笑|答|喊|看|点头|低声|突然|却|的|是|和|与|对|向|被|在|把|将|从|为|跟|让|来到|走|决定|发现|得知|遇|救|爱上|喜欢|背叛|追杀|联手|离开|回到|失踪|出发|[，。！？；：、“”]|$)", "gu");

function detect(lines) {
  const names = new Set();
  for (const line of lines) {
    for (const match of line.matchAll(speaker)) {
      if (!/^(?:小心|小时|小声|白天|突然|于是|向前|后来|高兴|何时|什么|小镇|小路|小屋|小雨)$/.test(match[1])) names.add(match[1]);
      if (names.size >= 80) return [...names];
    }
  }
  return [...names];
}

// Only retain bounded excerpts and paragraph references, never HTML from the book.
export function analyze(lines, fixed = []) {
  const names = fixed.length ? fixed : detect(lines);
  const people = new Map(), links = new Map(), plot = [];
  let first, last;
  for (const [index, line] of lines.entries()) {
    for (const match of line.matchAll(/[^。！？!?]+[。！？!?]*/gu)) {
      const sentence = match[0].trim();
      if (!sentence) continue;
      const evidence = { index, text: sentence.slice(0, 110) + (sentence.length > 110 ? "…" : "") };
      first ??= evidence;
      last = evidence;
      const present = names.filter(name => sentence.includes(name));
      for (const name of present) {
        const item = people.get(name) || { name, count: 0, evidence };
        item.count += sentence.split(name).length - 1;
        people.set(name, item);
      }
      const relation = relations.find(([, test]) => test.test(sentence))?.[0];
      // A crowd or a negation gives no reliable attribution.
      const label = present.length === 2 && !/不是|没有|并非|从未|不曾/.test(sentence) ? relation : null;
      if (present.length >= 2 && present.length <= 6) {
        present.sort();
        for (const [i, a] of present.entries()) for (const b of present.slice(i + 1)) {
          const key = JSON.stringify([a, b, label]);
          const item = links.get(key) || { a, b, label: label || "同句出现", count: 0, evidence };
          item.count++;
          links.set(key, item);
        }
      }
      const tag = events.find(([, test]) => test.test(sentence))?.[0] || label;
      if (tag) plot.push({ ...evidence, tag, present });
    }
  }
  if (first && !plot.length) {
    plot.push({ ...first, tag: "开篇" });
    if (last !== first) plot.push({ ...last, tag: "收尾" });
  }
  const byCount = (a, b) => b.count - a.count;
  return { people: [...people.values()].sort(byCount), links: [...links.values()].sort(byCount), plot };
}

export function setupNovel(host, uid) {
  const template = document.getElementById("novel-panel");
  for (const mode of ["history","study"]) {
    const panel = template.cloneNode(true);
    for (const node of [panel, ...panel.querySelectorAll("[id]")]) node.id = node.id.replace(/^novel-/, mode + "-");
    template.after(panel);
  }
  const readers = ["novel","history","study"].map(mode => setupReader(host, uid, mode));
  return message => readers.some(receive => receive(message));
}

function setupReader(host, uid, mode) {
  const get = id => document.getElementById(mode + "-" + id);
  const study = mode === "study", history = mode === "history";
  let track = "", lessons;
  const ai = createNovelAI(host, uid, get, mode, {
    current: () => book[current],
    at: n => book[n-1],
    topic: n => (study ? (track === "rust" ? "Rust " : "英语 ") : "") + book[n-1].title,
    track: () => track,
    names: () => fixed.join("、"),
    restore: (chapter, ratio, names) => {
      fixed = names.split("、").filter(Boolean);
      get("names").value = names;
      read(chapter - 1, ratio, true);
      showReader(true);
      body.scrollTop = ratio * (body.scrollHeight - body.clientHeight);
    },
    go: (chapter, paragraph) => {
      if (chapter !== current + 1) read(chapter - 1);
      jump(paragraph - 1);
    },
  });
  const node = (tag, text) => {
    const element = document.createElement(tag);
    element.textContent = text;
    return element;
  };
  const stage = get("stage"), select = get("chapter"), body = get("body"), results = get("results");
  let book = [], fixed = [], focus = "", current = 0, summary;
  function showReader(active) {
    get("reader").hidden = !active;
    get("import").hidden = active;
    get("back").hidden = !book.length;
    get("message").textContent = "";
  }
  function open(text, initial, topic = "") {
    if (new Blob([text]).size > 8388608) throw Error("超过 8 MiB，请分卷打开。");
    const next = chapters(text, study && get("track").value === "rust");
    if (!next.length) throw Error("请先输入正文。");
    book = next;
    track = study ? get("track").value : "";
    lessons = initial;
    body.classList.toggle("rust-text",track === "rust");
    fixed = [];
    focus = "";
    get("names").value = get("text").value = "";
    stage.hidden = !initial;
    stage.replaceChildren();
    select.replaceChildren();
    let group = select;
    book.forEach((chapter, index) => {
      const unit = initial?.get(index+1);
      if (unit?.number === 1) {
        group = node("optgroup", "");
        group.label = unit.stage;
        select.append(group);
        stage.add(new Option((stage.length+1) + " · " + unit.stage, index));
      }
      group.append(new Option((index+1) + " · " + chapter.title, index));
    });
    stage.onchange = () => read(Number(stage.value));
    get("message").textContent = "正在打开…";
    get("search").checked = Boolean(topic || initial);
    get("query").hidden = !get("search").checked;
    get("query").value = "";
    get("start").disabled = get("open").disabled = get("back").disabled = true;
    get("lookup").disabled = true;
    return ai.open(text, book.length, initial).then(() => {
      if (topic) {
        get("query").value = ((study ? track + " " : "") + topic).slice(0,160);
        ai.lookup();
      }
    }).finally(() => {
      get("lookup").disabled = false;
      get("start").disabled = get("open").disabled = get("back").disabled = false;
    });
  }
  function jump(index) {
    body.querySelector(".novel-hit")?.classList.remove("novel-hit");
    const target = index === book[current].lines.length ? body.querySelector(".reading-supplement") : body.children[index + 1];
    if (!target) return;
    target.classList.add("novel-hit");
    target.scrollIntoView({ block: target.classList.contains("reading-supplement") ? "start" : "center" });
  }
  function action(parent, caption, handler) {
    const button = node("button", caption);
    button.type = "button";
    button.onclick = handler;
    parent.append(button);
    return button;
  }
  function notes() {
    results.replaceChildren();
    const { people, links, plot } = summary;
    const heading = title => results.append(node("h3", title));
    const clue = (caption, evidence) => {
      const button = action(results, caption, () => jump(evidence.index));
      button.append(node("span", evidence.text));
    };
    heading("本章人物 · 提及次数");
    const cast = node("div", "");
    cast.className = "novel-bar";
    results.append(cast);
    for (const { name, count, evidence } of people) {
      const button = action(cast, name + " " + count, () => {
        focus = focus === name ? "" : name;
        notes();
        if (focus) jump(evidence.index);
      });
      button.setAttribute("aria-pressed", String(name === focus));
    }
    if (!people.length) results.append(node("p", "未识别到人物，可在上方输入人名。"));
    const related = links.filter(item => !focus || item.a === focus || item.b === focus);
    heading("关系线索" + (focus ? " · " + focus : ""));
    if (!related.length) results.append(node("p", "本章暂无同句出现的两个人物。"));
    for (const item of related.slice(0, 30)) {
      clue(item.a + " ─ " + item.label + " ─ " + item.b + "  × " + item.count, item.evidence);
    }
    if (related.length > 30) results.append(node("p", "显示次数最多的 30 条，可点击人物筛选。"));
    heading(history ? "史料段落线索" : "情节脉络 · 按原文顺序");
    const rows = plot.filter(item => !focus || (item.present ? item.present.includes(focus) : item.text.includes(focus)));
    if (!rows.length) results.append(node("p", "未找到相关情节线索。"));
    let shown = 0;
    function more() {
      for (const item of rows.slice(shown, shown + 20)) clue(item.tag + " · 第 " + (item.index + 1) + " 段", item);
      shown += 20;
      if (shown < rows.length) action(results, "继续查看", event => { event.currentTarget.remove(); more(); });
    }
    more();
    if (current && focus) {
      heading(focus + " · 前章足迹");
      let count = 0;
      for (let i = current - 1; i >= 0 && count < 20; i--) {
        const index = book[i].lines.findIndex(line => line.includes(focus));
        if (index < 0) continue;
        count++;
        const button = action(results, book[i].title, () => { read(i); jump(index); });
        button.append(node("span", book[i].lines[index].slice(0, 100)));
      }
      if (!count) results.append(node("p", "前章未找到该名字。"));
    }
  }
  function read(index, ratio = 0, restore = false) {
    if (study) window.speechSynthesis?.cancel();
    current = index;
    focus = "";
    select.selectedIndex = current;
    get("prev").disabled = !index;
    get("next").disabled = current === book.length - 1;
    const { title, lines } = book[index];
    const unit = lessons?.get(index+1);
    if (unit) stage.value = String(index+1-unit.number);
    const heading = node("h2", title);
    if (unit) {
      const meta = node("small", unit.stage + "  ·  " + (index+1) + " / " + book.length);
      meta.className = "reading-stage";
      heading.prepend(meta);
    }
    body.replaceChildren(heading, ...lines.map((line,i) => {
      const p = node("p",line);
      if (unit) {
        const labels = history ? ["背景","经过","影响","史料与思考"] : [track === "rust" ? "示例" : "跟读","本课目标","拆解","再想一步"];
        p.dataset.caption = labels[i] || "";
        if (track === "rust" && i === 0) { p.className = "reading-code"; p.textContent = unit.lesson.sample; }
      }
      return p;
    }));
    if (unit) {
      const extra = node("details", "");
      extra.className = "reading-review";
      body.append(extra);
      if (study) reviewStage(extra, lessons, unit.stage, n => read(n-1));
      else {
        extra.append(node("summary","中外对照 · 查看起始年代相邻的事件"));
        for (const other of nearbyEvents(unit.collection, unit.year)) {
          extra.append(node("strong",other.collection + " · " + other.date + " · " + other.items[1].subject),node("p",other.summary));
          ai.link(extra,other.source);
        }
        extra.append(node("p","按起始年代对照，事件未必同时发生，也不表示存在因果关系。"));
      }
    }
    body.scrollTop = get("notes").scrollTop = 0;
    if (history) {
      for (let n = get("ai").nextElementSibling; n; n = n.nextElementSibling) n.hidden = Boolean(unit);
    }
    if (!study && !unit) { summary = analyze(lines, fixed); notes(); }
    if (study) practice(get, book[index], unit?.lesson, track);
    if (mode !== "novel") get("query").value = ((study ? (track === "rust" ? "Rust " : "英语 ") : "") + title).slice(0,160);
    ai.move(index + 1, ratio, restore);
  }
  get("lookup").onclick = () => {
    const topic = get("topic").value.trim();
    if (!host) {get("message").textContent = "请在 OpenIDEA 的 Atlas 中使用联网检索。"; return;}
    if (!topic) {get("topic").focus(); return;}
    if (!get("start").disabled) open("# " + topic + "\n检索主题 · " + topic, undefined, topic);
  };
  get("topic").onkeydown = event => { if (event.key === "Enter") get("lookup").click(); };
  get("start").onclick = () => {
    try { const text = get("text").value; open(/^\s*(?:\[\s*\{\s*"title"\s*:|\{\s*"chapters"\s*:)/.test(text) ? importData(text) : text); } catch (error) { get("message").textContent = error.message; }
  };
  get("open").onclick = () => get("file").click();
  get("file").onchange = async event => {
    const file = event.target.files[0];
    if (!file) return;
    if (study && /\.rs$/i.test(file.name)) get("track").value = "rust";
    event.target.value = "";
    get("open").disabled = get("start").disabled = get("back").disabled = true;
    try {
      if (file.size > 8388608) throw Error("超过 8 MiB，请分卷打开。");
      const raw = new TextDecoder("utf-8", { fatal: true }).decode(await file.arrayBuffer());
      await open(/\.json$/i.test(file.name) ? importData(raw) : raw);
    } catch (error) {
      get("message").textContent = error instanceof TypeError ? "无法解码，请转为 UTF-8。" : error.message;
    } finally {
      get("open").disabled = get("start").disabled = get("back").disabled = false;
    }
  };
  get("change").onclick = () => { ai.save(); showReader(false); };
  get("back").onclick = () => showReader(true);
  get("prev").onclick = () => read(current - 1);
  get("next").onclick = () => read(current + 1);
  select.onchange = () => read(select.selectedIndex);
  get("cast").querySelector("button").onclick = event => {
    event.preventDefault();
    fixed = [...new Set(get("names").value.split(/[\s、，,;；]+/).filter(Boolean))].slice(0, 30);
    get("names").value = fixed.join("、");
    focus = "";
    summary = analyze(book[current].lines, fixed);
    notes();
    ai.save();
  };
  get("names").onkeydown = e => { if (e.key === "Enter") get("cast").querySelector("button").click(); };
  get("search").onchange = () => { get("query").hidden = !get("search").checked; };
  if (study || history) {
    const title = study ? "语言学习" : "人类历史";
    get("panel").setAttribute("aria-label", title);
    get("import").querySelector("h2").textContent = title;
    get("topic").placeholder = study ? "输入语法或知识点" : "输入历史时期、人物或事件";
    get("text").placeholder = study ? "粘贴英语或其他语言材料…" : "粘贴历史资料…";
    get("text").setAttribute("aria-label", title + "材料");
    get("change").textContent = "换材料";
    get("search").parentElement.previousElementSibling.textContent = study
      ? "单课分析会发送本课材料、当前草稿和最多 12 课的笔记节选。"
      : "单章分析会发送本章材料、指定人物和最多 12 章的笔记节选。";
    get("search").parentElement.lastChild.textContent = " 单章分析时联网补充（可能产生费用）";
    if (study) {
      get("prev").textContent = "上一课";
      get("next").textContent = "下一课";
    }
    get("query").placeholder = "公开检索主题";
    get("back").textContent = "返回阅读";
    const box = node("div", "");
    box.className = "novel-bar reading-entry-actions";
    get("import").querySelector("h2").after(box);
    box.after(node("p",study ? "英语与 Rust 各 36 课，分六个阶段。可按阶段跳转，完成例题后再看参考答案。导入前先选课程。" : "中国史 43 个节点，世界史 50 个节点。按时期浏览背景、经过与影响，点击资料出处核对。"));
    if (study) {
      const choice = node("select", "");
      choice.id = "study-track";
      choice.setAttribute("aria-label","导入课程");
      choice.add(new Option("英语","english"));
      choice.add(new Option("Rust","rust"));
      box.after(choice);
      choice.before(node("span","导入到 "));
      get("file").accept += ",.rs";
      get("text").placeholder = "粘贴英语短文或 Rust 代码…";
    }
    for (const name of study ? ["英语课程","Rust 课程"] : ["世界史","中国史"]) {
      const button = action(box, name, () => {
        if (study) get("track").value = name.startsWith("Rust") ? "rust" : "english";
        const data = study ? course(get("track").value) : historyBook(name);
        if (!get("start").disabled) open(data.text, data.notes);
      });
      button.className = "button primary";
    }
    if (study) {
      for (let n = get("ai").nextElementSibling; n; n = n.nextElementSibling) n.hidden = true;
    }
  }
  return ai.receive;
}
