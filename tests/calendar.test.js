import { test, expect } from "bun:test";
import { dayFacts } from "../web/atlas-reading-home.js";

test("the local calendar covers every date including leap day", () => {
  const days = new Set();
  for (let day=1;day<=366;day++) {
    const {name,rows}=dayFacts(new Date(2000,0,day));
    days.add(name);
    expect(rows).toHaveLength(3);
    for (const [year,title] of rows) {
      expect(Number.isInteger(year) && year!==0).toBe(true);
      expect(title.trim().length).toBeGreaterThan(0);
    }
  }
  expect(days.size).toBe(366);
  expect(days.has("2月29日")).toBe(true);
});
