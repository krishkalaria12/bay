// Android's new-window callback also fires for scripted sign-ins with user activation.
// Verify a real anchor click in the isolated world. Keep the address in the document only
// until the native callback consumes it or the short-lived activation expires.
export const LINK_ACTIVATION_SCRIPT = `
const key = Symbol.for("bay.linkActivation");
if (typeof args !== "undefined" && args.url) {
  const click = window[key]?.click;
  if (!click) return false;
  window[key].click = null;
  return !click.event.defaultPrevented && click.url === args.url && performance.now() - click.at < 1200;
}
if (window[key]) return true;
const state = window[key] = { click: null };
document.addEventListener("click", event => {
  if (!event.isTrusted) return;
  const anchor = event.composedPath().find(node => node.localName === "a" && node.href);
  if (!anchor || anchor.target.toLowerCase() !== "_blank" || anchor.hasAttribute("download")) return;
  const click = state.click = { event, url: anchor.href, at: performance.now() };
  setTimeout(() => { if (state.click === click) state.click = null; }, 1200);
}, true);
return true;
`;
