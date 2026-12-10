import { test, expect, describe } from "bun:test";
import {
  normalizeGraph, indexGraph, initialExpanded, visibleGraph, ancestors, descendants, relations,
  shortestPath, findNode, layoutGraph, sameAnchor, sameNoteSource, sameSourceFamily, matchingBinding,
  relatedNote, noteBody, sourceLines, restoreView, collectAnchors, validateBundle, RequestGate, label, canUpdateRequest,
  boundPayload, SOURCE_BOUND_REQUESTS, recordsForSource, analysisIsCurrent, wheelIntent
} from "../web/atlas-core.js";
import { ChunkAssembler, encodeTransport } from "../web/atlas-transport.js";
import { makeFixture } from "./ui-fixture.js";

const clone = value => structuredClone(value);
const baseView = graph => ({ expanded: initialExpanded(graph), hidden: [], pinned: [], path: [], query: "",
  selectedNode: null, focusedNode: null });
const ids = nodes => nodes.map(node => node.id);
const anchor = () => makeFixture().graph.nodes.find(n => n.id === "build").source;

describe("图可见性与有界证据", () => {
  test("24个外部依赖按多列分区布局，节点不重叠且范围紧凑", () => {
    const { graph } = makeFixture();
    for (let n = 0; n < 24; n++) graph.nodes.push({
      id: "dependency-" + n, name: "dependency_" + n, qualifiedName: "dependency_" + n,
      kind: "package", external: true, parentId: "root", packageId: "external-package-" + n
    });
    const visible = visibleGraph(graph, baseView(graph));
    const layout = layoutGraph(visible.nodes, graph);
    const dependencies = visible.nodes.filter(node => node.external).map(node => layout.positions.get(node.id));
    expect(new Set(dependencies.map(p => p.x)).size).toBeGreaterThanOrEqual(4);
    expect(layout.height).toBeLessThan(2000);
    expect(layout.groups.map(group => group.kind)).toEqual(["workspace", "external"]);
    const boxes = [...layout.positions.values()];
    for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
      const a = boxes[i], b = boxes[j];
      expect(a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y).toBe(true);
    }
    expect(layoutGraph(visible.nodes, graph).positions).toEqual(layout.positions);
  });
  test("触控板双向滚动保持缩放不变，ctrl/meta捏合才缩放", () => {
    expect(wheelIntent({ deltaX: 48, deltaY: 96, deltaMode: 0 })).toEqual({ kind: "pan", dx: -48, dy: -96 });
    expect(wheelIntent({ deltaX: 1, deltaY: 2, deltaMode: 1 })).toEqual({ kind: "pan", dx: -16, dy: -32 });
    expect(wheelIntent({ deltaY: -40, ctrlKey: true }).kind).toBe("zoom");
    expect(wheelIntent({ deltaY: -40, ctrlKey: true }).factor).toBeGreaterThan(1);
    expect(wheelIntent({ deltaY: 40, metaKey: true }).factor).toBeLessThan(1);
  });
  test("默认展示工作区包/目标/模块，外部符号与深层函数折叠", () => {
    const { graph } = makeFixture();
    const visible = visibleGraph(graph, baseView(graph));
    expect(ids(visible.nodes)).toContain("dep");
    expect(ids(visible.nodes)).toContain("index");
    expect(ids(visible.nodes)).not.toContain("build");
    expect(ids(visible.nodes)).not.toContain("dep-fn");
    expect(label("new-language-kind")).toBe("new-language-kind");
  });
  test("显式展开模块才显示其函数；隐藏祖先也隐藏固定后代", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.expanded.push("index");
    expect(ids(visibleGraph(graph, view).nodes)).toContain("build");
    view.hidden = ["index"]; view.pinned = ["build"];
    expect(ids(visibleGraph(graph, view).nodes)).not.toContain("build");
  });
  test("查询跨折叠层级并保留祖先路径，不凭空加载外部源码", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.query = "build";
    expect(ids(visibleGraph(graph, view).nodes)).toEqual(["root", "pkg", "lib", "index", "build"]);
    expect(graph.nodes).toHaveLength(13);
  });
  test("类型过滤与入口过滤不丢上下文", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    const result = visibleGraph(graph, view, { kind: "type" });
    expect(ids(result.nodes)).toContain("model");
    expect(ids(result.nodes)).not.toContain("build");
    expect(ids(visibleGraph(graph, view, { kind: "entry" }).nodes)).toContain("build");
  });
  test("候选调用开关改变路径证据，不把它升级为确认边", () => {
    const { graph } = makeFixture();
    expect(shortestPath(graph, "build", "write")).toEqual(["build", "write"]);
    expect(shortestPath(graph, "build", "write", { candidates: false })).toEqual([]);
    expect(shortestPath(graph, "write", "build")).toEqual([]);
    expect(shortestPath(graph, "write", "build", { undirected: true })).toEqual(["write", "build"]);
    expect(graph.edges.find(e => e.id === "call").confidence).toBe("candidate");
  });
  test("上游和下游遵守边方向，并在循环中终止", () => {
    const { graph } = makeFixture();
    graph.edges.push({ id: "back", from: "write", to: "build", kind: "references", confidence: "confirmed" });
    expect([...relations(graph, "write", "upstream", { edgeKind: "calls" })]).toEqual(["write", "build"]);
    expect([...relations(graph, "build", "downstream", { edgeKind: "calls" })]).toEqual(["build", "write"]);
    expect(shortestPath(graph, "build", "missing")).toEqual([]);
  });
  test("损坏层级循环与悬空边不能产生无限遍历", () => {
    const { graph } = makeFixture();
    graph.nodes.find(n => n.id === "root").parentId = "lib";
    graph.edges.push({ id: "dangling", from: "missing", to: "build", kind: "calls" });
    const normalized = normalizeGraph(graph), index = indexGraph(normalized);
    expect(normalized.edges.find(e => e.id === "dangling")).toBeUndefined();
    expect(ancestors("lib", index).length).toBeLessThan(4);
    expect(descendants("root", index).size).toBeLessThanOrEqual(graph.nodes.length);
  });
  test("渲染上限优先保留选择与路径，全量等价列表仍保留结果", () => {
    const { graph } = makeFixture(), view = baseView(graph);
    view.expanded.push("index", "store", "dep"); view.selectedNode = "dep-fn"; view.path = ["build"];
    const result = visibleGraph(graph, view, { limit: 3 });
    expect(result.nodes).toHaveLength(3);
    expect(result.truncated).toBe(true);
    expect(ids(result.nodes)).toContain("dep-fn");
    expect(ids(result.nodes)).toContain("build");
    expect(result.allNodes.length).toBeGreaterThan(3);
    const layout = layoutGraph(result.nodes, graph);
    expect([...layout.positions.values()].every(p => Number.isFinite(p.x + p.y))).toBe(true);
  });
  test("同名终点不能被随意挑选，保存视图忽略已失效节点", () => {
    const { graph } = makeFixture();
    graph.nodes.push({ ...graph.nodes.find(n => n.id === "write"), id: "write2", qualifiedName: "other::write" });
    expect(findNode(graph, "write")).toBeNull();
    expect(findNode(graph, "other::write").id).toBe("write2");
    const view = restoreView({ selectedNode: "gone", expanded: ["index", "gone"], pinned: ["build"], zoom: Infinity }, graph);
    expect(view.selectedNode).toBeNull();
    expect(view.expanded).toEqual(["index"]);
    expect(Number.isFinite(view.zoom)).toBe(true);
  });
});

describe("来源、版本与安全文本", () => {
  test("同路径同符号的其它项目或registry/fork解读不串读", () => {
    const current = anchor();
    const own = { id: "own", anchors: [current], status: "saved", graphSnapshotId: current.snapshotId };
    const variants = [
      source => { source.projectId = "other-project"; },
      source => { source.package.id = "other-fork"; },
      source => { source.package.source = "registry+https://other.invalid"; },
      source => { source.package.version = "9.9.9"; },
      source => { source.package.checksum = "different"; },
      source => { source.kind = "trait"; }
    ].map((change, n) => { const source = clone(current); change(source); return { ...own, id: "other-" + n, anchors: [source] }; });
    expect(recordsForSource([own, ...variants], current).map(record => record.id)).toEqual(["own"]);
    expect(analysisIsCurrent(own, current, current.snapshotId)).toBe(true);
    const changed = clone(own); changed.anchors[0].contentHash = "c".repeat(64);
    expect(analysisIsCurrent(changed, current, current.snapshotId)).toBe(false);
    expect(analysisIsCurrent({ ...own, status: "historical" }, current, current.snapshotId)).toBe(false);
    expect(analysisIsCurrent(own, current, current.snapshotId, true)).toBe(false);
  });
  test("全图快照和行号变化不会让同源笔记失配", () => {
    const a = anchor(), b = clone(a);
    b.snapshotId = "new-index"; b.range.start.line = 80;
    expect(sameAnchor(a, b)).toBe(false);
    expect(sameNoteSource(a, b, "project-usage")).toBe(true);
  });
  test("同版本不同来源、正文哈希、features、提交都不能误匹配", () => {
    const a = anchor();
    for (const change of [
      b => { b.package.source = "registry+https://another.invalid"; },
      b => { b.contentHash = "b".repeat(64); },
      b => { b.package.features = ["unstable"]; },
      b => { b.gitCommit = "new-commit"; },
      b => { b.analysisConfig = "different-target"; }
    ]) {
      const b = clone(a); change(b); expect(sameNoteSource(a, b)).toBe(false);
    }
  });
  test("已解析第三方源码可跨项目与缓存路径，项目用法不能", () => {
    const a = makeFixture().graph.nodes.find(n => n.id === "dep-fn").source;
    const b = clone(a); b.projectId = "other-project";
    b.path = "/different/cache/test_log/src/lib.rs"; b.package.manifestPath = "/different/cache/test_log/Cargo.toml";
    b.package.id = "cargo-id-at-another-cache"; b.snapshotId = "other-snapshot";
    expect(sameNoteSource(a, b, "library-source")).toBe(true);
    expect(sameNoteSource(a, b, "project-usage")).toBe(false);
    b.package.resolved = false;
    expect(sameNoteSource(a, b, "library-source")).toBe(false);
  });
  test("git包新提交是同一来源族，但必须显式迁移版本", () => {
    const a = makeFixture().graph.nodes.find(n => n.id === "dep-fn").source;
    a.package.source = "git+https://example.invalid/library#111";
    const b = clone(a); b.package.source = "git+https://example.invalid/library#222";
    expect(sameSourceFamily(a, b)).toBe(true);
    expect(sameNoteSource(a, b)).toBe(false);
  });
  test("相同features集合与包内路径归一化可正确关联", () => {
    const a = anchor(), b = clone(a);
    a.package.features = ["b", "a", "a"]; b.package.features = ["a", "b"];
    b.path = "./src/dir/../lib.rs";
    expect(sameNoteSource(a, b)).toBe(true);
  });
  test("绑定按对应修订读取，空正文不错误回退到另一版本", () => {
    const a = anchor();
    const note = { scope: "project-usage", revisions: [{ id: "v1", body: "" }, { id: "v2", body: "other source" }],
      bindings: [{ id: "b1", anchor: a, revisionId: "v1" }] };
    expect(noteBody(note, matchingBinding(note, a))).toBe("");
    expect(relatedNote(note, { source: a })).toBe(true);
    const other = clone(a); other.package.source = "unrelated";
    expect(relatedNote(note, { source: other })).toBe(false);
  });
  test("源码摘录保持Unicode与HTML为纯字符串；完整预览有界", () => {
    const a = anchor();
    const snippet = sourceLines(null, a);
    expect(snippet.rows.some(row => row.text.includes("<img src=x onerror=alert(1)>"))).toBe(true);
    expect(snippet.rows.some(row => row.text.includes("😀"))).toBe(true);
    const full = sourceLines({ available: true, text: Array.from({ length: 2000 }, (_, n) => "line " + n).join("\n"),
      range: { start: { line: 1000 }, end: { line: 1002 } } }, a);
    expect(full.rows.length).toBeLessThanOrEqual(600);
    expect(full.rows.find(row => row.number === 1001)?.active).toBe(true);
    expect(full.clipped).toBe(true);
  });
  test("采集引用保留完整锚点且去重，不以节点ID代替来源", () => {
    const { graph } = makeFixture();
    const anchors = collectAnchors(graph, ["build", "build", "missing"]);
    expect(anchors).toHaveLength(1);
    expect(anchors[0]).toEqual(graph.nodes.find(n => n.id === "build").source);
  });
  test("导入仅预检JSON结构与预算，合并仍交后端", () => {
    expect(() => validateBundle("not-json")).toThrow("有效的 JSON");
    expect(() => validateBundle("[]")).toThrow("导出对象");
    expect(validateBundle('{"schemaVersion":1,"notes":[]}').schemaVersion).toBe(1);
    expect(() => validateBundle(" ".repeat(8 * 1024 * 1024 + 1))).toThrow("8 MiB");
  });
  test("运行资源没有文本HTML注入入口、远程脚本或演示夹具", async () => {
    const script = await Bun.file(new URL("../web/atlas.js", import.meta.url)).text();
    const html = await Bun.file(new URL("../web/index.html", import.meta.url)).text();
    expect(script).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\s*\(/);
    expect(script).not.toMatch(/ui-fixture|makeFixture|localStorage|sessionStorage/);
    expect(html).not.toMatch(/<(script|link)[^>]+(?:src|href)=["']https?:/i);
    expect(script).toContain("textContent");
  });
});

describe("异步响应归属", () => {
  test("发送身份以捕获的工作区为准，调用方不能覆盖项目或快照", () => {
    const state = makeFixture();
    for (const type of SOURCE_BOUND_REQUESTS) {
      const payload = boundPayload(type, state, { nodeId: "build", projectId: "spoof", expectedSnapshotId: "spoof" });
      expect(payload.projectId).toBe(state.projectId);
      expect(payload.expectedSnapshotId).toBe(state.graph.snapshotId);
    }
    expect(boundPayload("set-secret", state, { value: "fixture-key", projectId: "spoof" }).projectId).toBe(state.projectId);
    expect(Object.hasOwn(boundPayload("ready", {}, { projectId: "spoof" }), "projectId")).toBe(false);
  });
  test("旧图确认后排队的笔记请求保留原快照，不迁移到处理时新图", () => {
    const state = makeFixture(), gate = new RequestGate();
    const payload = boundPayload("migrate-note", state, { noteId: "note-1", nodeId: "build", expectedRevision: 3 });
    const id = gate.begin("migrate-note", state, payload);
    const later = clone(state); later.graph.snapshotId = "new-source-snapshot";
    expect(payload.expectedSnapshotId).toBe("snapshot-test-1");
    expect(gate.get(id).payload.expectedSnapshotId).toBe("snapshot-test-1");
    expect(gate.accepts({ requestId: id, type: "state", data: state }, later, "build")).toBe(false);
    expect(gate.accepts({ requestId: id, type: "migrate-note", ok: false,
      error: { code: "STALE_SOURCE", message: "源码已变化" } }, later, "build")).toBe(true);
  });
  test("取消和完成之后的旧进度不能回退请求状态", () => {
    expect(canUpdateRequest({ status: "cancelled" }, { status: "completed" })).toBe(false);
    expect(canUpdateRequest({ status: "cancelled" }, { status: "streaming" })).toBe(false);
    expect(canUpdateRequest({ status: "completed" }, { status: "pending" })).toBe(false);
    expect(canUpdateRequest({ status: "streaming" }, { status: "completed" })).toBe(true);
  });
  test("重试刷新后丢弃先前超时但晚到的刷新结果", () => {
    const state = makeFixture(), gate = new RequestGate();
    const first = gate.begin("refresh", state);
    const second = gate.begin("refresh", state);
    expect(gate.accepts({ requestId: first, type: "state", data: state }, state)).toBe(false);
    expect(gate.accepts({ requestId: second, type: "state", data: state }, state)).toBe(true);
  });
  test("快速切换节点时丢弃晚到源码", () => {
    const state = makeFixture(), gate = new RequestGate();
    const id = gate.begin("select-node", state, { nodeId: "build" });
    expect(gate.accepts({ requestId: id, type: "select-node", ok: true, data: {} }, state, "write")).toBe(false);
    expect(gate.accepts({ requestId: id, type: "select-node", ok: true, data: {} }, state, "build")).toBe(true);
  });
  test("跨项目和跨快照的旧AI、源码响应不可覆盖当前", () => {
    const state = makeFixture(), gate = new RequestGate();
    const id = gate.begin("ai-request", state);
    const later = clone(state); later.graph.snapshotId = "new";
    expect(gate.accepts({ requestId: id, type: "ai-request", data: {} }, later)).toBe(false);
    const other = clone(state); other.workspace.config.projectId = "another-project";
    expect(gate.accepts({ requestId: id, type: "ai-request", data: {} }, other)).toBe(false);
    expect(gate.accepts({ type: "progress", data: { projectId: currentId(state), snapshotId: "old" } }, state)).toBe(false);
  });
  test("旧修订state与归属不一致的graph/workspace被拒绝", () => {
    const state = makeFixture(), gate = new RequestGate(), incoming = clone(state);
    incoming.workspace.revision = 1;
    expect(gate.accepts({ type: "state", data: incoming }, state)).toBe(false);
    incoming.workspace.revision = 4; incoming.graph.project.id = "different";
    expect(gate.accepts({ type: "state", data: incoming }, state)).toBe(false);
  });
  test("ready可确认宿主的真实项目切换，旧项目已有请求仍拒绝", () => {
    const state = makeFixture(), gate = new RequestGate(), incoming = clone(state);
    const ready = gate.begin("ready", state), select = gate.begin("select-node", state, { nodeId: "build" });
    incoming.projectId = "project-b"; incoming.workspace.config.projectId = "project-b"; incoming.graph.project.id = "project-b"; incoming.projectRoot = "/test/b";
    expect(gate.accepts({ requestId: ready, type: "state", data: incoming }, state)).toBe(true);
    expect(gate.accepts({ requestId: select, type: "select-node", data: {} }, incoming, "build")).toBe(false);
  });
});
function currentId(state) { return state.workspace.config.projectId; }

describe("宿主大消息分片", () => {
  test("大导入出站按UTF8边界分片，完整重组保持每个字符和请求ID", () => {
    const original = { requestId: "large-import", type: "import", payload: {
      bundle: "中文😀\n" + "\\".repeat(600000), expectedRevision: 1 } };
    const messages = encodeTransport(original, "test-project", "upload-1").map(JSON.parse);
    expect(messages.length).toBeGreaterThan(1);
    expect(messages.every(message => new TextEncoder().encode(JSON.stringify(message)).byteLength <= 1024 * 1024)).toBe(true);
    expect(messages.every(message => new TextEncoder().encode(message.payload.chunk).byteLength <= 256 * 1024)).toBe(true);
    const assembler = new ChunkAssembler();
    let result;
    for (const message of messages) result = assembler.push({ ...message, data: message.payload });
    expect(result).toEqual(original);
    expect(encodeTransport({ requestId: "small", type: "ready", payload: {} }, "", "unused")).toHaveLength(1);
  });
  const envelope = { requestId: "ui-test", type: "state", ok: true, data: { greeting: "中文😀" } };
  function chunks(value = envelope, size = 11) {
    const raw = JSON.stringify(value), parts = [];
    // 测试以码点切片，真实宿主以UTF8边界切片。
    const chars = [...raw];
    for (let index = 0; index < chars.length; index += size) parts.push(chars.slice(index, index + size).join(""));
    return parts.map((chunk, index) => ({ requestId: value.requestId, type: "transport-chunk",
      data: { projectId: "test", transferId: "transfer-1", index, total: parts.length, chunk } }));
  }
  test("乱序与相同重复片可正确重组，完成后释放内存", () => {
    const assembler = new ChunkAssembler(), messages = chunks();
    expect(assembler.push(messages[1])).toBeNull();
    expect(assembler.push(messages[1])).toBeNull();
    let completed;
    for (const message of [messages[0], ...messages.slice(2)]) completed = assembler.push(message);
    expect(completed).toEqual(envelope);
    expect(assembler.bytes).toBe(0); expect(assembler.transfers.size).toBe(0);
  });
  test("重复冲突与项目/请求/总片数混合必须整条拒绝", () => {
    for (const change of [
      m => { m.data.chunk = "conflict"; }, m => { m.data.projectId = "other"; },
      m => { m.requestId = "other"; }, m => { m.data.total += 1; }
    ]) {
      const assembler = new ChunkAssembler(), original = chunks()[0], bad = clone(original);
      assembler.push(original); change(bad);
      expect(() => assembler.push(bad)).toThrow();
      expect(assembler.bytes).toBe(0);
    }
  });
  test("以UTF8字节计数，拒绝超过单片和总预算的消息", () => {
    const assembler = new ChunkAssembler(), message = chunks()[0];
    message.data.chunk = "中".repeat(90000);
    expect(() => assembler.push(message)).toThrow("256 KiB");
    const tiny = new ChunkAssembler({ maxBytes: 10 });
    expect(() => tiny.push(chunks()[0])).toThrow("20 MiB");
  });
  test("30秒超时和项目切换清空残片", () => {
    let now = 0; const assembler = new ChunkAssembler({ now: () => now });
    assembler.push(chunks()[0]); now = 30000;
    expect(assembler.expire()).toEqual(["transfer-1"]); expect(assembler.bytes).toBe(0);
    assembler.push(chunks()[0]); assembler.clear();
    expect(assembler.transfers.size).toBe(0);
  });
  test("拒绝超限总片、请求替换与嵌套传输", () => {
    const assembler = new ChunkAssembler(), bad = chunks()[0]; bad.data.total = 81;
    expect(() => assembler.push(bad)).toThrow("格式无效");
    const nested = chunks({ ...envelope, type: "transport-chunk" }, 1000)[0];
    expect(() => assembler.push(nested)).toThrow("请求归属无效");
  });
});
