import { expect, test } from "bun:test";
import { makeReadingGuideFixture } from "./ui-reading-guide-smoke.mjs";
import { indexGraph } from "../web/atlas-core.js";
import { decodeGroups, encodeGroups, foldGroups, focusSet, linksFor, impact, exploreQuestion, zoomBuckets,
  semanticCache, summaryQuestion, readingLayout } from "../web/atlas-explore.js";
import { traceData } from "../web/atlas-trace.js";

test("分组跨多项保存，折叠投影不改变真实调用边", () => {
  const { graph } = makeReadingGuideFixture();
  const group = {name:"订单",folded:true,color:"#2876d0",ids:["guide-entry","guide-service",...Array.from({length:300},(_,i)=>"测试"+i)]};
  const filters = encodeGroups([group]);
  expect(filters.length).toBeGreaterThan(1);
  expect(decodeGroups(filters)).toEqual([group]);
  expect(decodeGroups(filters.slice(1))).toEqual([]);
  const { visible } = foldGroups(graph,[group]);
  expect(visible.nodes.some(n=>n.id==="guide-service")).toBe(false);
  expect(visible.edges.find(e=>e.id==="guide-call-store").from).toBe("guide-entry");
  expect(graph.edges.find(e=>e.id==="guide-call-store").from).toBe("guide-service");
});
test("反向影响传播候选且不跨包含边，专注阅读只取指定层数", () => {
  const {graph} = makeReadingGuideFixture(), index = indexGraph(graph);
  graph.edges.find(e=>e.id==="guide-call-store").confidence="candidate";
  const links = linksFor(graph,index.nodes,true);
  const result = impact(links,"guide-store");
  expect(result.rows.map(r=>r.distance)).toEqual([1,2]);
  expect(result.rows.every(r=>r.candidate)).toBe(true);
  expect(impact(linksFor(graph,index.nodes,false),"guide-store").rows).toHaveLength(0);
  expect(focusSet(links,"guide-entry",1,()=>true)).toEqual(new Set(["guide-entry","guide-service"]));
  expect(zoomBuckets(graph.nodes,index,.2).length).toBeLessThan(zoomBuckets(graph.nodes,index,.6).length);
  expect(exploreQuestion(graph,"订单保存在哪里").map(n=>n.id)).toContain("guide-store");
});
test("追踪赋值、跨函数实参、返回与写入，忽略注释和字符串中的伪调用",()=>{
  const {graph} = makeReadingGuideFixture(), index=indexGraph(graph);
  const service=index.nodes.get("guide-service");
  service.signature="fn create_order(data: Order)";
  service.source.excerpt="fn create_order(data: Order) { save(data); return data; }";
  const result=traceData(linksFor(graph,index.nodes,true),"guide-entry","input",
    'let user = input; // create_order(input)\nlet msg = "create_order(input)"; let out = create_order(user); return out;');
  expect(result.rows.some(r=>r.extra==="user → create_order(data)")).toBe(true);
  expect(result.rows.some(r=>r.kind==="读写线索" && r.field==="data")).toBe(true);
  expect(result.rows.some(r=>r.kind==="返回值" && r.field==="out")).toBe(true);
  expect(result.rows.filter(r=>r.extra.includes("create_order(data)"))).toHaveLength(1);
});
test("AI 语义仅使用当前项目、快照和被引用锚点，布局不接受越界序号",()=>{
  const state=makeReadingGuideFixture(), anchors=state.graph.nodes.filter(n=>n.source).slice(0,3).map(n=>n.source);
  const request={id:"r",graphSnapshotId:state.graph.snapshotId,projectId:state.graph.project.id,status:"completed",question:summaryQuestion,anchors};
  const record={requestId:"r",status:"saved",anchors:anchors.slice(0,2),graphSnapshotId:request.graphSnapshotId,markdown:"@1 入口\n@3 越界\n@atlas flow 2,1"};
  state.workspace.requests=[request];state.workspace.analyses=[record];
  expect([...semanticCache(state).values()]).toEqual(["入口"]);
  expect(readingLayout(record,request).anchors).toEqual([anchors[1],anchors[0]]);
  record.markdown="@1 入口\n@atlas compare 1,3";
  expect(readingLayout(record,request).style).toBe("cards");
  state.graph.snapshotId="another";
  expect(semanticCache(state).size).toBe(0);
});
