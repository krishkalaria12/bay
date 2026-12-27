// Runs in Bay's main-frame input world. Only the Chromium adapter can change
// native menu timing. WebKit uses its own content world and PiP permissions.
post("result", "true");
// An older NNCore evaluates in the main world with only post. A site must
// never be able to opt itself into native input by defining a pageInput global.
const native = typeof arguments !== "undefined" && arguments.length === 2 && typeof pageInput === "function" ? pageInput : null;
const key = Symbol.for("bay.pageInteractions");
const previous = document[key];
if (previous?.epoch !== config.epoch) {
  previous?.dispose?.();
  delete document[key];
}
const state = (document[key] ??= { epoch: config.epoch });
state.occupied = config.occupied;
const send = (data) => post("pageInteractions", JSON.stringify({ epoch: config.epoch, ...data }));

function watchVideo() {
  const controller = new AbortController();
  const options = { capture: true, passive: true, signal: controller.signal };
  const report = (outcome) => send({ outcome });
  const floating = (v) => document.pictureInPictureElement === v || v.webkitPresentationMode === "picture-in-picture";
  const playing = (v) => v.isConnected && !v.paused && !v.ended && v.readyState >= 2 && v.videoWidth > 0;
  const players = () => Array.from(document.querySelectorAll("video")).filter(playing);
  const eligible = (v) =>
    playing(v) &&
    !v.srcObject &&
    !v.disablePictureInPicture &&
    !v.hasAttribute("disablepictureinpicture") &&
    !v.muted &&
    v.volume > 0 &&
    !v.webkitDisplayingFullscreen &&
    !document.fullscreenElement &&
    !document.webkitFullscreenElement;
  let video,
    timer,
    source,
    visible = false,
    armed = false,
    pending = false,
    dismissedDuringOpen = false,
    owned = false,
    returning = false;
  let lastInput = -Infinity,
    lastScroll = -Infinity;
  const blocked = (state.blocked ??= new WeakMap());

  async function inline() {
    if (!owned || returning || !floating(video)) return;
    returning = true;
    try {
      if (document.pictureInPictureElement === video) await document.exitPictureInPicture();
      else video.webkitSetPresentationMode("inline");
      if (owned && !floating(video)) left();
    } catch {
      returning = false;
    }
  }

  function left() {
    if (!owned) return;
    owned = false;
    if (!returning) blocked.set(video, source);
    report(returning ? "returned" : "dismissed");
    returning = false;
    if (!controller.signal.aborted) select();
  }

  async function open() {
    if (
      !armed ||
      visible ||
      pending ||
      owned ||
      controller.signal.aborted ||
      state.occupied ||
      document.hidden ||
      !document.hasFocus() ||
      !eligible(video) ||
      video.currentSrc !== source ||
      players().length !== 1 ||
      document.pictureInPictureElement ||
      window.documentPictureInPicture?.window ||
      floating(video) ||
      blocked.get(video) === source
    )
      return;
    armed = false;
    pending = true;
    dismissedDuringOpen = false;
    try {
      if (document.pictureInPictureEnabled && video.requestPictureInPicture) {
        native?.("scrollPip");
        await video.requestPictureInPicture();
      } else if (document.pictureInPictureEnabled !== false && video.webkitSupportsPresentationMode?.("picture-in-picture")) {
        video.webkitSetPresentationMode("picture-in-picture");
      } else {
        throw new Error();
      }
      if (dismissedDuringOpen) {
        blocked.set(video, source);
        report("dismissed");
        return;
      }
      if (!floating(video)) throw new Error();
      owned = true;
      report("opened");
      if (controller.signal.aborted || visible || video.currentSrc !== source || !video.isConnected) await inline();
    } catch {
      blocked.set(video, source);
      report("denied");
    } finally {
      pending = false;
      if (!controller.signal.aborted) select();
    }
  }

  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (entry.target !== video) continue;
        clearTimeout(timer);
        visible = entry.intersectionRatio >= 0.55;
        if (visible) {
          armed = eligible(video) && !document.hidden && entry.isIntersecting !== false;
          if (owned) timer = setTimeout(inline, 250);
        } else if (armed && !owned && performance.now() - lastScroll < 400) {
          timer = setTimeout(open, 250);
        } else {
          armed = false;
        }
      }
    },
    { threshold: [0.55] },
  );

  function select() {
    if (pending || returning) return;
    if (owned) {
      if (!floating(video)) left();
      else if (video.currentSrc !== source || !video.isConnected) inline();
      return;
    }
    const all = players();
    const next = all.length === 1 && eligible(all[0]) ? all[0] : null;
    if (next === video && next?.currentSrc === source) return;
    clearTimeout(timer);
    observer.disconnect();
    video = next;
    source = next?.currentSrc;
    armed = visible = false;
    if (video) observer.observe(video);
  }

  for (const event of ["playing", "pause", "ended", "emptied", "volumechange", "fullscreenchange", "webkitfullscreenchange"]) {
    document.addEventListener(event, select, options);
  }
  // A same-element manual re-open is a different window. Relinquish ownership
  // on leave, even if it opens again before our next intersection callback.
  document.addEventListener(
    "leavepictureinpicture",
    (e) => {
      if (e.target === video) {
        if (pending && !owned) dismissedDuringOpen = true;
        if (!owned) blocked.set(video, source);
        left();
      }
    },
    options,
  );
  document.addEventListener(
    "webkitpresentationmodechanged",
    (e) => {
      if (e.target === video && !floating(video)) left();
    },
    options,
  );
  for (const event of ["wheel", "touchmove", "pointerdown", "keydown"]) {
    window.addEventListener(
      event,
      (e) => {
        if (!e.isTrusted) return;
        if (event === "keydown" && !["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(e.key)) return;
        if (event === "pointerdown" && e.button !== 0) return;
        lastInput = performance.now();
      },
      options,
    );
  }
  window.addEventListener(
    "scroll",
    (e) => {
      if (e.isTrusted && performance.now() - lastInput < 1500) lastScroll = performance.now();
    },
    options,
  );
  document.addEventListener(
    "visibilitychange",
    () => {
      clearTimeout(timer);
      armed = false;
      if (!document.hidden && video) {
        observer.unobserve(video);
        observer.observe(video);
      }
    },
    options,
  );
  select();
  return () => {
    controller.abort();
    clearTimeout(timer);
    observer.disconnect();
    inline();
  };
}

function watchPointer() {
  const controller = new AbortController();
  const options = { capture: true, signal: controller.signal };
  const excluded = (target) =>
    !target ||
    target.isContentEditable ||
    target.closest(
      "canvas, iframe, embed, object, input, textarea, select, [contenteditable], [role=application], [role=textbox], " +
        "[role=slider], [draggable=true], .leaflet-container, .mapboxgl-map, .gm-style, .ol-viewport, [aria-roledescription=map]",
    ) ||
    ["grab", "grabbing", "crosshair", "move"].includes(getComputedStyle(target).cursor);
  let stroke, timeout, frame, release, cancelledId;
  const reset = () => {
    clearTimeout(timeout);
    cancelAnimationFrame(frame);
    frame = 0;
    const s = stroke;
    stroke = null;
    if (s?.target.hasPointerCapture(s.id)) s.target.releasePointerCapture(s.id);
    native("restoreMenu");
  };
  const cancel = () => {
    if (!stroke) return;
    cancelledId = stroke.id;
    send({ phase: "cancel" });
    reset();
  };
  const sample = (e) => {
    const s = stroke;
    s.dx = e.clientX - s.x;
    s.left = Math.max(s.left, -s.dx);
    s.right = Math.max(s.right, s.dx);
    s.vertical = Math.max(s.vertical, Math.abs(e.clientY - s.y));
    return Math.max(s.left, s.right, s.vertical) > config.slop;
  };
  const step = (phase) => {
    const { dx, left, right, vertical } = stroke;
    send({ phase, dx, left, right, vertical });
  };
  window.addEventListener(
    "pointerdown",
    (e) => {
      if (!e.isTrusted) return;
      cancel();
      cancelledId = null;
      release = null;
      if (
        e.pointerType !== "mouse" ||
        e.button !== 2 ||
        e.buttons !== 2 ||
        e.ctrlKey ||
        e.altKey ||
        e.shiftKey ||
        e.metaKey ||
        e.defaultPrevented ||
        document.pointerLockElement ||
        document.fullscreenElement ||
        excluded(e.target)
      )
        return;
      native("menuOnRelease");
      stroke = { id: e.pointerId, target: e.target, url: location.href, x: e.clientX, y: e.clientY, dx: 0, left: 0, right: 0, vertical: 0 };
      send({ phase: "start" });
      timeout = setTimeout(cancel, 10000);
    },
    options,
  );
  window.addEventListener(
    "pointermove",
    (e) => {
      if (!stroke || !e.isTrusted || e.pointerId !== stroke.id) return;
      if (e.buttons !== 2 || location.href !== stroke.url || !stroke.target.isConnected) return cancel();
      if (!sample(e)) return;
      if (!stroke.target.hasPointerCapture(stroke.id)) {
        try {
          stroke.target.setPointerCapture(stroke.id);
        } catch {
          return cancel();
        }
      }
      if (!frame)
        frame = requestAnimationFrame(() => {
          frame = 0;
          if (stroke) step("move");
        });
    },
    options,
  );
  window.addEventListener(
    "pointerup",
    (e) => {
      if (!e.isTrusted) return;
      if (!stroke && cancelledId === e.pointerId) {
        cancelledId = null;
        release = { suppress: true };
        setTimeout(() => {
          release = null;
        }, 0);
        return;
      }
      if (!stroke || e.pointerId !== stroke.id) return;
      const dragged = sample(e);
      const target = document.elementFromPoint(e.clientX, e.clientY);
      const valid =
        e.button === 2 &&
        e.buttons === 0 &&
        location.href === stroke.url &&
        !document.hidden &&
        stroke.target.isConnected &&
        !!target &&
        !(dragged && excluded(target));
      // Blink dispatches contextmenu after mouseup in the same task. Keep a
      // one-use decision for that event only, including on Windows.
      release = { suppress: dragged || !valid };
      if (valid) step("end");
      else send({ phase: "cancel" });
      clearTimeout(timeout);
      cancelAnimationFrame(frame);
      frame = 0;
      const s = stroke;
      stroke = null;
      if (s.target.hasPointerCapture(s.id)) s.target.releasePointerCapture(s.id);
      setTimeout(() => {
        if (release) {
          release = null;
          native("restoreMenu");
        }
      }, 0);
    },
    options,
  );
  window.addEventListener(
    "contextmenu",
    (e) => {
      if (!e.isTrusted || e.button !== 2) return;
      if (stroke) return cancel(); // A host that already opened the menu keeps it.
      if (!release) return;
      if (release.suppress) {
        e.preventDefault();
        e.stopImmediatePropagation();
      }
      release = null;
      native("restoreMenu");
    },
    options,
  );
  window.addEventListener(
    "keydown",
    (e) => {
      if (stroke && e.isTrusted && e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        cancel();
      }
    },
    options,
  );
  window.navigation?.addEventListener("currententrychange", cancel, options);
  for (const event of ["pointercancel", "lostpointercapture", "blur", "pagehide", "popstate", "hashchange"]) {
    window.addEventListener(
      event,
      (e) => {
        if (e.isTrusted && (event !== "blur" || e.target === window)) cancel();
      },
      options,
    );
  }
  return {
    cancel,
    stop() {
      cancel();
      if (release) native("restoreMenu");
      controller.abort();
    },
  };
}

if (!config.scroll || (!native && !config.webkit)) {
  state.video?.();
  delete state.video;
} else if (!state.video && typeof IntersectionObserver === "function") state.video = watchVideo();
if (!config.drag || !native) {
  state.pointer?.stop();
  delete state.pointer;
} else if (!state.pointer) state.pointer = watchPointer();

// A cached document can return after settings or site permissions changed.
// It must wait for a fresh host decision before accepting input again.
if (!state.dispose) {
  state.dispose = () => {
    state.video?.();
    state.pointer?.stop();
    window.removeEventListener("pagehide", state.dispose);
    if (document[key] === state) delete document[key];
  };
  window.addEventListener("pagehide", state.dispose);
}
