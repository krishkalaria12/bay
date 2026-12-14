// The host supplies post as a lexical binding in each main-frame evaluation.
(({ url, saved, disabled, sessionOnly = false, desktop, nativeIndex }) => {
  if (desktop) post("result", "true");
  if (location.href !== url) return;
  // WebKit before the Navigation API gets the actual cursor from WKBackForwardList.
  // Chromium's native index also includes entries outside the Navigation API's origin.
  const slot = Number.isInteger(nativeIndex) && nativeIndex >= 0 ? nativeIndex : window.navigation?.currentEntry?.index;
  const entry = () => window.navigation?.currentEntry?.key || "native-" + slot;
  const key = entry();
  const nativeOnly = !window.navigation?.currentEntry?.key;
  let historySize = history.length;
  const previous = window.__bayReading;
  if (!disabled && previous?.url === url && previous.key === key && previous.sessionOnly === sessionOnly) return;
  previous?.stop?.();
  if (disabled || !Number.isInteger(slot) || slot < 0) return;

  const controller = new AbortController();
  const options = { passive: true, signal: controller.signal };
  const fragment = url.includes("#");
  const current = () => {
    if (controller.signal.aborted || location.href !== url || entry() !== key) return false;
    // Older WebKit emits no event for pushState. A change in history length signals that
    // the host must re-read its cursor. The length itself is never used as an entry key.
    if (nativeOnly && historySize !== history.length) {
      historySize = history.length;
      send({ type: "readingEntry" });
      return false;
    }
    return true;
  };
  const range = () => Math.max(0, document.scrollingElement.scrollHeight - innerHeight);
  const paragraphs = "p,h1,h2,h3,blockquote";
  const rows = "li,tr,[role=listitem],[role=row],[role=article],article";
  const bound = (value) => Math.max(0, Math.min(1, value));
  const send = (message) => (desktop ? post("reading", JSON.stringify(message)) : post(message));
  let width = innerWidth;
  let timer;
  let settling = false;
  // A cold tab may have lost its native history. Never borrow another entry's position on a normal navigation.
  let position =
    saved.find((mark) => mark.entry === key) || saved.find((mark) => mark.restored && mark.slot === slot) || (!sessionOnly && history.length === 1 && saved[0]);
  const report = () => {
    if (!current() || settling || !innerHeight || !document.scrollingElement) return;
    const distance = range();
    const fraction = distance >= innerHeight ? bound(scrollY / distance) : 0;
    let paragraph = null;
    let row = null;
    let offset = 0;
    let article = false;
    if (fraction > 0) {
      const blocks = document.querySelectorAll(paragraphs);
      article = !!document.querySelector("article,[itemprop=articleBody]") || blocks.length >= 6;
      // One hit test after scrolling stops. No text or selectors from the document leave the page.
      const hit = document.elementFromPoint(innerWidth / 2, innerHeight / 4);
      const block = hit?.closest(paragraphs) || hit?.closest(rows);
      if (block && fraction < 0.98) {
        const isRow = !block.matches(paragraphs);
        const index = Array.prototype.indexOf.call(isRow ? document.querySelectorAll(rows) : blocks, block);
        const top = block.getBoundingClientRect().top / innerHeight;
        if (index >= 0 && Math.abs(top) <= 1) {
          if (isRow) row = index;
          else paragraph = index;
          offset = top;
        }
      }
    }
    position = { entry: key, slot, fraction, paragraph, row, offset, article };
    send({ type: "reading", url, sessionOnly, ...position });
  };
  const schedule = () => {
    if (settling) return;
    clearTimeout(timer);
    timer = setTimeout(report, 260);
  };
  const settle = (reflow = false) => {
    clearTimeout(timer);
    if (!position?.fraction || fragment || (!reflow && window.__bayActivity?.interacted?.())) {
      settling = false;
      schedule();
      return;
    }
    settling = true;
    let lastHeight = -1;
    let lastTarget;
    let samples = 0;
    // SPA routers that opt out of native restoration often restore in a later render.
    const minimumSamples = !reflow && history.scrollRestoration === "manual" ? 6 : 3;
    const started = performance.now();
    const check = () => {
      if (!current() || !settling) return;
      // A throttled timer in a background tab must not jump the page on a much later activation.
      if (performance.now() - started > 2600) {
        settling = false;
        return;
      }
      const height = document.scrollingElement ? range() : 0;
      const index = position.row ?? position.paragraph;
      const block = index == null ? null : document.querySelectorAll(position.row != null ? rows : paragraphs)[index];
      const anchored = !!block?.getClientRects().length;
      const target = anchored ? scrollY + block.getBoundingClientRect().top - position.offset * innerHeight : position.fraction * height;
      // Let native and site restoration win. A stable skeleton isn't ready until its row appears.
      // Check both height and target since content can reflow without changing the document height.
      const ready =
        document.fonts?.status !== "loading" &&
        height >= innerHeight &&
        (index == null || anchored) &&
        height === lastHeight &&
        Math.abs(target - lastTarget) < 1;
      if (++samples < 20 && (!ready || samples < minimumSamples)) {
        lastHeight = height;
        lastTarget = target;
        timer = setTimeout(check, 120);
        return;
      }
      settling = false;
      const top = Math.max(0, Math.min(height, target));
      const tolerance = Math.max(8, innerHeight * 0.02);
      // On traversal avoid a second jump after the engine or site has already moved the viewport.
      // Width changes are different: intentionally keep following the visible paragraph.
      if (height >= innerHeight && (reflow || scrollY <= tolerance) && Math.abs(top - scrollY) > tolerance) {
        const before = scrollY;
        window.scrollTo({ top, behavior: "instant" });
        if (!reflow && Math.abs(scrollY - before) > tolerance) send({ type: "scrollCorrected" });
      }
      schedule();
    };
    timer = setTimeout(check, 120);
  };
  window.__bayReading = {
    url,
    key,
    sessionOnly,
    stop() {
      clearTimeout(timer);
      controller.abort();
      delete window.__bayReading;
    },
  };
  const interrupt = () => {
    if (!settling) return;
    settling = false;
    // A resize before the next scroll report must not resurrect the canceled target.
    position = null;
    schedule();
  };
  for (const type of ["touchstart", "pointerdown", "wheel", "keydown", "hashchange"]) addEventListener(type, interrupt, { ...options, capture: true });
  addEventListener("scroll", schedule, options);
  if (nativeOnly)
    addEventListener(
      "popstate",
      () => {
        if (location.href === url) send({ type: "readingEntry" });
      },
      options,
    );
  // A link may be followed before the scroll debounce expires. Snapshot before a same-document route change too.
  window.navigation?.addEventListener?.("navigate", report, options);
  // pushState can add a new entry without changing the address or firing a native load event.
  window.navigation?.addEventListener?.(
    "currententrychange",
    () => {
      if (location.href === url && entry() !== key) send({ type: "readingEntry" });
    },
    options,
  );
  addEventListener(
    "pagehide",
    () => {
      clearTimeout(timer);
      report();
      settling = false;
    },
    options,
  );
  // The back/forward cache reuses this observer; the host's redundant injection is a no-op.
  addEventListener(
    "pageshow",
    (event) => {
      if (!event.persisted) return;
      // Navigating away changed history length while this document was frozen.
      historySize = history.length;
      if (current()) settle();
    },
    options,
  );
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
      if (position?.fraction) settle(true);
      else schedule();
    },
    options,
  );
  if (position?.fraction) settle();
  else if (saved.length || scrollY > 0) schedule();
})(readingOptions);
