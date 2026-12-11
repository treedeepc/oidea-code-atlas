import { describe, expect, test } from "bun:test";
import { routeGraphEdge } from "../web/atlas-core.js";

const box = (x, y, width = 210, height = 64) => ({ x, y, width, height });
const map = (a, b, extras = []) => new Map([["a", a], ["b", b], ...extras]);
const edge = { from: "a", to: "b" };
const epsilon = 0.000001;

// 解析并采样真实 SVG 命令，验证可见几何，而非复刻生产路由的分支选择。
function segments(route) {
  expect(route).not.toBe("");
  expect(route).not.toMatch(/NaN|Infinity|undefined/);
  let current = null;
  const result = [];
  for (const [, kind, coordinates] of route.matchAll(/([MLCQ])([^MLCQ]*)/g)) {
    const values = coordinates.trim().split(/[\s,]+/).map(Number);
    expect(values.every(Number.isFinite)).toBe(true);
    expect(values).toHaveLength({ M: 2, L: 2, Q: 4, C: 6 }[kind]);
    const points = [];
    for (let i = 0; i < values.length; i += 2) points.push({ x: values[i], y: values[i + 1] });
    if (kind !== "M") result.push({ kind, start: current, points, end: points.at(-1) });
    current = points.at(-1);
  }
  expect(result.length).toBeGreaterThan(0);
  return result;
}
function sample(segment, t) {
  const [a, b, c, d] = [segment.start, ...segment.points], u = 1 - t;
  if (segment.kind === "L") return { x: u * a.x + t * b.x, y: u * a.y + t * b.y };
  if (segment.kind === "Q") return {
    x: u * u * a.x + 2 * u * t * b.x + t * t * c.x,
    y: u * u * a.y + 2 * u * t * b.y + t * t * c.y
  };
  return {
    x: u ** 3 * a.x + 3 * u * u * t * b.x + 3 * u * t * t * c.x + t ** 3 * d.x,
    y: u ** 3 * a.y + 3 * u * u * t * b.y + 3 * u * t * t * c.y + t ** 3 * d.y
  };
}
// 用曲率而非控制点坐标衡量实际转弯，能抓住“切线虽对齐、视觉仍像折角”的退化。
function minimumBendRadius(path) {
  let minimum = Infinity;
  for (const segment of path.filter(item => item.kind !== "L")) for (let i = 0; i <= 40; i++) {
    const [a, b, c, d] = [segment.start, ...segment.points], t = i / 40, u = 1 - t;
    let vx, vy, ax, ay;
    if (segment.kind === "Q") {
      vx = 2 * (u * (b.x - a.x) + t * (c.x - b.x));
      vy = 2 * (u * (b.y - a.y) + t * (c.y - b.y));
      ax = 2 * (c.x - 2 * b.x + a.x); ay = 2 * (c.y - 2 * b.y + a.y);
    } else {
      vx = 3 * (u * u * (b.x - a.x) + 2 * u * t * (c.x - b.x) + t * t * (d.x - c.x));
      vy = 3 * (u * u * (b.y - a.y) + 2 * u * t * (c.y - b.y) + t * t * (d.y - c.y));
      ax = 6 * (u * (c.x - 2 * b.x + a.x) + t * (d.x - 2 * c.x + b.x));
      ay = 6 * (u * (c.y - 2 * b.y + a.y) + t * (d.y - 2 * c.y + b.y));
    }
    const turning = Math.abs(vx * ay - vy * ax);
    if (turning > epsilon) minimum = Math.min(minimum, Math.hypot(vx, vy) ** 3 / turning);
  }
  return minimum;
}
function outsideCards(path, cards) {
  for (const segment of path) for (let i = 0; i <= 32; i++) {
    const point = sample(segment, i / 32);
    for (const card of cards) {
      const inside = point.x > card.x + epsilon && point.x < card.x + card.width - epsilon &&
        point.y > card.y + epsilon && point.y < card.y + card.height - epsilon;
      expect(inside).toBe(false);
    }
  }
}
function terminal(path, target, side) {
  const last = path.at(-1);
  expect(last.kind).toBe("L");
  const dx = last.end.x - last.start.x, dy = last.end.y - last.start.y;
  expect(Math.hypot(dx, dy)).toBeGreaterThanOrEqual(32 - epsilon);
  if (side === "left" || side === "right") {
    expect(dy).toBeCloseTo(0, 6);
    expect(dx * (side === "left" ? 1 : -1)).toBeGreaterThan(0);
    expect(last.end.x).toBeCloseTo(side === "left" ? target.x - 3 : target.x + target.width + 3, 6);
  } else {
    expect(dx).toBeCloseTo(0, 6);
    expect(dy * (side === "top" ? 1 : -1)).toBeGreaterThan(0);
    expect(last.end.y).toBeCloseTo(side === "top" ? target.y - 3 : target.y + target.height + 3, 6);
  }
  const previous = path.at(-2);
  if (previous?.kind === "C" || previous?.kind === "Q") {
    const control = previous.points.at(-2);
    const tx = previous.end.x - control.x, ty = previous.end.y - control.y;
    expect(tx * dy - ty * dx).toBeCloseTo(0, 6);
    expect(tx * dx + ty * dy).toBeGreaterThan(0);
  }
}

describe("关系线与箭头的轴心连接", () => {
  test("上下左右都在卡片外结束，末段至少32单位且与曲线切线同向", () => {
    const source = box(0, 0);
    for (const [target, side] of [
      [box(380, 24), "left"], [box(-380, -20), "right"],
      [box(50, 210), "top"], [box(-40, -210), "bottom"]
    ]) {
      const positions = map(source, target), before = JSON.stringify([...positions]);
      const path = segments(routeGraphEdge(edge, positions));
      terminal(path, target, side);
      outsideCards(path, [source, target]);
      expect(JSON.stringify([...positions])).toBe(before);
    }
  });

  test("长横跨且竖向净间距很小时仍缓弯入箭，不把转弯挤到一个点", () => {
    for (const sign of [-1, 1]) for (const reverse of [false, true]) {
      const a = box(0, 124), b = box(sign * 1400, 0);
      const from = reverse ? b : a, to = reverse ? a : b;
      const path = segments(routeGraphEdge(edge, map(from, to)));
      terminal(path, to, reverse ? "top" : "bottom");
      outsideCards(path, [a, b]);
      expect(path.some(segment => segment.kind === "C")).toBe(true);
      expect(minimumBendRadius(path)).toBeGreaterThanOrEqual(18);
    }
  });

  test("跨行侧向路线有障碍时保留行间通道，局部圆弯仍不刺穿节点", () => {
    const a = box(0, 124), b = box(1400, 0), obstacle = box(500, 124);
    const path = segments(routeGraphEdge(edge, map(a, b, [["block", obstacle]])));
    terminal(path, b, "bottom");
    outsideCards(path, [a, b, obstacle]);
    expect(minimumBendRadius(path)).toBeGreaterThanOrEqual(3);
  });

  test("短间距和贴边使用外侧通道，箭尾不缩短或倒折进端点", () => {
    const source = box(0, 0);
    for (const gap of [0, 1, 20, 57]) {
      for (const [target, side] of [[box(210 + gap, 0), "top"], [box(0, 64 + gap), "right"]]) {
        for (const reverse of [false, true]) {
          const from = reverse ? target : source, to = reverse ? source : target;
          const path = segments(routeGraphEdge(edge, map(from, to)));
          terminal(path, to, side);
          outsideCards(path, [source, target]);
        }
      }
    }
  });

  test("同排跨节点仍绕上方，并避开高出端点的中间卡片", () => {
    const a = box(0, 0), b = box(620, 10);
    const obstacles = [box(260, -70, 100, 160), box(430, -20, 90, 120)];
    for (const reverse of [false, true]) {
      const from = reverse ? b : a, to = reverse ? a : b;
      const path = segments(routeGraphEdge(edge, map(from, to, obstacles.map((item, i) => ["block-" + i, item]))));
      terminal(path, to, "top");
      outsideCards(path, [a, b, ...obstacles]);
      expect(minimumBendRadius(path)).toBeGreaterThanOrEqual(18);
      const points = path.flatMap(segment => [segment.start, ...segment.points]);
      expect(Math.min(...points.map(point => point.y))).toBeLessThan(-70 - 32);
    }
  });

  test("手动部分重叠和完全同位仍有外侧路线，不穿两端卡片", () => {
    const a = box(0, 0);
    for (const b of [box(100, 20), box(15, 40), box(-100, -20), box(-15, -40), box(0, 0)]) {
      for (const reverse of [false, true]) {
        const from = reverse ? b : a, to = reverse ? a : b;
        const path = segments(routeGraphEdge(edge, map(from, to)));
        expect(Math.hypot(path.at(-1).end.x - path.at(-1).start.x,
          path.at(-1).end.y - path.at(-1).start.y)).toBeGreaterThanOrEqual(32 - epsilon);
        outsideCards(path, [a, b]);
      }
    }
  });

  test("自环使用独立外侧端口，小卡片也保留完整箭尾直线", () => {
    for (const a of [box(20, -30), box(0, 0, 8, 8)]) {
      const path = segments(routeGraphEdge({ from: "a", to: "a" }, new Map([["a", a]])));
      terminal(path, a, "right");
      expect(path[0].start.y).toBe(a.y - 3);
      expect(path[0].start).not.toEqual(path.at(-1).end);
      outsideCards(path, [a]);
    }
  });

  test("缺失或非法几何返回空路径，不生成NaN也不改输入", () => {
    expect(routeGraphEdge(edge, new Map())).toBe("");
    expect(routeGraphEdge(edge, {})).toBe("");
    expect(routeGraphEdge(edge, { get: () => box(0, 0) })).toBe("");
    for (const invalid of [box(NaN, 0), box(0, Infinity), box(0, 0, 0), box(0, 0, 10, -1),
      { x: "1", y: 0, width: 210, height: 64 }, box(Number.MAX_VALUE, 0, Number.MAX_VALUE)]) {
      expect(routeGraphEdge(edge, map(box(0, 0), invalid))).toBe("");
    }
  });
});
