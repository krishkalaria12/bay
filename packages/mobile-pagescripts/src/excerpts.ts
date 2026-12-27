import { boundedText } from "./text.ts";

// Only Reader's sanitized article. The native sheet holds sentences and opaque references, never selectors.
export const READER_HIGHLIGHTS_SCRIPT = String.raw`
${boundedText}
const reader = window[Symbol.for("bay.reader")];
const root = reader?.main;
const jump = typeof args !== "undefined" && args;
if (!root?.isConnected || reader.articleUrl !== location.href.split("#")[0]) return jump ? false : null;
const visible = (p) => p.getClientRects().length && !p.closest("pre, code, table, [hidden], [aria-hidden=true]");
const text = (p) => (p.innerText || p.textContent || "").trim();
if (jump) {
  const state = reader.highlights;
  if (!state || state.token !== args.token || state.url !== location.href) return false;
  const entry = state.entries[args.index];
  const p = entry?.ref.deref();
  if (!p || !root.contains(p) || !visible(p) || text(p) !== entry.text) return false;
  p.setAttribute("tabindex", "-1");
  p.focus({ preventScroll: true });
  p.scrollIntoView({ block: "start", behavior: "instant" });
  p.addEventListener("blur", () => p.removeAttribute("tabindex"), { once: true });
  return true;
}
const entries = [];
let remaining = 100000;
for (const p of root.querySelectorAll("p:not(.site):not(.byline)")) {
  if (!visible(p)) continue;
  const value = text(p);
  if (!value || value.length > 8192) continue;
  if (value.length > remaining || entries.length === 400) break;
  remaining -= value.length;
  entries.push({ ref: new WeakRef(p), text: value });
}
const token = crypto.getRandomValues(new Uint32Array(4)).join("-");
reader.highlights = { token, entries, url: location.href };
return { token, title: boundedText(reader.title || location.hostname, 240), paragraphs: entries.map(e => boundedText(e.text, 8192)) };
`;

// No fetches. Prefer links in the results/article area. The core checks every candidate before display.
export const COMPARISON_LINKS_SCRIPT = String.raw`
const key = Symbol.for("bay.comparison");
const request = typeof args !== "undefined" && args;
const previous = window[key];
if (request.selected && (!previous || previous.token !== request.token || previous.url !== location.href)) return false;
const links = new Set();
const here = new URL(location.href);
here.hash = "";
let inspected = 0;
const results = document.querySelector("main, [role=main]") || document;
for (const anchor of results.querySelectorAll("a[href]")) {
  if (++inspected > 1200 || links.size === 128) break;
  if (!anchor.getClientRects().length || anchor.closest("nav, header, footer, [role=navigation], [hidden], [aria-hidden=true], [download]")) continue;
  if (!anchor.textContent.trim() || typeof anchor.href !== "string" || anchor.href.length > 2048) continue;
  if (getComputedStyle(anchor).visibility === "hidden" || anchor.checkVisibility?.({ opacityProperty: true }) === false) continue;
  try {
    const url = new URL(anchor.href);
    url.hash = "";
    if (url.protocol === "https:" && url.href !== here.href && !url.search) links.add(url.href);
  } catch {}
}
// Validate the exact disclosed URLs again before each request, never substitute a new href.
if (request.selected) return request.selected.every(url => previous.links.has(url) && links.has(url));
window[key] = { token: request.token, url: location.href, links };
return Array.from(links);
`;
