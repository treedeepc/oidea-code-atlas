import { expect, test } from "bun:test";
import { analyze, chapters } from "../web/atlas-novel.js";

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
