import assert from "node:assert/strict";
const {chromium} = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
const browser = await chromium.launch({headless:true,channel:process.env.ATLAS_CHANNEL || undefined});
try {
  const page = await browser.newPage({viewport:{width:390,height:800}});
  page.setDefaultTimeout(4000);
  const errors = [];
  page.on("pageerror",e=>errors.push(e.message));
  await page.addInitScript(() => {
    const books = {}, requests = [];
    let receive, active;
    window.openidea = {
      requests, onMessage(fn){receive=fn;},
      postMessage(raw){
        const {requestId,type,payload:p} = JSON.parse(raw);
        if (!type.startsWith("novel-")) return;
        requests.push({type,...p});
        const b = books[p.book] ||= {notes:{}};
        let data = {};
        if (type === "novel-load") data = {position:b.position,chapters:Object.keys(b.notes).map(Number)};
        if (type === "novel-progress") b.position = p;
        if (type === "novel-notes") data.notes = p.chapters.map(chapter=>({chapter,result:b.notes[chapter]}));
        if (type === "novel-analyze" && window.rejectAuth) {
          queueMicrotask(()=>receive(JSON.stringify({type,requestId,ok:false,error:{code:"DEEPSEEK_AUTH",message:"检索资料时认证失败（HTTP 401）"}})));
          return;
        }
        if (type === "novel-check-key") data={accepted:true};
        if (type === "novel-analyze") active=p;
        if (type === "novel-poll") {
          const row = {subject:"小林",target:"苏月",kind:"relation",paragraph:1,quote:active.lines[0],detail:"好友"};
          const result = {summary:"分析完成",items:[row]};
          if (active.search) result.supplement={evidence:active.track==="rust"?"text":"search-results",truncated:active.track!=="rust",text:"资料测试",query:active.query,sources:[{url:"https://example.org",title:"来源测试"}]};
          if (active.history && active.search) {
            result.supplement.text = "## 周口店与早期人类：年代、发现与争议\n\n**结论先行**：周口店遗址的年代仍有讨论。参见[文献](https://example.org/ref)。\n\n### 地点与背景\n\n- 遗址位于北京房山\n- 对比不同年代测定方法\n\n资料测试\n\n<script>throw Error('unsafe')</script>";
          }
          if (window.failQuote && active.track === "rust") {
            result.analysisError="引文无法定位";
            result.items=[];
            result.summary="";
            window.failQuote=false;
          }
          b.notes[p.chapter] = result;
          data={result};
        }
        queueMicrotask(()=>receive(JSON.stringify({type,requestId,data,ok:true})));
      },
    };
  });
  await page.goto(new URL("../web/atlas.html",import.meta.url).href);
  const click = text => page.getByRole("button",{name:text,exact:true}).first().click();
  const switchMode = async name => {
    await page.click("#reading-switch");
    await page.locator("#reading-choices button").filter({hasText:name}).click();
    assert.equal(await page.innerText("#reading-label"),name);
    assert.ok(await page.isHidden("#reading-choices"));
    const title = page.locator('section.page-panel:visible > [id$="-import"] > h2');
    if (await title.isVisible()) {
      const gap = await title.evaluate(h => h.nextElementSibling.getBoundingClientRect().top - h.getBoundingClientRect().bottom);
      assert.ok(gap >= 16, "title gap: " + gap);
    }
  };
  await page.focus("#reading-switch");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("End");
  assert.equal(await page.evaluate(()=>document.activeElement.dataset.tab),"study");
  await page.keyboard.press("Escape");
  assert.ok(await page.isHidden("#reading-choices"));
  await page.click("#reading-switch");
  await page.click('[data-tab="overview"]');
  assert.ok(await page.isHidden("#reading-choices"));
  await switchMode("人类历史");
  await click("中国史");
  await page.waitForSelector("#history-ai .novel-sequence");
  assert.equal(await page.locator("#history-ai .novel-sequence button").count(),24);
  assert.equal(await page.locator("#history-stage option").count(),6);
  await page.selectOption("#history-stage",{index:5});
  assert.match(await page.innerText("#history-body"),/新中国成立/);
  await page.selectOption("#history-stage",{index:0});
  await page.click("#history-body .reading-review summary");
  assert.match(await page.innerText("#history-body .reading-review"),/世界史/);
  await page.click("#history-next");
  await click("人物与组织");
  await page.waitForSelector("#history-ai svg");
  await click("事件影响");
  await page.waitForSelector("#history-ai .novel-sequence");
  await page.click("#history-analyze");
  await page.getByText("来源测试",{exact:false}).waitFor();
  const article = page.locator("#history-body .reading-supplement");
  assert.equal(await article.locator(".reading-supplement-title").innerText(),"周口店与早期人类：年代、发现与争议");
  assert.equal(await article.locator(".analysis-markdown strong").innerText(),"结论先行");
  assert.equal(await article.locator(".analysis-markdown li").count(),2);
  assert.equal(await article.locator("script").count(),0);
  assert.doesNotMatch(await article.innerText(),/##|\*\*|服务商返回/);
  await article.locator(".analysis-markdown a").click();
  assert.equal(await page.evaluate(()=>window.openidea.requests.at(-1).url),"https://example.org/ref");
  const split = page.locator("#history-splitter");
  assert.ok(await split.isHidden());
  await page.setViewportSize({width:1920,height:1050});
  await split.waitFor();
  const notesWidth = async () => (await page.locator("#history-notes").boundingBox()).width;
  const defaultWidth = await notesWidth();
  assert.ok((await article.boundingBox()).width > 1300);
  const grip = await split.boundingBox();
  await page.mouse.move(grip.x+3,grip.y+100);
  await page.mouse.down();
  await page.mouse.move(grip.x-147,grip.y+100);
  await page.mouse.up();
  assert.equal(await notesWidth(),defaultWidth+150);
  await split.press("ArrowLeft");
  assert.equal(await notesWidth(),defaultWidth+166);
  await page.click("#history-ai button:has-text('查看补充资料与来源')");
  if (process.env.ATLAS_READER_PREVIEW) await page.screenshot({path:process.env.ATLAS_READER_PREVIEW});
  await split.dblclick();
  assert.equal(await notesWidth(),defaultWidth);
  await page.setViewportSize({width:790,height:840});
  assert.ok(await split.isVisible());
  await split.press("Home");
  assert.equal(await notesWidth(),290);
  await page.setViewportSize({width:390,height:800});
  assert.ok(await split.isHidden());
  await click("换材料");
  await click("中国史");
  await page.getByText("资料测试",{exact:true}).waitFor();
  assert.equal(await page.inputValue("#history-chapter"),"1");
  await switchMode("语言学习");
  await click("英语课程");
  await page.selectOption("#study-chapter","5");
  await page.click("#study-body .reading-review summary");
  const review = page.locator("#study-body .reading-review");
  for (let i=0;i<6;i++) {
    await review.locator("button").first().click();
    await review.locator("button").last().click();
  }
  assert.match(await review.innerText(),/答对 .*6/);
  await page.click("#study-body .reading-review summary");
  await click("Every night");
  await page.getByText(/答对了/).waitFor();
  await page.click("#study-next");
  await click("换材料");
  await click("Rust 课程");
  assert.equal(await page.inputValue("#study-chapter"),"0");
  await page.selectOption("#study-stage",{index:5});
  assert.equal(await page.inputValue("#study-chapter"),"30");
  await page.uncheck("#study-search");
  assert.equal(await page.getByText("慢速").count(),0);
  await page.fill("#study-draft","let mut x = 1;");
  await page.click("#study-analyze");
  await page.waitForFunction(()=>window.openidea.requests.some(r=>r.track==="rust" && r.draft==="let mut x = 1;"));
  await switchMode("小说阅读");
  await page.fill("#novel-text","第一章 初见\n小林与苏月是好友。\n第二章\n两人离开。");
  await page.click("#novel-start");
  await page.click("#novel-analyze");
  await page.waitForSelector("#novel-ai svg");
  await page.click("#novel-ai .novel-sequence button");
  assert.equal(await page.locator("#novel-body .novel-hit").count(),1);
  assert.deepEqual(await page.evaluate(()=>window.openidea.requests.filter(r=>r.type==="novel-analyze").map(r=>r.search)),[true,false,false]);
  await page.click("#novel-change");
  await page.fill("#novel-topic","海岛故事");
  await page.click("#novel-lookup");
  await page.waitForSelector("#novel-body .reading-supplement");
  assert.match(await page.innerText("#novel-body .reading-supplement-meta"),/搜索结果.*摘要已截短/);
  assert.equal(await page.innerText("#novel-body .reading-supplement-title"),"海岛故事");
  assert.equal(await page.evaluate(()=>window.openidea.requests.filter(r=>r.type==="novel-analyze").at(-1).query),"海岛故事");
  await switchMode("语言学习");
  await page.click("#study-batch summary");
  await page.selectOption("#study-range","all");
  assert.match(await page.innerText("#study-estimate"),/待补 36 条/);
  await page.selectOption("#study-range","stage");
  await page.click("#study-fill");
  await page.waitForFunction(()=>document.querySelector("#study-state").textContent.includes("已补充并保存 6"));
  assert.match(await page.innerText("#study-state"),/6 条仅有模型链接/);
  const batch = await page.evaluate(()=>window.openidea.requests.filter(r=>r.type==="novel-analyze" && r.search && r.track==="rust"));
  assert.deepEqual(batch.map(r=>r.chapter),[31,32,33,34,35,36]);
  assert.ok(batch.every(r=>r.draft==="" && r.query.startsWith("Rust ")));
  assert.equal(await page.inputValue("#study-chapter"),"30");
  assert.ok(await page.isDisabled("#study-fill"));
  await click("换材料");
  await click("Rust 课程");
  await page.waitForSelector("#study-body .reading-supplement");
  await page.click("#study-batch summary");
  assert.match(await page.innerText("#study-estimate"),/待补 0 条/);
  await page.selectOption("#study-stage",{index:1});
  await page.click("#study-fill");
  await page.click("#study-stop");
  assert.match(await page.innerText("#study-state"),/停止/);
  await page.evaluate(()=>{window.rejectAuth=true;});
  const before=await page.evaluate(()=>window.openidea.requests.filter(r=>r.type==="novel-analyze").length);
  await page.click("#study-fill");
  await page.waitForSelector("#study-state:has-text('401')");
  assert.match(await page.innerText("#study-state"),/自动补充 1\/6 · 「.+」/);
  assert.doesNotMatch(await page.innerText("#study-state"),/已保存 0 条/);
  assert.equal(await page.evaluate(()=>window.openidea.requests.filter(r=>r.type==="novel-analyze").length),before+1);
  await click("检查已保存密钥");
  await page.waitForSelector("#study-state:has-text('模型列表认证')");
  assert.equal(await page.evaluate(()=>window.openidea.requests.filter(r=>r.type==="novel-analyze").length),before+1);
  await page.evaluate(()=>{window.rejectAuth=false; window.failQuote=true;});
  await page.click("#study-fill");
  await page.waitForSelector("#study-state:has-text('1 条笔记待分析')");
  assert.match(await page.innerText("#study-estimate"),/待补 1 条，预计 1 次模型请求/);
  await page.click("#study-fill");
  await page.waitForSelector("#study-state:has-text('已补充并保存 1 条资料')");
  assert.ok(await page.isDisabled("#study-fill"));
  assert.deepEqual(errors,[]);
  console.log("Reading modes browser checks passed");
} finally {await browser.close();}
