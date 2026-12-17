import { createSearch, directoryTree, branches, members, directoryRelations } from "./atlas-search.js";
import { label, EDGE_LABELS, visibleGraph, kindMatches } from "./atlas-core.js";
import { analysisArchiveBudget } from "./atlas-budgets.js";

const $ = id => document.getElementById(id);
function el(tag, name, value) {
  const node = document.createElement(tag);
  node.className = name;
  if (value != null) node.textContent = value;
  return node;
}
function button(name, value, click) {
  const item = el("button",name,value);
  item.type = "button";
  item.onclick = click;
  return item;
}
const key = g => g.type+":"+g.path;
const location = n => n.source?.path || n.pendingSource?.path || n.qualifiedName || "";
const groupTitle = g => g.type === "file" ? g.count+" 个节点" : g.files+" 文件 · "+g.count+" 节点";
const PAGE = 60;
function settings() {
  return {field:$("search-field").value,mode:$("search-mode").value,context:$("search-context").value,
    layout:$("search-layout").value};
}

export function createSearchUI({context,refresh,preview,send,icon}) {
  let diagram = false;
  let sessionKey, search, model, branchKey, options, run, resultKey, scrollKey;
  const expanded = new Set(), pages = new Map();
  const canvas = () => $("directory-map");
  const resetBranch = () => { diagram = false; branchKey = null; expanded.clear(); pages.clear(); };
  function reset() {
    run = sessionKey = search = model = null;
    resetBranch();
  }
  function restore(filters) {
    for (const id of ["field","mode","context","layout"]) {
      const control = $("search-"+id), prefix = "search-"+id+":";
      control.value = filters.find(s=>s.startsWith(prefix))?.slice(prefix.length) || "";
      if (!control.value) control.selectedIndex = 0;
    }
    reset();
  }
  function save() {
    return Object.entries(settings()).filter(([id])=>$("search-"+id).selectedIndex > 0).map(([id,v])=>"search-"+id+":"+v);
  }
  function change() {
    run = null; resetBranch(); refresh();
  }
  const requestKey = () => {
    const {state,view} = context();
    return JSON.stringify([state.projectRoot,state.graph?.project?.id,state.graph?.snapshotId,view.query,settings()]);
  };
  function nextPage() {
    if (!run || run.key !== requestKey()) return;
    const ids = run.ids.slice(run.read,run.read+24);
    run.pending = ids.length ? send("search-source",{ids,query:search.query,mode:settings().mode}) : null;
    if (ids.length && !run.pending) run.error = "无法读取项目文件";
  }
  function receive(id,data,error) {
    if (!run || run.pending !== id || run.key !== requestKey()) return;
    run.pending = null;
    if (error || !data?.read || data.read > 24) run.error = error || "源码搜索未完成";
    else {
      for (const hit of data.hits || []) run.hits.set(hit.id,hit);
      run.read += data.read;
      run.skipped += data.skipped || 0;
      nextPage();
    }
    if (run.pending) progress();
    else refresh();
  }
  function progress() {
    $("search-full").textContent = run?.pending ? "停止搜索" : "查完整源码";
    const {mode} = settings();
    $("search-help").textContent = run ? (run.error || (run.pending ? "读取中" : "已读取")+" "+run.read+" / "+run.ids.length+
      " 个文件 · 跳过 "+run.skipped+" 个变更或不可读文件") :
      ({contains:"多个词用空格分隔，须全部出现",exact:"完整字段匹配，源码按整行匹配",regex:"输入正则表达式，无需两侧斜杠"})[mode]+" · 忽略大小写";
  }
  function install() {
    for (const id of ["layout","mode","context","field"]) $("search-"+id).onchange = change;
    $("search-toggle").onclick = () => {
      const panel = $("search-options");
      panel.hidden = !panel.hidden;
      $("search-toggle").setAttribute("aria-expanded",String(!panel.hidden));
    };
    $("search-reset").onclick = () => {
      const {view,ui} = context();
      view.query = ""; ui.kind = ui.edgeKind = "all"; ui.candidates = true;
      restore([]); refresh();
    };
    $("search-full").onclick = () => {
      if (run?.pending) { run.pending = null; run.error = "搜索已停止，保留已读取的 "+run.read+" 个文件结果"; refresh(); return; }
      if (sessionKey !== requestKey()) refresh();
      if (!search?.query || search.error) return;
      const ids = context().state.graph.nodes.filter(n=>!n.external && n.kind==="file" && n.source?.path).map(n=>n.id);
      run = {key:requestKey(), ids, read:0, skipped:0, hits:new Map()};
      nextPage(); progress();
    };
  }

  function prepare(graph,view,opts) {
    const {ui} = context(), config = settings();
    const session = requestKey();
    if (sessionKey !== session) { run = null; sessionKey = session; }
    const filterKey = JSON.stringify([session,opts.kind,view.focusedNode,ui.scopeMode,ui.direction,$("explore-mode").value]);
    if (resultKey !== filterKey) { resetBranch(); resultKey = filterKey; }
    options = { ...opts, acceptKind:n=>kindMatches(n,opts.kind) };
    const filtered = Boolean(view.query.trim() || opts.kind !== "all");
    search = createSearch(view.query, {...config,filtered},run?.hits);
    if (filtered) options.search = search;
    const manual = config.layout === "tree";
    const ordinary = $("explore-mode").value === "map" && !ui.direction;
    const unlinked = graph?.nodes.some(n=>n.kind==="target" && n.qualifiedName?.includes("<unlinked>"));
    // A package's semantic parent chain often has no physical directories.
    const missingFolders = !graph?.nodes.some(n=>n.kind==="directory" && !n.external);
    const flat = graph && !filtered && !ui.scopeMode && ordinary && config.layout === "auto" &&
      (!view.focusedNode || ["package","project","target","directory"].includes(graph.nodes.find(n=>n.id===view.focusedNode)?.kind)) &&
      (unlinked ||
       (missingFolders && graph.nodes.filter(n=>!n.external && n.kind==="file" && n.source?.path?.includes("/")).length >= 8));
    options.unfold = ordinary && (manual || flat);
    const visible = visibleGraph(graph,view,options);
    const direct = visible.allNodes.filter(n=>!filtered || visible.matched.has(n.id));
    const extras = filtered ? visible.allNodes.filter(n=>!visible.matched.has(n.id)) : [];
    const autoTree = config.layout==="auto" && (flat || (search.query && (direct.length>12 ||
      new Set(direct.map(n=>location(n)).filter(p=>p.includes("/"))).size >= 3)));
    model = null;
    if (ordinary && direct.length && (manual || autoTree)) {
      const tree = directoryTree(direct,graph,search.hits);
      let start = tree.root;
      while (!start.items.length && start.children.size === 1 && branches(start)[0].type==="folder")
        start = branches(start)[0];
      const current = tree.groups.get(branchKey) || start;
      model = {...tree, current, start, extras};
      if (diagram) {
        const ids = new Set(members(current).map(n=>n.id));
        const scoped = visibleGraph(graph,view,{...options,unfold:true,search:{
          match: search.match,
          refine: rows=>rows.filter(n=>ids.has(n.id)),
          slice: search.slice
        }});
        return {...scoped,allNodes:visible.allNodes,total:visible.total};
      }
      // Do not lay out hundreds of off-screen SVG nodes behind the directory map.
      return {...visible,nodes:[],edges:[],truncated:false};
    }
    return visible;
  }

  function marked(target,value) {
    target.replaceChildren();
    let end = 0;
    for (const [at,size] of search.ranges(value)) {
      if (at < end) continue;
      target.append(value.slice(end,at),el("mark","",value.slice(at,at+size)));
      end = at+size;
    }
    target.append(value.slice(end));
    return target;
  }
  function reason(node) {
    const hit = search.hits.get(node.id);
    if (!hit) return el("small","match-reason",search.context==="related" ? "一跳关联" : "层级或保留节点");
    const row = el("small","match-reason");
    const value = hit.evidence?.join(" · ") || hit.value;
    const start = Math.max(0,(search.ranges(value)[0]?.[0] || 0)-10);
    row.append(hit.label+" · ",marked(el("span",""),(start ? "…" : "")+value.slice(start,start+110)));
    row.title = hit.label+" · "+value;
    return row;
  }
  function open(group) {
    diagram = false;
    branchKey = key(group);
    for (let g=group;g;g=g.parent) expanded.add(key(g));
    const file = group.type==="file" && group.items.find(n=>n.kind==="file");
    if (file) preview(file.id);
    else if (group.type==="file" && group.items.length===1) preview(group.items[0].id);
    else refresh();
    canvas().scrollTop = 0;
  }
  function realRow(n,depth=0) {
    const active = context().view.selectedNode === n.id;
    const row = el("div","node-item result-node"+(active?" active":""));
    row.dataset.nodeId=n.id; row.dataset.nodeKind=n.kind;
    row.style.setProperty("--node-depth",Math.min(4,depth));
    const select = button("node-select","",()=>preview(n.id));
    select.title = [n.qualifiedName,location(n)].join("\n");
    const copy = el("span","node-copy"), title = el("span","node-title");
    title.append(marked(el("span","node-label"),n.name),el("span","node-type",label(n.kind)));
    copy.append(title);
    if (search.query) copy.append(reason(n));
    else copy.append(el("span","node-location",location(n)));
    select.append(icon(n.kind==="file"?"code":"target"),copy);
    row.append(select);
    return row;
  }
  function paged(parent,items,id,make,pageSize=PAGE) {
    let count = Math.min(items.length,pages.get(id)||pageSize);
    for (let i=0;i<count;i++) parent.append(make(items[i]));
    if (count >= items.length) return;
    const more = button("text-button dir-more","",()=>{
      const next=Math.min(items.length,count+pageSize);
      for (;count<next;count++) more.before(make(items[count]));
      pages.set(id,count);
      if (count===items.length) more.remove();
      else more.textContent = "继续显示 · 剩余 "+(items.length-count);
    });
    more.textContent = "继续显示 · 剩余 "+(items.length-count);
    parent.append(more);
  }

  function folder(g,depth) {
    if (g.type==="file" && g.items.length===1 && g.items[0].kind==="file") return realRow(g.items[0],depth);
    const wrap = el("div","dir-tree"), header=el("div","dir-head");
    const file = g.type==="file" && g.items.find(n=>n.kind==="file");
    if (file) {
      header.classList.add("node-item","dir-file");
      header.dataset.nodeId=file.id;
      header.dataset.nodeKind="file";
    }
    header.style.paddingLeft = Math.min(depth,5)*10+"px";
    const body = el("div","dir-body");
    const toggle=button("dir-toggle","",()=>{
      if (body.hidden) expanded.add(key(g)); else expanded.delete(key(g));
      draw();
    });
    function draw() {
      const on = expanded.has(key(g));
      body.hidden = !on;
      toggle.textContent = on ? "▾" : "▸";
      toggle.setAttribute("aria-expanded",String(on));
      toggle.setAttribute("aria-label",(on?"折叠 ":"展开 ")+g.name);
      if (on && !body.childElementCount) populate(g,body,depth+1);
    }
    const show = button(file ? "dir-open node-select" : "dir-open","",()=>open(g));
    show.append(icon(g.type==="file"?"code":"folder"),marked(el("span",""),g.name),el("small","",g.count));
    show.title = g.path+" · "+groupTitle(g);
    if (g===model.current) show.setAttribute("aria-current","true");
    header.append(toggle,show);
    wrap.append(header,body); draw();
    return wrap;
  }
  function populate(g,body,depth) {
    paged(body,branches(g),"tree"+key(g),child=>folder(child,depth));
    const rows = g.type==="file" && g.items.filter(n=>n.kind==="file").length===1 ?
      g.items.filter(n=>n.kind!=="file") : g.items;
    paged(body,rows,"nodes"+key(g),n=>realRow(n,depth));
  }
  function sidebar(visible) {
    const list = $("node-list"), top = scrollKey===resultKey ? list.scrollTop : 0;
    scrollKey=resultKey;
    if (!model && !search.query) return false;
    const fragment = document.createDocumentFragment();
    if (model) {
      if (!branchKey) {
        for (let g=model.start;g;g=g.parent) expanded.add(key(g));
      }
      const header = button("dir-root","项目目录",()=>open(model.root));
      header.append(el("small","",model.root.files+" 文件"));
      fragment.append(header);
      populate(model.root,fragment,0);
    } else {
      paged(fragment,visible.allNodes.filter(n=>visible.matched.has(n.id)),"sorted",n=>realRow(n));
    }
    const extras=model?.extras || visible.allNodes.filter(n=>!visible.matched.has(n.id));
    if (extras.length) {
      const aside=el("details","dir-extra");
      aside.open=true;
      aside.append(el("summary","",(search.context==="related"?"一跳关联":"层级与保留节点")+" · "+extras.length));
      paged(aside,extras,"extras",n=>realRow(n)); fragment.append(aside);
    }
    if (!visible.total) fragment.append(el("p","list-empty",search.error || "当前范围无匹配"));
    list.replaceChildren(fragment);
    list.scrollTop = top;
    return true;
  }
  function linkRow(link,index) {
    const row = el("details","dir-link");
    const head = el("summary","");
    const relation = label(link.kind,EDGE_LABELS)+(link.confidence==="candidate"?" · 候选":"");
    head.append(el("span","",link.from.name),el("b","",relation+" × "+link.count+" →"),el("span","",link.to.name));
    row.append(head);
    for (const edge of link.samples) {
      const a = index.nodes.get(edge.from), b=index.nodes.get(edge.to);
      if (!a || !b) continue;
      const trace = el("div","dir-trace");
      for (const n of [a,b]) {
        const step = button("text-button",n.name,()=>preview(n.id));
        step.title = location(n);
        trace.append(step);
        if (n===a) trace.append("→");
      }
      trace.append(el("span","",edge.evidence || relation));
      row.append(trace);
    }
    if (link.count>link.samples.length) row.append(el("small","","展示前 8 条证据"));
    return row;
  }
  function card(group) {
    const item = button("dir-card","",()=>open(group));
    item.dataset.path = group.path;
    item.title = group.path;
    const title = el("strong","");
    title.append(icon(group.type==="file"?"code":"folder"),marked(el("span",""),group.name),el("b","","›"));
    item.append(title,el("span","dir-caption",groupTitle(group)));
    const children = branches(group);
    if (children.length) {
      const sample = el("span","dir-sample");
      for (const child of children.slice(0,3)) sample.append(marked(el("span",""),child.name));
      item.append(sample);
    } else if (group.items.length) {
      const hit = group.items[0];
      if (search.query) item.append(reason(hit));
      else item.append(el("span","dir-sample",group.items.slice(0,3).map(n=>n.name).join(" · ")));
    }
    return item;
  }
  function drawDirectory() {
    const {state,index} = context(), panel=canvas();
    const group = model.current;
    const top=panel.scrollTop;
    const trail=el("nav","dir-trail");
    trail.setAttribute("aria-label","目录路径");
    const chain=[];
    for (let g=group;g;g=g.parent) chain.unshift(g);
    for (const g of chain) {
      if (g.parent) trail.append(" / ");
      const crumb=button("text-button",g.name || "项目目录",()=>open(g));
      crumb.disabled=g===group; trail.append(crumb);
    }
    const showDiagram = button("text-button dir-diagram","本层关系图",()=>{diagram=true;refresh();});
    showDiagram.title="只显示此目录及子目录中匹配的节点与关系";
    trail.append(showDiagram);
    const main=el("div","dir-main");
    const children=branches(group);
    const links=directoryRelations(children,state.graph.edges,options);
    const title=el("div","dir-heading");
    title.append(el("strong","",group.name || state.graph.project?.name || "项目源码"),
      el("span","",groupTitle(group)),el("span","",links.length+" 组跨项关系"));
    main.append(title);
    if (links.length) {
      const routes=el("div","dir-links");
      paged(routes,links,"links"+key(group),l=>linkRow(l,index),4);
      main.append(routes);
    }
    if (children.length) {
      const cards=el("div","dir-cards");
      paged(cards,children,"cards"+key(group),card,24);
      main.append(cards);
    }
    if (group.items.length) {
      const rows = el("div","dir-items");
      paged(rows,group.items,"items"+key(group),n=>realRow(n));
      main.append(rows);
    }
    if (model.extras.length) {
      const more=el("details","dir-extra");
      more.append(el("summary","",(search.context==="related"?"一跳关联":"层级与保留节点")+" · "+model.extras.length));
      paged(more,model.extras,"map-extra",n=>realRow(n));
      main.append(more);
    }
    panel.replaceChildren(trail,main);
    panel.scrollTop=top;
  }
  function finish(visible) {
    const {state,ui} = context(), config=settings();
    const archive=analysisArchiveBudget(state);
    const count = state.graph?.nodes.length || 0;
    const summary=$("search-summary");
    const active=Boolean(search.query || ui.kind!=="all");
    const direct=visible.allNodes.filter(n=>visible.matched.has(n.id)).length;
    const source=config.field==="source" || config.field==="all";
    const full=$("search-full");
    full.hidden=!source;
    full.disabled=!search.query || !!search.error || !state.graph?.nodes.some(n=>n.kind==="file" && !n.external && n.source?.path);
    full.title="按行搜索当前快照内已载入、可校验的项目文件，不读取外部依赖";
    progress();
    $("search-toggle").textContent = save().some(v=>!v.startsWith("search-layout:")) ? "搜索选项 · 已设置" : "搜索选项";
    summary.hidden=!active;
    summary.classList.toggle("search-error",!!search.error);
    summary.textContent=search.error || (direct+" 个命中 · "+(visible.total-direct)+" 个上下文 · 仅检索当前载入 "+count+" 个节点"+
      (archive?.usage.maxNodes!=null ? "（累计分析 "+archive.usage.maxNodes+"，未载入部分不参与）" :
        state.graph?.coverage?.truncated ? "（部分覆盖）" : "")+
      (source && search.query ? (run ? " · "+run.read+" 个文件已查，跳过 "+run.skipped : " · 源码限已载入片段") : ""));
    if (model && diagram) {
      summary.hidden=false;
      if (!active) summary.textContent="";
      const back=button("text-button","← 返回目录",()=>open(model.current));
      summary.prepend(back,document.createTextNode((model.current.path || "项目目录")+" · "+model.current.count+" 个节点  "));
    }
    const grouped=!!model && !diagram;
    canvas().hidden=!grouped;
    $("graph-viewport").classList.toggle("behind-directory",grouped);
    if (grouped) {
      const info=$("graph-info");
      info.textContent="目录聚合 · "+model.root.files+" 个文件 · "+model.root.count+" 个节点"+(info.textContent ? " · "+info.textContent : "");
      $("explore-board").hidden=true;
      drawDirectory();
    } else canvas().replaceChildren();
  }
  function decorate(group,node) {
    if (!search?.query) return;
    const hit=search.hits.get(node.id);
    const decorated = group.classList.contains("search-hit");
    group.classList.toggle("search-hit",!!hit);
    group.classList.toggle("search-relative",!hit);
    if (!hit) return;
    if (!decorated) group.querySelector("title").textContent+="\n"+hit.label+" · "+hit.value;
    const name=group.querySelector(".node-name"), value=name.textContent;
    const spans=search.ranges(value);
    if (!spans.length) return;
    name.replaceChildren();
    let end=0;
    for (const [at,size] of spans) {
      const part=document.createElementNS("http://www.w3.org/2000/svg","tspan");
      part.textContent=value.slice(at,at+size);
      name.append(value.slice(end,at),part); end=at+size;
    }
    name.append(value.slice(end));
  }
  function lineFor(id) {
    return run?.key === requestKey() ? run.hits.get(id)?.line : undefined;
  }
  function markSource(code,value) {
    if (search?.query && ["all","source"].includes(settings().field) && search.query === context().view.query.trim())
      marked(code,value);
  }
  return {install,prepare,save,restore,sidebar,finish,decorate,receive,lineFor,markSource,grouped:()=>!!model && !diagram};
}

