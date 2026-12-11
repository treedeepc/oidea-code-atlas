import { sourceCommentPreview } from "./atlas-core.js";

/** 只读源码注释预览；焦点留在节点，方向键可滚动正文，Tab 仍按地图原顺序移动。 */
export function installSourceCommentTooltip({ container, tooltip, readNode, isBlocked }) {
  const body = tooltip.querySelector(".source-comment-body");
  const context = tooltip.querySelector(".source-comment-context");
  let current = null, showTimer = null, hideTimer = null, pointerActive = false, tooltipPointer = false, quietFocus = null;
  let suppressedAfterDrag = null;
  const HOVER_DELAY_MS = 550;
  const cancelTimers = () => { clearTimeout(showTimer); clearTimeout(hideTimer); showTimer = hideTimer = null; };
  const blocked = () => pointerActive || isBlocked() || document.querySelector("dialog[open]");
  const hide = () => {
    cancelTimers();
    if (current) {
      current.element.removeAttribute("aria-describedby");
      if (current.title?.isConnected) current.title.textContent = current.titleText;
    }
    current = null; tooltip.hidden = true;
  };
  const position = element => {
    const anchor = element.getBoundingClientRect(), bounds = tooltip.getBoundingClientRect();
    const inset = 12, gap = 8, maxLeft = Math.max(inset, innerWidth - bounds.width - inset);
    const left = Math.max(inset, Math.min(anchor.left, maxLeft));
    const below = anchor.bottom + gap;
    const top = below + bounds.height <= innerHeight - inset ? below :
      anchor.top - gap - bounds.height >= inset ? anchor.top - gap - bounds.height :
        Math.max(inset, Math.min(anchor.top, innerHeight - bounds.height - inset));
    tooltip.style.left = left + "px"; tooltip.style.top = top + "px";
  };
  const show = element => {
    if (!element?.isConnected || blocked()) { hide(); return; }
    const node = readNode(element.dataset.nodeId), preview = sourceCommentPreview(node);
    if (!preview.text) { hide(); return; }
    cancelTimers();
    if (current?.element === element) return;
    hide();
    const title = element.querySelector(":scope > title"), titleText = title?.textContent || node.name;
    current = { element, title, titleText };
    context.textContent = titleText;
    // 保留完整原文给鼠标悬停和辅助技术；视觉区域最多显示五行。
    context.title = titleText;
    context.setAttribute("aria-label", titleText);
    body.textContent = preview.text; body.scrollTop = 0;
    // 以可滚动浮层代替同一节点的浏览器原生提示，关闭时恢复完整来源 title。
    if (title) title.textContent = "";
    element.setAttribute("aria-describedby", tooltip.id);
    tooltip.style.left = "0px"; tooltip.style.top = "0px"; tooltip.hidden = false;
    position(element);
  };
  const queueShow = (element, immediate = false) => {
    clearTimeout(hideTimer);
    // 拖动结束时光标仍停在原节点上：必须明确移出再进入，才恢复悬浮提示。
    if (suppressedAfterDrag === element || current?.element === element || blocked()) return;
    hide();
    if (immediate) show(element);
    else showTimer = setTimeout(() => show(element), HOVER_DELAY_MS);
  };
  const queueHide = () => {
    clearTimeout(showTimer); clearTimeout(hideTimer);
    hideTimer = setTimeout(hide, 160);
  };
  const nodeElement = target => target instanceof Element ? target.closest(".graph-node") : null;
  container.addEventListener("pointerover", event => {
    if (event.pointerType === "touch") return;
    const element = nodeElement(event.target);
    if (element && !element.contains(event.relatedTarget)) {
      if (suppressedAfterDrag && suppressedAfterDrag !== element) suppressedAfterDrag = null;
      queueShow(element);
    }
  });
  container.addEventListener("pointerout", event => {
    const element = nodeElement(event.target);
    if (element && !element.contains(event.relatedTarget)) {
      if (suppressedAfterDrag === element) suppressedAfterDrag = null;
      if (!tooltip.contains(event.relatedTarget)) queueHide();
    }
  });
  container.addEventListener("focusin", event => {
    const element = nodeElement(event.target);
    // 键盘聚焦保持即时可达；拖放产生的悬浮抑制只作用于指针进入。
    if (element === event.target && element !== quietFocus) queueShow(element, true);
  });
  container.addEventListener("focusout", event => {
    if (current?.element.contains(event.target) && !current.element.contains(event.relatedTarget) &&
      !tooltip.contains(event.relatedTarget) && !tooltipPointer) hide();
  });
  tooltip.addEventListener("pointerenter", () => clearTimeout(hideTimer));
  tooltip.addEventListener("pointerleave", event => {
    if (!current?.element.contains(event.relatedTarget)) queueHide();
  });
  document.addEventListener("pointerdown", event => {
    tooltipPointer = tooltip.contains(event.target);
    if (tooltipPointer) return;
    pointerActive = true; hide();
  }, true);
  const releasePointer = () => { pointerActive = false; tooltipPointer = false; };
  window.addEventListener("pointerup", releasePointer);
  window.addEventListener("pointercancel", releasePointer);
  document.addEventListener("contextmenu", hide, true);
  document.addEventListener("focusin", event => {
    if (current && !current.element.contains(event.target) && !tooltip.contains(event.target) && !tooltipPointer) hide();
  });
  document.addEventListener("keydown", event => {
    if (!current || tooltip.hidden) return;
    if (event.key === "Escape") {
      event.preventDefault(); event.stopImmediatePropagation(); hide(); return;
    }
    if (!current.element.contains(event.target)) return;
    const distance = { ArrowDown: 48, ArrowUp: -48, PageDown: body.clientHeight * .8,
      PageUp: -body.clientHeight * .8, Home: -body.scrollHeight, End: body.scrollHeight }[event.key];
    if (distance != null) {
      event.preventDefault(); event.stopPropagation(); body.scrollTop += distance;
    }
  }, true);
  document.addEventListener("wheel", event => { if (!tooltip.contains(event.target)) hide(); }, { capture: true, passive: true });
  document.addEventListener("scroll", event => { if (!tooltip.contains(event.target)) hide(); }, true);
  window.addEventListener("blur", () => { releasePointer(); hide(); });
  window.addEventListener("resize", hide);
  // 部分弹窗由宿主异步响应打开；无指针/焦点事件时也不能留下旧注释。
  const dialogs = new MutationObserver(() => { if (document.querySelector("dialog[open]")) hide(); });
  document.querySelectorAll("dialog").forEach(dialog => dialogs.observe(dialog, { attributes: true, attributeFilter: ["open"] }));
  return { hide, suppressAfterDrag(element) {
    hide(); suppressedAfterDrag = element?.isConnected ? element : null;
  }, focusWithoutPreview(element) {
    hide(); quietFocus = element;
    element.focus({ preventScroll: true });
    quietFocus = null;
  } };
}
