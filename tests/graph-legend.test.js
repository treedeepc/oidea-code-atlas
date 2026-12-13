import { describe, expect, test } from "bun:test";
import { relationLegendType } from "../web/atlas-core.js";

describe("关系图例分类与高亮规则", () => {
  const edge = (kind, confidence = "confirmed") => ({ kind, confidence });

  test("四类图例互斥，采用蓝紫橙绿四类视觉身份", () => {
    expect(relationLegendType(edge("contains"))).toBe("structure");
    expect(relationLegendType(edge("calls"))).toBe("call");
    expect(relationLegendType(edge("renders"))).toBe("call");
    expect(relationLegendType(edge("declares-dependency"))).toBe("dependency");
    expect(relationLegendType(edge("resolves-dependency"))).toBe("dependency");
    expect(relationLegendType(edge("locks-dependency"))).toBe("dependency");
    expect(relationLegendType(edge("references"))).toBe("reference");
  });

  test("候选关系无论底层关系类型均归到候选虚线，选中时可独立突出", () => {
    for (const kind of ["contains", "calls", "renders", "locks-dependency", "references"]) {
      expect(relationLegendType(edge(kind, "candidate"))).toBe("candidate");
    }
  });

  test("未知关系和不完整记录有安全的中性引用样式", () => {
    expect(relationLegendType(edge("unknown"))).toBe("reference");
    expect(relationLegendType(null)).toBe("reference");
  });
});
