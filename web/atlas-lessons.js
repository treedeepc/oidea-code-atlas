import { englishPath } from "./atlas-english.js";
import { rustPath } from "./atlas-rust.js";
const english = [
  ["从一句话开始", "I read a book every night.", "我每天晚上读一本书。",
    "I 是主语，read 表示动作，a book 是宾语，every night 说明时间。", "book 从古英语 bōc、中古英语 bok 演变而来。试着连读 a book。",
    "说话人什么时候读书？", ["Every night", "Every morning"], 0, "every night 表示每天晚上。",
    "把读书改成写日记。", "I write in my diary every night.", "https://www.etymonline.com/word/wordbook"],
  ["第三人称与提问", "Mia reads at home. Does she read every day?", "米娅在家读书。她每天都读吗？",
    "Mia 是第三人称单数，肯定句用 reads。提问时 does 承担人称变化，后面的 read 用原形。", "read → reads 加了第三人称单数词尾。一般现在时中 read 读 /riːd/。",
    "Does Mia ___ at home?", ["reads", "read"], 1, "does 后用动词原形。", "用 play tennis 提一个类似的问题。",
    "Does Mia play tennis at home?", "https://learnenglish.britishcouncil.org/free-resources/grammar/english-grammar-reference/present-simple"],
  ["用 because 说明原因", "I walk to school because I live nearby.", "我步行上学，因为我住得近。",
    "前半句是主句，because 引导原因状语从句。从句中的 I 是主语，live 是谓语。", "nearby 在这里表示在附近。先读主句，停顿后再补上原因。",
    "为什么步行上学？", ["I live nearby.", "I like running."], 0, "because 后给出了原因。",
    "说说自己为什么学习英语。", "I study English because I want to travel.", "https://dictionary.cambridge.org/grammar/british-grammar/conjunctions-causes-reasons-results-and-purpose"],
  ["英语从哪里来", "English changed after the Norman Conquest.", "诺曼征服之后，英语发生了变化。",
    "changed 为一般过去时。after 后面接名词短语，说明时间。", "英语经历了古英语、中古英语和现代英语等阶段。1066 年诺曼征服后，法语对英语词汇产生了深远影响。",
    "哪个词表示事情已经发生？", ["English", "changed"], 1, "动词 change 加 d 构成过去式。",
    "用 after 描述一次变化。", "My plans changed after lunch.", "https://www.englishclub.com/history-of-english/"],
];


export function course(track) {
  const notes = new Map(), isRust = track === "rust";
  const stages = isRust ? rustPath : englishPath(english);
  const text = stages.flatMap(([stage, lessons]) => lessons.map((row, index) => {
    const [title,sample,meaning,grammar,word,question,choices,correct,why,exercise,example,source] = row;
    const line = sample.replace(/\n\s*/g, ' ');
    const i = notes.size;
    const swap = (i * 7 + Math.floor(i / 3)) % 5 < 2;
    const options = swap ? [...choices].reverse() : choices;
    const answer = swap ? 1 - correct : correct;
    const lesson = {sample,question,options,why,exercise,example,answer};
    notes.set(i+1,{stage,number:index+1,builtin:true,summary:meaning,lesson,items:[
      {kind:"grammar",subject:title,detail:grammar,paragraph:1,quote:line},
      {kind:"word",subject:title,detail:word,paragraph:1,quote:line},
    ],source:{title:isRust ? "Rust 官方教程" : "英语学习参考", url:isRust ? "https://doc.rust-lang.org/book/"+source+".html" : source}});
    return "# " + title + "\n" + line + "\n" + meaning + "\n" + grammar + "\n" + word;
  })).join("\n");
  return {text,notes};
}

export function practice(get, chapter, lesson, track) {
  const root = get("practice");
  root.replaceChildren();
  function add(tag, text, action) {
    const el = document.createElement(tag);
    el.textContent = text;
    if (action) { el.onclick = action; el.className = "button"; }
    root.append(el);
    return el;
  }
  if (track === "english") {
    add("h3","先听，再跟读");
    window.speechSynthesis?.getVoices();
    const line = add("select","");
    line.setAttribute("aria-label","跟读句子");
    for (const text of (lesson ? [chapter.lines[0]] : chapter.lines).filter(t => /[a-z]/i.test(t)).flatMap(t => t.split(/(?<=[.?!])\s+/)).slice(0,100)) {
      line.add(new Option(text.slice(0,80),text.slice(0,400)));
    }
    const status = add("p","");
    for (const [name,rate] of [["慢速",.7],["常速",1]]) add("button",name,()=>{
      if (!line.value || !window.speechSynthesis) { status.textContent = "没有可读文本或当前窗口不支持朗读。"; return; }
      const voice = speechSynthesis.getVoices().find(v => v.localService && v.lang.startsWith("en"));
      if (!voice) { status.textContent = "未找到本机英语语音，请安装后重试。"; return; }
      speechSynthesis.cancel();
      const utterance = new SpeechSynthesisUtterance(line.value);
      utterance.lang = voice.lang; utterance.voice = voice; utterance.rate = rate;
      utterance.onerror = () => { status.textContent = "朗读中断，可重新尝试。"; };
      status.textContent = "听完后，试着遮住原文复述。";
      speechSynthesis.speak(utterance);
    });
    add("button","停止",()=>window.speechSynthesis?.cancel());
  }
  if (lesson) {
    add("h3",lesson.question);
    lesson.options.forEach((option,i)=>add("button",option,()=>{ feedback.textContent = i===lesson.answer ? "答对了！"+lesson.why : "再试试。"+lesson.why; }));
    const feedback = add("p","");
  }
  add("h3",track === "rust" ? "改写代码 · 不执行" : "表达练习");
  add("p",lesson?.exercise || "用自己的话重写上面的例子。");
  const draft = add("textarea","");
  draft.id = "study-draft"; draft.maxLength = 2000; draft.rows = 3;
  draft.setAttribute("aria-label","练习草稿");
  draft.value = chapter.draft || "";
  draft.oninput = () => { chapter.draft = draft.value; };
  add("p","草稿仅保留在当前窗口。点击 AI 分析会一并发送草稿，反馈随笔记保存。");
  if (lesson) {
    const details = add("details","");
    const summary = document.createElement("summary");
    summary.textContent = "查看参考答案";
    const answer = document.createElement("p");
    answer.textContent = lesson.example;
    details.append(summary,answer);
  }
}

export function reviewStage(parent, notes, stage, go) {
  const rows = [...notes].filter(([,note]) => note.stage === stage);
  const title = document.createElement("summary");
  title.textContent = "阶段复习 · " + rows.length + " 题";
  parent.append(title);
  const area = document.createElement("div");
  parent.append(area);
  function add(tag, text) {
    const el = document.createElement(tag);
    el.textContent = text;
    area.append(el);
    return el;
  }
  let index = 0;
  const mistakes = [];
  function show() {
    area.replaceChildren();
    if (index === rows.length) {
      add("strong","答对 " + (index - mistakes.length) + " / " + index);
      for (const n of mistakes) add("button","复习第 " + n + " 课").onclick = () => go(n);
      add("button","再练一次").onclick = () => { mistakes.length = 0; index = 0; show(); };
      return;
    }
    const [n,{lesson}] = rows[index];
    add("strong", (index+1) + " / " + rows.length + " · 第 " + n + " 课");
    add("pre",lesson.sample);
    add("p",lesson.question);
    lesson.options.forEach((value,i) => {
      add("button",value).onclick = () => {
        for (const btn of area.querySelectorAll("button")) btn.disabled = true;
        if (i !== lesson.answer) mistakes.push(n);
        add("p",(i === lesson.answer ? "答对了。" : "正确答案为 " + lesson.options[lesson.answer] + "。") + lesson.why);
        add("button",index+1 === rows.length ? "查看成绩" : "下一题").onclick = () => { index++; show(); };
      };
    });
  }
  show();
}
