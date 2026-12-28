import { ARTICLE_HELPERS } from "./article.ts";
import { READABILITY } from "./vendor.generated.ts";

// Reader: the page's article (Mozilla's Readability) typeset in a full-page layer of the page itself, in a closed
// shadow root the page's CSS and scripts can't reach. Settings are CSS variables, so changing them doesn't rebuild it.
// Runs on both engines through runPageScript; state lives under Symbol.for("bay.reader").

const STYLE = [
  ":host{all:initial;position:fixed;inset:0;z-index:2147483647;display:block;overflow-y:auto;-webkit-overflow-scrolling:touch;background:var(--bay-bg);}",
  "main{box-sizing:border-box;max-width:680px;margin:0 auto;padding:28px 22px 160px;color:var(--bay-text);font-family:var(--bay-font);font-size:var(--bay-size);line-height:1.6;-webkit-text-size-adjust:100%;}",
  ".site{font:600 13px/1.4 ui-sans-serif,-apple-system,system-ui,Roboto,sans-serif;letter-spacing:.04em;text-transform:uppercase;color:var(--bay-muted);margin:0 0 10px;}",
  "h1.title{font-size:1.65em;line-height:1.2;margin:0 0 10px;}",
  ".byline{color:var(--bay-muted);font-size:.85em;margin:0 0 26px;}",
  "a{color:var(--bay-link);}",
  "p:focus{outline:2px solid var(--bay-link);outline-offset:5px;scroll-margin-block:1em;}",
  "img,video,figure,picture,svg{max-width:100%;height:auto;}",
  "figure{margin:1.4em 0;}figcaption{color:var(--bay-muted);font-size:.8em;}",
  "pre,code{font-family:ui-monospace,Menlo,monospace;font-size:.85em;}pre{overflow-x:auto;padding:12px;border-radius:10px;background:color-mix(in srgb,var(--bay-text) 7%,transparent);}",
  "blockquote{margin:1.2em 0;padding-left:1em;border-left:3px solid color-mix(in srgb,var(--bay-text) 25%,transparent);color:var(--bay-muted);}",
  "table{border-collapse:collapse;max-width:100%;display:block;overflow-x:auto;}td,th{border:1px solid color-mix(in srgb,var(--bay-text) 15%,transparent);padding:6px 8px;}",
  "h2,h3,h4{line-height:1.3;}",
].join("");

/**
 * Opens Reader with `args.variables` (CSS variables from the app); resolves `{ ok: true, title }`, or
 * `{ ok: false }` when the page has no article.
 */
export const OPEN_READER_SCRIPT = `
const state = (window[Symbol.for("bay.reader")] ??= {});
state.Readability ??= ${READABILITY};
const articleUrl = location.href.split("#")[0];
if (state.articleUrl !== articleUrl) state.close?.();
if (state.host && state.host.isConnected) {
  for (const [name, value] of Object.entries(args.variables)) state.host.style.setProperty(name, value);
  return { ok: true, title: state.title };
}
${ARTICLE_HELPERS}
// Reader must clone original text even when a native restore is still queued.
window[Symbol.for("bay.translation")]?.restore();
const article = new state.Readability(clonePage(), { charThreshold: 400 }).parse();
if (!article || !article.content || article.length < 200) return { ok: false };
if (state.close) state.close();
const host = document.createElement("bay-reader");
const root = host.attachShadow({ mode: "closed" });
const style = document.createElement("style");
style.textContent = ${JSON.stringify(STYLE)};
const main = document.createElement("main");
const site = document.createElement("p");
site.className = "site";
site.textContent = article.siteName || location.hostname.replace(/^www\\./, "");
const title = document.createElement("h1");
title.className = "title";
title.textContent = article.title || document.title;
const byline = document.createElement("p");
byline.className = "byline";
byline.textContent = article.byline || "";
const body = safeArticle(article.content);
main.append(site, title, byline, body);
root.append(style, main);
for (const [name, value] of Object.entries(args.variables)) host.style.setProperty(name, value);
const page = document.documentElement.style;
const overflow = ["overflow-x", "overflow-y"].map((axis) => [axis, page.getPropertyValue(axis), page.getPropertyPriority(axis)]);
for (const [axis] of overflow) page.setProperty(axis, "hidden");
document.documentElement.append(host);
state.articleUrl = articleUrl;
state.host = host;
state.main = main;
window[Symbol.for("bay.outline")]?.transfer?.(main);
state.title = title.textContent;
state.close = () => {
  const outline = window[Symbol.for("bay.outline")];
  if (outline) {
    outline.transfer?.(document);
    outline.transfer = null;
  }
  host.remove();
  for (const [axis, value, priority] of overflow) page.setProperty(axis, value, priority);
  state.host = null;
  state.main = null;
  state.highlights = null;
  state.close = null;
};
return { ok: true, title: title.textContent };
`;

/** Restyles open Reader with `args.variables`. */
export const UPDATE_READER_SCRIPT = `
const state = window[Symbol.for("bay.reader")];
if (!state || !state.host || !state.host.isConnected) return false;
for (const [name, value] of Object.entries(args.variables)) state.host.style.setProperty(name, value);
return true;
`;

export const CLOSE_READER_SCRIPT = `
const state = window[Symbol.for("bay.reader")];
if (state && state.close) state.close();
return true;
`;
