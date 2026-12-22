// The site's one motion module: reveals, the header, the sheet over the night footer, scroll progress, jelly
// controls, the brush underline, Lenis and copy buttons. Section demos (spaces, tour, speed, terminal) keep their
// own scripts and read the helpers exported here.
import Lenis from "lenis";
import { capture, type SiteInteraction } from "../lib/telemetry";

type Cleanup = () => void;
let cleanups: Cleanup[] = [];
let lenis: Lenis | null = null;

export const reducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Smooth-scroll to a y position or element, falling back to native scrolling. */
export function scrollToTarget(target: number | HTMLElement, offset = 0, immediate = false) {
  if (lenis) {
    lenis.scrollTo(target, { offset, immediate, duration: immediate ? 0 : 1.1 });
    return;
  }
  const y = typeof target === "number" ? target : target.getBoundingClientRect().top + window.scrollY;
  window.scrollTo({ top: y + offset, behavior: immediate || reducedMotion() ? "auto" : "smooth" });
}

const BLUR = "blur(10px)";

/**
 * Swap one panel for another the way the changelog's platform switch does: the old one softens and fades, `change`
 * runs, then the new one comes into focus. `change` returns the panel to bring in.
 */
export function blurSwap(from: Element | null | undefined, change: () => Element | null | undefined) {
  if (!from || reducedMotion()) {
    change();
    return;
  }
  from.getAnimations().forEach((a) => a.cancel());
  const out = from.animate(
    [
      { opacity: 1, filter: "blur(0px)" },
      { opacity: 0, filter: BLUR, transform: "translateY(-4px)" },
    ],
    { duration: 170, easing: "cubic-bezier(0.5, 0, 0.75, 0)", fill: "forwards" },
  );
  void out.finished.then(
    () => {
      out.cancel();
      const to = change();
      to?.animate(
        [
          { opacity: 0, filter: BLUR, transform: "translateY(8px)" },
          { opacity: 1, filter: "blur(0px)", transform: "none" },
        ],
        {
          duration: 460,
          easing: "cubic-bezier(0.16, 1, 0.3, 1)",
        },
      );
    },
    () => {},
  );
}

/** Count a demo interaction on the production site only, like the page views. */
export function track(kind: SiteInteraction) {
  if (import.meta.env.PROD && location.origin === "https://baybrowser.in") capture({ event: "site_interaction", kind });
}

function initLenis(): Cleanup {
  if (reducedMotion()) return () => {};
  lenis = new Lenis({
    lerp: 0.1,
    syncTouch: false,
    autoRaf: true,
  });
  const instance = lenis;
  return () => {
    instance.destroy();
    if (lenis === instance) lenis = null;
  };
}

/** Reveal groups: every rise / fade / bars / odometer inside a [data-reveal] (or on its own) gets .is-in once. */
function initReveals(): Cleanup {
  const targets = document.querySelectorAll<HTMLElement>(".rise, [data-fade], .bars[data-draw], .odo, .horizon-line, [data-reveal]");
  const groups = new Map<Element, HTMLElement[]>();
  for (const el of targets) {
    const root = el.closest("[data-reveal]") ?? el;
    const list = groups.get(root) ?? [];
    list.push(el);
    groups.set(root, list);
  }

  const show = (root: Element) => {
    root.classList.add("is-in");
    for (const el of groups.get(root) ?? []) el.classList.add("is-in");
  };

  if (!document.documentElement.classList.contains("motion") || typeof IntersectionObserver === "undefined") {
    for (const root of groups.keys()) show(root);
    return () => {};
  }

  const io = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        show(entry.target);
        io.unobserve(entry.target);
      }
    },
    { rootMargin: "0px 0px -8% 0px", threshold: 0.01 },
  );
  for (const root of groups.keys()) io.observe(root);
  return () => io.disconnect();
}

/** Floating header: frosted after a little scroll, hides going down past 120px, returns on the way up. */
function initHeader(): Cleanup {
  const header = document.querySelector<HTMLElement>("[data-site-header]");
  if (!header) return () => {};
  let lastY = window.scrollY;
  let frame = 0;

  const update = () => {
    frame = 0;
    const y = window.scrollY;
    const delta = y - lastY;
    header.dataset.scrolled = String(y > 16);
    if (y < 120) header.dataset.hidden = "false";
    else if (delta > 8) header.dataset.hidden = "true";
    else if (delta < -8) header.dataset.hidden = "false";
    if (Math.abs(delta) > 8) lastY = y;
  };
  const onScroll = () => {
    frame ||= requestAnimationFrame(update);
  };
  update();
  window.addEventListener("scroll", onScroll, { passive: true });
  return () => {
    cancelAnimationFrame(frame);
    window.removeEventListener("scroll", onScroll);
  };
}

/**
 * Scroll progress. [data-progress="view"] gets --p from 0 (its top meets the viewport bottom) to 1 (its bottom
 * leaves the top); "pin" measures a tall container against its sticky child (0 at its top, 1 when it lets go);
 * "enter" runs 0 → 1 while it rises from the viewport bottom to fully in view. Elements also get a `progress`
 * event so scripts can follow along. The sheet's radius rides on the same loop.
 */
function initProgress(): Cleanup {
  const els = [...document.querySelectorAll<HTMLElement>("[data-progress]")];
  const sheet = document.querySelector<HTMLElement>("[data-page-sheet]");
  const footer = document.querySelector<HTMLElement>("[data-site-footer]");
  const active = new Set<HTMLElement>(els);
  let frame = 0;

  const measure = () => {
    frame = 0;
    const vh = window.innerHeight;
    for (const el of active) {
      const r = el.getBoundingClientRect();
      let p: number;
      switch (el.dataset.progress) {
        case "scroll":
          p = window.scrollY / (vh * 1.5);
          break;
        case "pin":
          p = -r.top / Math.max(1, r.height - vh);
          break;
        case "enter":
          p = (vh - r.top) / Math.max(1, Math.min(r.height, vh));
          break;
        default:
          p = (vh - r.top) / (vh + r.height);
      }
      p = Math.min(1, Math.max(0, p));
      const prev = Number(el.dataset.p ?? -1);
      if (Math.abs(prev - p) < 0.0005) continue;
      el.dataset.p = p.toFixed(4);
      el.style.setProperty("--p", p.toFixed(4));
      el.dispatchEvent(new CustomEvent("progress", { detail: p }));
    }
    if (sheet && footer) {
      // Measure from the sheet's bottom edge: the footer may be sticky, so its own box never moves.
      const shown = Math.max(0, vh - sheet.getBoundingClientRect().bottom);
      const reduced = reducedMotion();
      const t = reduced ? 1 : Math.min(1, shown / 240);
      sheet.style.setProperty("--sheet-radius", `${(t * 28).toFixed(1)}px`);
      const p = reduced ? 1 : Math.min(1, shown / Math.max(1, footer.offsetHeight * 0.85));
      footer.style.setProperty("--p", p.toFixed(4));
    }
  };

  const io =
    typeof IntersectionObserver === "undefined"
      ? null
      : new IntersectionObserver(
          (entries) => {
            for (const e of entries) {
              if (e.isIntersecting) active.add(e.target as HTMLElement);
              else active.delete(e.target as HTMLElement);
            }
            frame ||= requestAnimationFrame(measure);
          },
          { rootMargin: "20% 0px" },
        );
  if (io) for (const el of els) io.observe(el);

  const onScroll = () => {
    frame ||= requestAnimationFrame(measure);
  };
  measure();
  window.addEventListener("scroll", onScroll, { passive: true });
  window.addEventListener("resize", onScroll, { passive: true });
  return () => {
    io?.disconnect();
    cancelAnimationFrame(frame);
    window.removeEventListener("scroll", onScroll);
    window.removeEventListener("resize", onScroll);
  };
}

/** Manifesto: each word goes from faint to ink as the paragraph scrolls through. */
function initInkWords(): Cleanup {
  const blocks = [...document.querySelectorAll<HTMLElement>("[data-ink-words]")];
  const offs: Cleanup[] = [];
  for (const block of blocks) {
    const words = [...block.querySelectorAll<HTMLElement>("[data-w]")];
    if (reducedMotion()) {
      for (const w of words) w.dataset.lit = "";
      continue;
    }
    const onProgress = (e: Event) => {
      // Light words between 15% and 60% of the trip, so the paragraph is complete while it's still mid-screen.
      const p = Math.min(1, Math.max(0, ((e as CustomEvent<number>).detail - 0.15) / 0.45));
      const lit = Math.round(p * words.length);
      words.forEach((w, i) => w.toggleAttribute("data-lit", i < lit));
    };
    block.addEventListener("progress", onProgress);
    offs.push(() => block.removeEventListener("progress", onProgress));
  }
  return () => offs.forEach((f) => f());
}

/** Jelly segmented controls: move the thumb under whichever button is selected. */
export function syncJelly(group: HTMLElement, animate = true) {
  const thumb = group.querySelector<HTMLElement>(".jelly__thumb");
  const on = group.querySelector<HTMLElement>('.jelly__btn[aria-selected="true"], .jelly__btn[aria-pressed="true"], .jelly__btn[aria-current="page"]');
  if (!thumb || !on) return;
  if (!animate) thumb.style.transition = "none";
  else {
    thumb.classList.remove("is-moving");
    void thumb.offsetWidth;
    thumb.classList.add("is-moving");
  }
  thumb.style.setProperty("--w", `${on.offsetWidth}px`);
  thumb.style.setProperty("--x", `${on.offsetLeft}px`);
  group.classList.add("is-ready");
  if (!animate) {
    void thumb.offsetWidth;
    thumb.style.transition = "";
  }
}

function initJelly(): Cleanup {
  const groups = [...document.querySelectorAll<HTMLElement>(".jelly")];
  if (!groups.length) return () => {};
  const all = (animate: boolean) => groups.forEach((g) => syncJelly(g, animate));
  all(false);
  void document.fonts?.ready.then(() => all(false));
  const mo = new MutationObserver((records) => {
    const touched = new Set<HTMLElement>();
    for (const r of records) {
      const g = (r.target as Element).closest<HTMLElement>(".jelly");
      if (g) touched.add(g);
    }
    touched.forEach((g) => syncJelly(g, true));
  });
  for (const g of groups) {
    mo.observe(g, { subtree: true, attributes: true, attributeFilter: ["aria-selected", "aria-pressed", "aria-current"] });
  }
  const onResize = () => all(false);
  window.addEventListener("resize", onResize, { passive: true });
  return () => {
    mo.disconnect();
    window.removeEventListener("resize", onResize);
  };
}

/** The brush underline draws its next stroke each time its host is hovered. */
function initHorizon(): Cleanup {
  const hosts = [...document.querySelectorAll<HTMLElement>("[data-horizon-host]")];
  const offs: Cleanup[] = [];
  for (const host of hosts) {
    const shapes = [...host.querySelectorAll<SVGElement>(".horizon-line svg")];
    if (shapes.length < 2) continue;
    let i = 0;
    const next = () => {
      host.querySelector<HTMLElement>(".horizon-line")?.style.setProperty("--d", "0ms");
      shapes[i]?.classList.remove("is-current");
      i = (i + 1) % shapes.length;
      shapes[i]?.classList.add("is-current");
    };
    host.addEventListener("pointerenter", next);
    offs.push(() => host.removeEventListener("pointerenter", next));
  }
  return () => offs.forEach((f) => f());
}

/** Any [data-copy] button copies its text and rolls its [data-copy-label] to "Copied". */
function bindCopyOnce() {
  const KEY = "__bayCopy";
  const w = window as unknown as Record<string, boolean>;
  if (w[KEY]) return;
  w[KEY] = true;
  document.addEventListener("click", async (event) => {
    const button = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-copy]") : null;
    if (!button) return;
    const labels = button.querySelectorAll<HTMLElement>("[data-copy-label]");
    let text = "Copied";
    try {
      await navigator.clipboard.writeText(button.dataset.copy ?? "");
      if (button.dataset.track) track(button.dataset.track as SiteInteraction);
    } catch {
      text = "Select to copy";
    }
    button.dataset.copied = "true";
    labels.forEach((l) => (l.textContent = text));
    window.clearTimeout(Number(button.dataset.copyTimer ?? 0));
    button.dataset.copyTimer = String(
      window.setTimeout(() => {
        labels.forEach((l) => (l.textContent = "Copy"));
        button.dataset.copied = "false";
      }, 1600),
    );
  });
}

/** A primary click with no modifier keys: the ones that open a link somewhere else are left to the browser. */
const plainClick = (event: MouseEvent) => !event.button && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;

/** Mac ↔ Linux on the changelog, which keeps its heading in place instead of rising again. */
const notesIndex = /^\/(mac|linux|windows)\/release-notes\/$/;
const platformSwitch = (from: URL, to: URL) => from.pathname !== to.pathname && notesIndex.test(from.pathname) && notesIndex.test(to.pathname);

function hold(doc: Document) {
  for (const el of doc.querySelectorAll<HTMLElement>("[data-hold]")) el.style.viewTransitionName = `page-${el.dataset.hold}`;
}

function teardown() {
  for (const f of cleanups) {
    try {
      f();
    } catch {
      // A section that never mounted has nothing to clean.
    }
  }
  cleanups = [];
}

function boot() {
  teardown();
  cleanups = [initLenis(), initReveals(), initHeader(), initProgress(), initInkWords(), initJelly(), initHorizon()];
}

const BOUND = "__bayMotion";
const flag = window as unknown as Record<string, boolean>;
if (!flag[BOUND]) {
  flag[BOUND] = true;
  bindCopyOnce();
  document.addEventListener("astro:page-load", boot);
  document.addEventListener("astro:before-swap", (event) => {
    teardown();
    // The new document arrives without the classes the head script set; carry them over before it paints.
    const swap = event as Event & { newDocument: Document; from: URL; to: URL };
    const next = swap.newDocument.documentElement;
    if (document.documentElement.classList.contains("motion")) next.classList.add("motion");
    next.dataset.navigated = "";
    if (platformSwitch(swap.from, swap.to)) {
      next.dataset.quietHero = "";
      hold(swap.newDocument);
    }
  });
  // Links to a section of this page (the header's Spaces, Tour, Benchmarks…) scroll there smoothly. Capture phase, so
  // the router doesn't also handle the click and jump the page somewhere else first.
  document.addEventListener(
    "click",
    (event) => {
      if (event.defaultPrevented || !plainClick(event)) return;
      const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>("a[href*='#']") : null;
      if (!link || (link.target && link.target !== "_self")) return;
      const url = new URL(link.href);
      if (url.origin !== location.origin || url.pathname !== location.pathname || url.hash.length < 2) return;
      const section = document.getElementById(decodeURIComponent(url.hash.slice(1)));
      if (!section) return;
      event.preventDefault();
      history.replaceState(history.state, "", url.hash);
      scrollToTarget(section, -(parseFloat(getComputedStyle(section).scrollMarginTop) || 0));
    },
    { capture: true },
  );
  // The logo on the home page goes back to the top instead of reloading the page.
  document.addEventListener("click", (event) => {
    const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>("[data-home-link]") : null;
    if (!link || location.pathname !== "/" || !plainClick(event)) return;
    event.preventDefault();
    if (location.hash) history.replaceState(history.state, "", "/");
    scrollToTarget(0);
  });
  document.addEventListener("astro:before-preparation", (event) => {
    const prep = event as Event & { from: URL; to: URL };
    if (!platformSwitch(prep.from, prep.to)) return;
    // The thumb slides to the picked platform while the page loads, and the heading and switch hold still.
    for (const a of document.querySelectorAll<HTMLAnchorElement>('[data-hold="switch"] a')) {
      if (new URL(a.href).pathname === prep.to.pathname) a.setAttribute("aria-current", "page");
      else a.removeAttribute("aria-current");
    }
    hold(document);
  });
}
