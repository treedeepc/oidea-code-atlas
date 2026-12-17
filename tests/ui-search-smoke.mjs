import { makeReadingGuideFixture } from "./ui-reading-guide-smoke.mjs";

export function makeSearchFixture() {
  const fixture = makeReadingGuideFixture(), graph = fixture.graph;
  const f = graph.nodes.find(n=>n.id==="guide-file"), fn = graph.nodes.find(n=>n.id==="guide-service");
  const root = graph.nodes.find(n=>n.id==="lib");
  root.name="未链接文件"; root.qualifiedName="runlume::<unlinked>";
  graph.nodes=graph.nodes.filter(n=>["root","lib","pkg"].includes(n.id));
  graph.edges=graph.edges.filter(e=>["root","lib","pkg"].includes(e.to));
  for (let i=0;i<500;i++) {
    const dir=["repository","application","domain","approval","execution"][i%5];
    const file=i<5 ? "access.rs" : "task_"+i+".rs";
    const path="backend/src/modules/agent/"+dir+"/"+file;
    const symbol=i===3 ? "agent" : "service_"+i;
    graph.nodes.push({...f,id:"file"+i,name:file,qualifiedName:file,source:{...f.source,symbol:file,path,excerpt:"fn "+symbol+"() {}"}},
      {...fn,id:"fn"+i,parentId:"file"+i,name:symbol,qualifiedName:"project::"+symbol,
        source:{...fn.source,symbol,path,excerpt:"fn "+symbol+"() {}"}});
    graph.edges.push({id:"c"+i,from:"lib",to:"file"+i,kind:"contains",confidence:"confirmed"},
      {id:"f"+i,from:"file"+i,to:"fn"+i,kind:"contains",confidence:"confirmed"});
    if (i%5===1) graph.edges.push({id:"call"+i,from:"fn"+i,to:"fn"+(i-1),kind:"calls",confidence:"confirmed",evidence:"服务调用仓库"});
  }
  fixture.workspace.view.selectedNode="fn3";
  fixture.workspace.view.expanded=["root","pkg","lib"];
  return fixture;
}

export async function verifySearch(page, check, screenshots) {
  page.setDefaultTimeout(5000);
  const id = key=>page.locator("#"+key), q=id("node-search"), board=id("directory-map");
  const select=(key,value)=>id("search-"+key).selectOption(value);
  const query=async value=>{await q.fill(value);await page.waitForTimeout(300);};
  check(await board.isVisible() && await id("node-list").getByText("backend",{exact:true}).count()===1,"已分析的未链接文件自动重建目录");
  await query("agent");
  check(await board.locator(".dir-card").count()===5 && await id("node-count").textContent()==="1003","1000 个命中按实际路径聚合并单列祖先");
  check((await id("search-summary").textContent()).includes("1000 个命中"),"区分直接命中和上下文");
  check((await board.locator(".dir-card").first().textContent()).includes("approval"),"名称精确命中的模块优先");
  check((await board.locator(".dir-link summary").textContent()).includes("100"),"跨目录调用证据合并计数，不受原 220 个节点限制");
  await board.locator(".dir-link summary").click();
  check((await board.textContent()).includes("服务调用仓库"),"关系可查看原始证据");
  await board.locator(".dir-link summary").click();
  await page.screenshot({path:screenshots+"/atlas-search.png"});
  await board.locator('[data-path$="/application"]').click();
  check(await board.locator(".dir-card").count()===24 && await board.locator(".dir-more").count()>0,"下钻按文件分页");
  await board.locator(".dir-more").first().click();
  check(await board.locator(".dir-card").count()===48,"可继续加载文件");
  const list=id("node-list");
  const rect = await list.boundingBox();
  await page.mouse.move(rect.x+rect.width-6,rect.y+20);
  await page.mouse.down(); await page.mouse.move(rect.x+rect.width-6,rect.y+90,{steps:6}); await page.mouse.up();
  check(await list.evaluate(n=>n.scrollTop>0 && getComputedStyle(n,"::-webkit-scrollbar").display!=="none"),"可拖动左侧滚动条独立浏览目录");
  await board.locator('[data-path$="/application/access.rs"]').click();
  check(await list.evaluate(n=>n.scrollTop>0),"浏览文件后保留导航滚动位置");
  await board.locator('[data-node-id="fn1"] button').click();
  check(await id("inspector-title").textContent()==="service_1" && await q.inputValue()==="agent","同名文件下钻至正确符号，预览保留查询");
  await page.screenshot({path:screenshots+"/atlas-search-file.png"});
  await board.locator(".dir-diagram").click();
  check(await page.locator(".graph-node").count()===2 && await board.isHidden(),"本层关系图限定在所选文件的真实节点");
  await id("search-summary").locator("button").click();
  check(await board.isVisible() && await board.locator('[data-node-id="fn1"]').count()===1,"从关系图返回原目录");
  await select("layout","graph");
  check(await board.isHidden() && await page.locator(".graph-node").count()===220,"可切换回代码关系图");
  check(await list.locator(".node-item").first().getAttribute("data-node-id")==="fn3" && await list.locator("mark").count()>0,"直接匹配排序且命中片段高亮");
  await id("search-toggle").click();
  await select("field","symbol"); await select("mode","exact"); await select("context","only");
  check(await id("node-count").textContent()==="1" && await page.locator(".graph-node tspan").filter({hasText:"agent"}).count()>0,"精确符号与仅匹配模式及画布高亮");
  await query("service_1"); await select("context","related");
  check(await list.locator('[data-node-id="fn0"]').count()===1 && await id("node-count").textContent()==="2","真实一跳调用，不沿包含边扩散");
  await select("mode","regex"); await query("[");
  check((await id("search-summary").textContent()).includes("无效"),"错误正则可恢复");
  await select("context","only"); await query("^service_[12]$");
  check(await id("node-count").textContent()==="2","正则匹配符号");
  await select("field","path"); await select("mode","contains"); await query("approval access.rs");
  check(await id("node-count").textContent()==="2","多词路径搜索");
  await select("field","source"); await query("only_deep");
  check(await id("node-count").textContent()==="0","未读完整源码时如实提示片段范围");
  await id("search-full").click();
  await page.waitForFunction(()=>document.querySelector("#search-help").textContent.includes("500 / 500"));
  check((await list.textContent()).includes("源码 L87") && await id("node-count").textContent()==="1","分批完整源码检索定位行号");
  await list.locator('[data-node-id="file1"] .node-select').click();
  await page.locator("#source-code mark").first().waitFor();
  check((await id("source-code").locator(".code-line.active").textContent()).includes("87fn only_deep"),"完整源码预览定位并高亮实际命中行");
  await id("search-reset").click();
  check(await q.inputValue()==="" && await board.isVisible(),"恢复默认目录视图");
  await page.setViewportSize({width:640,height:830});
  await query("agent");
  check(await board.evaluate(n=>n.scrollWidth<=n.clientWidth+1 && n.clientWidth>0),"窄屏目录自适应");
  await page.screenshot({path:screenshots+"/atlas-search-small.png",fullPage:true});
}
