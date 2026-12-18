import { expect, test } from "bun:test";
import { course } from "../web/atlas-lessons.js";
import { historyBook, importData } from "../web/atlas-history.js";
import { bookId, visibleItems } from "../web/atlas-novel-ai.js";
import { chapters } from "../web/atlas-novel.js";

test("all reading selections have grounded notes and public references", () => {
  for (const {text,notes} of [course("rust"),course("english"),historyBook("中国史"),historyBook("世界史")]) {
    const book = chapters(text);
    expect(book.length).toBe(notes.size);
    for (const [chapter, note] of notes) {
      expect(note.source.url.startsWith("https://")).toBe(true);
      for (const row of note.items) expect(book[chapter-1].lines[row.paragraph-1]).toContain(row.quote);
    }
  }
});

test("chapter cutoff excludes later events when requested", () => {
  const {notes} = historyBook("中国史");
  expect(visibleItems(notes, 2, "event").map(x => x.year)).toEqual([-700000,-10000]);
  expect(visibleItems(notes, 2, "relation")).toHaveLength(2);
});

test("book identity survives line endings and separates study tracks", async () => {
  expect(await bookId("rust/abc\r\nxyz")).toBe(await bookId("rust/abc\nxyz"));
  expect(await bookId("rust/abc")).not.toBe(await bookId("english/abc"));
});

test("import JSON and preserve indentation for Rust", () => {
  const input = JSON.stringify([{title:"Rust",text:"fn main() {\n    let a = 1;\n}"}]);
  expect(chapters(importData(input),true)[0].lines[1]).toBe("    let a = 1;");
  expect(()=>importData('[{"title":"空白"}]')).toThrow();
});

test("six stages per course, distinct assignments and complete answers", () => {
  for (const track of ["english","rust"]) {
    const {text,notes} = course(track);
    expect(notes.size).toBe(36);
    expect(new Set(chapters(text).map(ch=>ch.title)).size).toBe(notes.size);
    expect(new Set([...notes.values()].map(n=>n.stage)).size).toBe(6);
    for (const [i,{lesson,number}] of notes) {
      expect(number).toBe((i-1)%6+1);
      expect(lesson.options[lesson.answer]).toBeTruthy();
      expect(new Set(lesson.options).size).toBe(2);
      for(const key of ["question","why","exercise","sample","example"]) expect(lesson[key].trim().length).toBeGreaterThan(1);
      if (track === "rust") expect(lesson.sample).toContain("fn main()");
    }
  }
});

test("chronologies preserve durations, topic coverage and chronological ordering", () => {
  for (const [name, count] of [["中国史",43],["世界史",50]]) {
    const {notes} = historyBook(name);
    const rows = [...notes.values()];
    expect(rows.length).toBe(count);
    expect(new Set(rows.map(row => row.stage)).size).toBe(6);
    const years = rows.map(row => row.year);
    expect(years).toEqual([...years].sort((a,b)=>a-b));
    expect(years.at(-1)).toBeGreaterThan(2010);
    for (const row of rows) {
      expect(row.date).toBeTruthy();
      expect(row.items.map(i => i.kind)).toEqual(["cause","event","impact","debate","relation"]);
    }
  }
});
