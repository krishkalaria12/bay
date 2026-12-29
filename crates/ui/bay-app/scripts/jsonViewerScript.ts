// Developer Mode's JSON viewer (Arc installed the JSON Formatter extension; Bay needs none), run in the page by
// evaluate (in its main world, with `post` to answer and to message the app as "devMode": devMode.ts ›
// onDeveloperMessage). Only on a JSON document (Chrome shows one as a <pre>): it's drawn as a tree that folds,
// with Raw to see the original text and a click on a key to copy its path. The viewer is in a closed shadow root the
// page's CSS can't reach; the original <pre> is kept, hidden, for Raw. No template literals or backticks inside:
// this file's string is one.
export const JSON_VIEWER_SCRIPT = String.raw`
const KEY = Symbol.for("bay.jsonViewer");
// Chrome draws JSON as a <pre>, with its own Pretty-print control beside it in newer versions.
const pre = document.body ? document.body.querySelector(":scope > pre") : null;
const chromeExtras = document.body ? [...document.body.children].filter((child) => child !== pre) : [];
if (document[KEY] || !/json/i.test(document.contentType || "") || !pre) {
  post("result", JSON.stringify(!!document[KEY]));
  return;
}
const raw = pre.textContent || "";
// Keep the existing limit on parsing and retaining a second copy of the response.
if (raw.length > 4000000) {
  post("result", "false");
  return;
}
let data;
try {
  data = JSON.parse(raw);
} catch (e) {
  post("result", "false");
  return;
}
const send = (message) => post("devMode", JSON.stringify(message));
const dark = matchMedia("(prefers-color-scheme: dark)").matches;

const host = document.createElement("bay-json");
host.style.cssText = "all: initial; display: block;";
const shadow = host.attachShadow({ mode: "closed" });
shadow.innerHTML =
  "<style>" +
  ":host { all: initial; }" +
  ".bar { position: sticky; top: 0; z-index: 1; display: flex; gap: 6px; align-items: center; padding: 8px 14px; font: 12px/16px -apple-system, system-ui, sans-serif; background: " + (dark ? "#1e1e20" : "#f6f6f7") + "; border-bottom: 1px solid " + (dark ? "rgba(255,255,255,0.1)" : "rgba(0,0,0,0.1)") + "; color: " + (dark ? "#ddd" : "#333") + "; }" +
  ".bar .info { flex: 1; opacity: 0.6; }" +
  "button { font: inherit; padding: 3px 10px; border-radius: 6px; border: 1px solid " + (dark ? "rgba(255,255,255,0.15)" : "rgba(0,0,0,0.15)") + "; background: " + (dark ? "#2c2c2e" : "#fff") + "; color: inherit; cursor: default; }" +
  "button.on { background: " + (dark ? "#3a3a3c" : "#e8e8ea") + "; }" +
  // Its own background, so its colours never sit on a page painted for the other appearance.
  ".tree { min-height: 100vh; box-sizing: border-box; padding: 10px 14px 40px; background: " + (dark ? "#161618" : "#ffffff") + "; color: " + (dark ? "#e6e6e6" : "#1d1d1f") + "; }" +
  ".tree, .measure { font: 12.5px/19px ui-monospace, Menlo, monospace; white-space: pre-wrap; word-break: break-word; tab-size: min(16px, 2.5vw); }" +
  ".measure { position: fixed; inset: 0 14px auto; visibility: hidden; contain: layout style paint; }" +
  ".group { content-visibility: auto; }" +
  ".tree:empty { display: none; }" +
  ".fold { display: inline-block; width: 14px; margin-left: -14px; text-align: center; opacity: 0.55; user-select: none; }" +
  ".fold:hover { opacity: 1; }" +
  ".fold::before { content: '▾'; }" +
  ".closed > .fold::before { content: '▸'; }" +
  ".key { color: " + (dark ? "#9cdcfe" : "#a31515") + "; }" +
  ".key:hover { text-decoration: underline; }" +
  ".string { color: " + (dark ? "#ce9178" : "#0b7a0b") + "; }" +
  ".number { color: " + (dark ? "#b5cea8" : "#1750eb") + "; }" +
  ".boolean, .null { color: " + (dark ? "#569cd6" : "#9b2393") + "; }" +
  ".punct { opacity: 0.6; }" +
  "a { color: inherit; }" +
  "</style>" +
  "<div class='bar'><span class='info'></span><button class='collapse'>Collapse All</button><button class='expand'>Expand All</button><button class='raw'>Raw</button></div>" +
  "<div class='tree'></div><div class='measure'></div>";
const $ = (s) => shadow.querySelector(s);
const tree = $(".tree");
const measure = $(".measure");
const el = (tag, cls, text) => {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
};
const IDENT = /^[A-Za-z_$][\w$]*$/;
const pathOf = (parent, key) => (typeof key === "number" ? parent + "[" + key + "]" : IDENT.test(key) ? parent + "." + key : parent + "[" + JSON.stringify(key) + "]");

const value = (v) => {
  if (v === null) return el("span", "null", "null");
  if (typeof v === "string") {
    const text = JSON.stringify(v);
    if (/^https?:\/\/\S+$/.test(v)) {
      const span = el("span", "string");
      const link = el("a", "", text);
      link.href = v;
      span.appendChild(link);
      return span;
    }
    return el("span", "string", text);
  }
  return el("span", typeof v, String(v));
};

// Walk open branches without recursion. Parents are immutable, so we can replay a
// group from just its starting parent and child index, even in a very deep tree.
const GROUP_LINES = 192;
const root = { item: [data], length: 1, depth: 0 };
let levels = 3;
let toggled = new WeakSet();
const summary = (count, array) => " " + count + (array ? (count === 1 ? " item " : " items ") : count === 1 ? " key " : " keys ");
const pathFor = (parent, key) => {
  const parts = [key];
  while (parent.key !== null) {
    parts.push(parent.key);
    parent = parent.parent;
  }
  return parts.reverse().reduce(pathOf, "$");
};
// Identical tab stops keep wrapping and copied text consistent before and after
// decoration. Cap the indent so even very deep values stay in the viewport.
const indents = Array.from({ length: 17 }, (_, n) => "\t".repeat(n));
const indent = (depth) => indents[Math.min(depth, 16)];
const row = (parent, key, label, item, tail, count, closed) => {
  const line = el("div", "row", indent(parent.depth + 1));
  if (count) {
    const fold = el("span", "fold");
    line.classList.toggle("closed", closed);
    fold.addEventListener("click", () => {
      if (toggled.has(item)) toggled.delete(item);
      else toggled.add(item);
      render();
    });
    line.appendChild(fold);
  }
  if (key !== null) {
    const k = el("span", "key", label);
    k.addEventListener("mouseenter", () => { k.title = "Copy path: " + pathFor(parent, key); }, { once: true });
    k.addEventListener("click", () => send({ type: "copyJsonPath", text: pathFor(parent, key) }));
    line.appendChild(k);
    line.appendChild(el("span", "punct", ": "));
  }
  if (!item || typeof item !== "object") line.appendChild(value(item));
  line.appendChild(el("span", "punct", tail));
  return line;
};

// The same traversal produces either selectable, searchable text or interactive
// rows. Both include array indices, summaries, commas and closing brackets.
const walk = (cursor, fragment) => {
  let { parent, index } = cursor;
  let text = "";
  let lines = 0;
  let longest = 0;
  while (lines < GROUP_LINES && !(parent === root && index === 1)) {
    lines++;
    if (index === parent.length) {
      const tail = (parent.keys ? "}" : "]") + parent.comma;
      const end = indent(parent.depth) + tail;
      if (fragment) fragment.appendChild(el("div", "punct", end));
      else text += end + "\n";
      index = parent.index + 1;
      parent = parent.parent;
      continue;
    }
    const key = parent === root ? null : parent.keys ? parent.keys[index] : index;
    const item = parent.item[key ?? index];
    const label = key === null ? "" : typeof key === "number" ? String(key) : JSON.stringify(key);
    const comma = index === parent.length - 1 ? "" : ",";
    let tail = comma;
    let count = 0;
    let closed = false;
    let keys;
    if (item && typeof item === "object") {
      const array = Array.isArray(item);
      keys = array ? null : Object.keys(item);
      count = array ? item.length : keys.length;
      closed = count > 0 && ((parent.depth >= levels) !== toggled.has(item));
      tail = array ? "[" : "{";
      if (!count || closed) tail += (closed ? summary(count, array) : "") + (array ? "]" : "}") + comma;
    } else if (!fragment) {
      tail = (typeof item === "string" ? JSON.stringify(item) : String(item)) + comma;
    }
    if (fragment) fragment.appendChild(row(parent, key, label, item, tail, count, closed));
    else {
      const prefix = indent(parent.depth + 1);
      longest = Math.max(longest, prefix.length + label.length + 2 + tail.length);
      text += prefix + (key === null ? "" : label + ": ") + tail + "\n";
    }
    if (count && !closed) {
      parent = { parent, index, key, item, keys, comma, length: count, depth: parent.depth + 1 };
      index = 0;
    } else index++;
  }
  cursor.parent = parent === root && index === 1 ? null : parent;
  cursor.index = index;
  return { text, lines, longest };
};

// Keep only nearby groups interactive. One group per frame bounds both script
// work and the layout it triggers. Never replace the nodes of a selection:
// document.getSelection() alone reports a collapsed caret inside a shadow root.
const pending = new Map();
let frame = 0;
const selected = () => !window.getSelection().isCollapsed || shadow.getSelection?.()?.type === "Range";
const schedule = () => {
  if (!frame && pending.size && !selected()) frame = requestAnimationFrame(updateGroup);
};
const groups = typeof IntersectionObserver === "function" && new IntersectionObserver((entries) => {
  for (const { target, isIntersecting } of entries) {
    if (target.isConnected && isIntersecting !== !!target.firstElementChild) pending.set(target, isIntersecting);
    else pending.delete(target);
  }
  schedule();
}, { rootMargin: "100% 0px" });
const updateGroup = () => {
  frame = 0;
  if (selected() || tree.hidden || tree.hasAttribute("aria-busy")) return;
  for (const [group, visible] of pending) {
    pending.delete(group);
    if (!group.isConnected || group.contains(shadow.activeElement)) continue;
    if (visible) {
      const fragment = document.createDocumentFragment();
      walk({ ...group.cursor }, fragment);
      group.replaceChildren(fragment);
    } else group.replaceChildren(group.plain);
    break;
  }
  schedule();
};
document.addEventListener("selectionchange", schedule);

// Stage a complete replacement in short tasks. The raw source (or previous
// tree) stays searchable until the swap, and the scrollbar never grows in steps.
// Raw and subsequent fold commands supersede any unfinished traversal.
let generation = 0;
let layoutWidth;
const render = () => {
  const current = ++generation;
  if (groups) groups.disconnect();
  pending.clear();
  tree.setAttribute("aria-busy", "true");
  if (tree.hidden) return;
  const cursor = { parent: root, index: 0 };
  const next = document.createDocumentFragment();
  layoutWidth = window.innerWidth;
  const width = layoutWidth - 28;
  walk(cursor, next);
  const fill = () => {
    if (current !== generation || !host.isConnected) return;
    const until = performance.now() + 6;
    while (cursor.parent) {
      if (groups) {
        const start = { ...cursor };
        const { text, lines, longest } = walk(cursor);
        const group = el("div", "group", text.slice(0, -1));
        // Short lines fit without layout. Measure possible wraps in an isolated
        // box during the same time slice, so End works before visiting each group.
        let height = lines * 19;
        if (longest * 16 > width) {
          measure.textContent = group.textContent;
          height = measure.offsetHeight;
          measure.textContent = "";
        }
        group.style.containIntrinsicBlockSize = "auto " + height + "px";
        group.cursor = start;
        group.plain = group.firstChild;
        next.appendChild(group);
      } else walk(cursor, next);
      if (performance.now() >= until && cursor.parent) {
        setTimeout(fill, 0);
        return;
      }
    }
    if (selected()) {
      document.addEventListener("selectionchange", fill, { once: true });
      return;
    }
    tree.replaceChildren(next);
    if (groups) for (const group of tree.querySelectorAll(".group")) groups.observe(group);
    tree.removeAttribute("aria-busy");
    pre.style.display = "none";
    document.body.style.margin = "0";
  };
  fill();
};

// Skipped groups retain their intrinsic height until visited. Recompute it once
// after resizing so wrapping at the old width cannot move the end of the page.
let resizeTimer;
window.addEventListener("resize", () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => {
    if (layoutWidth !== window.innerWidth && (tree.hasAttribute("aria-busy") || $(".group"))) render();
  }, 100);
});

const bytes = new TextEncoder().encode(raw).length;
const kind = Array.isArray(data) ? data.length + " items" : data === null ? "null" : typeof data === "object" ? Object.keys(data).length + " keys" : typeof data;
$(".info").textContent = kind + " · " + (bytes > 1024 ? Math.round(bytes / 1024) + " KB" : bytes + " bytes");
const setAll = (depth) => {
  levels = depth;
  toggled = new WeakSet();
  render();
};
$(".collapse").addEventListener("click", () => setAll(1));
$(".expand").addEventListener("click", () => setAll(Infinity));
const rawButton = $(".raw");
rawButton.addEventListener("click", () => {
  const showRaw = !rawButton.classList.contains("on");
  rawButton.classList.toggle("on", showRaw);
  tree.hidden = showRaw;
  if (showRaw) {
    generation++;
    pre.style.display = "";
  } else {
    if (tree.firstChild) pre.style.display = "none";
    if (tree.hasAttribute("aria-busy")) render();
    else schedule();
  }
});
for (const child of chromeExtras) child.style.display = "none";
// Leave Chrome's pre in place while building: moving it or changing its width
// would force layout of the entire raw document again before the tree is ready.
document.body.insertBefore(host, document.body.firstChild);
document[KEY] = true;
render();
post("result", "true");
`;
