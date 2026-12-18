import { expect, test } from "bun:test";
import { analyze, analyzeBook, chapters, decodeReadingFile, novelTopic } from "../web/atlas-novel.js";

test("detect Chinese books without a BOM and keep them identical to the UTF-8 text", () => {
  const gbk = Buffer.from("b5dad2bbd5c220b3f5bcfb0d0ac1d6d6dbd3ebcbd5d4c2a1a3","hex");
  const text = "第一章 初见\r\n林舟与苏月。";
  expect(decodeReadingFile(gbk)).toBe(text);
  expect(decodeReadingFile(gbk,"gb18030")).toBe(text);
  expect(decodeReadingFile(new TextEncoder().encode("\ufeff"+text).buffer)).toBe(text);
  expect(decodeReadingFile(Buffer.from("b5dad2bbd5c20a95328236","hex"))).toBe("第一章\n𠀀");
  const big5 = Buffer.from("b2c4a440b3b920acdbb94a0ab36fac4fa440a5bba470bba1a143","hex");
  expect(decodeReadingFile(big5)).toBe("第一章 相遇\n這是一本小說。");
  expect(decodeReadingFile(big5,"big5")).toBe(decodeReadingFile(big5));
  expect(() => decodeReadingFile(gbk,"utf-8")).toThrow("UTF-8");
});

test("import UTF-16 in either byte order and allow manual selection for ambiguous files", () => {
  const text = "第一章\r\n林舟🌙";
  for (const bom of ["\ufeff",""]) {
    const bytes = Buffer.from(bom+text,"utf16le");
    expect(decodeReadingFile(bytes)).toBe(text);
    expect(decodeReadingFile(bytes.swap16())).toBe(text);
  }
  expect(decodeReadingFile(Buffer.from("春风","utf16le"),"utf-16le")).toBe("春风");
  expect(decodeReadingFile(Uint8Array.of(0x93,65,0x94),"windows-1252")).toBe("“A”");
});

test("do not silently substitute damaged bytes, import binary archives or read oversized books", () => {
  expect(() => decodeReadingFile(Uint8Array.of(0x81))).toThrow("文件编码");
  expect(() => decodeReadingFile(Uint8Array.of(0xef,0xbb,0xbf,0xd6))).toThrow("UTF-8");
  expect(() => decodeReadingFile(Uint8Array.of(0xff,0xfe,65))).toThrow("UTF-16");
  expect(() => decodeReadingFile(Uint8Array.of(80,75,3,4))).toThrow("纯文本");
  expect(() => decodeReadingFile(new Uint8Array(8*1024*1024+1))).toThrow("8 MiB");
});

test("split headings and keep the current analysis independent of later chapters", () => {
  const book = chapters("楔子\r\n风起。\r\n第一章 雨夜\n林舟救下了苏月。\n## 离别\n苏月却背叛了林舟。\nChapter 3\n尾声。");
  expect(book.map(c => c.title)).toEqual(["楔子", "第一章 雨夜", "离别", "Chapter 3"]);
  const current = analyze(book[1].lines);
  expect(current.people.map(p => p.name)).toEqual(["林舟", "苏月"]);
  expect(current.links.map(r => r.label)).toEqual(["救助"]);
  expect(analyze(book[2].lines).links[0].label).toBe("背叛");
});

test("track changes and keep evidence in narrative order", () => {
  const story = analyze(["林舟和苏月是好友。", "林舟发现了密信。苏月背叛了林舟。"]);
  expect(story.plot.map(item => item.tag)).toEqual(["同行", "发现", "背叛"]);
  expect(story.links[1].evidence.index).toBe(1);
  expect(story.people[0].count).toBe(3);
});

test("manual cast uses literal names and avoids attributing crowds or negations", () => {
  const story = analyze(["A+和B不是兄妹。", "C救了A+和B。"], ["A+", "B", "C"]);
  expect(story.links).toHaveLength(3);
  expect(story.links.every(r => r.label === "同句出现")).toBe(true);
  expect(story.links[0].count).toBe(2);
});

test("handle empty input and paginate long unbroken prose without splitting Unicode", () => {
  expect(chapters(" \r\n ")).toEqual([]);
  const prose = "月🌙".repeat(20000);
  const book = chapters(prose);
  expect(book.length).toBeGreaterThan(1);
  expect(book.flatMap(c => c.lines).join("")).toBe(prose);
});

test("infer translated names from recurring speaker cues without counting overlapping shorter names", () => {
  const local = analyze(["保尔说：“你好！”", "保尔问道：“哪里？”", "阿尔焦姆说：“这里。”", "阿尔焦姆点头。", "保尔和阿尔焦姆是兄弟。"]);
  expect(local.people.map(p=>p.name)).toContain("保尔");
  expect(local.people.map(p=>p.name)).not.toContain("阿尔焦");
  expect(local.links.some(l=>l.label==="亲属" && [l.a,l.b].includes("保尔") && [l.a,l.b].includes("阿尔焦姆"))).toBe(true);
});

test("whole book counts distinct chapters per relationship and keeps paragraph anchors", async () => {
  const book = chapters("第一章\n林舟与苏月是好友。苏月和林舟是朋友。\n第二章\n林舟。\n第三章\n苏月。\n苏月和林舟是好友。\n林舟救下苏月。");
  const {links} = await analyzeBook(book, ["苏月","林舟"]);
  expect(links).toHaveLength(2);
  expect(links[0].count).toBe(3);
  expect(links[0].passages.map(p => [p.chapter,p.paragraph])).toEqual([[1,1],[3,2]]);
  expect(links[1].label).toBe("救助");
  expect((await analyzeBook(book, ["林舟"])).links).toHaveLength(0);
});
test("recognizes recurring speakers in chapters without dialogue cues", async () => {
  const graph = await analyzeBook(chapters("第一章\n保尔说。保尔问。\n第二章\n冬妮亚说。冬妮亚问。\n第三章\n保尔遇见冬妮亚。"));
  expect(graph.links.some(l => l.label === "相遇" && l.passages[0].chapter === 3)).toBe(true);
});

test("search suggestions use headings and the base name without exposing paths or prose", () => {
  const book = chapters("第二部\n第四章\n私人正文");
  expect(novelTopic(book,1,"C:\\用户\\远海来信.txt")).toBe("《远海来信》 第二部 第四章");
  expect(novelTopic(book,1)).toBe("");
  expect(novelTopic(chapters("私人正文"),0)).toBe("");
  expect(novelTopic(chapters("《海岛故事》\n第一章\n正文"),1)).toBe("《海岛故事》 第一章");
  expect(novelTopic(chapters("# 初遇\n正文"),0)).toBe("初遇");
});

test("references to a third person's parent are not kinship evidence", () => {
  const cast = ["林舟","苏月"];
  expect(analyze(["林舟见到了苏月的母亲。"],cast).links[0].label).toBe("同句出现");
  expect(analyze(["林舟是苏月的父亲。"],cast).links[0].label).toBe("亲属");
});
