import { describe, expect, test } from "bun:test";
import { parseStreamingAnalysis } from "../web/atlas-markdown.js";

describe("增量解读只展示已到齐的正文", () => {
  test("完整结果与任意分块前缀可以在完成前读取 Markdown", () => {
    const value = { title: "错误处理", markdown: "## 源码事实\n调用 **run**。\n\n" + String.fromCharCode(96).repeat(3) + "rust\nfn run() {}\n" + String.fromCharCode(96).repeat(3), citations: ["source-1"] };
    const wire = JSON.stringify(value);
    let sawPartial = false;
    for (let end = 1; end <= wire.length; end++) {
      const actual = parseStreamingAnalysis(wire.slice(0, end));
      expect(value.title.startsWith(actual.title)).toBe(true);
      expect(value.markdown.startsWith(actual.markdown)).toBe(true);
      if (actual.markdown && actual.markdown !== value.markdown) sawPartial = true;
    }
    expect(sawPartial).toBe(true);
    expect(parseStreamingAnalysis(wire)).toEqual({ title: value.title, markdown: value.markdown });
  });
  test("跨批转义、引号和 Unicode 代理对不闪现半个字符", () => {
    const wire = '{"title":"\\u6e90\\u7801","markdown":"A\\nB\\tC\\\\D\\"E\\uD83D\\uDE80Z"}';
    const expected = "A\nB\tC\\D\"E🚀Z";
    for (let end = 1; end <= wire.length; end++) {
      const actual = parseStreamingAnalysis(wire.slice(0, end));
      expect(expected.startsWith(actual.markdown)).toBe(true);
      expect(/[\ud800-\udbff]$/u.test(actual.markdown)).toBe(false);
    }
    expect(parseStreamingAnalysis(wire)).toEqual({ title: "源码", markdown: expected });
  });
  test("顶层字符串和转义字段名可识别，嵌套内容不能冒充正文", () => {
    const nested = '{"metadata":{"markdown":"假的正文"},"citations":[{"title":"别的标题"}],"ti\\u0074le":"真实标题","markdown":"真实正文"}';
    expect(parseStreamingAnalysis(nested)).toEqual({ title: "真实标题", markdown: "真实正文" });
    expect(parseStreamingAnalysis('{"metadata":{"markdown":"假的正文"}')).toEqual({ title: "", markdown: "" });
  });
  test("JSON 代码围栏逐步到达不进入正文，HTML 保持纯文本交给安全渲染器", () => {
    const fence = String.fromCharCode(96).repeat(3);
    const wire = fence + 'json\n{"title":"T","markdown":"<img src=x onerror=alert(1)> **正文**","citations":[]}\n' + fence;
    expect(parseStreamingAnalysis(wire)).toEqual({ title: "T", markdown: "<img src=x onerror=alert(1)> **正文**" });
    expect(parseStreamingAnalysis(fence + "jso")).toEqual({ title: "", markdown: "" });
  });
  test("取消时未闭合段保留可读前缀，非法转义不变成可执行文本", () => {
    expect(parseStreamingAnalysis('{"title":"T","markdown":"已收到正文\\')).toEqual({ title: "T", markdown: "已收到正文" });
    expect(parseStreamingAnalysis('{"title":"T","markdown":"x\\u12')).toEqual({ title: "T", markdown: "x" });
    expect(parseStreamingAnalysis('{"title":"T","markdown":"x\\q')).toEqual({ title: "T", markdown: "" });
  });
  test("不解析空输入或错误协议，不从超过上限的内容截去开头再猜测", () => {
    for (const raw of [null, "", "[]", "data: xxx", '{"markdown":"' + "a".repeat(524288)]) {
      expect(parseStreamingAnalysis(raw)).toEqual({ title: "", markdown: "" });
    }
  });
});
