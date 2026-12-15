// Shared by the desktop Find bar and both mobile page menus. No observers run while browsing.
// A jump addresses the exact node from this document, never a selector supplied by page text.
// oxlint-disable-next-line no-unused-vars -- called by the mobile and desktop script wrappers
function bayOutline(request) {
  const key = Symbol.for("bay.outline");
  const reader = window[Symbol.for("bay.reader")];
  const root = reader?.main?.isConnected ? reader.main : document;
  const title = (node) => (node.innerText || node.getAttribute("aria-label") || node.textContent || "").replace(/\s+/gu, " ").trim().slice(0, 160);
  const visible = (node) =>
    !node.isContentEditable &&
    !node.closest("nav, [role=navigation], [hidden], [inert], [aria-hidden=true], template, pre, code, form") &&
    node.checkVisibility?.({ opacityProperty: true, visibilityProperty: true }) !== false &&
    getComputedStyle(node).visibility !== "hidden" &&
    node.getClientRects().length > 0;
  function headings(scope) {
    const entries = [];
    const counts = new Map();
    const ancestors = [];
    for (const node of scope.querySelectorAll("h1,h2,h3,h4,h5,h6,[role=heading]")) {
      if (!visible(node)) continue;
      const name = title(node);
      if (!name) continue;
      const level = Math.min(6, Math.max(1, Number(node.getAttribute("aria-level")) || Number(node.tagName[1]) || 2));
      while (ancestors.length && ancestors.at(-1) >= level) ancestors.pop();
      const occurrence = (counts.get(name) || 0) + 1;
      counts.set(name, occurrence);
      const label = occurrence === 1 ? name : name + " (" + occurrence + ")";
      entries.push({ ref: new WeakRef(node), label, name, occurrence, depth: ancestors.length });
      ancestors.push(level);
      if (entries.length === 160) break;
    }
    return entries;
  }
  function reveal(node) {
    node.scrollIntoView({ block: "start", behavior: "instant" });
    if (!node.hasAttribute("tabindex")) {
      node.setAttribute("tabindex", "-1");
      node.focus({ preventScroll: true });
      node.removeAttribute("tabindex");
    } else node.focus({ preventScroll: true });
  }
  if (request) {
    const state = window[key];
    if (!state || request.token !== state.token || state.url !== location.href) return false;
    const selected = state.entries[request.index];
    const node = selected?.ref.deref();
    if (!node?.isConnected || !root.contains(node) || !visible(node) || title(node) !== selected.name) return false;
    reveal(node);
    // Reader may rewrite IDs or promote headings. Use the text and occurrence to cross that boundary.
    state.transfer = (nextRoot) => {
      const rect = node.getBoundingClientRect();
      if (!node.isConnected || rect.bottom < 0 || rect.top >= innerHeight || state.url !== location.href) return;
      const target = headings(nextRoot).find((entry) => entry.name === selected.name && entry.occurrence === selected.occurrence);
      if (target) reveal(target.ref.deref());
    };
    return true;
  }
  const entries = headings(root);
  const token = crypto.getRandomValues(new Uint32Array(2)).join("-");
  const previous = window[key];
  window[key] = { token, entries, url: location.href, transfer: previous?.transfer };
  return { token, rows: entries.length < 2 ? [] : entries.map(({ label, depth }) => ({ label, depth })) };
}
