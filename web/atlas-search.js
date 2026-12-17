// Search is scoped to the working graph. The directory tree is a projection only:
// synthetic folders never become source anchors, graph edges or saved node IDs.
const pathOf = n => (n.source?.path || n.pendingSource?.path || "").replaceAll("\\", "/");
const containers = new Set(["directory","project","file","package","target","configuration"]);
const lower = s => s.toLowerCase();
const compare = new Intl.Collator("zh-CN", { numeric: true }).compare;

function compile(query, mode) {
  if (query.length > 256) throw Error("搜索词请控制在 256 个字符内");
  const terms = mode === "contains" ? query.split(/\s+/) : [query];
  if (terms.length > 16) throw Error("一次最多搜索 16 个关键词");
  if (mode === "regex") {
    // Do not run unbounded backtracking patterns on the UI thread.
    const plain = query.replace(/\\[^1-9]|\[(?:\\.|[^\]\\])*\]/g, "x").replaceAll("(?:","(");
    if (/\\[1-9]|\(\?|\)[*+?{]|\{\d{4}|,\d{4}/.test(plain) ||
        (plain.match(/[+*{?]/g) || []).length > 2) throw Error("请简化正则表达式，避免重复分组、回溯引用或过多量词");
    let re;
    try { re = new RegExp(query, "iu"); } catch { throw Error("正则表达式无效，请检查括号和转义"); }
    if (re.test("")) throw Error("正则表达式不能匹配空字符串");
    return [value => {
      const hit = re.exec(value);
      return hit?.[0] ? [hit.index, hit[0].length] : null;
    }];
  }
  return terms.map(term => value => {
    const at = lower(value).indexOf(lower(term));
    return at < 0 || (mode === "exact" && term.length !== value.length) ? null : [at,term.length];
  });
}

export function createSearch(query, settings = {}, full = new Map()) {
  const { field = "all", mode = "contains", context = "parents" } = settings;
  query = query.trim();
  const hits = new Map(), visited = new Set();
  let checks, error = "";
  try { checks = compile(query, mode); } catch (e) { error = e.message; }
  function match(n) {
    if (!query) return true;
    if (error || visited.has(n.id)) return hits.has(n.id);
    visited.add(n.id);
    const source = n.source;
    const symbol = !containers.has(n.kind);
    const fields = [];
    const add = (label, value, score) => { if (value) fields.push({label,value,score}); };
    if (field === "name" || field === "all" || (field === "symbol" && symbol)) add("名称", n.name, 1);
    if (field === "all" || (field === "symbol" && symbol)) {
      if (symbol) add("符号",source?.symbol,2);
      add("限定名",n.qualifiedName,3);
    }
    if (field === "path" || field === "all") add("路径",pathOf(n),4);
    if (field === "all") {
      add("包",source?.package?.name,5); add("版本",source?.package?.version,5); add("类型",n.kind,5);
    }
    if (field === "source" || (field === "all" && !checks.every(test=>fields.some(f=>test(f.value))))) {
      const hit = full.get(n.id);
      if (hit) {
        hits.set(n.id,{label:"源码 L"+hit.line,value:hit.snippet,score:6});
        return true;
      }
      if (source?.excerpt) {
        const lines = source.excerpt.split(/\r?\n/);
        for (const line of lines) {
          if (!line.trim() || !checks.every(test => test(line.trim()))) continue;
          add("源码片段",line.trim(),6); break;
        }
      }
    }
    const results = [];
    for (const test of checks) {
      const item = fields.find(f => test(f.value));
      if (!item) return false;
      results.push(item);
    }
    const first = results[0];
    const score = first.label === "名称" && lower(n.name) === lower(query) ? 0 : Math.max(...results.map(f => f.score));
    hits.set(n.id,{ ...first, score, label:[...new Set(results.map(r => r.label))].join("、"), evidence:[...new Set(results.map(r=>r.value))] });
    return true;
  }
  function ranges(value) {
    if (!value || !query || !checks) return [];
    const spans = checks.map(test => test(value)).filter(Boolean).sort((a,b) => a[0]-b[0]);
    return spans.filter(([i],k) => !k || i >= spans[k-1][0]+spans[k-1][1]);
  }
  function refine(nodes, graph, index, options, allowed) {
    if (!query && !settings.filtered) return nodes;
    const direct = new Set(nodes.filter(n => (!query || hits.has(n.id)) && options.acceptKind(n)).map(n=>n.id));
    if (!direct.size) return [];
    const kept = context === "parents" ? nodes : nodes.filter(n => direct.has(n.id));
    if (context === "related") {
      const ids = new Set(direct);
      for (const edge of graph.edges) {
        if (edge.kind === "contains" || !acceptEdge(edge,options)) continue;
        const id = direct.has(edge.from) ? edge.to : direct.has(edge.to) ? edge.from : null;
        if (!id || ids.has(id) || !index.nodes.has(id) || !allowed(id)) continue;
        ids.add(id); kept.push(index.nodes.get(id));
      }
    }
    const score = n => direct.has(n.id) ? hits.get(n.id)?.score ?? 0 : 10;
    return kept.sort((a,b) => score(a)-score(b) || compare(a.name,b.name) || compare(pathOf(a),pathOf(b)));
  }
  function slice(nodes, selected, limit) {
    const result = nodes.slice(0,limit);
    const active = nodes.find(n=>n.id===selected);
    if (active && !result.includes(active)) result[result.length-1] = active;
    return result;
  }
  return { query, hits, error, context, match, ranges, refine, slice };
}

function acceptEdge(edge, options) {
  return (options.candidates !== false || edge.confidence !== "candidate") &&
    (!options.edgeKind || options.edgeKind === "all" || options.edgeKind === edge.kind);
}

export function directoryTree(nodes, graph, hits) {
  const rootPath = (graph?.project?.root || "").replaceAll("\\","/").replace(/\/+$/,"");
  const groups = new Map();
  function branch(parent, name, type) {
    const key = JSON.stringify([type,name]);
    if (parent?.children.has(key)) return parent.children.get(key);
    const path = parent?.path ? parent.path + "/" + name : name;
    const group = { name, type, path, parent, children:new Map(), items:[], count:0, files:0, rank:10 };
    if (parent) parent.children.set(key,group);
    groups.set(type+":"+path,group);
    return group;
  }
  const root = branch(null,"","root");
  for (const node of nodes) {
    let path = pathOf(node);
    if (rootPath && path.startsWith(rootPath+"/")) path = path.slice(rootPath.length+1);
    let current = root;
    if (node.external) current = branch(root,"第三方依赖","external");
    const parts = path.split("/").filter(p=>p && p!==".");
    if (!parts.length) {
      const namespace = (node.qualifiedName || "").split("::").filter(Boolean).slice(0,-1);
      parts.push(...(namespace.length ? namespace : ["包与入口"]));
    }
    const file = path && node.kind !== "directory" ? parts.pop() : null;
    for (const part of parts) current = branch(current,part,"folder");
    if (file) current = branch(current,file,"file");
    current.items.push(node);
    const uniqueFile = current.type === "file" && current.items.length === 1;
    for (let g=current; g; g=g.parent) {
      g.count++; if (uniqueFile) g.files++;
      g.rank=Math.min(g.rank,hits.get(node.id)?.score ?? 0);
    }
  }
  return { root, groups };
}

export function branches(group) {
  return [...group.children.values()].sort((a,b)=> a.rank-b.rank || (a.type==="file")-(b.type==="file") ||
    b.count-a.count || compare(a.name,b.name));
}

export function members(group) {
  const result = [], stack = [group];
  while (stack.length) {
    const entry = stack.pop();
    for (const node of entry.items) result.push(node);
    for (const child of entry.children.values()) stack.push(child);
  }
  return result;
}

// Only real cross-group evidence. Containment is represented by the directory tree.
export function directoryRelations(groups, edges, options) {
  const owner = new Map(), links = new Map();
  for (const group of groups) for (const n of members(group)) owner.set(n.id,group);
  for (const edge of edges) {
    if (edge.kind === "contains" || !acceptEdge(edge,options)) continue;
    const from = owner.get(edge.from), to = owner.get(edge.to);
    if (!from || !to || from === to) continue;
    const key = JSON.stringify([from.path,to.path,edge.kind,edge.confidence]);
    let link = links.get(key);
    if (!link) {
      link = {from,to,kind:edge.kind,confidence:edge.confidence,count:0,samples:[]};
      links.set(key,link);
    }
    link.count++;
    if (link.samples.length < 8) link.samples.push(edge);
  }
  return [...links.values()].sort((a,b)=>b.count-a.count);
}
