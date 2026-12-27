import { ELEMENT_RULES } from "./elementRules.ts";
import { SELECTOR_FOR } from "./selectorFor.ts";
import { withArgs } from "./args.ts";

// Hide elements: while editing, a tap on the page picks the element under it instead of acting; it's outlined, and the
// app gets `{ type: "picked", selector, label }` through post(). "Parent" widens the pick. The matcher verifies each
// user edit separately from the built-in cleanup sheet. State lives under Symbol.for("bay.picker").

export interface PickedElement {
  type: "picked";
  selector: string;
  /** What it is, in words: its kind and its text (Link “Pricing”). */
  label: string;
  /** Its tag, as <a>. */
  tag: string;
  width: number;
  height: number;
}

const PICKER = `
${ELEMENT_RULES}
const state = (window[Symbol.for("bay.picker")] ??= {});
${SELECTOR_FOR}
const KINDS = { a: "Link", button: "Button", img: "Image", picture: "Image", svg: "Icon", video: "Video", audio: "Audio",
  iframe: "Embedded page", input: "Field", textarea: "Text field", select: "Menu", h1: "Heading", h2: "Heading", h3: "Heading",
  h4: "Heading", h5: "Heading", h6: "Heading", p: "Paragraph", ul: "List", ol: "List", li: "List item", nav: "Navigation",
  header: "Header", footer: "Footer", aside: "Sidebar", form: "Form", table: "Table", section: "Section", article: "Article",
  main: "Main content", label: "Label", figure: "Figure", blockquote: "Quote", code: "Code", pre: "Code block", dialog: "Dialog" };
const ROLES = { button: "Button", link: "Link", dialog: "Dialog", navigation: "Navigation", img: "Image", heading: "Heading", menu: "Menu", tab: "Tab" };
// "Link “Pricing”": its role or tag in words, and the words a person sees or hears for it.
const describe = (el) => {
  const tag = el.tagName.toLowerCase();
  const kind = ROLES[el.getAttribute("role")] || KINDS[tag] || (el.children.length ? "Block" : "Text");
  const fields = "input,textarea,select,option,output,[contenteditable],[role=textbox],[role=combobox]";
  const words = el.closest(fields) || el.querySelector(fields) ? "" : (el.getAttribute("aria-label") || el.getAttribute("alt") || el.getAttribute("title") || el.getAttribute("placeholder") || el.textContent || "")
    .replace(/\\s+/g, " ")
    .trim();
  return words ? kind + " “" + (words.length > 48 ? words.slice(0, 47) + "…" : words) + "”" : kind;
};
const outline = () => {
  if (!state.box) {
    state.host = document.createElement("bay-picker");
    state.host.style.cssText = "position:fixed;inset:0;z-index:2147483646;pointer-events:none;display:block;";
    const root = state.root = state.host.attachShadow({ mode: "closed" });
    state.box = document.createElement("div");
    state.box.style.cssText = "position:fixed;border:2px solid #FF453A;background:rgba(255,69,58,.12);border-radius:4px;box-sizing:border-box;pointer-events:none;transition:all .12s ease;";
    root.append(state.box);
    document.documentElement.append(state.host);
  }
  if (state.editing) { state.box.style.display = "none"; return; }
  const el = state.current;
  if (!el || !el.isConnected) {
    state.box.style.display = "none";
    return;
  }
  const rect = el.getBoundingClientRect();
  state.box.style.display = "block";
  state.box.style.left = rect.left + "px";
  state.box.style.top = rect.top + "px";
  state.box.style.width = rect.width + "px";
  state.box.style.height = rect.height + "px";
};
const pick = (el) => {
  elements.close();
  state.current = el;
  outline();
  const selector = selectorFor(el, 0);
  state.selector = selector;
  state.rule = elements.capture(el, selector);
  const rect = el.getBoundingClientRect();
  if (selector) post({ type: "picked", selector, label: describe(el), tag: "<" + el.tagName.toLowerCase() + ">", width: Math.round(rect.width), height: Math.round(rect.height) });
};
`;

export const START_PICKER_SCRIPT = `
${PICKER}
if (state.active) return true;
state.active = true;
// Don't cancel pointerdown: doing so suppresses the compatibility click on touch devices. Touch taps are picked
// at touchend, while a moved touch keeps its native scrolling behavior and never picks the element under its end.
state.touch = null;
state.lastTouch = 0;
state.onTap = (event) => {
  if (event.target === state.host) return;
  if (state.editing) { event.preventDefault(); event.stopImmediatePropagation(); return; }
  event.stopPropagation();
  event.stopImmediatePropagation();
  if (event.type === "touchstart") {
    const point = event.touches[0];
    state.touch = point && event.touches.length === 1 ? { x: point.clientX, y: point.clientY, moved: false } : null;
    return;
  }
  if (event.type === "touchmove") {
    const point = event.touches[0];
    if (state.touch && point && (event.touches.length !== 1 || Math.hypot(point.clientX - state.touch.x, point.clientY - state.touch.y) > 10)) state.touch.moved = true;
    return;
  }
  if (event.type === "touchcancel") { state.touch = null; return; }
  let point = event;
  if (event.type === "touchend") {
    const touch = state.touch;
    state.touch = null;
    state.lastTouch = Date.now();
    if (!touch || touch.moved || event.touches.length) return;
    point = event.changedTouches[0];
    event.preventDefault();
  } else if (event.type === "click") {
    event.preventDefault();
    if (Date.now() - state.lastTouch < 700) return;
  } else return;
  if (!point) return;
  const el = document.elementFromPoint(point.clientX, point.clientY);
  if (el && el !== document.documentElement && el !== document.body) pick(el);
};
state.onScroll = () => outline();
state.onResize = () => outline();
state.events = ["click", "pointerdown", "pointerup", "touchstart", "touchmove", "touchend", "touchcancel", "mousedown", "mouseup"];
for (const type of state.events) window.addEventListener(type, state.onTap, { capture: true, passive: false });
window.addEventListener("scroll", state.onScroll, true);
window.addEventListener("resize", state.onResize);
state.pick = pick;
state.clear = () => {
  elements.close();
  state.editing = false;
  state.rule = state.current = null;
  outline();
};
state.edit = args => {
  if (args.op === "clear") { state.clear(); return true; }
  if (args.op === "preview") { state.clear(); return elements.inspect(args.rule); }
  if (!state.current || !state.rule || args.selector !== state.selector) return false;
  const current = elements.capture(state.current, state.selector);
  if (current?.fingerprint !== state.rule.fingerprint || current.selector !== state.rule.selector) return false;
  if (args.op === "hide") return current;
  if (args.op === "begin") {
    state.editing = elements.begin(state.current, state.selector, state.root, () => {}, args.labels);
    outline();
    return state.editing;
  }
  if (!state.editing) return false;
  if (args.op === "save") {
    const rule = elements.save();
    if (rule) state.clear();
    return rule;
  }
  if (["x","y","width","height"].includes(args.op) && Math.abs(args.delta) === 1) {
    elements.step(args.op, args.delta);
    return true;
  }
  return false;
};
// Add the (hidden) outline layer now: WebKit only starts sending touches to new listeners after the page next
// renders, so on a still page the first taps would never reach them.
state.current = null;
outline();
return true;
`;

/** Widens the pick to the parent element; resolves false when there is none worth hiding. */
export const PICK_PARENT_SCRIPT = `
const state = window[Symbol.for("bay.picker")];
const parent = state && state.current && state.current.parentElement;
if (!parent || parent === document.body || parent === document.documentElement) return false;
state.pick(parent);
return true;
`;

export const STOP_PICKER_SCRIPT = `
const state = window[Symbol.for("bay.picker")];
if (!state || !state.active) return true;
for (const type of state.events) window.removeEventListener(type, state.onTap, true);
window.removeEventListener("scroll", state.onScroll, true);
window.removeEventListener("resize", state.onResize);
state.clear();
if (state.host) state.host.remove();
state.active = false;
state.root = state.host = state.box = state.current = state.touch = state.pick = state.clear = state.edit = null;
return true;
`;

function validEdit(value: unknown): boolean {
  if (!value || typeof value !== "object") return false;
  const args = value as Record<string, unknown>;
  if (args.op === "clear") return true;
  if (args.op === "preview") return typeof args.rule === "string";
  if (typeof args.selector !== "string") return false;
  switch (args.op) {
    case "hide":
    case "save":
      return true;
    case "begin":
      return Array.isArray(args.labels) && args.labels.length === 2 && args.labels.every((label) => typeof label === "string");
    case "x":
    case "y":
    case "width":
    case "height":
      return args.delta === 1 || args.delta === -1;
    default:
      return false;
  }
}

export const EDIT_ELEMENTS_SCRIPT = `
if (typeof args === "undefined" || !(${validEdit})(args)) return false;
const state = window[Symbol.for("bay.picker")];
return state?.active ? state.edit(args) : false;
`;

/** Only built-in cleanup selectors go into the sheet. User rules always go through the matcher. */
export const HIDE_ELEMENTS_SCRIPT = `
${ELEMENT_RULES}
if (args.host && location.hostname.replace(/^www\\./, "") !== args.host) return 0;
const SELECTORS = args.selectors || [];
const state = (window[Symbol.for("bay.hidden")] ??= {});
if (!state.style || !state.style.isConnected) {
  state.style = document.createElement("style");
  state.style.setAttribute("data-bay-hidden", "");
  (document.head || document.documentElement).append(state.style);
}
const valid = SELECTORS.filter((s) => { try { document.querySelector(s); return true; } catch (e) { return false; } });
state.style.textContent = valid.map((s) => s + "{display:none!important}").join("\\n");
const picker = window[Symbol.for("bay.picker")];
if (picker?.active) picker.clear();
return valid.reduce((count, s) => count + document.querySelectorAll(s).length, elements.install(args.rules || []));
`;

export function hideElementsScript(selectors: readonly string[]): string {
  return withArgs(HIDE_ELEMENTS_SCRIPT, { selectors });
}
