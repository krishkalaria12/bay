// Blink may change scrollY when moving a card into a full viewport with browser controls.
// Keep the offset in the document's isolated world. A new document or user interaction always wins.
export const KEEP_PREVIEW_SCRIPT = `
(() => {
  // Android reports the first layout in the tab container. The wait for that layout can outlast
  // the entire settling interval on a busy device, so start the interval only when it arrives.
  if (typeof args !== "undefined" && args.mounted) {
    window.__bayPreviewOffset?.mounted();
    return;
  }
  window.__bayPreviewOffset?.stop();
  const x = window.scrollX;
  const y = window.scrollY;
  if (!x && !y) return;
  const original = location.href;
  const controller = new AbortController();
  const options = { signal: controller.signal, passive: true };
  const stop = () => {
    controller.abort();
    clearTimeout(timeout);
    delete window.__bayPreviewOffset;
  };
  // Bound the lifetime if the view is closed or never mounted.
  let timeout = setTimeout(stop, 5000);
  for (const event of ["pointerdown", "touchstart", "wheel", "keydown", "pagehide"]) {
    window.addEventListener(event, stop, options);
  }
  const restore = () => {
    if (controller.signal.aborted) return;
    if (location.href !== original) return stop();
    if (Math.abs(window.scrollX - x) < 1 && Math.abs(window.scrollY - y) < 1) return;
    window.scrollTo({ left: x, top: y, behavior: "instant" });
  };
  const settle = () => {
    restore();
    requestAnimationFrame(restore);
  };
  window.__bayPreviewOffset = {
    stop,
    mounted() {
      clearTimeout(timeout);
      timeout = setTimeout(stop, 750);
      settle();
    }
  };
  // Browser controls can adjust the visual offset after the last layout viewport resize.
  window.addEventListener("scroll", restore, options);
  window.addEventListener("resize", settle, options);
  window.visualViewport?.addEventListener("resize", settle, options);
  window.visualViewport?.addEventListener("scroll", restore, options);
})();
`;
