import { setupToday, setupCourses } from "./atlas-reading-home.js";
import { setupBookmarks } from "./atlas-bookmarks.js";
import { plausibleName } from "./atlas-person.js";
import { characterNetwork, drawCharacterMap, personMenu } from "./atlas-character-map.js";
import { createNovelAI } from "./atlas-novel-ai.js";
import { historyBook, importData, nearbyEvents } from "./atlas-history.js";
import { course, practice, reviewStage } from "./atlas-lessons.js";
const heading = /^(?:#{1,6}\s+.{1,100}|第[零〇一二三四五六七八九十百千万两\d０-９]+[章回卷节部篇]\s*.{0,60}|chapter\s+(?:\d+|[ivxlcdm]+)\b.{0,60}|(?:序章|楔子|尾声|后记)(?:\s+.{1,60})?)$/i;

const maxImportBytes = 8 * 1024 * 1024;
const fileEncodings = ["utf-8", "gb18030", "big5", "utf-16le", "utf-16be", "windows-1252"];

function unicodeEncoding(bytes) {
  const [a,b,c] = bytes;
  if (a === 0xef && b === 0xbb && c === 0xbf) return "utf-8";
  if (a === 0xff && b === 0xfe) return "utf-16le";
  if (a === 0xfe && b === 0xff) return "utf-16be";
  // Without a BOM, only infer UTF-16 from repeated, consistently aligned ASCII bytes.
  if (bytes.length % 2) return;
  let le = 0, be = 0, leLines = 0, beLines = 0;
  for (let i = 0; i < Math.min(bytes.length, 8192); i += 2) {
    const lo = bytes[i], hi = bytes[i+1];
    if (lo === 0 && hi > 0 && hi < 128) be++;
    if (hi === 0 && lo > 0 && lo < 128) le++;
    if (lo === 0 && hi === 10) beLines++;
    if (hi === 0 && lo === 10) leLines++;
  }
  // Common Chinese characters such as 一 (U+4E00) also contain a zero byte.
  if (leLines && !beLines) return "utf-16le";
  if (beLines && !leLines) return "utf-16be";
  if (le >= 2 && le > 4 * be) return "utf-16le";
  if (be >= 2 && be > 4 * le) return "utf-16be";
}

export function decodeReadingFile(buffer, encoding = "auto") {
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  if (bytes.length > maxImportBytes) throw Error("超过 8 MiB，请分卷打开。");
  const signature = String.fromCharCode(...bytes.subarray(0,4));
  if (signature === "%PDF" || signature === "PK\x03\x04" || signature === "\xd0\xcf\x11\xe0") {
    throw Error("请选择纯文本文件。PDF、Word 或电子书请先导出为 TXT 或 Markdown。");
  }
  const decode = name => {
    try {
      const text = new TextDecoder(name, { fatal: true }).decode(bytes);
      if (!/[\x00-\x08\x0e-\x1a\x1c-\x1f]/.test(text)) return text;
    } catch (error) {
      if (!(error instanceof TypeError || error instanceof RangeError)) throw error;
    }
  };
  const selected = encoding === "auto" ? unicodeEncoding(bytes) : encoding;
  if (selected) {
    const text = fileEncodings.includes(selected) ? decode(selected) : undefined;
    if (text !== undefined) return text;
    throw Error("文件与 " + selected.toUpperCase() + " 编码不符或内容损坏，请检查文件或改选编码。");
  }
  const utf8 = decode("utf-8");
  if (utf8 !== undefined) return utf8;
  // GB18030 covers common GBK/GB2312 books. Many Big5 byte pairs are also valid GBK.
  const gb = decode("gb18030"), big5 = decode("big5");
  if (gb !== undefined && big5 !== undefined) {
    const score = text => (text.slice(0,8192).match(/[的一是了在不有他我人这這中大来來上个個到说說们們第章，。！？]/g) || []).length;
    return score(big5) > score(gb) ? big5 : gb;
  }
  if (gb !== undefined || big5 !== undefined) return gb ?? big5;
  throw Error("无法识别文本编码，请在“文件编码”中手动选择后重新打开，或检查文件是否损坏。");
}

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

// Public search suggestions use the file's base name and explicit headings only.
// Never substitute a passage, a local path, a bookmark or the user's cast list.
export function novelTopic(book, index, filename = "") {
  const stem = filename.split(/[\\/]/).pop().replace(/\.[^.]+$/, "").trim();
  const cover = book[0].title === "正文" ? book[0].lines[0] : book[0].title;
  const title = cover?.match(/^《([^《》\n]{1,80})》$/u)?.[1]
    || (/^(?:novel|book|text|untitled|正文|小说|新建文本文档|未命名|\d+)$/i.test(stem) ? "" : stem);
  const parts = [];
  if (title) parts.push("《" + title.replace(/^《|》$/g,"").slice(0,80) + "》");
  for (let i = index; i >= 0; i--) {
    const heading = book[i].title;
    if (/^第[零〇一二三四五六七八九十百千万两\d０-９]+[部卷篇]/.test(heading)) {
      if (i !== index) parts.push(heading);
      break;
    }
  }
  const chapter = book[index].title;
  if (!/^(?:正文|续读 \d+)$/.test(chapter) && !parts.includes(chapter)) parts.push(chapter);
  if (!title && !parts.some(h => !/^(?:第[零〇一二三四五六七八九十百千万两\d０-９]+[章回卷节部篇]|chapter\s+(?:\d+|[ivxlcdm]+)|序章|楔子|尾声|后记)$/i.test(h))) return "";
  return Array.from(parts.join(" ")).slice(0,160).join("");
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

// A surname plus punctuation alone is a weak signal. Require a speaking or
// personal action, an explicit interpersonal cue, or a recurring speaker.
const personalAction = /^(?:说道|问道|说|问|回答|笑道|答道|喊|叫道|摇头|点头|低声|转身|站起|看见|看到|走到|听到|想起|决定|发现|得知|来到|离开|出发|回到|失踪|遇见|遇到|救下|救了|爱上|喜欢|背叛|追杀|联手|帮助|保护|对.{1,6}(?:说|喊|笑)|(?:和|与|跟).{1,8}(?:是|一起|同行|联手))/u;
const interpersonal = /(?:遇见|遇到|重逢|帮助|喜欢|爱上|背叛|追杀|救下|救|保护|叫作|名叫|叫做|叫)(?:了)?$/u;
// Transliterations need not start with a Chinese surname. Only accept a
// phonetic spelling in a speaking/action position, never an entire clause.
const translated = /^[阿奥安艾埃尔利卢加克乌谢多拉保宁维亚娜丽托罗布苏莫米菲弗洛伊卡潘帕普达沙基什斯尼科夫瓦塔巴德叶季姆文特焦杰马林西麦梅兰雷约列廖朱赫来杜冬妮扎奇切恩吉图萨比辛彼戈涅索奎金诺乔治里法海曼柳柯察玛库琳雅内查廷顿贝迪莉霞申茨耶格肖波泽伯捷塞伦士勒泰鲍森费哈凯朗纳丹]{2,7}$/u;

function detect(lines) {
  const names = new Set(), speakers = new Map();
  for (const line of lines) {
    for (const match of line.matchAll(/(?:^|[，。！？；：“”\s]|回答|叫做|名叫|叫|指着|看见|向|对|和|与)([\u4e00-\u9fff]{2,7}?)(?=说道|问道|回答|说|问|喊|叫道|笑道|摇头|点头|察看|看|走到|转身|站起|站住|听到|想起|坐下|认为|认出|转过|指着|抬起|握住|接过|同志|先生|小姐|夫人|少尉|上尉|上校|队长|·)/gu)) {
      const name = match[1];
      if (!plausibleName(name) || name.startsWith("向")) continue;
      const tail = line.slice(match.index+match[0].length);
      const quoted = /^(?:说道|问道|回答|说|问|喊|叫道|笑道)[：，]?[“「『"]/u.test(tail);
      if (!translated.test(name)) continue;
      const named = /^(?:同志|先生|小姐|夫人|少尉|上尉|上校|队长|·)/.test(tail);
      speakers.set(name, (speakers.get(name) || 0) + (quoted || named || name.length>=3 ? 2 : 1));
    }
  }
  for (const [name, score] of speakers) {
    if (score >= 2) names.add(name);
    if (names.size >= 40) break;
  }
  for (const line of lines) {
    for (const match of line.matchAll(speaker)) {
      const name = match[1];
      if (!plausibleName(name)) continue;
      const end = match.index + match[0].length;
      const before = line.slice(Math.max(0,end-name.length-8),end-name.length);
      const after = line.slice(end,end+20);
      const paired = /(?:和|与|跟)$/.test(before) && /^(?:是|一起|同行|联手|并肩|[。！？]|$)/.test(after);
      if (interpersonal.test(before) || personalAction.test(after.replace(/^(?:却|突然|又|便)/, "")) || paired) names.add(name);
      if (names.size >= 80) return [...names];
    }
  }
  return [...names];
}

// A long sentence may introduce both people after the opening excerpt.
function pairExcerpt(sentence, a, b, evidence) {
  if (sentence.length<=110 || (evidence.text.includes(a) && evidence.text.includes(b))) return evidence;
  const [first,last] = [sentence.indexOf(a),sentence.indexOf(b)].sort((x,y)=>x-y);
  const cut = (start,end) => (start>0 ? "…" : "")+sentence.slice(Math.max(0,start),end)+(end<sentence.length ? "…" : "");
  const text = last-first<=90 ? cut(first-35,last+55)
    : cut(first-20,first+45)+" "+cut(last-20,last+45);
  return {index:evidence.index,text};
}

// Only retain bounded excerpts and paragraph references, never HTML from the book.
export function analyze(lines, fixed = [], recurring = []) {
  const candidates = fixed.length ? fixed : [...new Set([...detect(lines), ...recurring])];
  const names = fixed.length ? fixed : candidates.filter((name, _, all) =>
    !all.some(other => (name.length > other.length && name.startsWith(other) && /[说问认比回喊答走看追来]$/.test(name))
      || (other.length > name.length && other.includes(name) && !lines.some(line => line.replaceAll(other, "").includes(name)))));
  const people = new Map(), links = new Map(), plot = [];
  let first, last;
  for (const [index, line] of lines.entries()) {
    for (const match of line.matchAll(/[^。！？!?]+[。！？!?]*/gu)) {
      const sentence = match[0].trim();
      if (!sentence) continue;
      const evidence = { index, text: sentence.slice(0, 110) + (sentence.length > 110 ? "…" : "") };
      first ??= evidence;
      last = evidence;
      const present = names.filter(name => sentence.includes(name) && (fixed.length ||
        !names.some(longer => longer.length > name.length && longer.includes(name) && !sentence.replaceAll(longer, "").includes(name))));
      for (const name of present) {
        const item = people.get(name) || { name, count: 0, evidence };
        item.count += sentence.split(name).length - 1;
        people.set(name, item);
      }
      const relation = relations.find(([, test]) => test.test(sentence))?.[0];
      // A crowd or a negation gives no reliable attribution.
      let label = present.length === 2 && !/不是|没有|并非|从未|不曾/.test(sentence) ? relation : null;
      // "A met B's mother" is not evidence that A and B are relatives.
      if (label === "亲属" && /的(?:父亲|母亲|儿子|女儿|哥哥|姐姐|弟弟|妹妹)/.test(sentence)
        && !present.some(name => sentence.includes("是" + name + "的"))) label = null;
      if (present.length >= 2 && present.length <= 6) {
        present.sort();
        for (const [i, a] of present.entries()) for (const b of present.slice(i + 1)) {
          const key = JSON.stringify([a, b, label]);
          const item = links.get(key) || { a, b, label: label || "同句出现", count: 0, evidence:pairExcerpt(sentence,a,b,evidence) };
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

// Find recurring names first so a speaker in one chapter can be recognised in
// another. Keep sentence boundaries and one original passage per chapter/edge.
export async function analyzeBook(book, fixed = [], progress = () => true) {
  const people = new Map(), links = new Map(), frequency = new Map();
  let recurring = [], last = performance.now();
  const passes = fixed.length ? 1 : 2;
  for (let pass = 0; pass < passes; pass++) {
    const collect = pass === passes - 1;
    for (const [i, {lines}] of book.entries()) {
      if (performance.now() - last >= 12) {
        if (!progress(pass * book.length + i, passes * book.length)) return;
        await new Promise(resolve => setTimeout(resolve, 0));
        last = performance.now();
      }
      const result = analyze(lines, fixed, recurring);
      for (const {name,count} of result.people) {
        const counts = collect ? people : frequency;
        counts.set(name, (counts.get(name) || 0) + count);
      }
      if (!collect) continue;
      for (const {a,b,label,count,evidence} of result.links) {
        const key = JSON.stringify([a,b,label]);
        const edge = links.get(key) || {a,b,label,count:0,passages:[]};
        edge.count += count;
        edge.passages.push({chapter:i+1, paragraph:evidence.index+1, text:evidence.text, count});
        links.set(key,edge);
      }
    }
    if (!collect) recurring = [...frequency].sort((a,b) => b[1]-a[1]).slice(0,80).map(([name]) => name);
  }
  return {
    people: [...people].sort((a,b) => b[1]-a[1]).map(([name,count]) => ({name,count})),
    links: [...links.values()].sort((a,b) => b.passages.length-a.passages.length || b.count-a.count),
  };
}

export function setupNovel(host, uid, showNovel) {
  const template = document.getElementById("novel-panel");
  for (const mode of ["history","study"]) {
    const panel = template.cloneNode(true);
    for (const node of [panel, ...panel.querySelectorAll("[id]")]) node.id = node.id.replace(/^novel-/, mode + "-");
    template.after(panel);
  }
  const readers = ["novel","history","study"].map(mode => setupReader(host, uid, mode));
  let lastDocument;
  return message => {
    if (message?.type === "reading-document" && typeof message.data?.token === "string") {
      const { token } = message.data;
      if (lastDocument !== token) {
        lastDocument = token;
        showNovel();
        readers[0].readDocument(token);
      }
      return true;
    }
    return readers.some(reader => reader.receive(message));
  };
}

function setupReader(host, uid, mode) {
  const get = id => document.getElementById(mode + "-" + id);
  const study = mode === "study", history = mode === "history";
  let track = "", lessons, filename = "";
  const topicFor = n => mode === "novel" ? novelTopic(book, n-1, filename)
    : (study ? (track === "rust" ? "Rust " : "英语 ") : "") + book[n-1].title;
  function go(chapter, paragraph) {
    if (chapter !== current + 1) read(chapter - 1);
    jump(paragraph - 1);
  }
  const bookmarks = setupBookmarks(get, () => current + 1, n => book[n-1], go, change => ai.bookmark(change));
  const ai = createNovelAI(host, uid, get, mode, {
    current: () => book[current],
    at: n => book[n-1],
    topic: topicFor,
    track: () => track,
    names: () => fixed.join("、"),
    restore: (chapter, ratio, names) => {
      fixed = names.split("、").filter(Boolean);
      get("names").value = names;
      read(chapter - 1, ratio, true);
      showReader(true);
      body.scrollTop = ratio * (body.scrollHeight - body.clientHeight);
    },
    go, bookmarks,
    review: chapter => {
      const excluded = ai.excludedPeople();
      const data = graph ? graph.links.flatMap(edge => {
        if (excluded.has(edge.a) || excluded.has(edge.b)) return [];
        const hit = edge.passages.find(p=>p.chapter === chapter);
        return hit ? [{subject:edge.a,target:edge.b,detail:edge.label,paragraph:hit.paragraph}] : [];
      }) : [];
      const local = chapter === current+1 ? summary : analyze(book[chapter-1].lines,fixed);
      if (!graph) for (const edge of local.links) {
        if (excluded.has(edge.a) || excluded.has(edge.b)) continue;
        data.push({subject:edge.a,target:edge.b,detail:edge.label,paragraph:edge.evidence.index+1});
      }
      const paired = new Set(data.flatMap(row=>[row.subject,row.target]));
      for (const p of local.people) if (!paired.has(p.name) && !excluded.has(p.name)) data.push({subject:p.name,paragraph:p.evidence.index+1});
      return data.slice(0,60);
    },
    exclusionsChanged: (name,expanded) => {
      if (name===focus) focus="";
      if (name===centerName) centerName="";
      if (name===chapterPerson) chapterPerson="";
      notes(expanded);
    },
    relationsChanged: () => { if (mode === "novel") notes(); },
    showMap: full => {
      whole = full;
      notes();
      results.scrollIntoView({block:"start"});
    },
  });
  const node = (tag, text) => {
    const element = document.createElement(tag);
    element.textContent = text;
    return element;
  };
  if (mode === "novel") {
    const shortcut = action(get("save").parentElement, "人物关系图", () => get("results").scrollIntoView({block:"start"}));
    shortcut.className = "button";
    get("cast").previousElementSibling.previousElementSibling.textContent = "人物与情节";
  }
  const stage = get("stage"), select = get("chapter"), body = get("body"), results = get("results");
  const side = get("notes"), fullSide = node("dialog","");
  fullSide.className = "reading-fullside";
  fullSide.setAttribute("aria-label","阅读分析");
  side.after(fullSide);
  function closeSide() {
    if (!fullSide.open) return;
    fullSide.close();
    restoreSide();
  }
  function restoreSide() {
    if (!fullSide.contains(side)) return;
    const top = side.scrollTop;
    fullSide.before(side);
    side.scrollTop = top;
    maximize.textContent = "全屏";
    maximize.setAttribute("aria-expanded","false");
  }
  const maximize = action(get("save").parentElement,"全屏",()=>{
    if (fullSide.open) return closeSide();
    const top = side.scrollTop;
    fullSide.append(side);
    maximize.textContent = "退出全屏";
    maximize.setAttribute("aria-expanded","true");
    fullSide.showModal();
    side.scrollTop = top;
  });
  maximize.className = "button reading-maximize";
  maximize.title = "全屏查看右侧分析栏";
  maximize.setAttribute("aria-expanded","false");
  fullSide.onclose = restoreSide;
  let book = [], fixed = [], focus = "", current = 0, summary;
  const query = get("query");
  let queryBox = query;
  if (mode === "novel") {
    queryBox = node("details", "");
    queryBox.className = "reading-query";
    query.before(queryBox);
    query.hidden = false;
    queryBox.append(node("summary", ""), query);
    query.oninput = () => {
      const value = query.value.trim() || topicFor(current+1);
      queryBox.firstElementChild.textContent = value ? "检索主题 · " + value : "未识别标题，仅分析本章 · 可选填主题";
    };
  }
  function suggestQuery(value) {
    query.value = value.slice(0,160);
    if (mode === "novel") {
      queryBox.open = false;
      query.oninput();
    }
  }
  const palette = new Map();
  let whole = false, graph, graphTask, disposeMap, centerName = "", chapterPerson = "";
  function resetGraph() {
    graph = graphTask = undefined;
    centerName = chapterPerson = "";
  }
  function showReader(active) {
    if (!active) closeSide();
    get("reader").hidden = !active;
    get("import").hidden = active;
    get("back").hidden = !book.length;
    get("message").textContent = "";
  }
  function open(text, initial, topic = "", sourceBytes, name = "") {
    // Count an imported file in its original encoding, even when its UTF-8 form is larger.
    if ((sourceBytes ?? new Blob([text]).size) > maxImportBytes) throw Error("超过 8 MiB，请分卷打开。");
    const next = chapters(text, study && get("track").value === "rust");
    if (!next.length) throw Error("请先输入正文。");
    whole = mode === "novel";
    resetGraph();
    book = next;
    palette.clear();
    filename = name;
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
    queryBox.hidden = !get("search").checked;
    get("start").disabled = get("open").disabled = get("back").disabled = true;
    get("lookup").disabled = true;
    return ai.open(text, book.length, initial).then(() => {
      if (topic) {
        suggestQuery((study ? track + " " : "") + topic);
        ai.lookup();
      }
    }).finally(() => {
      get("lookup").disabled = false;
      get("start").disabled = get("open").disabled = get("back").disabled = false;
    });
  }
  function jump(index) {
    closeSide();
    body.querySelector(".novel-hit")?.classList.remove("novel-hit");
    const target = index === book[current].lines.length ? body.querySelector(".reading-supplement") || body.firstElementChild : body.children[index + 1];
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
  async function fullGraph(box,expanded) {
    if (!graph) {
      const status = node("p", "正在本地统计全文人物关系…");
      status.setAttribute("role", "status");
      box.append(status);
      graphTask = status;
      const data = await analyzeBook(book, fixed, (done,total) => {
        status.textContent = "正在本地统计全文人物关系 · " + Math.floor(done * 100 / total) + "%";
        return graphTask === status;
      });
      if (graphTask !== status || !data) return;
      graph = data;
      status.remove();
    }
    const rows = ai.relations();
    const excluded = ai.excludedPeople();
    const local = excluded.size ? {...graph,links:graph.links.filter(e=>!excluded.has(e.a) && !excluded.has(e.b))} : graph;
    const network = characterNetwork(local,rows,current+1,fixed,palette);
    const ignored = new Set(network.corrections.filter(r=>r.kind==="notPerson" && r.chapter===current+1).map(r=>r.subject));
    const highlights = whole ? null : new Set();
    if (highlights) {
      const lines = book[current].lines;
      for (const {name} of network.people)
        if (!ignored.has(name) && lines.some(line=>line.includes(name))) highlights.add(name);
      for (const row of rows) if (row.chapter===current+1 && row.kind==="relation") {
        if (!ignored.has(row.subject)) highlights.add(row.subject);
        if (!ignored.has(row.target)) highlights.add(row.target);
      }
    }
    box.append(node("p", "全文共 " + book.length + " 章 · 含后续情节" + (whole ? "" : " · 高亮「"+book[current].title+"」中的人物")));
    if (network.edges.length) {
      disposeMap = drawCharacterMap(box, network,{
        title: n => book[n-1].title, go, highlights, expanded, excluded, excludePerson:ai.excludePerson,
        selected: whole ? centerName : chapterPerson,
        choose: name => { if (whole) centerName = name; else chapterPerson = name; },
      });
      box.append(node("p","右键点击人物可标记为识别错误，本书内生效。拖动人物或画布，滚轮缩放。点连线查看关系摘要和原文，点人物高亮相关连线。点击图例高亮一类关系，再点取消。灰色虚线仅表示同句出现。"));
    } else {
      if (excluded.size) personMenu(box,excluded,ai.excludePerson);
      box.append(node("p", "全文暂无关系线索。可指定人物，或用 AI 分析全文。"));
    }
    if (network.corrections.length) {
      const details = node("details","");
      details.className = "graph-evidence";
      details.append(node("summary","AI 排除记录 · "+network.corrections.length));
      for (const row of network.corrections) {
        const caption = row.kind==="unlink" ? row.subject+" ↔ "+row.target : row.subject;
        const b = action(details,row.chapter+" · "+caption+" · "+row.detail,()=>go(row.chapter,row.paragraph));
        b.append(node("span",row.quote));
      }
      box.append(details);
    }
  }
  function notes(expanded) {
    disposeMap?.();
    disposeMap = graphTask = undefined;
    results.replaceChildren();
    const { links, plot } = summary;
    const invalid = new Set(history ? [] : ai.relations(current+1).filter(r=>r.kind==="notPerson" && !fixed.includes(r.subject)).map(r=>r.subject));
    const people = summary.people.filter(p=>!invalid.has(p.name) && !ai.excludedPeople().has(p.name));
    const heading = title => results.append(node("h3", title));
    const clue = (caption, evidence) => {
      const button = action(results, caption, () => jump(evidence.index));
      button.append(node("span", evidence.text));
    };
    if (!history) {
      const bar = node("div", "");
      bar.className = "novel-bar graph-scope";
      bar.append(node("strong", "人物关系图"));
      for (const full of [true, false]) {
        const button = action(bar, full ? "全文" : "本章", () => {
          if (whole === full) return;
          whole = full;
          graphTask = undefined;
          notes();
        });
        button.setAttribute("aria-pressed", String(whole === full));
        button.title = full ? "查看全书人物关系，含后续情节" : "在全书图上高亮本章人物";
      }
      const update = action(bar, "AI 分析全文", () => ai.reviewBook());
      update.className = "map-update";
      update.disabled = !ai.canReview();
      const box = node("div","");
      results.append(bar,box);
      fullGraph(box,expanded);
      if (whole) return;
    }
    heading("本章人物 · 提及次数");
    const cast = node("div", "");
    cast.className = "novel-bar";
    results.append(cast);
    for (const { name, count, evidence } of people) {
      const button = action(cast, name + " " + count, () => {
        focus = focus === name ? "" : name;
        chapterPerson = focus;
        notes();
        if (focus) jump(evidence.index);
      });
      button.setAttribute("aria-pressed", String(name === focus));
    }
    if (!people.length) results.append(node("p", "未识别到人物，可在上方输入人名。"));
    if (history) {
      const related = links.filter(item => !focus || item.a === focus || item.b === focus);
      heading("关系线索" + (focus ? " · " + focus : ""));
      if (!related.length) results.append(node("p", "本章暂无同句出现的两个人物。"));
      for (const item of related.slice(0, 30)) {
        clue(item.a + " ─ " + item.label + " ─ " + item.b + "  × " + item.count, item.evidence);
      }
      if (related.length > 30) results.append(node("p", "显示次数最多的 30 条，可点击人物筛选。"));
    }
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
    focus = chapterPerson = "";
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
    body.scrollTop = 0;
    if (mode !== "novel" || restore) get("notes").scrollTop = 0;
    if (history) {
      for (let n = get("ai").nextElementSibling; n; n = n.nextElementSibling) n.hidden = Boolean(unit);
    }
    if (!study && !unit) {
      summary = analyze(lines, fixed);
      if (!whole || restore) notes();
    }
    if (study) practice(get, book[index], unit?.lesson, track);
    suggestQuery(topicFor(index+1));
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
    if (!/\.(?:txt|md|markdown|json)$/i.test(file.name) && !(study && /\.rs$/i.test(file.name))) {
      event.target.value = "";
      get("message").textContent = "请选择 TXT、Markdown 或 JSON 文本文件。复杂文档请使用 OpenIDEA 查看器打开。";
      return;
    }
    if (study && /\.rs$/i.test(file.name)) get("track").value = "rust";
    event.target.value = "";
    const encoding = get("encoding");
    encoding.disabled = get("open").disabled = get("start").disabled = get("back").disabled = true;
    get("message").textContent = "正在读取文件…";
    try {
      if (file.size > maxImportBytes) throw Error("超过 8 MiB，请分卷打开。");
      const raw = decodeReadingFile(await file.arrayBuffer(), encoding.value);
      const text = /\.json$/i.test(file.name) ? importData(raw) : raw;
      await open(text, undefined, "", file.size, file.name);
    } catch (error) {
      get("message").textContent = error instanceof SyntaxError
        ? "JSON 格式无效，请检查章节数组或文件编码。" : error.message || "无法读取文件，请重新选择。";
    } finally {
      encoding.disabled = get("open").disabled = get("start").disabled = get("back").disabled = false;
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
    resetGraph();
    focus = "";
    summary = analyze(book[current].lines, fixed);
    notes();
    ai.save();
  };
  get("names").onkeydown = e => { if (e.key === "Enter") get("cast").querySelector("button").click(); };
  get("search").onchange = () => { queryBox.hidden = !get("search").checked; };
  if (study || history) {
    const title = study ? "学习工坊" : "史海拾贝";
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
        if (study) {
          get("track").value = name.startsWith("Rust") ? "rust" : "english";
          get("track").dispatchEvent(new Event("change"));
        }
        const data = study ? course(get("track").value) : historyBook(name);
        if (!get("start").disabled) open(data.text, data.notes);
      });
      button.className = "button primary";
    }
    if (history) setupToday(box,get,ai);
    if (study) {
      setupCourses(get,async (data,n)=>{
        if (get("start").disabled) return;
        await open(data.text,data.notes);
        if (lessons===data.notes && !get("reader").hidden) read(n-1);
      });
      for (let n = get("ai").nextElementSibling; n; n = n.nextElementSibling) n.hidden = true;
    }
  }
  let latestToken;
  async function readDocument(token) {
    latestToken = token;
    ai.stop();
    ai.save();
    showReader(false);
    const message = get("message");
    message.textContent = "正在读取所选文档…";
    get("open").disabled = get("start").disabled = get("back").disabled = true;
    try {
      const data = await ai.readDocument(token);
      if (latestToken !== token) return;
      const binary = atob(data.bytes);
      const bytes = new Uint8Array(binary.length);
      for (let i=0; i<binary.length; i++) bytes[i] = binary.charCodeAt(i);
      const raw = decodeReadingFile(bytes, get("encoding").value);
      await open(raw, undefined, "", bytes.length, data.name);
    } catch (error) {
      if (latestToken === token) message.textContent = error.message || "无法读取所选文档。";
    } finally {
      if (latestToken === token) get("open").disabled = get("start").disabled = get("back").disabled = false;
    }
  }
  return { receive:ai.receive, readDocument };
}
