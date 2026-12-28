// Find on page keeps the matching DOM ranges in the isolated script world. Counting, painting and
// stepping all use this one list. CSS custom highlights leave the page and its selection intact.
import { withArgs } from "./args.ts";

/** At most this many matches are marked, so a huge page stays responsive. */
export const MAX_MATCHES = 1000;

export interface FindResult {
  count: number;
  /** The current match, from 0; -1 when there are none. */
  index: number;
}

const STATE = `
const state = (window[Symbol.for("bay.find")] ??= {});
const highlights = typeof CSS !== "undefined" && CSS.highlights && typeof Highlight === "function" &&
  typeof CSSStyleSheet !== "undefined" && CSSStyleSheet.prototype.replaceSync && document.adoptedStyleSheets;
`;

const CLEAR = `
clearTimeout(state.flash);
if (highlights) {
  CSS.highlights.delete("bay-find");
  CSS.highlights.delete("bay-find-current");
  CSS.highlights.delete("bay-find-flash");
  for (const root of state.roots || []) {
    root.adoptedStyleSheets = root.adoptedStyleSheets.filter(sheet => sheet !== state.sheet);
  }
} else if (state.selection) {
  const selection = getSelection();
  if (selection?.rangeCount && selection.getRangeAt(0) === state.selection) selection.removeAllRanges();
}
state.selection = null;
state.roots = new Set();
state.ranges = [];
state.index = -1;
`;

const SHOW = `
const current = state.ranges[state.index];
if (current) {
  // Work outwards, measuring again after each scroll. A match inside a panel can look onscreen
  // in window coordinates even while the panel clips it.
  const reveal = (target, left, top, width, height, lowest = height, rest = height / 2) => {
    const rect = current.getBoundingClientRect();
    const dx = rect.left < left || rect.right > left + width ? rect.left + (rect.width - width) / 2 - left : 0;
    const dy = rect.top < top || rect.bottom > top + lowest ? rect.top + rect.height / 2 - top - rest : 0;
    if (dx || dy) target.scrollBy({ left: dx, top: dy, behavior: "instant" });
  };
  let child = current.startContainer;
  while (child) {
    child = child.assignedSlot || child.parentElement || child.getRootNode().host;
    if (!child || child === document.scrollingElement) break;
    if (child.scrollHeight <= child.clientHeight && child.scrollWidth <= child.clientWidth) continue;
    const rect = child.getBoundingClientRect();
    reveal(child, rect.left + child.clientLeft, rect.top + child.clientTop, child.clientWidth, child.clientHeight);
  }
  const viewport = window.visualViewport;
  const height = viewport?.height ?? innerHeight;
  // Find's bar and the keyboard are at the foot, so the page brings a match into the upper half.
  reveal(window, viewport?.offsetLeft ?? 0, viewport?.offsetTop ?? 0, viewport?.width ?? innerWidth, height, height / 2, height / 3);
  if (highlights) {
    clearTimeout(state.flash);
    CSS.highlights.delete("bay-find-flash");
    CSS.highlights.set("bay-find-current", new Highlight(current));
    if (!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      CSS.highlights.set("bay-find-flash", new Highlight(current));
      state.flash = setTimeout(() => CSS.highlights.delete("bay-find-flash"), 380);
    }
  } else {
    const selection = getSelection();
    selection?.removeAllRanges();
    selection?.addRange(current);
    state.selection = current;
  }
}
return { count: state.ranges.length, index: state.index };
`;

/** Index visible runs of inline text, with the original UTF-16 offsets needed by Range. */
export const FIND_SCRIPT = String.raw`
if (typeof args === "undefined" || typeof args?.query !== "string" ||
    (args.matchCase !== undefined && typeof args.matchCase !== "boolean") ||
    (args.wholeWords !== undefined && typeof args.wholeWords !== "boolean")) return null;
${STATE}
${CLEAR}
if (!args.query.trim()) return { count: 0, index: -1 };
const limit = ${MAX_MATCHES};
const escaped = args.query.replace(/[.*+?^$(){}|[\]\\]/g, "\\$&").replace(/\s+/gu, "\\s+");
const pattern = new RegExp(escaped, args.matchCase ? "gu" : "giu");
const wordBefore = /[\p{L}\p{M}\p{N}_]$/u;
const wordAfter = /^[\p{L}\p{M}\p{N}_]/u;
let text = "";
let parts = [];
const flush = () => {
  if (!text) return;
  let part = 0;
  for (const match of text.matchAll(pattern)) {
    if (state.ranges.length >= limit) break;
    const start = match.index;
    const end = start + match[0].length;
    if (args.wholeWords && (wordBefore.test(text.slice(Math.max(0, start - 2), start)) ||
                            wordAfter.test(text.slice(end, end + 2)))) continue;
    while (parts[part].end <= start) part++;
    const range = document.createRange();
    range.setStart(parts[part].node, start - parts[part].start);
    while (parts[part].end < end) part++;
    range.setEnd(parts[part].node, end - parts[part].start);
    if (!Array.from(range.getClientRects()).some(rect => rect.width && rect.height)) continue;
    state.ranges.push(range);
    state.roots.add(range.startContainer.getRootNode());
  }
  text = "";
  parts = [];
};

// Range cannot cross a shadow boundary. Follow assigned slots once, skipping unrendered light DOM.
const skip = new Set(["script", "style", "template", "noscript", "input", "textarea", "select", "option"]);
const walk = node => {
  if (state.ranges.length >= limit) return;
  if (node.nodeType === Node.TEXT_NODE) {
    if (!node.length) return;
    parts.push({ node, start: text.length, end: text.length + node.length });
    text += node.data;
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE || skip.has(node.localName)) return;
  const style = getComputedStyle(node);
  if (node.hidden || style.display === "none" || style.visibility === "hidden" || style.visibility === "collapse" ||
      style.contentVisibility === "hidden" || style.opacity === "0") return;
  const boundary = node.shadowRoot || node.localName === "slot" || node.localName === "br" ||
    (style.display && style.display !== "inline" && style.display !== "contents");
  if (boundary) flush();
  if (node.localName === "details" && !node.open) {
    const summary = node.querySelector(":scope > summary");
    if (summary) walk(summary);
  } else {
    const assigned = node.assignedNodes?.({ flatten: true });
    const children = assigned?.length ? assigned : (node.shadowRoot || node).childNodes;
    for (const child of children) {
      if (state.ranges.length >= limit) break;
      walk(child);
    }
  }
  if (boundary) flush();
};
const article = window[Symbol.for("bay.reader")]?.main;
walk(article?.isConnected ? article : document.body || document.documentElement);
flush();
if (state.ranges.length) {
  const first = state.ranges.findIndex(range => range.getBoundingClientRect().bottom >= (window.visualViewport?.offsetTop ?? 0));
  state.index = Math.max(first, 0);
  if (highlights) {
    if (!state.sheet) {
      state.sheet = new CSSStyleSheet();
      state.sheet.replaceSync(
        "::highlight(bay-find){background-color:#FFE066;color:#1C1C1E}" +
        "::highlight(bay-find-current){background-color:#FF9F0A;color:#1C1C1E}" +
        "::highlight(bay-find-flash){background-color:#713800;color:white}"
      );
    }
    for (const root of state.roots) root.adoptedStyleSheets = [...root.adoptedStyleSheets, state.sheet];
    CSS.highlights.set("bay-find", new Highlight(...state.ranges));
  }
}
${SHOW}
`;

export function findScript(query: string, options: { matchCase?: boolean; wholeWords?: boolean } = {}): string {
  return withArgs(FIND_SCRIPT, { query, ...options });
}

/** Moves to the next (1) or previous (-1) match, wrapping around. */
export const FIND_STEP_SCRIPT = `
if (typeof args === "undefined" || (args?.step !== 1 && args?.step !== -1)) return null;
${STATE}
if (!state.ranges?.length) return { count: 0, index: -1 };
state.index = (state.index + args.step + state.ranges.length) % state.ranges.length;
${SHOW}
`;

export function findStepScript(step: 1 | -1): string {
  return withArgs(FIND_STEP_SCRIPT, { step });
}

/** Removes Find's highlights and releases the ranges, including those in shadow roots. */
export const FIND_CLEAR_SCRIPT = `
${STATE}
${CLEAR}
return true;
`;
