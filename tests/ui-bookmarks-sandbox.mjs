// OpenIDEA PluginView grants scripts, but not native HTML form submission.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const {chromium} = await import(process.env.ATLAS_PLAYWRIGHT_MODULE || "playwright");
const browser = await chromium.launch({headless:true,channel:process.env.ATLAS_CHANNEL || undefined});
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(4000);
  const errors = [];
  page.on("pageerror",error=>errors.push(error.message));
  page.on("console",event=>{ if (/blocked form submission/i.test(event.text())) console.error(event.text()); });
  await page.addInitScript(()=>{
    let receive, marks=[];
    window.openidea = {
      onMessage(fn){receive=fn;},
      postMessage(raw) {
        const {type,requestId,payload:p} = JSON.parse(raw);
        if (!type.startsWith("novel-")) return;
        let data = {};
        if (type==="novel-hash") data.hash="a".repeat(64);
        if (type==="novel-load") data={chapters:[],bookmarks:marks};
        if (type==="novel-bookmark") {
          marks=marks.filter(m=>m.chapter!==p.chapter || m.paragraph!==p.paragraph);
          if (p.action==="set") marks.push(p);
          data.bookmarks=marks;
        }
        queueMicrotask(()=>receive(JSON.stringify({type,requestId,data,ok:true})));
      }
    };
  });
  await page.route("https://atlas.test/", route=>route.fulfill({contentType:"text/html",body:"<!doctype html><body></body>"}));
  await page.goto("https://atlas.test/");
  const html = await readFile(new URL("../web/atlas.html",import.meta.url),"utf8");
  await page.evaluate(html=>{
    const frame=document.createElement("iframe");
    frame.sandbox="allow-scripts";
    frame.width="1100";
    frame.height="680";
    frame.srcdoc=html;
    document.body.append(frame);
  },html);
  const frame = page.frameLocator("iframe");
  const find = id => frame.locator("#novel-"+id);
  await frame.locator("#reading-switch").click();
  await frame.locator('#reading-choices button[data-tab="novel"]').click();
  const sample = "第一章 初见\n小林和苏月是好友。\n第二章 归来\n苏月回到港口。";
  async function openBook() {
    await find("text").fill(sample);
    await find("start").click();
    await find("body").waitFor();
  }
  await openBook();
  await find("bookmarks").click();
  await find("mark-label").fill("初遇");
  await find("mark-add").click();
  await find("mark-list").getByText("初遇",{exact:true}).waitFor();
  assert.match(await find("mark-status").innerText(),/已保存/);
  await find("mark-label").fill("港口初遇");
  await find("mark-label").press("Enter");
  await find("mark-list").getByText("港口初遇",{exact:true}).waitFor();
  assert.equal(await find("mark-list").locator("strong").count(),1);
  await find("marks-close").click();
  await find("change").click();
  await openBook();
  await find("next").click();
  await find("bookmarks").click();
  if (process.env.ATLAS_MARKS_PNG) await find("marks").screenshot({path:process.env.ATLAS_MARKS_PNG});
  await find("mark-list").getByText("港口初遇",{exact:true}).click();
  assert.equal(await find("chapter").inputValue(),"0");
  assert.equal(await find("body").locator(".novel-hit").innerText(),"小林和苏月是好友。");
  assert.deepEqual(errors,[]);
  console.log("Sandboxed bookmark add, rename, reload and jump passed");
} finally { await browser.close(); }
