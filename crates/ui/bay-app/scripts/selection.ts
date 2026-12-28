// Page scripts extracted by bay-app/build.rs (Jump to Selection and Find/Replace).
const FOCUSED = `const focused = () => {
  let el = document.activeElement;
  for (;;) {
    if (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
    else if (el && el.tagName === "IFRAME") {
      try { el = el.contentDocument.activeElement; } catch (e) { return el; }
    } else return el;
  }
};
const isTextField = (el) => !!el && !el.readOnly && !el.disabled &&
  (el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && /^(text|search|url|email|tel|)$/i.test(el.getAttribute("type") || "")));`;

export const JUMP_TO_SELECTION = `(() => {
  ${FOCUSED}
  const el = focused();
  if (isTextField(el)) {
    const [start, end] = [el.selectionStart, el.selectionEnd];
    el.scrollIntoView({ block: "center", inline: "nearest" });
    if (start === null || end === null) return post("result", "true");
    // Re-applying the selection scrolls a focused field to it; a textarea gets there by its line.
    el.setSelectionRange(end, end);
    el.setSelectionRange(start, end);
    if (el.tagName === "TEXTAREA") {
      const style = getComputedStyle(el);
      const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.2;
      const line = el.value.slice(0, start).split("\\n").length - 1;
      el.scrollTop = Math.max(0, line * lineHeight - el.clientHeight / 2);
    }
    return post("result", "true");
  }
  const win = el ? el.ownerDocument.defaultView : window;
  const sel = win.getSelection();
  if (!sel || !sel.rangeCount || (sel.isCollapsed && !(el && el.isContentEditable))) return post("result", "false");
  const range = sel.getRangeAt(0);
  const node = range.startContainer.nodeType === 1 ? range.startContainer : range.startContainer.parentElement;
  node.scrollIntoView({ block: "center", inline: "nearest" });
  const r = range.getBoundingClientRect();
  if (r.height && (r.top < 0 || r.bottom > win.innerHeight)) win.scrollBy(0, r.top + r.height / 2 - win.innerHeight / 2);
  post("result", "true");
})()`;

export const REPLACE = `(query, replacement, all) => {
  ${FOCUSED}
  const el = focused();
  const done = (field, count) => post("result", JSON.stringify({ field, count }));
  const q = query.toLowerCase();
  if (!el || !q) return done(false, 0);
  const doc = el.ownerDocument, win = doc.defaultView;
  // Lowercasing can expand one character to several UTF-16 units.
  function* ranges(value, from = 0) {
    const lower = value.toLowerCase();
    let source = 0, folded = 0;
    const original = (offset) => {
      if (lower.length === value.length) return offset;
      while (folded < offset && source < value.length) {
        const ch = String.fromCodePoint(value.codePointAt(source));
        folded += ch.toLowerCase().length;
        source += ch.length;
      }
      return source;
    };
    for (let i = lower.indexOf(q); i !== -1; i = lower.indexOf(q, i + q.length)) {
      const start = original(i), end = original(i + q.length);
      if (start >= from && end > start) yield [start, end];
    }
  }
  if (isTextField(el)) {
    const caret = el.selectionStart !== null && el.selectionEnd !== null;
    // Through the editing commands, so the page sees input events and ⌘Z undoes it.
    const insert = (start, end, text) => {
      el.focus();
      if (caret) el.setSelectionRange(start, end);
      if (!caret || !doc.execCommand("insertText", false, text)) {
        if (caret) el.setRangeText(text, start, end, "end");
        else el.value = el.value.slice(0, start) + text + el.value.slice(end);
        el.dispatchEvent(new win.InputEvent("input", { bubbles: true, inputType: "insertReplacementText", data: text }));
      }
    };
    const value = el.value;
    if (all) {
      let out = "", last = 0, count = 0;
      for (const [start, end] of ranges(value)) {
        out += value.slice(last, start) + replacement;
        last = end;
        count++;
      }
      if (count) insert(0, value.length, out + value.slice(last));
      return done(true, count);
    }
    // The selected match, else the next one after the caret (wrapping).
    const first = (text, from) => ranges(text, from).next().value || ranges(text).next().value;
    const selected = caret && value.slice(el.selectionStart, el.selectionEnd).toLowerCase() === q;
    const match = selected ? [el.selectionStart, el.selectionEnd] : first(value, el.selectionEnd ?? 0);
    if (!match) return done(true, 0);
    insert(match[0], match[1], replacement);
    const next = caret && first(el.value, match[0] + replacement.length);
    if (next) el.setSelectionRange(...next);
    return done(true, 1);
  }
  if (!el.isContentEditable) return done(false, 0);
  const matches = () => {
    const found = [];
    const walker = doc.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let n; (n = walker.nextNode()); ) {
      for (const [start, end] of ranges(n.data)) {
        const r = doc.createRange();
        r.setStart(n, start);
        r.setEnd(n, end);
        found.push(r);
      }
    }
    return found;
  };
  const sel = win.getSelection();
  const select = (r) => {
    sel.removeAllRanges();
    sel.addRange(r);
  };
  const replace = (r) => {
    select(r);
    if (!doc.execCommand("insertText", false, replacement)) {
      r.deleteContents();
      r.insertNode(doc.createTextNode(replacement));
    }
  };
  el.focus();
  const found = matches();
  if (all) {
    // Last to first keeps the earlier ranges valid.
    for (const r of found.reverse()) replace(r);
    return done(true, found.length);
  }
  const current = sel.rangeCount ? sel.getRangeAt(0) : null;
  const isCurrent = (r) => current && r.compareBoundaryPoints(Range.START_TO_START, current) === 0 && r.compareBoundaryPoints(Range.END_TO_END, current) === 0;
  const target = found.find(isCurrent) || (current && found.find((r) => r.compareBoundaryPoints(Range.START_TO_START, current) >= 0)) || found[0];
  if (!target) return done(true, 0);
  replace(target);
  const caret = sel.rangeCount ? sel.getRangeAt(0) : null;
  const rest = matches();
  const next = (caret && rest.find((r) => r.compareBoundaryPoints(Range.START_TO_END, caret) >= 0)) || rest[0];
  if (next) select(next);
  done(true, 1);
}`;
