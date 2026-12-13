import { test, expect } from "bun:test";
import { translatedNodePositions, nodesInSelectionRect, graphPoint, NODE_POSITION_LIMIT } from "../web/atlas-core.js";

test("多选拖动在非1倍缩放与负坐标下使用同一图坐标位移", () => {
  const view = { zoom: .4, panX: 40, panY: -20 };
  const start = graphPoint({ x: 100, y: 80 }, view), end = graphPoint({ x: 130, y: 64 }, view);
  const original = { first: { x: -120, y: 50 }, second: { x: 270, y: -80 } };
  const moved = translatedNodePositions(original, { x: end.x - start.x, y: end.y - start.y });
  expect(moved).toEqual({ first: { x: -45, y: 10 }, second: { x: 345, y: -120 } });
  expect(moved.second.x - moved.first.x).toBe(original.second.x - original.first.x);
  expect(moved.second.y - moved.first.y).toBe(original.second.y - original.first.y);
  expect(original.first).toEqual({ x: -120, y: 50 });
});

test("触及坐标上限时整组共同限幅，不改变相对位置", () => {
  const limit = NODE_POSITION_LIMIT;
  const original = { near: { x: limit - 10, y: -limit + 5 }, far: { x: 20, y: 30 } };
  expect(translatedNodePositions(original, { x: 80, y: -40 })).toEqual({
    near: { x: limit, y: -limit }, far: { x: 30, y: 25 }
  });
  expect(translatedNodePositions(original, { x: NaN, y: 0 })).toEqual({});
});

test("正向反向框选命中相交节点，只碰边与零面积不纳入", () => {
  const positions = new Map([
    ["a", { x: 10, y: 20, width: 100, height: 60 }],
    ["b", { x: 150, y: 90, width: 100, height: 60 }],
    ["outside", { x: 300, y: 20, width: 100, height: 60 }]
  ]);
  expect(nodesInSelectionRect(positions, { x: 0, y: 0 }, { x: 200, y: 100 })).toEqual(["a", "b"]);
  expect(nodesInSelectionRect(positions, { x: 200, y: 100 }, { x: 0, y: 0 })).toEqual(["a", "b"]);
  expect(nodesInSelectionRect(positions, { x: 110, y: 20 }, { x: 150, y: 80 })).toEqual([]);
  expect(nodesInSelectionRect(positions, { x: 0, y: 0 }, { x: 0, y: 100 })).toEqual([]);
});
