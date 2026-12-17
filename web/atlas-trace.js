// 保守地追踪已载入片段。只跨已有 calls 边，绝不把同名全局搜索当作参数绑定。
const identifier = /^[\p{L}_$][\p{L}\p{N}_$]*$/u;
function statements(source) {
  const rows = [], line = [];
  let depth = 0;
  const tokens = source.slice(0, 48000).matchAll(/\/\/[^\n]*|\/\*[\s\S]*?\*\/|#[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|\x60(?:\\.|[^\x60\\])*\x60|[\p{L}_$][\p{L}\p{N}_$]*|==|!=|<=|>=|=>|:=|->|[^\s]|\n/gu);
  for (const [token] of tokens) {
    if (token.startsWith("//") || token.startsWith("/*") || token.startsWith("#")) continue;
    if (token === "(") depth++;
    if (token === ")") depth = Math.max(0, depth-1);
    if (!depth && [";", "\n", "{", "}"].includes(token)) {
      if (line.length) rows.push(line.splice(0));
    } else if (token !== "\n") line.push(/^["'\x60]/.test(token) ? "…" : token);
    if (rows.length >= 500 || line.length > 500) break;
  }
  if (line.length) rows.push(line);
  return rows;
}
function argumentsAt(tokens, start) {
  const args = [[]];
  let depth = 0;
  for (const token of tokens.slice(start + 1)) {
    if (!depth && token === ")") return args;
    if (!depth && token === ",") { args.push([]); continue; }
    if (["(", "["].includes(token)) depth++;
    if ([")", "]"].includes(token)) depth--;
    args.at(-1).push(token);
  }
  return [];
}
function parameters(node) {
  const header = statements(node.signature || node.source?.excerpt || "")[0] || [];
  const open = header.indexOf("(");
  if (open < 0) return [];
  return argumentsAt(header, open).map(arg => {
    const colon = arg.indexOf(":");
    const tokens = arg.slice(0, colon < 0 ? arg.length : colon).filter(value => identifier.test(value));
    return tokens.at(-1);
  }).filter(name => name !== "self" && name !== "this");
}
export function traceData(links, start, field, text = "") {
  const rows = [], seen = new Set(), queue = [{ id: start, field, at: 0, depth: 0 }];
  if (!identifier.test(field)) return { rows, error: "请输入单个变量或字段名，例如 user_id。" };
  const parsed = new Map();
  let clipped = false;
  for (const item of queue) {
    const node = links.nodes.get(item.id), name = item.field;
    if (!node || item.depth > 6 || seen.size >= 64 || rows.length >= 80) { clipped = true; break; }
    const key = JSON.stringify([item.id, name, item.at]);
    if (seen.has(key)) continue;
    seen.add(key);
    if (!parsed.has(node.id)) {
      const body = (node.id === start && text) || node.source?.excerpt || "";
      if (body.length > 48000) clipped = true;
      parsed.set(node.id, statements(body));
    }
    const body = parsed.get(node.id);
    for (let i = item.at; i < body.length && rows.length < 80; i++) {
      const tokens = body[i], assign = tokens.findIndex(t => t === "=" || t === ":=");
      const lhs = assign > 0 ? tokens.slice(0, assign) : [];
      const target = lhs.includes(":") ? lhs[lhs.indexOf(":")-1] : lhs.at(-1);
      const rhs = tokens.slice(assign+1);
      const use = rhs.includes(name), evidence = tokens.join(" ").slice(0,240);
      if (!use && target !== name) continue;
      const add = (kind, extra = "") => {
        if (rows.length < 80) rows.push({ node, kind, field: name, evidence, extra, depth: item.depth });
      };
      if (target === name) {
        add("赋值来源", rhs.join(" ").slice(0,120));
        if (item.at > 0 && !use) break;
      }
      if (!use) continue;
      if (target && target !== name && identifier.test(target)) {
        add("赋值", name + " → " + target);
        queue.push({ ...item, field: target, at: i+1 });
      }
      if (tokens.includes("return")) {
        add("返回值");
        if (item.caller?.target) queue.push({ ...item.caller, depth: item.depth+1 });
      }
      if (tokens.some(t => /^(query|execute|insert|update|save|persist|delete|find|read|write)$/i.test(t))) add("读写线索");
      if (tokens.includes(".") && tokens[tokens.indexOf(name)-1] === ".") add("字段访问");
      for (const edge of (links.outgoing.get(node.id) || []).slice(0, 128)) {
        if (edge.kind !== "calls" || queue.length >= 128) continue;
        const callee = links.nodes.get(edge.to);
        const position = rhs.findIndex((t,j) => t === callee.name && rhs[j+1] === "(");
        if (position < 0) continue;
        const args = argumentsAt(rhs, position+1), params = parameters(callee);
        args.forEach((arg,j) => {
          if (!arg.includes(name)) return;
          const param = params[j];
          add(edge.confidence === "confirmed" ? "传参线索" : "候选传参",
            name + " → " + callee.name + "(" + (param || "第 " + (j+1) + " 个参数，目标未解析") + ")");
          if (param && queue.length < 128) queue.push({ id: callee.id, field: param, at: 0, depth: item.depth+1,
            caller: target && identifier.test(target) ? { ...item, field: target, target, at: i+1 } : null });
        });
      }
      if (rows.at(-1)?.evidence !== evidence) add("引用");
    }
  }
  return { rows, clipped: clipped || rows.length >= 80 || queue.length >= 128 };
}
