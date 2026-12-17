import {test,expect} from "bun:test";
import {createSearch, directoryTree, directoryRelations, branches, members} from "../web/atlas-search.js";
import {visibleGraph,kindMatches} from "../web/atlas-core.js";

const graph = {
  project:{root:"C:/demo"},
  nodes:[
    {id:"dir",kind:"directory",name:"services"},
    {id:"a",name:"access.rs",kind:"file",parentId:"dir",source:{path:"C:\\demo\\agent\\access.rs",excerpt:"// agent lookup"}},
    {id:"b",name:"access.rs",kind:"file",parentId:"dir",pendingSource:{path:"tests/access.rs"}},
    {id:"f",name:"agent",kind:"function",qualifiedName:"svc::agent",parentId:"a",source:{path:"agent/access.rs",symbol:"agent",excerpt:"fn agent() {}"}},
    {id:"g",name:"run_agent",kind:"function",qualifiedName:"svc::run_agent",parentId:"a",source:{path:"agent/access.rs"}},
    {id:"h",name:"remote",kind:"function",source:{path:"rpc/client.rs"}},
    {id:"i",name:"blocked",kind:"function",source:{path:"other/client.rs"}}
  ],
  edges:[
    {from:"f",to:"h",kind:"calls",confidence:"confirmed"},
    {from:"h",to:"i",kind:"calls",confidence:"confirmed"},
    {from:"f",to:"b",kind:"references",confidence:"candidate"},
    {from:"a",to:"f",kind:"contains"}
  ]
};
function result(query,settings={},opts={},view={}) {
  const search = createSearch(query,settings);
  const visible=visibleGraph(graph,{query,...view},{
    search,acceptKind:n=>kindMatches(n,opts.kind),...opts
  });
  return visible.allNodes.map(n=>n.id);
}
test("字段匹配和排序区分节点、符号、路径、待解析文件与源码",()=>{
  expect(result("AGENT",{context:"only"})).toEqual(["f","g","a"]);
  expect(result("agent",{field:"name",context:"only"})).toEqual(["f","g"]);
  expect(result("tests/access.rs",{field:"path",mode:"exact",context:"only"})).toEqual(["b"]);
  expect(result("SVc::AGENT",{field:"symbol",mode:"exact",context:"only"})).toEqual(["f"]);
  expect(result("access.rs",{field:"symbol"})).toEqual([]);
  expect(result("lookup agent",{field:"source",context:"only"})).toEqual(["a"]);
  expect(result("agent",{field:"source",mode:"exact"})).toEqual([]);
  expect(result("svc agent",{field:"symbol",context:"only"})).toEqual(["f","g"]);
});
test("目录路径按完整物理来源区分，同一文件归并，不生成虚假关系",()=>{
  const tree=directoryTree(graph.nodes,graph,new Map());
  expect(tree.root.files).toBe(4);
  expect(members(tree.groups.get("file:agent/access.rs")).map(n=>n.id)).toEqual(["a","f","g"]);
  expect(tree.groups.get("file:tests/access.rs").count).toBe(1);
  expect(directoryRelations(branches(tree.root),graph.edges,{candidates:false})).toHaveLength(2);
  expect(directoryRelations(branches(tree.root),graph.edges,{edgeKind:"references"})[0].confidence).toBe("candidate");
});
test("上下文保留真实祖先或一跳证据，尊重隐藏、关系和候选过滤",()=>{
  const only={field:"name",mode:"exact",context:"only"};
  expect(result("agent",only)).toEqual(["f"]);
  expect(result("agent",{...only,context:"parents"}).sort()).toEqual(["a","dir","f"]);
  const related={...only,context:"related"};
  expect(result("agent",related).sort()).toEqual(["b","f","h"]);
  expect(result("agent",related,{candidates:false})).toEqual(["f","h"]);
  expect(result("agent",related,{edgeKind:"calls"},{hidden:["h"]})).toEqual(["f"]);
  expect(result("agent",related,{}, {hidden:["dir"]})).toEqual([]);
});
test("正则无效、空匹配或重复分组不阻塞搜索，合法词定位字符范围",()=>{
  for(const invalid of ["[","(a+)+","a*"]) expect(createSearch(invalid,{mode:"regex"}).error).toBeTruthy();
  expect(createSearch("agent",{mode:"regex"}).ranges("run_AGENT")).toEqual([[4,5]]);
  expect(result("^run_.*$",{field:"name",mode:"regex",context:"only"})).toEqual(["g"]);
});
