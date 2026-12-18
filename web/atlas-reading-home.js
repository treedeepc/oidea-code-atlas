import { calendar } from "./atlas-calendar.js";

function add(parent,tag,text,cls) {
  const el=document.createElement(tag);
  if (cls) el.className=cls;
  el.textContent=text;
  parent.append(el);
  return el;
}
function action(parent,label,click) {
  const b=add(parent,"button",label,"button");
  b.type="button";
  b.onclick=click;
  return b;
}

export function dayFacts(date) {
  const month=date.getMonth()+1, day=date.getDate();
  return {name:month+"月"+day+"日", rows:calendar[month*100+day]};
}

export function setupToday(box,get,ai) {
  const panel=document.createElement("section");
  panel.className="history-today";
  panel.id="history-today";
  box.after(panel);
  const toggle=action(box,"历史上的今天",()=>{
    panel.hidden=!panel.hidden;
    toggle.setAttribute("aria-expanded",String(!panel.hidden));
    if (!panel.hidden) render(new Date());
  });
  toggle.setAttribute("aria-controls",panel.id);
  toggle.setAttribute("aria-expanded","true");
  const header=add(panel,"div","","today-heading");
  const title=add(header,"strong","");
  const tools=add(header,"div","","novel-bar");
  let selected;
  const step=delta=>render(new Date(2000,selected.getMonth(),selected.getDate()+delta));
  action(tools,"前一天",()=>step(-1));
  action(tools,"今天",()=>render(new Date()));
  action(tools,"后一天",()=>step(1));
  const entries=add(panel,"ol","","today-entries");
  entries.setAttribute("aria-live","polite");
  const footer=add(panel,"div","","today-footer");
  const sources=add(footer,"div","");
  const search=action(footer,"联网补充当天史事",()=>{
    get("topic").value="历史上的今天 · "+dayFacts(selected).name+"，中国与世界历史事件、背景、影响及可核实来源";
    get("lookup").click();
  });
  search.title="使用 Atlas 模型检索公开资料，可能产生费用";
  function render(date) {
    selected=date;
    const {name,rows}=dayFacts(date);
    title.textContent=name+" · "+(dayFacts(new Date()).name===name ? "历史上的今天" : "历史上的这一天");
    entries.replaceChildren();
    for (const [year,subject,action,role] of rows) {
      const row=add(entries,"li","");
      add(row,"time",(year<0?"公元前":"")+Math.abs(year)+" 年");
      add(row,"span",role!==undefined ? (role ? role+" " : "")+subject+action : subject+(action||""));
    }
    sources.replaceChildren();
    ai.link(sources,{title:"维基百科 · 当日年表",url:"https://zh.wikipedia.org/wiki/"+encodeURIComponent(name)});
  }
  render(new Date());
  document.addEventListener("visibilitychange",()=>{
    if (!document.hidden && !panel.hidden && title.textContent.includes("今天")) render(new Date());
  });
}
