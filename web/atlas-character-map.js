import { plausibleName } from "./atlas-person.js";

function relationKind(link) {
  return link.ai ? "ai" : link.label === "同句出现" ? "together" : "typed";
}

// Each unordered pair gets one line. Keep the directional claims and their
// evidence separately so a later chapter can change a relationship.
export function characterNetwork(local, rows, chapter, fixed = [], palette = new Map()) {
  const pairs = new Map(), cast = new Set(fixed);
  const counts = new Map(local.people.map(p => [p.name,p.count]));
  function connect(a,b,claim) {
    if (!a || !b || a === b || (cast.size && (!cast.has(a) || !cast.has(b)))) return;
    const key = JSON.stringify([a,b].sort());
    const edge = pairs.get(key) || {a,b,claims:[],weight:0};
    edge.claims.push(claim);
    edge.weight += claim.count;
    if (claim.ai) edge.ai = true;
    pairs.set(key,edge);
  }
  const excluded = new Set(), reviewed = new Set(), corrections = [];
  const personKey = (n,name) => JSON.stringify([n,name]);
  const pairKey = (n,a,b) => JSON.stringify([n,...[a,b].sort()]);
  const valid = rows.filter(r=>r.quote && !r.web && r.detail);
  for (const row of valid) {
    if (row.kind === "notPerson" && !cast.has(row.subject)) {
      excluded.add(personKey(row.chapter,row.subject));
      corrections.push(row);
    }
    if (row.kind === "unlink") {
      reviewed.add(pairKey(row.chapter,row.subject,row.target));
      corrections.push(row);
    }
  }
  for (const row of valid) {
    if (row.kind !== "relation") continue;
    const a = row.subject?.trim(), b = row.target?.trim();
    if (!a || !b || a===b || (!cast.size && (!plausibleName(a) || !plausibleName(b)))) continue;
    if (excluded.has(personKey(row.chapter,a)) || excluded.has(personKey(row.chapter,b))) continue;
    reviewed.add(pairKey(row.chapter,a,b));
    const passages = [{chapter:row.chapter,paragraph:row.paragraph,text:row.quote}];
    const label = (typeof row.relationship === "string" && row.relationship.trim()) || (row.detail.length <= 12 ? row.detail : "关系未明");
    connect(a,b,{a,b,label,detail:row.detail===label ? "" : row.detail,ai:true,count:1,passages});
  }
  for (const link of local.links) {
    const {a,b} = link;
    const raw = link.passages || [{chapter,paragraph:link.evidence.index+1,text:link.evidence.text,count:link.count}];
    const passages = raw.filter(p=>!excluded.has(personKey(p.chapter,a)) && !excluded.has(personKey(p.chapter,b))
      && !reviewed.has(pairKey(p.chapter,a,b)));
    if (passages.length) connect(a,b,{...link,passages,count:passages.reduce((sum,p)=>sum+p.count,0)});
  }
  const nodes = new Map();
  function person(name) {
    if (!nodes.has(name)) nodes.set(name,{name,count:counts.get(name) || 0,degree:0});
    const item = nodes.get(name);
    item.degree++;
    return item;
  }
  const edges = [...pairs.values()];
  for (const edge of edges) {
    edge.from = person(edge.a);
    edge.to = person(edge.b);
    edge.claims.sort((a,b)=>Number(!!b.ai)-Number(!!a.ai) || b.passages[0].chapter-a.passages[0].chapter);
    const primary = edge.claims.find(c=>c.ai) || edge.claims.find(c=>c.label !== "同句出现") || edge.claims[0];
    edge.label = primary.label;
    edge.kind = relationKind(primary);
  }
  const people = [...nodes.values()].sort((a,b)=>b.count-a.count || b.degree-a.degree);
  // Keep existing colors when changing chapter, filtering the cast or adding AI edges.
  for (const person of people) {
    if (!palette.has(person.name)) {
      const i = palette.size;
      const hue = (214 + i * 137.508) % 360;
      palette.set(person.name, "hsl("+hue.toFixed(3)+" "+(62+i%3*7)+"% "+(41+i%4*4)+"%)");
    }
    person.color = palette.get(person.name);
  }
  return {people,edges,corrections};
}

// Use graph distance for attraction, with local repulsion in spatial buckets.
// Layout is deterministic and runs once, never while dragging or zooming.
export function arrangeCharacters({people,edges}) {
  people.forEach((p,i) => {
    const r = Math.sqrt(i)*88, angle = i*2.39996;
    Object.assign(p,{x:r*Math.cos(angle),y:r*Math.sin(angle),dx:0,dy:0});
  });
  if (people.length === 2) {
    people[0].x = -110;
    people[1].x = 110;
    people[1].y = 0;
    return;
  }
  const steps = people.length > 500 ? 24 : 96;
  for (let step=0; step<steps; step++) {
    const cells = new Map();
    for (const p of people) {
      const x = Math.floor(p.x/190), y = Math.floor(p.y/190);
      for (let i=x-1; i<=x+1; i++) for (let j=y-1; j<=y+1; j++) {
        const bucket = cells.get(i + "," + j);
        if (!bucket) continue;
        for (const q of bucket) {
          const dx = p.x-q.x, dy = p.y-q.y;
          const distance = Math.hypot(dx,dy*1.36) || .01;
          if (distance >= 190) continue;
          const force = (190-distance)*.24/distance;
          p.dx += dx*force; p.dy += dy*force;
          q.dx -= dx*force; q.dy -= dy*force;
        }
      }
      const key = x + "," + y;
      if (!cells.has(key)) cells.set(key,[]);
      cells.get(key).push(p);
    }
    for (const {from:a,to:b,weight} of edges) {
      const dx = b.x-a.x, dy = b.y-a.y;
      const force = Math.max(0,1-115/(Math.hypot(dx,dy) || 1)) * Math.min(.16,.05+.018*Math.log2(weight+1));
      a.dx += dx*force; a.dy += dy*force;
      b.dx -= dx*force; b.dy -= dy*force;
    }
    for (const p of people) {
      const limit = 24*(1-step/steps);
      const scale = Math.min(1,limit/(Math.hypot(p.dx,p.dy)||1));
      p.x += (p.dx-p.x*.018)*scale;
      p.y += (p.dy-p.y*.018)*scale;
      p.dx = p.dy = 0;
    }
  }
}

function element(tag, text, cls) {
  const el = document.createElement(tag);
  if (text) el.textContent = text;
  if (cls) el.className = cls;
  return el;
}
function button(parent, caption, handler, title) {
  const b = element("button",caption);
  b.type = "button";
  b.onclick = handler;
  if (title) { b.title = title; b.setAttribute("aria-label",title); }
  parent.append(b);
  return b;
}
function shape(parent, tag, cls, text) {
  const el = document.createElementNS("http://www.w3.org/2000/svg",tag);
  el.setAttribute("class",cls);
  if (text) el.textContent = text;
  parent.append(el);
  return el;
}
function interactive(el, name, select) {
  el.setAttribute("aria-label",name);
  el.setAttribute("tabindex","0");
  el.setAttribute("role","button");
  shape(el,"title","",name);
  el.onkeydown = e => {
    if (e.key === "Enter" || e.key === " ") { e.preventDefault(); select(); }
  };
}

// Preserve the order of the book. Co-occurrence alone is not a relationship.
export function relationshipDigest(edge) {
  const entries = edge.claims.flatMap(c=>c.passages.map(item=>({
    ...item, ai:Boolean(c.ai), label:c.label, detail:c.detail, a:c.a, b:c.b,
  }))).sort((a,b)=>a.chapter-b.chapter || a.paragraph-b.paragraph);
  const chapters = new Set(entries.map(x=>x.chapter)).size;
  const labels = [...new Set(entries.filter(x=>edge.ai ? x.ai : x.label!=="同句出现").map(x=>x.label))];
  const summary = labels.length
    ? "涉及 "+chapters+" 章，"+(edge.ai ? "含 AI 解读" : "根据原文关键词推测")+"。"
    : "两人在 "+chapters+" 章中同句出现，具体关系尚待核实。";
  const latest = entries.findLast(item=>item.ai && item.detail);
  return {entries,summary,labels,latest};
}

// A native popover stays above both the sidebar and the full-window dialog.
export function personMenu(parent, excluded, update) {
  const menu = element("div",null,"node-context-menu person-menu");
  menu.popover = "auto";
  menu.setAttribute("role","dialog");
  parent.append(menu);
  function open(anchor,person,y) {
    const title = person || "本书已排除的人物";
    menu.setAttribute("aria-label",title);
    menu.replaceChildren(element("strong",title));
    const action = (caption,name,exclude) => button(menu,caption,async event=>{
      const choice = event.currentTarget;
      choice.disabled = true;
      menu.querySelector("[role=alert]")?.remove();
      try {
        const dialog = parent.closest(".character-dialog[open]");
        await update(name,exclude,dialog ? {canvasOnly:dialog.classList.contains("canvas-only")} : null);
        if (menu.matches(":popover-open")) menu.hidePopover();
      } catch (error) {
        choice.disabled = false;
        const message = element("div",error.message);
        message.setAttribute("role","alert");
        menu.append(message);
      }
    });
    if (person) {
      action("标记为识别错误",person,true);
      menu.append(element("small","仅在本书隐藏，可从「已排除」恢复。"));
    } else {
      for (const name of [...excluded].reverse()) action("恢复 · "+name,name,false);
    }
    const rect = anchor.getBoundingClientRect();
    menu.showPopover();
    const left = person && rect.right+menu.offsetWidth+14>innerWidth
      ? rect.left-menu.offsetWidth-8 : person ? rect.right+8 : rect.left;
    menu.style.left = Math.max(6,Math.min(left,innerWidth-menu.offsetWidth-6))+"px";
    menu.style.top = Math.max(6,Math.min(y ?? rect.bottom,innerHeight-menu.offsetHeight-6))+"px";
    menu.querySelector("button").focus({preventScroll:true});
  }
  if (excluded.size) {
    const restore = button(parent,"已排除 "+excluded.size,()=>open(restore));
    restore.className = "map-excluded";
    restore.setAttribute("aria-haspopup","dialog");
  }
  return (el,name)=>{
    el.setAttribute("aria-haspopup","dialog");
    el.oncontextmenu = event=>{
      event.preventDefault();
      event.stopPropagation();
      open(el,name,event.clientY);
    };
    el.addEventListener("keydown",event=>{
      if (event.key==="ContextMenu" || (event.shiftKey && event.key==="F10")) {
        event.preventDefault();
        open(el,name);
      }
    });
  };
}

export function drawCharacterMap(parent, network, {go, title, selected, choose, highlights, expanded, excluded, excludePerson}) {
  const {people,edges} = network;
  arrangeCharacters(network);
  const container = element("div",null,"character-map");
  const dialog = element("dialog",null,"character-dialog");
  dialog.setAttribute("aria-label","人物关系图");
  const bar = element("div",null,"map-toolbar");
  const picker = element("select");
  picker.setAttribute("aria-label","定位人物");
  picker.add(new Option("全部人物 · " + people.length + " 人",""));
  for (const {name,count} of people) picker.add(new Option(name + (count ? " · 提及 " + count + " 次" : " · AI"),name));
  bar.append(picker);
  const svg = shape(container,"svg","reading-graph character-canvas");
  svg.setAttribute("aria-label","人物关系图，拖动人物或画布，滚轮缩放");
  svg.style.height = people.length <= 2 ? "140px" : people.length < 9 ? "300px" : "408px";
  const info = element("div",null,"map-info");
  const evidence = element("div",null,"map-passages");
  const legend = element("div",null,"map-legend");
  legend.setAttribute("role","group");
  legend.setAttribute("aria-label","突出显示关系类型");
  const kinds = {ai:"AI 关系",typed:"本地推测",together:"同句出现"};
  let highlighted;
  const choices = Object.entries(kinds).map(([kind,label])=>{
    const choice = button(legend,label,()=>select(null,null,highlighted===kind ? null : kind));
    choice.className = kind;
    choice.disabled = !edges.some(e=>e.kind===kind);
    return {kind,choice};
  });
  container.prepend(bar);
  container.append(legend,info,evidence);
  parent.append(container,dialog);
  let active = people.find(p=>p.name===selected), pair, drag, scale=1, tx=0, ty=0, base=1;
  const screenX = p => p.x*scale+tx, screenY = p => p.y*scale+ty;
  function fit() {
    let xmin=Infinity, xmax=-Infinity, ymin=Infinity, ymax=-Infinity;
    for (const p of people) {
      xmin=Math.min(xmin,p.x); xmax=Math.max(xmax,p.x);
      ymin=Math.min(ymin,p.y); ymax=Math.max(ymax,p.y);
    }
    base = scale = Math.max(.001,Math.min(2,(svg.clientWidth-90)/Math.max(xmax-xmin,1),(svg.clientHeight-74)/Math.max(ymax-ymin,1)));
    tx = (svg.clientWidth - (xmin+xmax)*scale)/2;
    ty = (svg.clientHeight - (ymin+ymax)*scale)/2 - 7;
    paint();
  }
  function zoom(factor, x=svg.clientWidth/2, y=svg.clientHeight/2) {
    const next = Math.max(base*.5,Math.min(5,scale*factor));
    tx = x-(x-tx)*next/scale;
    ty = y-(y-ty)*next/scale;
    scale = next;
    paint();
  }
  button(bar,"−",()=>zoom(.8),"缩小");
  button(bar,"+",()=>zoom(1.25),"放大");
  button(bar,"适应",fit,"适应画布");
  const hideList = button(bar,"显示证据",()=>{
    const hidden = dialog.classList.toggle("canvas-only");
    hideList.textContent = hidden ? "显示证据" : "隐藏证据";
  });
  hideList.hidden = true;
  const expand = button(bar,"全窗口",()=>{
    if (dialog.open) { dialog.close(); return; }
    dialog.classList.add("canvas-only");
    hideList.hidden = false;
    hideList.textContent = "显示证据";
    dialog.append(container);
    dialog.showModal();
    expand.textContent = "退出全窗口";
    fit();
  });
  const bindPerson = personMenu(bar,excluded,excludePerson);
  dialog.onclose = () => {
    if (dialog.isConnected) parent.insertBefore(container,dialog);
    hideList.hidden = true;
    expand.textContent = "全窗口";
    fit();
  };
  function select(p,edge,kind) {
    highlighted=kind;
    for (const {kind,choice} of choices) {
      const on = highlighted===kind;
      choice.setAttribute("aria-pressed",String(on));
      choice.title = choice.disabled ? "暂无此类连线" : on ? "取消高亮，恢复原图" : "高亮此类关系和相关人物，其他内容变暗";
    }
    active=p; pair=edge;
    picker.value = p?.name || "";
    choose(picker.value);
    const related = highlighted ? edges.filter(e=>e.kind===highlighted)
      : pair ? [pair] : active ? edges.filter(e=>e.from===p || e.to===p) : edges;
    if (pair && dialog.open && dialog.classList.contains("canvas-only")) hideList.click();
    const marking = !pair && !active && !highlighted && highlights;
    const near = new Set(related.flatMap(e=>[e.from,e.to]));
    for (const n of people) {
      const dim = marking ? !highlights.has(n.name) : !near.has(n);
      n.el.setAttribute("class","map-person " + (n===active ? "graph-center" : "graph-peer") + (dim ? " faded" : marking ? " in-chapter" : ""));
    }
    for (const e of edges) {
      const on = highlighted ? e.kind===highlighted : pair ? pair===e : active && (e.from===active || e.to===active);
      e.hot = !!on;
      e.line.classList.toggle("hot",e.hot);
      e.line.classList.toggle("faded",marking ? !(highlights.has(e.a) && highlights.has(e.b)) : !!(pair || active || highlighted) && !on);
    }
    info.replaceChildren();
    const caption = highlighted ? kinds[highlighted]+" · "+near.size+" 人 · "+related.length+" 条连线" : active ? active.name+" · "+related.length+" 条关系"
      : (marking ? "本章高亮 "+people.filter(p=>highlights.has(p.name)).length+" 人 · " : "")+people.length+" 人 · "+edges.length+" 条连线";
    if (pair) {
      const names = element("strong",null,"pair-names");
      for (const person of [pair.from,pair.to]) {
        if (names.childNodes.length) names.append(" ↔ ");
        const name = element("b",person.name);
        name.style.setProperty("--person-color",person.color);
        names.append(name);
      }
      info.append(names);
    } else info.append(element("strong",caption));
    if (pair || active || highlighted) button(info,"查看全部",()=>select());
    const claims = related.filter(e=> !marking || highlights.has(e.a) || highlights.has(e.b)).flatMap(e=>e.claims)
      .filter(c=>!highlighted || relationKind(c)===highlighted)
      .sort((a,b)=>Number(!!b.ai)-Number(!!a.ai) || b.passages.length-a.passages.length || b.count-a.count);
    evidence.replaceChildren();
    if (pair) {
      showDigest(pair);
      evidence.scrollTop=0;
      paint();
      return;
    }
    let shown=0;
    function more() {
      for (const c of claims.slice(shown,shown+24)) {
        const box = element("details",null,"graph-evidence");
        const source = c.ai ? "AI · " : "";
        const amount = c.ai ? "" : " · "+c.passages.length+" 章 / "+c.count+" 次";
        box.append(element("summary",source+c.a+" ─ "+c.label+" ─ "+c.b+amount));
        box.ontoggle = () => {
          if (!box.open || box.childElementCount>1) return;
          if (c.detail) box.append(element("div",c.detail,"relation-detail"));
          for (const item of c.passages) {
            const b = button(box,item.chapter+" · "+title(item.chapter)+" · 第 "+item.paragraph+" 段",()=>{
              if (dialog.open) dialog.close();
              go(item.chapter,item.paragraph);
            });
            b.append(element("span",item.text));
          }
        };
        evidence.append(box);
      }
      shown+=24;
      if (shown<claims.length) button(evidence,"更多关系",e=>{ e.currentTarget.remove(); more(); });
    }
    more();
    evidence.scrollTop=0;
    paint();
  }
  function showDigest(edge) {
    const {entries,labels,summary,latest} = relationshipDigest(edge);
    const card = element("section",null,"relation-digest");
    card.setAttribute("aria-label","关系摘要");
    card.setAttribute("aria-live","polite");
    card.append(element("strong","关系摘要"),element("div",labels.join("、") || "同句出现","digest-label"));
    if (latest) card.append(element("div","第 "+latest.chapter+" 章 · "+latest.detail,"relation-detail"));
    card.append(element("small",summary));
    evidence.append(card);
    let shown=0;
    function more() {
      for (const item of entries.slice(shown,shown+12)) {
        const source = item.ai ? "AI 解读" : item.label==="同句出现" ? "原文" : "本地推测";
        const entry = button(evidence,"",()=>{
          if (dialog.open) dialog.close();
          go(item.chapter,item.paragraph);
        });
        entry.className="digest-passage";
        entry.append(element("small",item.chapter+" · "+title(item.chapter)+" · 第 "+item.paragraph+" 段 ↗"),
          element("strong",source+" · "+item.a+" ─ "+item.label+" ─ "+item.b));
        if (item.detail && item!==latest) entry.append(element("div",item.detail,"relation-detail"));
        entry.append(element("span",item.text));
      }
      shown+=12;
      if (shown<entries.length) button(evidence,"更多原文",e=>{ e.currentTarget.remove(); more(); });
    }
    more();
    if (!dialog.open) evidence.querySelector(".digest-passage")?.scrollIntoView({block:"nearest"});
  }
  picker.onchange = () => {
    const p = people.find(n=>n.name===picker.value);
    if (p) { tx=svg.clientWidth/2-p.x*scale; ty=svg.clientHeight/2-p.y*scale; }
    else fit();
    select(p);
  };

  const targets = new Map();
  // A continuous hit area also spans the gaps in dashed lines.
  for (const e of edges) {
    e.hit = shape(svg,"line","map-edge-hit");
    targets.set(e.hit,{activate:()=>select(null,e)});
  }
  for (const e of edges) {
    e.line = shape(svg,"path","map-line "+e.kind+(e.label==="关系未明" ? " uncertain" : ""));
    e.line.style.strokeWidth = Math.min(4,1+Math.log2(1+e.weight)*.5);
    const activate = ()=>select(null,e);
    interactive(e.line,e.a+" · "+e.label+" · "+e.b+(e.claims[0].detail ? "。"+e.claims[0].detail : ""),activate);
    targets.set(e.line,{activate});
  }
  for (const e of edges) {
    const caption = e.label.length>8 ? e.label.slice(0,7)+"…" : e.label;
    e.text = shape(svg,"text","map-caption",caption);
    targets.set(e.text,{activate:()=>select(null,e)});
  }
  for (const p of [...people].reverse()) {
    p.el = shape(svg,"g","map-person");
    p.el.style.setProperty("--person-color",p.color);
    p.radius = 6 + Math.min(11,Math.log2(p.degree+1)*2);
    p.dot = shape(p.el,"circle","map-dot");
    const caption = p.name.length>8 ? p.name.slice(0,7)+"…" : p.name;
    p.text = shape(p.el,"text","map-name",caption);
    p.text.setAttribute("y",p.radius+15);
    const activate = ()=>select(p===active ? undefined : p);
    interactive(p.el,p.name,activate);
    bindPerson(p.el,p.name);
    targets.set(p.el,{p,activate});
  }
  function paint() {
    const boxes=[], dots=[];
    const width=svg.clientWidth, height=svg.clientHeight;
    function occupied(x,y,w,dotCheck=true) {
      return boxes.some(b=>Math.abs(b.y-y)<16 && Math.abs(b.x-x)<b.w+w)
        || (dotCheck && dots.some(d=>Math.abs(d.y-y)<d.r+7 && Math.abs(d.x-x)<d.r+w));
    }
    function label(el,x,y,priority) {
      const w = el.textContent.length*6.6+3;
      const hide = !priority && (x+w<0 || x-w>width || y<0 || y>height+10 ||
        occupied(x,y,w));
      el.style.display = hide ? "none" : "";
      if (!hide) boxes.push({x,y,w});
    }
    for (const p of people) {
      const x=screenX(p), y=screenY(p);
      p.el.setAttribute("transform","translate("+x+" "+y+")");
      p.r = Math.max(3,p.radius*Math.min(1,scale**.7));
      p.dot.setAttribute("r",p.r);
      if (x>=-20 && x<=width+20 && y>=-20 && y<=height+20) dots.push({x,y:y+4,r:p.r});
    }
    const priority = p=>highlighted ? !p.el.classList.contains("faded") : p===active || (pair && (p===pair.from || p===pair.to)) || (!active && !pair && highlights?.has(p.name));
    for (const first of [true,false]) for (const [i,p] of people.entries()) {
      if (!!priority(p)!==first) continue;
      const x=screenX(p), y=screenY(p), w=p.text.textContent.length*6.6+3;
      const slots=[[0,p.r+14],[0,-p.r-7],[p.r+3+w,4],[-p.r-3-w,4]];
      const important = first || (i<8 && !active && !pair && !highlights && !highlighted);
      const visible = slots.filter(([dx,dy])=>x+dx>=w && x+dx<=width-w && y+dy>=13 && y+dy<height-2);
      let slot=visible.find(([dx,dy])=>!occupied(x+dx,y+dy,w));
      if (!slot && important) slot=visible.find(([dx,dy])=>!occupied(x+dx,y+dy,w,false));
      p.text.style.display=slot ? "" : "none";
      if (!slot) continue;
      p.text.setAttribute("x",slot[0]);
      p.text.setAttribute("y",slot[1]);
      boxes.push({x:x+slot[0],y:y+slot[1],w});
    }
    for (const e of edges) {
      const x=screenX(e.from), y=screenY(e.from), u=screenX(e.to), v=screenY(e.to);
      e.hit.setAttribute("x1",x); e.hit.setAttribute("y1",y);
      e.hit.setAttribute("x2",u); e.hit.setAttribute("y2",v);
      e.line.setAttribute("d","M"+x+" "+y+" L"+u+" "+v);
      if (e.hot || (!active && !pair && !highlighted && !e.line.classList.contains("faded") && (edges.length<10 || e.ai))) {
        e.text.setAttribute("x",(x+u)/2);
        e.text.setAttribute("y",(y+v)/2-4);
        label(e.text,(x+u)/2,(y+v)/2-4,e===pair);
      } else e.text.style.display="none";
    }
  }
  svg.onwheel = e => {
    e.preventDefault();
    const rect=svg.getBoundingClientRect();
    zoom(e.deltaY<0 ? 1.15 : 1/1.15,e.clientX-rect.left,e.clientY-rect.top);
  };
  svg.onpointerdown = e => {
    if (e.button!==0 || drag) return;
    const hit=targets.get(e.target.closest("g,path,line,text.map-caption"));
    const p=hit?.p;
    drag={id:e.pointerId,hit,x:e.clientX,y:e.clientY,left:p?.x ?? tx,top:p?.y ?? ty};
    svg.setPointerCapture(e.pointerId);
  };
  svg.onpointermove = e => {
    if (drag?.id!==e.pointerId) return;
    const dx=e.clientX-drag.x, dy=e.clientY-drag.y;
    if (!drag.moved && Math.hypot(dx,dy)<4) return;
    drag.moved=true;
    const p=drag.hit?.p;
    if (p) { p.x=drag.left+dx/scale; p.y=drag.top+dy/scale; }
    else { tx=drag.left+dx; ty=drag.top+dy; }
    paint();
  };
  svg.onpointerup = e => {
    if (drag?.id!==e.pointerId) return;
    if (!drag.moved) {
      if (drag.hit) drag.hit.activate();
      else select();
    }
    drag=null;
  };
  svg.onlostpointercapture = () => { drag=null; };
  svg.ondblclick=fit;
  const observer=new ResizeObserver(fit);
  observer.observe(svg);
  fit();
  select(active);
  if (expanded) {
    expand.click();
    if (!expanded.canvasOnly) hideList.click();
  }
  return () => { observer.disconnect(); if (dialog.open) dialog.close(); };
}
