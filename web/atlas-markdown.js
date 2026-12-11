import { Lexer } from "./vendor/marked.esm.js";

const MAX_RENDER_NODES = 20_000;
const MAX_RENDER_DEPTH = 64;
const valueOf = value => typeof value === "string" ? value : "";


/**
 * 模型协议返回的是 JSON，但阅读区只预览 title/markdown 的已接收部分。
 * 逐字符识别顶层字段，容忍未闭合字符串；不执行文本，不用正则误取嵌套字段。
 * 不完整转义和半个代理对留到下一批，避免闪现反斜线或破碎的 Unicode 字符。
 */
export function parseStreamingAnalysis(raw) {
  const result = { title: "", markdown: "" };
  let source = valueOf(raw).replace(/^\uFEFF/u, "").trimStart();
  const fence = String.fromCharCode(96).repeat(3);
  if (source.startsWith(fence + "json")) source = source.slice(7).trimStart();
  else if (source.startsWith(fence)) source = source.slice(3).trimStart();
  if (!source.startsWith("{") || source.length > 524288) return result;
  const whitespace = at => { while (/\s/u.test(source[at] || "") && at < source.length) at++; return at; };
  const quoted = start => {
    if (source[start] !== '"') return null;
    let value = "", at = start + 1;
    while (at < source.length) {
      const char = source[at];
      if (char === '"') return { value, end: at + 1, complete: true };
      if (char === "\\") {
        if (at + 1 >= source.length) break;
        const escape = source[at + 1];
        const simple = { '"': '"', "\\": "\\", "/": "/", b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" };
        if (Object.hasOwn(simple, escape)) { value += simple[escape]; at += 2; continue; }
        if (escape !== "u") return null;
        if (at + 6 > source.length) break;
        const digits = source.slice(at + 2, at + 6);
        if (!/^[0-9a-f]{4}$/iu.test(digits)) return null;
        const unit = Number.parseInt(digits, 16);
        if (unit >= 0xd800 && unit <= 0xdbff) {
          // JSON 允许写代理对；等低位也到齐后再追加一个完整码点。
          if (at + 12 > source.length) break;
          const tail = source.slice(at + 6, at + 12);
          if (!/^\\u[dD][c-fC-F][0-9a-fA-F]{2}$/u.test(tail)) return null;
          const low = Number.parseInt(tail.slice(2), 16);
          value += String.fromCodePoint(0x10000 + (unit - 0xd800) * 0x400 + low - 0xdc00);
          at += 12; continue;
        }
        if (unit >= 0xdc00 && unit <= 0xdfff) return null;
        value += String.fromCharCode(unit); at += 6; continue;
      }
      const unit = source.charCodeAt(at);
      if (unit < 0x20) return null;
      if (unit >= 0xd800 && unit <= 0xdbff) {
        if (at + 1 >= source.length) break;
        const low = source.charCodeAt(at + 1);
        if (low < 0xdc00 || low > 0xdfff) return null;
        value += source.slice(at, at + 2); at += 2; continue;
      }
      if (unit >= 0xdc00 && unit <= 0xdfff) return null;
      value += char; at++;
    }
    return { value, end: at, complete: false };
  };
  const skipValue = start => {
    const stack = [];
    let at = start;
    while (at < source.length) {
      const char = source[at];
      if (char === '"') {
        const string = quoted(at);
        if (!string?.complete) return null;
        at = string.end; continue;
      }
      if (char === "{" || char === "[") stack.push(char === "{" ? "}" : "]");
      else if (char === "}" || char === "]") {
        if (!stack.length) return char === "}" ? at : null;
        if (stack.pop() !== char) return null;
      } else if (char === "," && !stack.length) return at;
      at++;
    }
    return null;
  };
  let at = 1;
  while (at < source.length) {
    at = whitespace(at);
    if (source[at] === "}") break;
    const key = quoted(at);
    if (!key?.complete) break;
    at = whitespace(key.end);
    if (source[at] !== ":") break;
    at = whitespace(at + 1);
    if (source[at] === '"') {
      const value = quoted(at);
      if (!value) break;
      if (key.value === "title" || key.value === "markdown") result[key.value] = value.value;
      if (!value.complete) break;
      at = value.end;
    } else {
      const end = skipValue(at);
      if (end === null) break;
      at = end;
    }
    at = whitespace(at);
    if (source[at] !== ",") break;
    at++;
  }
  return result;
}

/**
 * AI 正文只借助 Markdown 词法树识别结构，页面元素由固定分支创建。
 * 模型提供的 HTML、属性和资源地址不会直接进入页面标记。
 */
export function renderMarkdownPreview(markdown, { openLink } = {}) {
  const source = valueOf(markdown), root = document.createElement("div");
  root.className = "analysis-markdown";
  // 解码器始终脱离文档，且每次只接收一个形如 &amp; 的字符实体。
  // 不能把整段文本交给 HTML 解析，否则源码中的标签可能改变页面。
  const decoder = document.createElement("textarea");
  const decode = text => valueOf(text).replace(/&(?:#[xX][0-9a-fA-F]+|#\d+|[a-zA-Z][a-zA-Z0-9]+);/g, entity => {
    decoder.innerHTML = entity;
    return decoder.value;
  });
  let budget = MAX_RENDER_NODES;
  const node = (tag, className, text) => {
    if (--budget < 0) throw new Error("Markdown rendering budget reached");
    const result = document.createElement(tag);
    if (className) result.className = className;
    if (text != null) result.textContent = text;
    return result;
  };
  const appendText = (parent, text) => {
    if (--budget < 0) throw new Error("Markdown rendering budget reached");
    parent.append(document.createTextNode(valueOf(text)));
  };
  const externalUrl = (href, autolink) => {
    // 自动链接保留 URI 字面值；普通 Markdown 目标才按语法解码实体。
    const candidate = (autolink ? valueOf(href) : decode(href)).trim();
    if (!candidate || candidate.length > 8192 || /[\s\u0000-\u001f\u007f]/u.test(candidate)) return null;
    try {
      const url = new URL(candidate);
      if (!["http:", "https:"].includes(url.protocol) || !url.hostname || url.username || url.password) return null;
      return url.href;
    } catch { return null; }
  };
  const link = (token, depth) => {
    const href = externalUrl(token.href, token.autolink), label = node(href ? "a" : "span", href ? "" : "markdown-link-text");
    if (token.autolink) appendText(label, token.text);
    else if (token.tokens?.length) appendTokens(label, token.tokens, depth + 1);
    else appendText(label, decode(token.text));
    if (href) {
      label.href = href;
      label.title = token.title ? decode(token.title) : href;
      label.rel = "noopener noreferrer";
      // 宿主 iframe 不允许弹出窗口；用户主动点击后交给公开 open_url 能力。
      const activate = event => {
        event.preventDefault();
        if (event.type === "auxclick" && event.button !== 1) return;
        openLink?.(href);
      };
      label.addEventListener("click", activate);
      label.addEventListener("auxclick", activate);
    } else {
      const address = token.autolink ? valueOf(token.href) : decode(token.href);
      if (address && label.textContent !== address) appendText(label, "（" + address + "）");
    }
    return label;
  };
  const appendTokens = (parent, tokens, depth = 0) => {
    if (depth > MAX_RENDER_DEPTH) throw new Error("Markdown nesting limit reached");
    for (const token of tokens || []) {
      if (--budget < 0) throw new Error("Markdown rendering budget reached");
      switch (token.type) {
        case "space":
        case "def": break; // 参考式链接定义由 Lexer 解析，定义行不属于可见正文。
        case "heading": {
          const heading = node("h" + Math.max(1, Math.min(6, token.depth)));
          appendTokens(heading, token.tokens, depth + 1); parent.append(heading); break;
        }
        case "paragraph":
        case "blockquote":
        case "strong":
        case "em":
        case "del": {
          const tag = token.type === "paragraph" ? "p" : token.type;
          const block = node(tag);
          appendTokens(block, token.tokens, depth + 1); parent.append(block); break;
        }
        case "text":
          if (token.tokens?.length) appendTokens(parent, token.tokens, depth + 1);
          else appendText(parent, token.escaped ? token.text : decode(token.text));
          break;
        case "escape": appendText(parent, token.text); break;
        case "codespan": parent.append(node("code", "", token.text)); break;
        case "code": {
          const block = node("figure", "markdown-code-block");
          const language = valueOf(token.lang).trim().split(/\s+/)[0].slice(0, 40);
          if (language) block.append(node("figcaption", "markdown-code-language", language));
          const pre = node("pre"), code = node("code", "", token.text);
          pre.tabIndex = 0; pre.setAttribute("aria-label", language ? language + " 代码块" : "代码块");
          pre.append(code); block.append(pre); parent.append(block); break;
        }
        case "list": {
          const list = node(token.ordered ? "ol" : "ul");
          if (token.ordered && Number.isSafeInteger(token.start)) list.start = token.start;
          for (const entry of token.items || []) {
            const item = node("li", entry.task ? "markdown-task-item" : "");
            appendTokens(item, entry.tokens, depth + 1); list.append(item);
          }
          parent.append(list); break;
        }
        case "checkbox": {
          const checkbox = node("input", "markdown-task-checkbox");
          checkbox.type = "checkbox"; checkbox.disabled = true; checkbox.checked = Boolean(token.checked);
          checkbox.setAttribute("aria-label", token.checked ? "已完成" : "未完成");
          parent.append(checkbox); break;
        }
        case "table": {
          const wrapper = node("div", "markdown-table"), table = node("table"), head = node("thead"), body = node("tbody");
          wrapper.tabIndex = 0; wrapper.setAttribute("role", "region"); wrapper.setAttribute("aria-label", "解读表格");
          const row = (cells, header) => {
            const tr = node("tr");
            for (const [index, cell] of cells.entries()) {
              const td = node(header ? "th" : "td");
              if (header) td.scope = "col";
              const alignment = token.align?.[index];
              if (["left", "center", "right"].includes(alignment)) td.style.textAlign = alignment;
              appendTokens(td, cell.tokens, depth + 1); tr.append(td);
            }
            return tr;
          };
          head.append(row(token.header || [], true));
          for (const cells of token.rows || []) body.append(row(cells, false));
          table.append(head, body); wrapper.append(table); parent.append(wrapper); break;
        }
        case "link": parent.append(link(token, depth)); break;
        case "image": {
          // 与宿主预览一致，不因模型返回图片地址就自动请求远端资源。
          const image = node("span", "markdown-image");
          appendText(image, "图片：");
          image.append(link({ ...token, text: token.text || "查看图片", tokens: undefined }, depth));
          parent.append(image); break;
        }
        case "hr": parent.append(node("hr")); break;
        case "br": parent.append(node("br")); break;
        case "html":
          if (token.block) parent.append(node("div", "markdown-raw-html", token.text || token.raw));
          else appendText(parent, token.text || token.raw);
          break;
        default: appendText(parent, token.raw || token.text);
      }
    }
  };
  try {
    appendTokens(root, Lexer.lex(source, { gfm: true, breaks: false }));
  } catch {
    // 极深或异常格式仍保留完整原文；单份解读不能阻断其它卡片和整个面板。
    const notice = document.createElement("p"), original = document.createElement("pre");
    notice.className = "help-text"; notice.textContent = "此段内容暂以 Markdown 原文显示。";
    original.className = "markdown-fallback"; original.textContent = source;
    root.replaceChildren(notice, original);
  }
  return root;
}
