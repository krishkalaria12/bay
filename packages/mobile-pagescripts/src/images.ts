// Image long-press (B13): a bare image's menu. WebKit exposes link elements in its context-menu hook but nothing
// for images, so on iOS the page reports long presses itself; Android's hit test covers images natively and ignores
// the report. State lives under Symbol.for("bay.images").

/**
 * Starts reporting long presses on images (outside links); running it again on the same document does nothing.
 * Posts `{ type: "image", ready: true }` once armed, so the engine can tell WebKit to keep its own image menu down
 * while this one is watching, then one `{ type: "image", src, title }` per long press.
 */
export const WATCH_IMAGES_SCRIPT = `
const state = (window[Symbol.for("bay.images")] ??= {});
if (state.watching) return true;
state.watching = true;
post({ type: "image", ready: true });
let timer = null;
let target = null;
const imageIn = (event) => {
  const path = event.composedPath?.() || [];
  const image = path[0]?.nodeType === 1 ? path[0] : event.target;
  if (image?.localName !== "img" || !image.isConnected) return null;
  // A link around the shadow host also owns the gesture.
  return image.closest("a") || path.some((node) => node.localName === "a") ? null : image;
};
document.addEventListener("touchstart", (event) => {
  timer !== null && clearTimeout(timer);
  target = null;
  const image = imageIn(event);
  if (!image || event.touches.length !== 1) return;
  target = image;
  // Beats WebKit's own long-press menu, which shows at about 0.5s.
  timer = setTimeout(() => {
    const image = target;
    target = null;
    if (!image || !image.isConnected) return;
    const src = image.currentSrc || image.getAttribute("src")?.trim();
    if (!src) return;
    try {
      const address = new URL(src, location.href).toString();
      if (address.startsWith("http")) {
        post({ type: "image", src: address, title: (image.alt || "").slice(0, 200) });
      }
    } catch {}
  }, 400);
}, true);
const leave = () => {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  target = null;
};
for (const type of ["touchend", "touchmove", "touchcancel"]) document.addEventListener(type, leave, true);
return true;
`;
