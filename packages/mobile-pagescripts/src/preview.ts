// Blink may change scrollY when the page moves from the card into the full viewport with browser controls.
// Keep the offset in the document's isolated world. A new document or user interaction always wins.
export const KEEP_PREVIEW_SCRIPT = `
(() => {
  const x = window.scrollX;
  const y = window.scrollY;
  if (!x && !y) return;
  const original = location.href;
  const controller = new AbortController();
  const options = { signal: controller.signal, passive: true };
  const stop = () => controller.abort();
  for (const event of ["pointerdown", "touchstart", "wheel", "keydown", "pagehide"]) {
    window.addEventListener(event, stop, options);
  }
  const restore = () => {
    if (controller.signal.aborted || location.href !== original) return;
    if (Math.abs(window.scrollX - x) < 1 && Math.abs(window.scrollY - y) < 1) return;
    window.scrollTo({ left: x, top: y, behavior: "instant" });
  };
  // Browser controls can adjust the visual offset *after* the last viewport resize.
  window.addEventListener("scroll", restore, options);
  window.addEventListener("resize", () => {
    restore();
    requestAnimationFrame(restore);
  }, options);
  setTimeout(stop, 750);
})();
`;
