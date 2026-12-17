// Both engines run this function in Bay's isolated main-frame world.
(({ url, saved, disabled, desktop, nativeIndex }) => {
  if (desktop) post("result", "true");
  if (location.href !== url) return;
  // WebKit before the Navigation API gets the actual cursor from WKBackForwardList.
  // Chromium's native index also includes entries outside the Navigation API's origin.
  const slot = Number.isInteger(nativeIndex) && nativeIndex >= 0 ? nativeIndex : window.navigation?.currentEntry?.index;
  const entry = () => window.navigation?.currentEntry?.key || "native-" + slot;
  const key = entry();
  const previous = window.__bayReading;
  if (!disabled && previous?.url === url && previous.key === key) return;
  previous?.stop();
  if (disabled || !Number.isInteger(slot) || slot < 0) return;

  const controller = new AbortController();
  const options = { passive: true, signal: controller.signal };
  const current = () => !controller.signal.aborted && location.href === url && entry() === key;
  const range = () => Math.max(0, document.scrollingElement.scrollHeight - innerHeight);
  const paragraphs = () => document.querySelectorAll("p,h1,h2,h3,blockquote");
  const bound = (value) => Math.max(0, Math.min(1, value));
  let width = innerWidth;
  let timer;
  let settling = false;
  // A cold tab may have lost its native history. Never borrow another entry's position on a normal navigation.
  let position = saved.find((mark) => mark.entry === key) || saved.find((mark) => mark.restored && mark.slot === slot) || (history.length === 1 && saved[0]);
  const report = () => {
    if (!current() || settling || !innerHeight || !document.scrollingElement) return;
    const distance = range();
    const fraction = distance >= innerHeight ? bound(scrollY / distance) : 0;
    let paragraph = null;
    let offset = 0;
    let article = false;
    if (fraction > 0) {
      const blocks = paragraphs();
      article = !!document.querySelector("article,[itemprop=articleBody]") || blocks.length >= 6;
      // One hit test after scrolling stops. No text or selectors from the document leave the page.
      const block = document.elementFromPoint(innerWidth / 2, innerHeight / 4)?.closest("p,h1,h2,h3,blockquote");
      if (block && fraction < 0.98) {
        const index = Array.prototype.indexOf.call(blocks, block);
        const top = block.getBoundingClientRect().top / innerHeight;
        if (index >= 0 && Math.abs(top) <= 1) {
          paragraph = index;
          offset = top;
        }
      }
    }
    position = { entry: key, slot, fraction, paragraph, offset, article };
    const message = { type: "reading", url, ...position };
    if (desktop) post("reading", JSON.stringify(message));
    else post(message);
  };
  const schedule = () => {
    if (settling) return;
    clearTimeout(timer);
    timer = setTimeout(report, 260);
  };
  const settle = () => {
    clearTimeout(timer);
    settling = true;
    let lastHeight = -1;
    let samples = 0;
    const check = () => {
      if (!current() || !settling) return;
      const height = document.scrollingElement ? range() : 0;
      const ready = document.fonts?.status !== "loading" && height === lastHeight && height >= innerHeight;
      if (!ready && ++samples < 20) {
        lastHeight = height;
        timer = setTimeout(check, 120);
        return;
      }
      settling = false;
      if (height >= innerHeight && position?.fraction) {
        const block = position.paragraph == null ? null : paragraphs()[position.paragraph];
        const target =
          block && block.getClientRects().length ? scrollY + block.getBoundingClientRect().top - position.offset * innerHeight : position.fraction * height;
        window.scrollTo({ top: target, behavior: "instant" });
      }
      schedule();
    };
    timer = setTimeout(check, 120);
  };
  window.__bayReading = {
    url,
    key,
    stop() {
      clearTimeout(timer);
      controller.abort();
      delete window.__bayReading;
    },
  };
  const interrupt = () => {
    if (!settling) return;
    settling = false;
    schedule();
  };
  for (const type of ["touchstart", "pointerdown", "wheel", "keydown"]) addEventListener(type, interrupt, options);
  addEventListener("scroll", schedule, options);
  addEventListener("pagehide", report, options);
  addEventListener("pageshow", schedule, options);
  document.addEventListener(
    "visibilitychange",
    () => {
      if (document.hidden) report();
    },
    options,
  );
  addEventListener(
    "resize",
    () => {
      // Showing/hiding browser chrome or the software keyboard must never reposition the page.
      if (width === innerWidth) return;
      width = innerWidth;
      if (position?.fraction) settle();
      else schedule();
    },
    options,
  );
  if (position?.fraction) settle();
  else if (saved.length || scrollY > 0) schedule();
})(readingOptions);
