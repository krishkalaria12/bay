// Unit tests for procedural cosmetic adblock filters in page_script.js.
//
//   node --test packages/chromium/macos/procedural_cosmetic.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const rawSource = readFileSync(new URL("./page_script.js", import.meta.url), "utf8");
const scriptSource = rawSource.trim().replace(/;$/, "");

// Mirrors NNCoreHost.mm CompactPageScript so regressions against line-based stripping are caught.
const compactPageScript = (raw) =>
  raw
    .split(/\r?\n/)
    .map((line) => line.replace(/^[ \t]+|[ \t]+$/g, ""))
    .filter((line) => line.length > 0 && !line.startsWith("//"))
    .join("\n")
    .replace(/;$/, "");

function createDomEnv({ pathname = "/watch", search = "?v=1", source = scriptSource } = {}) {
  const stats = {
    qsaCalls: 0,
    textReads: 0,
    computedStyleCalls: 0,
    styleSetCalls: 0,
    styleRemoveCalls: 0,
    attrRemoveCalls: 0,
    classRemoveCalls: 0,
    nodeRemoveCalls: 0,
    forcedReflows: 0,
    observerDisconnects: 0,
    observerObserves: 0,
    timersScheduled: 0,
  };

  let layoutDirty = false;
  const markWrite = () => {
    layoutDirty = true;
  };

  class MockStyle {
    constructor(owner) {
      this._owner = owner;
      this._props = new Map();
      return new Proxy(this, {
        get(target, prop, receiver) {
          if (typeof prop === "string" && /^\d+$/.test(prop)) {
            return Array.from(target._props.keys())[Number(prop)];
          }

          return Reflect.get(target, prop, receiver);
        },
      });
    }
    get length() {
      return this._props.size;
    }
    get cssText() {
      return Array.from(this._props.entries())
        .map(([k, v]) => `${k}:${v.value}${v.priority ? `!${v.priority}` : ""}`)
        .join(";");
    }
    set cssText(text) {
      this._props.clear();

      for (const part of String(text).split(";")) {
        const idx = part.indexOf(":");

        if (idx <= 0) continue;
        const name = part.slice(0, idx).trim().toLowerCase();
        let val = part.slice(idx + 1).trim();
        let priority = "";

        if (/!important$/i.test(val)) {
          val = val.replace(/!important$/i, "").trim();
          priority = "important";
        }
        this._props.set(name, { value: val, priority });
      }
    }
    setProperty(name, value, priority = "") {
      if (this._owner?.isConnected) {
        stats.styleSetCalls++;
        markWrite();
      }
      this._props.set(name.toLowerCase(), { value: String(value), priority: priority || "" });
    }
    removeProperty(name) {
      if (this._owner?.isConnected) {
        stats.styleRemoveCalls++;
        markWrite();
      }
      const key = name.toLowerCase();
      const prev = this._props.get(key)?.value ?? "";
      this._props.delete(key);

      return prev;
    }
    getPropertyValue(name) {
      return this._props.get(name.toLowerCase())?.value ?? "";
    }
    getPropertyPriority(name) {
      return this._props.get(name.toLowerCase())?.priority ?? "";
    }
  }

  class MockClassList {
    constructor(el) {
      this._el = el;
      this._set = new Set();
    }
    add(...names) {
      for (const n of names) if (n) this._set.add(n);
      this._el._attrs.set("class", this.value);
    }
    remove(...names) {
      stats.classRemoveCalls++;
      markWrite();

      for (const n of names) this._set.delete(n);
      this._el._attrs.set("class", this.value);
    }
    contains(name) {
      return this._set.has(name);
    }
    get value() {
      return Array.from(this._set).join(" ");
    }
    set value(v) {
      this._set = new Set(String(v).split(/\s+/).filter(Boolean));
    }
  }

  const matchesCompound = (el, sel) => {
    let rest = sel.trim();

    if (!rest || rest === "*") return true;
    const tagMatch = /^[a-zA-Z][a-zA-Z0-9-]*/.exec(rest);

    if (tagMatch) {
      if (el.tagName !== tagMatch[0].toUpperCase()) return false;
      rest = rest.slice(tagMatch[0].length);
    }

    while (rest.length) {
      if (rest[0] === ".") {
        const m = /^\.([a-zA-Z0-9_-]+)/.exec(rest);

        if (!m || !el.classList.contains(m[1])) return false;
        rest = rest.slice(m[0].length);
      } else if (rest[0] === "#") {
        const m = /^#([a-zA-Z0-9_-]+)/.exec(rest);

        if (!m || el.id !== m[1]) return false;
        rest = rest.slice(m[0].length);
      } else if (rest[0] === "[") {
        const m = /^\[([a-zA-Z0-9_-]+)(?:=(?:"([^"]*)"|'([^']*)'|([^\]]*)))?\]/.exec(rest);

        if (!m) return false;
        const [, attr, v1, v2, v3] = m;

        if (!el.hasAttribute(attr)) return false;
        const expected = v1 ?? v2 ?? v3;

        if (expected !== undefined && el.getAttribute(attr) !== expected) return false;
        rest = rest.slice(m[0].length);
      } else if (rest.startsWith(":nth-child(")) {
        const m = /^:nth-child\((\d+)\)/.exec(rest);

        if (!m || !el.parentElement) return false;
        const idx = el.parentElement.children.indexOf(el) + 1;

        if (idx !== Number(m[1])) return false;
        rest = rest.slice(m[0].length);
      } else if (rest.startsWith(":empty")) {
        if (el.children.length > 0 || el._text.length > 0) return false;
        rest = rest.slice(":empty".length);
      } else {
        return false;
      }
    }

    return true;
  };

  // Supports comma lists and combinators (' ', '>', '+', '~') including `:scope`.
  const matchesSelector = (el, sel, scope = null) => {
    const trimmed = sel.trim();

    if (trimmed.includes(",")) return trimmed.split(",").some((part) => matchesSelector(el, part, scope));

    // Tokenize combinators outside [...]
    const tokens = [];
    let buf = "";
    let inBracket = false;

    for (let i = 0; i < trimmed.length; i++) {
      const ch = trimmed[i];

      if (ch === "[") inBracket = true;
      else if (ch === "]") inBracket = false;

      if (!inBracket && (ch === ">" || ch === "+" || ch === "~")) {
        if (buf.trim()) tokens.push(buf.trim());
        tokens.push(ch);
        buf = "";
      } else if (!inBracket && /\s/.test(ch)) {
        if (buf.trim()) {
          tokens.push(buf.trim());
          buf = "";
        }
      } else {
        buf += ch;
      }
    }
    if (buf.trim()) tokens.push(buf.trim());

    // Normalize implicit descendant combinators (' ') between two compound tokens.
    const chain = [];

    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];

      if (chain.length && ![">", "+", "~"].includes(t) && ![">", "+", "~"].includes(chain[chain.length - 1])) {
        chain.push(" ");
      }
      chain.push(t);
    }

    const matchAt = (node, idx) => {
      const part = chain[idx];
      const ok = part === ":scope" ? node === scope : matchesCompound(node, part);

      if (!ok) return false;
      if (idx === 0) return true;
      const comb = chain[idx - 1];

      if (comb === ">") return !!node.parentElement && matchAt(node.parentElement, idx - 2);

      if (comb === " ") {
        let p = node.parentElement;

        while (p) {
          if (matchAt(p, idx - 2)) return true;
          p = p.parentElement;
        }

        return false;
      }

      if (comb === "+") {
        const siblings = node.parentElement?.children;

        if (!siblings) return false;
        const pos = siblings.indexOf(node);

        return pos > 0 && matchAt(siblings[pos - 1], idx - 2);
      }

      if (comb === "~") {
        const siblings = node.parentElement?.children;

        if (!siblings) return false;
        const pos = siblings.indexOf(node);

        for (let k = pos - 1; k >= 0; k--) {
          if (matchAt(siblings[k], idx - 2)) return true;
        }

        return false;
      }

      return false;
    };

    return matchAt(el, chain.length - 1);
  };

  function setConnected(node, val) {
    node.isConnected = val;

    for (const child of node.children) setConnected(child, val);
  }

  class MockElement {
    constructor(tag, { id = "", classes = [], attrs = {}, text = "", style = "", computed = {}, pseudo = {} } = {}) {
      this.nodeType = 1;
      this.tagName = tag.toUpperCase();
      this._attrs = new Map();
      this.classList = new MockClassList(this);
      if (id) this._attrs.set("id", id);
      if (classes.length) this.classList.add(...classes);
      for (const [k, v] of Object.entries(attrs)) this._attrs.set(k, String(v));
      this._text = text;
      this._computed = computed;
      this._pseudo = pseudo;
      this.style = new MockStyle(this);
      if (style) this.style.cssText = style;
      this.children = [];
      this.parentElement = null;
      this.isConnected = false;
    }
    get id() {
      return this._attrs.get("id") ?? "";
    }
    set id(v) {
      this._attrs.set("id", String(v));
    }
    get className() {
      return this.classList.value;
    }
    set className(v) {
      this.classList.value = v;
      this._attrs.set("class", this.classList.value);
    }
    get firstElementChild() {
      return this.children[0] ?? null;
    }
    get nextElementSibling() {
      if (!this.parentElement) return null;
      const idx = this.parentElement.children.indexOf(this);

      return idx >= 0 && idx + 1 < this.parentElement.children.length ? this.parentElement.children[idx + 1] : null;
    }
    get textContent() {
      stats.textReads++;

      if (!this.children.length) return this._text;
      let out = this._text;

      for (const ch of this.children) out += ch.textContent;

      return out;
    }
    set textContent(v) {
      this._text = String(v);
    }
    getAttribute(name) {
      return this._attrs.has(name) ? this._attrs.get(name) : null;
    }
    setAttribute(name, val) {
      if (name === "class") this.classList.value = val;
      this._attrs.set(name, String(val));
    }
    hasAttribute(name) {
      return this._attrs.has(name);
    }
    removeAttribute(name) {
      stats.attrRemoveCalls++;
      markWrite();
      if (name === "class") this.classList.value = "";
      this._attrs.delete(name);
    }
    getAttributeNames() {
      return Array.from(this._attrs.keys());
    }
    appendChild(child) {
      child.parentElement = this;
      this.children.push(child);
      if (this.isConnected) setConnected(child, true);

      return child;
    }
    remove() {
      stats.nodeRemoveCalls++;
      markWrite();

      if (this.parentElement) {
        const idx = this.parentElement.children.indexOf(this);

        if (idx >= 0) this.parentElement.children.splice(idx, 1);
        this.parentElement = null;
      }
      setConnected(this, false);
    }
    contains(other) {
      let cur = other;

      while (cur) {
        if (cur === this) return true;
        cur = cur.parentElement;
      }

      return false;
    }
    matches(sel) {
      return matchesSelector(this, sel, null);
    }
    closest(sel) {
      let cur = this;

      while (cur) {
        if (cur.matches(sel)) return cur;
        cur = cur.parentElement;
      }

      return null;
    }
    querySelectorAll(sel) {
      stats.qsaCalls++;
      const out = [];
      const walk = (node) => {
        for (const ch of node.children) {
          if (matchesSelector(ch, sel, this)) out.push(ch);
          walk(ch);
        }
      };
      walk(this);

      return out;
    }
    querySelector(sel) {
      return this.querySelectorAll(sel)[0] ?? null;
    }
  }

  const root = new MockElement("html");
  root.isConnected = true;
  const body = new MockElement("body");
  root.appendChild(body);

  const timers = [];
  const docListeners = new Map();
  const navListeners = new Map();
  const observers = [];
  let activeObserver = null;
  let lastObserveOptions = null;

  class MockMutationObserver {
    constructor(cb) {
      this._cb = cb;
      this._options = null;
      this._pending = [];
      observers.push(this);
    }
    observe(_target, options) {
      stats.observerObserves++;
      this._options = options ? { ...options } : {};
      lastObserveOptions = this._options;
      activeObserver = this;
    }
    disconnect() {
      stats.observerDisconnects++;
      this._options = null;
      this._pending = [];
    }
    takeRecords() {
      return this._pending.splice(0, this._pending.length);
    }
  }

  const deliverMutations = (records) => {
    for (const obs of observers) {
      const opt = obs._options;

      if (!opt) continue;
      const filtered = records.filter((record) => {
        if (record.type === "childList") return !!opt.childList;
        if (record.type === "characterData") return !!opt.characterData;

        if (record.type === "attributes") {
          if (!opt.attributes) return false;
          if (opt.attributeFilter && !opt.attributeFilter.includes(record.attributeName)) return false;

          return true;
        }

        return false;
      });
      if (filtered.length) obs._cb(filtered, obs);
    }
  };

  const flushTimers = () => {
    layoutDirty = false;
    const batch = timers.splice(0, timers.length);

    for (const fn of batch) fn();
  };

  const location = {
    protocol: "https:",
    origin: "https://example.com",
    pathname,
    search,
    get href() {
      return `${this.origin}${this.pathname}${this.search}`;
    },
  };

  const xpathHandlers = new Map();

  const document = {
    nodeType: 9,
    readyState: "complete",
    hidden: false,
    contentType: "text/html",
    get baseURI() {
      return location.href;
    },
    documentElement: root,
    body,
    createElement: (tag) => new MockElement(tag),
    createElementNS: (_ns, tag) => new MockElement(tag),
    querySelectorAll: (sel) => root.querySelectorAll(sel),
    querySelector: (sel) => root.querySelector(sel),
    addEventListener: (type, fn) => {
      if (!docListeners.has(type)) docListeners.set(type, []);
      docListeners.get(type).push(fn);
    },
    removeEventListener: () => {},
    createExpression: (expr) => ({
      evaluate: (ctxNode) => {
        const items = xpathHandlers.get(expr)?.(ctxNode) ?? [];

        return {
          snapshotLength: items.length,
          snapshotItem: (i) => items[i] ?? null,
        };
      },
    }),
  };

  const navigation = {
    addEventListener: (type, fn) => {
      if (!navListeners.has(type)) navListeners.set(type, []);
      navListeners.get(type).push(fn);
    },
  };

  const getComputedStyle = (node, pseudo = null) => {
    stats.computedStyleCalls++;

    if (layoutDirty) {
      stats.forcedReflows++;
      layoutDirty = false;
    }
    const bag = pseudo ? (node._pseudo?.[pseudo] ?? {}) : (node._computed ?? {});

    return {
      getPropertyValue: (prop) => bag[prop] ?? node.style.getPropertyValue(prop) ?? "",
    };
  };

  const windowObj = {
    location,
    document,
    navigation,
    navigator: { platform: "MacIntel", mediaDevices: {} },
    performance: { now: () => 0, getEntriesByType: () => [] },
    MutationObserver: MockMutationObserver,
    getComputedStyle,
    setTimeout: (fn) => {
      stats.timersScheduled++;
      timers.push(fn);

      return timers.length;
    },
    clearTimeout: () => {},
    queueMicrotask: () => {},
    requestAnimationFrame: () => 0,
    cancelAnimationFrame: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    HTMLElement: MockElement,
    Element: MockElement,
    HTMLAnchorElement: class {},
    HTMLAreaElement: class {},
    HTMLVideoElement: class {},
    HTMLAudioElement: class {},
    HTMLMediaElement: class {},
    CSS: { escape: (s) => s },
    innerWidth: 1280,
    innerHeight: 800,
    scrollY: 0,
  };
  windowObj.window = windowObj;
  windowObj.top = windowObj;
  windowObj.self = windowObj;
  windowObj.globalThis = windowObj;

  const init = runInNewContext(`(${source})`, windowObj);
  const receive = init(() => {});

  return {
    root,
    body,
    document,
    location,
    MockElement,
    stats,
    xpathHandlers,
    getObserveOptions: () => lastObserveOptions,
    getObserver: () => activeObserver,
    resetStats: () => {
      for (const k of Object.keys(stats)) stats[k] = 0;
      layoutDirty = false;
    },
    installProcedural: (rules) => receive("config", JSON.stringify({ procedural: rules })),
    deliverMutations,
    flushTimers,
    navigateTo: (newPathname, newSearch = "") => {
      location.pathname = newPathname;
      location.search = newSearch;

      for (const fn of navListeners.get("navigatesuccess") ?? []) fn();
    },
    setHidden: (hidden) => {
      document.hidden = hidden;

      for (const fn of docListeners.get("visibilitychange") ?? []) fn();
    },
  };
}

test("evaluates every procedural operator and action accurately", () => {
  const env = createDomEnv({ pathname: "/feed/caf%C3%A9", search: "?tab=home" });
  const { body, MockElement, xpathHandlers } = env;

  const card1 = body.appendChild(new MockElement("article", { classes: ["card"] }));
  const badge1 = card1.appendChild(new MockElement("span", { classes: ["badge"], text: "Sponsored" }));

  const card2 = body.appendChild(new MockElement("article", { classes: ["card"] }));
  card2.appendChild(new MockElement("p", { classes: ["long"], text: "1234567890" }));

  const attrTarget = body.appendChild(new MockElement("div", { attrs: { "data-ad-slot": "top-1", "data-track": "yes" }, classes: ["promo", "keep"] }));
  const cssTarget = body.appendChild(new MockElement("section", { classes: ["box"], computed: { "background-color": "rgb(255, 0, 0)" } }));
  const beforeTarget = body.appendChild(new MockElement("section", { classes: ["box"], pseudo: { "::before": { content: '"Ad"' } } }));
  const afterTarget = body.appendChild(new MockElement("section", { classes: ["box"], pseudo: { "::after": { content: '"Promo"' } } }));
  const removeTarget = body.appendChild(new MockElement("aside", { classes: ["popup"], text: "Subscribe now" }));
  const sibHead = body.appendChild(new MockElement("h3", { classes: ["ad-label"] }));
  const sibBody = body.appendChild(new MockElement("div", { classes: ["ad-sibling"] }));
  const xpathTarget = body.appendChild(new MockElement("div", { id: "xpath-hit" }));
  xpathHandlers.set("//div[@id='xpath-hit']", () => [xpathTarget]);

  env.installProcedural([
    // has-text + upward selector
    {
      selector: [
        { type: "css-selector", arg: "span.badge" },
        { type: "has-text", arg: "/sponsored/i" },
        { type: "upward", arg: "article.card" },
      ],
    },
    // min-text-length + numeric upward
    {
      selector: [
        { type: "css-selector", arg: "p.long" },
        { type: "min-text-length", arg: "10" },
        { type: "upward", arg: "1" },
      ],
    },
    // matches-path (non-ASCII encoded) + matches-attr + remove-attr
    {
      selector: [
        { type: "matches-path", arg: "/feed/café?tab=home" },
        { type: "css-selector", arg: "div" },
        { type: "matches-attr", arg: "/^data-ad-/=top-1" },
      ],
      action: { type: "remove-attr", arg: "data-track" },
    },
    // remove-class
    {
      selector: [{ type: "css-selector", arg: "div.promo" }],
      action: { type: "remove-class", arg: "promo" },
    },
    // matches-css, matches-css-before, matches-css-after
    {
      selector: [
        { type: "css-selector", arg: "section.box" },
        { type: "matches-css", arg: "background-color: rgb(255, 0, 0)" },
      ],
    },
    {
      selector: [
        { type: "css-selector", arg: "section.box" },
        { type: "matches-css-before", arg: 'content: "Ad"' },
      ],
    },
    {
      selector: [
        { type: "css-selector", arg: "section.box" },
        { type: "matches-css", arg: 'after, content: "Promo"' },
      ],
    },
    // remove action
    {
      selector: [
        { type: "css-selector", arg: "aside.popup" },
        { type: "has-text", arg: "Subscribe" },
      ],
      action: { type: "remove", arg: "" },
    },
    // sibling combinator in subsequent css-selector step
    {
      selector: [
        { type: "css-selector", arg: "h3.ad-label" },
        { type: "css-selector", arg: " + div.ad-sibling" },
      ],
    },
    // xpath
    {
      selector: [{ type: "xpath", arg: "//div[@id='xpath-hit']" }],
    },
  ]);

  assert.equal(card1.style.getPropertyValue("display"), "none");
  assert.equal(card1.style.getPropertyPriority("display"), "important");
  assert.equal(badge1.style.getPropertyValue("display"), "");
  assert.equal(card2.style.getPropertyValue("display"), "none");
  assert.equal(attrTarget.hasAttribute("data-track"), false);
  assert.equal(attrTarget.classList.contains("promo"), false);
  assert.equal(attrTarget.classList.contains("keep"), true);
  assert.equal(cssTarget.style.getPropertyValue("display"), "none");
  assert.equal(beforeTarget.style.getPropertyValue("display"), "none");
  assert.equal(afterTarget.style.getPropertyValue("display"), "none");
  assert.equal(removeTarget.isConnected, false);
  assert.equal(sibHead.style.getPropertyValue("display"), "");
  assert.equal(sibBody.style.getPropertyValue("display"), "none");
  assert.equal(xpathTarget.style.getPropertyValue("display"), "none");
  // READ/WRITE separation guarantees 0 forced synchronous reflows even when style writes precede matches-css rules.
  assert.equal(env.stats.forcedReflows, 0);
});

test("hoists :matches-path checks and restores original inline styles on SPA navigation", () => {
  const env = createDomEnv({ pathname: "/watch", search: "?v=42" });
  const { body, MockElement } = env;

  const watchAd = body.appendChild(new MockElement("div", { classes: ["watch-ad"], style: "display: flex; color: red !important" }));
  const shortsAd = body.appendChild(new MockElement("div", { classes: ["shorts-ad"] }));
  const alwaysAd = body.appendChild(new MockElement("div", { classes: ["always-ad"] }));

  env.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "div.watch-ad" },
        { type: "matches-path", arg: "/watch" },
      ],
      action: { type: "style", arg: "display: none !important; color: gray" },
    },
    {
      selector: [
        { type: "css-selector", arg: "div.shorts-ad" },
        { type: "matches-path", arg: "/shorts" },
      ],
    },
    {
      selector: [{ type: "css-selector", arg: "div.always-ad" }],
    },
  ]);

  // Only watch-ad and always-ad ran QSA; shorts-ad was hoisted and skipped.
  assert.equal(env.stats.qsaCalls, 2);
  assert.equal(watchAd.style.getPropertyValue("display"), "none");
  assert.equal(watchAd.style.getPropertyPriority("display"), "important");
  assert.equal(watchAd.style.getPropertyValue("color"), "gray");
  assert.equal(shortsAd.style.getPropertyValue("display"), "");
  assert.equal(alwaysAd.style.getPropertyValue("display"), "none");

  env.resetStats();

  // Navigate to /shorts: watch-ad restores original styles WITHOUT querying DOM; shorts-ad activates; always-ad doesn't re-run.
  env.navigateTo("/shorts", "");
  env.flushTimers();

  assert.equal(env.stats.qsaCalls, 1);
  assert.equal(watchAd.style.getPropertyValue("display"), "flex");
  assert.equal(watchAd.style.getPropertyPriority("display"), "");
  assert.equal(watchAd.style.getPropertyValue("color"), "red");
  assert.equal(watchAd.style.getPropertyPriority("color"), "important");
  assert.equal(shortsAd.style.getPropertyValue("display"), "none");

  env.resetStats();

  // Navigate to /home (neither path matches): shorts-ad restores WITHOUT any QSA call.
  env.navigateTo("/home", "");
  env.flushTimers();

  assert.equal(env.stats.qsaCalls, 0);
  assert.equal(shortsAd.style.getPropertyValue("display"), "");
});

test("style restoration does not clobber page-overwritten inline styles and handles overlapping rules", () => {
  const env = createDomEnv();
  const { body, MockElement } = env;

  const el1 = body.appendChild(new MockElement("div", { classes: ["ad", "a"], style: "display: inline-block" }));
  const el2 = body.appendChild(new MockElement("div", { classes: ["rule1"], style: "display: grid" }));

  env.installProcedural([
    { selector: [{ type: "css-selector", arg: "div.a" }] },
    { selector: [{ type: "css-selector", arg: "div.rule1" }] },
    { selector: [{ type: "css-selector", arg: "div.rule2" }] },
  ]);

  assert.equal(el1.style.getPropertyValue("display"), "none");
  assert.equal(el2.style.getPropertyValue("display"), "none");

  // Page overwrites el1's inline display before el1 stops matching: restore must leave page's style intact.
  el1.style.setProperty("display", "table", "");
  el1.classList.remove("a");
  // Swap el2 from rule1 -> rule2 in the same tick: rule1 restores "grid" before rule2 snapshots "grid" and hides it.
  el2.classList.remove("rule1");
  el2.classList.add("rule2");
  env.deliverMutations([
    { type: "attributes", target: el1, attributeName: "class" },
    { type: "attributes", target: el2, attributeName: "class" },
  ]);
  env.flushTimers();

  assert.equal(el1.style.getPropertyValue("display"), "table");
  assert.equal(el2.style.getPropertyValue("display"), "none");

  // Now stop matching rule2: el2 should restore all the way back to original "grid"!
  el2.classList.remove("rule2");
  env.deliverMutations([{ type: "attributes", target: el2, attributeName: "class" }]);
  env.flushTimers();

  assert.equal(el2.style.getPropertyValue("display"), "grid");
});

test("skips redundant writes and observer disconnect/observe when DOM is unchanged", () => {
  const env = createDomEnv();
  const { body, MockElement } = env;

  const ad = body.appendChild(new MockElement("article", { classes: ["ad", "bad-cls"], attrs: { "data-track": "1" }, text: "Sponsored" }));
  const other = body.appendChild(new MockElement("article", { classes: ["organic"], text: "Hello" }));

  env.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "article.ad" },
        { type: "has-text", arg: "Sponsored" },
      ],
    },
    { selector: [{ type: "css-selector", arg: "article.ad" }], action: { type: "remove-attr", arg: "data-track" } },
    { selector: [{ type: "css-selector", arg: "article.ad" }], action: { type: "remove-class", arg: "bad-cls" } },
  ]);

  assert.equal(ad.style.getPropertyValue("display"), "none");
  assert.equal(ad.hasAttribute("data-track"), false);
  assert.equal(ad.classList.contains("bad-cls"), false);

  env.resetStats();

  // Trigger a full childList removal on an unrelated sibling: rules re-evaluate, nothing needs changing -> 0 writes & 0 disconnects!
  const temp = body.appendChild(new MockElement("span"));
  temp.remove();
  env.deliverMutations([{ type: "childList", target: body, addedNodes: [], removedNodes: [temp] }]);
  env.flushTimers();

  assert.equal(env.stats.styleSetCalls, 0);
  assert.equal(env.stats.attrRemoveCalls, 0);
  assert.equal(env.stats.classRemoveCalls, 0);
  assert.equal(env.stats.observerDisconnects, 0);
  assert.equal(env.stats.observerObserves, 0);
  assert.equal(other.style.getPropertyValue("display"), "");

  // If the page tampers with an applied element's style, procedural filter re-applies it.
  ad.style.setProperty("display", "block", "");
  env.resetStats();
  env.deliverMutations([{ type: "attributes", target: ad, attributeName: "style" }]);
  env.flushTimers();

  assert.equal(ad.style.getPropertyValue("display"), "none");
  assert.equal(ad.style.getPropertyPriority("display"), "important");
  assert.equal(env.stats.styleSetCalls, 1);
  assert.equal(env.stats.observerDisconnects, 1);
  assert.equal(env.stats.observerObserves, 1);
});

test("narrows MutationObserver options based on installed rule dependencies", () => {
  // 1. Non-text rules omit characterData: true
  const env1 = createDomEnv();
  env1.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "article.ad" },
        { type: "matches-attr", arg: "/^data-ad-/" },
      ],
    },
  ]);
  const opt1 = env1.getObserveOptions();
  assert.equal(opt1.childList, true);
  assert.equal(opt1.subtree, true);
  assert.equal(opt1.characterData, undefined);
  assert.equal(opt1.attributes, true);
  assert.equal(opt1.attributeFilter, undefined);

  // 2. Pure tag + has-text + remove action omits attributes: true
  const env2 = createDomEnv();
  env2.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "div > p" },
        { type: "has-text", arg: "Sponsored" },
      ],
      action: { type: "remove", arg: "" },
    },
  ]);
  const opt2 = env2.getObserveOptions();
  assert.equal(opt2.childList, true);
  assert.equal(opt2.characterData, true);
  assert.equal(opt2.attributes, undefined);

  // 3. Fixed-attribute rules narrow attributeFilter to exact referenced attributes
  const env3 = createDomEnv();
  env3.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "span.badge" },
        { type: "has-text", arg: "Sponsored" },
        { type: "upward", arg: "article.card" },
      ],
    },
    {
      selector: [{ type: "css-selector", arg: "div#banner[data-slot]" }],
      action: { type: "remove-attr", arg: "data-track" },
    },
  ]);
  const opt3 = env3.getObserveOptions();
  assert.equal(opt3.attributes, true);
  assert.deepEqual([...opt3.attributeFilter].sort(), ["class", "data-slot", "data-track", "id", "style"]);
});

test("skips unrelated characterData and attributes ticks while handling real matches and restores", () => {
  const env = createDomEnv();
  const { body, MockElement } = env;

  const feed = body.appendChild(new MockElement("main", { id: "feed" }));
  const card = feed.appendChild(new MockElement("article", { classes: ["card"], computed: { "background-color": "rgb(255, 255, 255)" } }));
  const badge = card.appendChild(new MockElement("span", { classes: ["badge"], text: "New" }));
  const hoverBtn = card.appendChild(new MockElement("button", { classes: ["share-btn"], text: "Share" }));
  const timer = body.appendChild(new MockElement("span", { id: "timer", text: "0:00" }));
  const progress = body.appendChild(new MockElement("div", { id: "progress", attrs: { "aria-valuenow": "0" } }));

  env.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "span.badge" },
        { type: "has-text", arg: "Sponsored" },
        { type: "upward", arg: "article.card" },
      ],
    },
    {
      selector: [
        { type: "css-selector", arg: "article.card" },
        { type: "matches-css", arg: "background-color: rgb(255, 250, 230)" },
      ],
    },
  ]);

  env.resetStats();

  // Unrelated characterData on timer: 0 QSA, 0 text reads, 0 computedStyle calls
  timer._text = "0:01";
  env.deliverMutations([{ type: "characterData", target: { nodeType: 3, parentElement: timer } }]);
  env.flushTimers();
  assert.equal(env.stats.qsaCalls, 0);
  assert.equal(env.stats.textReads, 0);
  assert.equal(env.stats.computedStyleCalls, 0);

  // Unrelated aria-valuenow on leaf progress bar: 0 QSA, 0 computedStyle calls
  progress.setAttribute("aria-valuenow", "42");
  env.deliverMutations([{ type: "attributes", target: progress, attributeName: "aria-valuenow" }]);
  env.flushTimers();
  assert.equal(env.stats.qsaCalls, 0);
  assert.equal(env.stats.computedStyleCalls, 0);

  // Hover class toggle on button inside card: text/upward rule skips, card stays visible
  hoverBtn.classList.add("hover");
  env.deliverMutations([{ type: "attributes", target: hoverBtn, attributeName: "class" }]);
  env.flushTimers();
  assert.equal(env.stats.textReads, 0);
  assert.equal(card.style.getPropertyValue("display"), "");

  // Real characterData mutation on badge: "New" -> "Sponsored" hides card
  badge._text = "Sponsored";
  env.deliverMutations([{ type: "characterData", target: { nodeType: 3, parentElement: badge } }]);
  env.flushTimers();
  assert.equal(card.style.getPropertyValue("display"), "none");

  // Reverting badge text back to "New" restores card
  badge._text = "New";
  env.deliverMutations([{ type: "characterData", target: { nodeType: 3, parentElement: badge } }]);
  env.flushTimers();
  assert.equal(card.style.getPropertyValue("display"), "");

  // Real attribute mutation changing card's computed style hides it, and reverting restores it
  card._computed["background-color"] = "rgb(255, 250, 230)";
  card.classList.add("promo-bg");
  env.deliverMutations([{ type: "attributes", target: card, attributeName: "class" }]);
  env.flushTimers();
  assert.equal(card.style.getPropertyValue("display"), "none");

  card._computed["background-color"] = "rgb(255, 255, 255)";
  card.classList.remove("promo-bg");
  env.deliverMutations([{ type: "attributes", target: card, attributeName: "class" }]);
  env.flushTimers();
  assert.equal(card.style.getPropertyValue("display"), "");
});

test("handles descendant-selector ancestor class removal and incremental childList appends accurately", () => {
  const env = createDomEnv();
  const { body, MockElement } = env;

  const feed = body.appendChild(new MockElement("main", { id: "feed" }));
  const box = feed.appendChild(new MockElement("div", { classes: ["ad-box"] }));
  const inner = box.appendChild(new MockElement("span", { classes: ["label"], text: "Ad" }));
  const existingCard = feed.appendChild(new MockElement("article", { classes: ["card"], computed: { "background-color": "rgb(255, 250, 230)" } }));

  env.installProcedural([
    {
      selector: [{ type: "css-selector", arg: "div.ad-box > span.label" }],
    },
    {
      selector: [
        { type: "css-selector", arg: "span.badge" },
        { type: "has-text", arg: "Sponsored" },
        { type: "upward", arg: "article.card" },
      ],
    },
    {
      selector: [
        { type: "css-selector", arg: "article.card" },
        { type: "matches-css", arg: "background-color: rgb(255, 250, 230)" },
      ],
    },
  ]);

  assert.equal(inner.style.getPropertyValue("display"), "none");
  assert.equal(existingCard.style.getPropertyValue("display"), "none");

  // Removing .ad-box from ancestor must restore descendant span.label even though querySelector no longer finds it.
  box.classList.remove("ad-box");
  env.deliverMutations([{ type: "attributes", target: box, attributeName: "class" }]);
  env.flushTimers();
  assert.equal(inner.style.getPropertyValue("display"), "");

  // Pure childList append: new sponsored card is hidden, and if existingCard stops matching matches-css (e.g. :last-child), it is restored.
  existingCard._computed["background-color"] = "rgb(255, 255, 255)";
  const newCard = new MockElement("article", { classes: ["card"] });
  newCard.appendChild(new MockElement("span", { classes: ["badge"], text: "Sponsored" }));
  feed.appendChild(newCard);
  env.deliverMutations([{ type: "childList", target: feed, addedNodes: [newCard], removedNodes: [] }]);
  env.flushTimers();

  assert.equal(newCard.style.getPropertyValue("display"), "none");
  assert.equal(existingCard.style.getPropertyValue("display"), "");

  // Appending a Text node (nodeType === 3) inside an existing element triggers text rules.
  const lateCard = feed.appendChild(new MockElement("article", { classes: ["card"] }));
  const lateBadge = lateCard.appendChild(new MockElement("span", { classes: ["badge"], text: "" }));
  env.deliverMutations([{ type: "childList", target: feed, addedNodes: [lateCard], removedNodes: [] }]);
  env.flushTimers();
  assert.equal(lateCard.style.getPropertyValue("display"), "");

  lateBadge._text = "Sponsored";
  env.deliverMutations([{ type: "childList", target: lateBadge, addedNodes: [{ nodeType: 3 }], removedNodes: [] }]);
  env.flushTimers();
  assert.equal(lateCard.style.getPropertyValue("display"), "none");
});

test("accumulates mutations while hidden and flushes on visibilitychange", () => {
  const env = createDomEnv();
  const { body, MockElement } = env;

  const card = body.appendChild(new MockElement("article", { classes: ["card"] }));
  const badge = card.appendChild(new MockElement("span", { classes: ["badge"], text: "New" }));

  env.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "span.badge" },
        { type: "has-text", arg: "Sponsored" },
        { type: "upward", arg: "article.card" },
      ],
    },
  ]);

  env.setHidden(true);
  env.resetStats();

  badge._text = "Sponsored";
  env.deliverMutations([{ type: "characterData", target: { nodeType: 3, parentElement: badge } }]);
  assert.equal(env.stats.timersScheduled, 0);
  assert.equal(card.style.getPropertyValue("display"), "");

  env.setHidden(false);
  env.flushTimers();
  assert.equal(card.style.getPropertyValue("display"), "none");
});

test("remains valid after NNCoreHost CompactPageScript comment and whitespace stripping", () => {
  const env = createDomEnv({ source: compactPageScript(rawSource) });
  const { body, MockElement } = env;
  const ad = body.appendChild(new MockElement("div", { classes: ["ad"], text: "Sponsored" }));

  env.installProcedural([
    {
      selector: [
        { type: "css-selector", arg: "div.ad" },
        { type: "has-text", arg: "Sponsored" },
      ],
    },
  ]);

  assert.equal(ad.style.getPropertyValue("display"), "none");
});
