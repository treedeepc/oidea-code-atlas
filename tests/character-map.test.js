import { expect, test } from "bun:test";
import { analyze, analyzeBook, chapters } from "../web/atlas-novel.js";
import { characterNetwork, arrangeCharacters, relationshipDigest } from "../web/atlas-character-map.js";

test("descriptions, objects, actions and pronoun fragments do not become repeated speakers", async () => {
  const fragments = ["向他","小说","任务","我要","高额头","蓝眼睛","白发","温厚地","小心地","许多路","方下",
    "向周围","尤其苦","小屋里","高高","你听我","小声地","保尔第一次","而在保尔","冬妮亚忽然","扎尔基听人",
    "高鼻子","小孩子","黑衣服","新情况","正在","门口","林中","回过头来","小姑娘","布尔什维克"];
  const lines = [...fragments.map(s=>s+"说：“保尔来了。”"),"保尔问：“是谁？”","冬妮亚说：“你好！”","保尔遇见冬妮亚。"];
  const local = analyze([...lines,...lines]);
  expect(local.people.map(p=>p.name).sort()).toEqual(["保尔","冬妮亚"]);
  const book = await analyzeBook(chapters("第一章\n"+lines.join("\n")+"\n第二章\n"+lines.join("\n")));
  expect(book.people.map(p=>p.name).sort()).toEqual(["保尔","冬妮亚"]);
  expect(analyze(["宁静和林舟是朋友。"],["宁静","林舟"]).people.length).toBe(2);
});

test("the graph includes peers of peers and more than eight neighbors", () => {
  const people = Array.from({length:14},(_,i)=>"人"+String.fromCharCode(65+i));
  const lines = people.slice(1).map(n=>people[0]+"与"+n+"是朋友。");
  lines.push("人B和人C是兄弟。");
  const graph = characterNetwork(analyze(lines,people),[],1,people);
  expect(graph.people.length).toBe(14);
  expect(graph.edges.length).toBe(14);
  expect(graph.edges.some(e=>e.a==="人B" && e.b==="人C")).toBe(true);
  arrangeCharacters(graph);
  expect(graph.people.every(n=>Number.isFinite(n.x+n.y))).toBe(true);
});

test("a correction replaces only the reviewed chapter, preserving unrelated links", async () => {
  const graph = await analyzeBook(chapters("第一章\n林舟和苏月是朋友。林舟遇见秦云。\n第二章\n林舟和苏月是朋友。"),["林舟","苏月","秦云"]);
  const row = {kind:"relation",subject:"苏月",target:"林舟",chapter:1,paragraph:1,detail:"同事",quote:"林舟和苏月"};
  const result = characterNetwork(graph,[row],1);
  expect(result.edges).toHaveLength(2);
  const pair = result.edges.find(e=>e.ai);
  expect(pair.label).toBe("同事");
  expect(pair.claims.map(c=>c.passages.map(p=>p.chapter))).toEqual([[1],[2]]);
  expect(pair.claims[1].count).toBe(1);
  const removed = characterNetwork(graph,[{...row,kind:"unlink"},{...row,kind:"notPerson",subject:"秦云"}],1);
  expect(removed.edges).toHaveLength(1);
  expect(removed.edges[0].claims[0].passages[0].chapter).toBe(2);
  expect(removed.corrections).toHaveLength(2);
  expect(characterNetwork(graph,[{...row,web:true}],1).edges.some(e=>e.ai)).toBe(false);
  expect(characterNetwork(graph,[],1).edges).toHaveLength(2);
});

test("an AI edge labels a role, explains the change and keeps colors across chapters", () => {
  const palette = new Map();
  const local = analyze(["林舟和苏月是朋友。","苏月救下秦云。"],["林舟","苏月","秦云"]);
  const initial = characterNetwork(local,[],1,[],palette);
  const colors = new Map(initial.people.map(p=>[p.name,p.color]));
  expect(new Set(colors.values()).size).toBe(3);
  const row = {kind:"relation",subject:"林舟",target:"苏月",chapter:2,paragraph:1,
    relationship:"师徒",detail:"林舟正式收苏月为徒。",quote:"林舟收苏月为徒。"};
  const graph = characterNetwork(local,[row],1,[],palette);
  for (const p of graph.people) expect(p.color).toBe(colors.get(p.name));
  const pair = graph.edges.find(e=>e.ai);
  expect(pair.label).toBe("师徒");
  expect(pair.kind).toBe("ai");
  const {entries,latest} = relationshipDigest(pair);
  expect(entries.map(x=>x.chapter)).toEqual([1,2]);
  expect(latest.detail).toBe(row.detail);
  expect(latest.text).toBe(row.quote);
});
