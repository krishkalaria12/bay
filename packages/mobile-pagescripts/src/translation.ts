import { boundedText } from "./text.ts";

type Translation =
  | { op: "probe"; id: string; url?: string; hintOnly?: boolean }
  | { op: "restore"; id: string }
  | { op: "batch"; id: string; sequence: number; values?: string[] | null };

function validTranslation(value: unknown): value is Translation {
  if (!value || typeof value !== "object") return false;
  const args = value as Record<string, unknown>;
  if (typeof args.id !== "string" || !args.id) return false;
  switch (args.op) {
    case "probe":
      return (args.url === undefined || typeof args.url === "string") && (args.hintOnly === undefined || typeof args.hintOnly === "boolean");
    case "restore":
      return true;
    case "batch":
      return (
        typeof args.sequence === "number" &&
        Number.isSafeInteger(args.sequence) &&
        args.sequence >= 0 &&
        (args.values == null || (Array.isArray(args.values) && args.values.every((v) => typeof v === "string")))
      );
    default:
      return false;
  }
}

// Only text crosses the provider boundary. The isolated world owns the nodes, original whitespace and
// batch identity. A cancelled native task can request the same pending batch when its tab returns.
export const TRANSLATE_PAGE_SCRIPT = String.raw`
if (typeof args === "undefined" || !(${validTranslation})(args)) return null;
${boundedText}
const key = Symbol.for("bay.translation");
const previous = window[key];
if (args.op !== "probe") {
  if (!previous || previous.id !== args.id) return null;
  if (args.op === "restore") return previous.restore();
  return previous.batch(args);
}
// A probe queued before navigation must not reset a newer document's undo state.
if (args.url && args.url !== location.href) return null;
previous?.restore();
const address = location.href;
const root = window[Symbol.for("bay.reader")]?.main || document.body;
if (!root) return null;
const exclude = 'script,style,noscript,template,svg,math,canvas,iframe,pre,code,kbd,samp,var,input,textarea,select,option,datalist,[contenteditable],[role="textbox"],[role="searchbox"],[translate="no" i],.notranslate,[hidden],[inert],[aria-hidden="true" i]';
const eligible = node => {
  const parent = node.parentElement;
  if (!parent || !node.isConnected || !root.contains(node) || parent.isContentEditable ||
      parent.closest(exclude) || !/\p{L}/u.test(node.data)) return false;
  const style = getComputedStyle(parent);
  return style.visibility === "visible" && style.opacity !== "0" && parent.getClientRects().length > 0;
};
function* texts(container) {
  if (container.nodeType === Node.TEXT_NODE) yield container;
  else {
    const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) yield walker.currentNode;
  }
}
let sample = "";
if (!args.hintOnly) {
  for (const node of texts(root)) {
    if (eligible(node)) sample += " " + boundedText(node.data.trim(), 1024);
    if (sample.length >= 1024) break;
  }
}

const changed = new Map();
// A long paragraph may require several provider calls. Replace its text only after its final chunk.
const partial = new WeakMap();
const maxChars = 4096;
function chunk(node) {
  const original = node.data;
  const saved = partial.get(node);
  const offset = saved?.original === original ? saved.offset : 0;
  const start = offset + original.slice(offset).search(/\S/);
  let end = Math.min(original.length, start + maxChars);
  if (end < original.length) {
    const space = original.lastIndexOf(" ", end);
    if (space > start + maxChars / 2) end = space;
    else if (/[\uD800-\uDBFF]/.test(original[end - 1])) end--;
  }
  return {node, original, start, end, text:original.slice(start, end).trimEnd(),
    prefix:(offset ? saved.result : "") + original.slice(offset, start)};
}
const visible = new Set(), later = new Set();
let pending = [], seq = 0, observing = false, frame = 0, waking = false;
const dirty = new Set();
function scan(container) {
  for (const node of texts(container)) {
    const entry = changed.get(node);
    if (entry?.result === node.data) {
      if (node.parentElement?.closest(exclude)) undo(node);
      continue;
    }
    changed.delete(node);
    if (!eligible(node)) continue;
    const rect = node.parentElement.getBoundingClientRect();
    const near = rect.bottom > 0 && rect.top < innerHeight && rect.right > 0 && rect.left < innerWidth;
    if (near) later.delete(node);
    if (!visible.has(node)) (near ? visible : later).add(node);
  }
}
function undo(node) {
  const entry = changed.get(node);
  if (entry && entry.result === node.data) node.data = entry.original;
  changed.delete(node);
  partial.delete(node);
  visible.delete(node);
  later.delete(node);
}
const observer = new MutationObserver(records => {
  for (const record of records) {
    for (const removed of record.removedNodes) {
      for (const node of texts(removed)) undo(node);
    }
    for (const added of record.addedNodes) dirty.add(added);
    if (record.type === "characterData" && record.target.data !== changed.get(record.target)?.result) dirty.add(record.target);
    if (record.type === "attributes") dirty.add(record.target);
  }
  if (!dirty.size || frame) return;
  frame = requestAnimationFrame(() => {
    frame = 0;
    for (const part of dirty) if (part.isConnected) scan(part);
    dirty.clear();
    if (!waking && !pending.length && (visible.size || later.size)) {
      waking = true;
      post({type:"translationReady"});
    }
  });
});
function restore() {
  observer.disconnect();
  if (frame) cancelAnimationFrame(frame);
  window.removeEventListener("pagehide", restore);
  for (const node of changed.keys()) undo(node);
  delete window[key];
  return true;
}
function batch({values, sequence}) {
  if (!root.isConnected || location.href !== address) return null;
  waking = false;
  if (!observing) {
    observing = true;
    scan(root);
    observer.observe(root, {subtree:true, childList:true, characterData:true, attributes:true,
      attributeFilter:["hidden","aria-hidden","translate","contenteditable","inert","class","style"]});
  }
  if (pending.length && sequence === seq && values?.length === pending.length) {
    for (let i = 0; i < pending.length; i++) {
      const {node, original, text, start, end, prefix} = pending[i];
      if (node.data !== original || !eligible(node) || !values[i]?.trim()) continue;
      const translated = prefix + values[i].trim() + original.slice(start + text.length, end);
      if (/\S/.test(original.slice(end))) {
        partial.set(node, {original, offset:end, result:translated});
        scan(node);
        continue;
      }
      partial.delete(node);
      const result = translated + original.slice(end);
      changed.set(node, {original, result});
      if (result !== original) node.data = result;
    }
    pending = [];
  }
  if (!pending.length) {
    seq++;
    let length = 0;
    outer: for (const queue of [visible, later]) {
      for (const node of queue) {
        if (changed.has(node) || !eligible(node)) {
          queue.delete(node);
          continue;
        }
        const item = chunk(node);
        if (length + item.text.length > maxChars || pending.length >= 12) break outer;
        queue.delete(node);
        length += item.text.length;
        pending.push(item);
      }
      // Paint the visible batch before waiting for offscreen text.
      if (pending.length) break;
    }
  }
  return {sequence:seq, texts:pending.map(item => boundedText(item.text, maxChars)), applied:changed.size};
}
window[key] = {id:args.id, batch, restore};
window.addEventListener("pagehide", restore, {once:true});
return {language:boundedText(document.documentElement.lang || "", 40), sample:boundedText(sample.trim(), 1024)};
`;
