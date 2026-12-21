// The browser objects `bay exec` puts in scope, on the other side of Rust: Session, Tab, Element, Key and the
// helpers, talking to Bay through the CDP connection Rust keeps. Ported from apps/cli/src/browser.ts and
// src/browsing.ts; the run itself is assembled in engine.rs.
//
// Host calls, provided by engine.rs:
//   __bayCall(op, arg)  -> a JSON envelope {ok:true,value} | {ok:false,kind,error}
//   __bayNextEvent()    -> one CDP event, as JSON
//   __bayLog(level, text)
// Globals: __bayEndpoint, __bayRoot, __bayFilename, __bayHome.

const NOT_REACHABLE = 'Bay isn\'t running, or "Let the bay command control Bay" is off in Settings.';
const NO_PAGE_TAB = "the user isn't on a web page (New Tab or another Bay view); open one with new_tab(url) or pick one from tabs";
const NO_VISIBLE_TAB = "no web page is visible (New Tab, another Bay view, or a hidden window); open one with new_tab(url) or pick one from tabs";

class BayError extends Error {
  constructor(message) {
    super(message);
    this.name = new.target.name;
  }
}

class NoPageTab extends BayError {}
class ElementNotFound extends BayError {}
class WaitElementTimeout extends BayError {}
class WaitTimeout extends BayError {}
class PageLoadTimeout extends BayError {}
class NavigationError extends BayError {}
class ScriptEvaluationError extends BayError {}
class CdpError extends BayError {}
class ConnectionLost extends BayError {}
class EndpointError extends BayError {}
class BrowsingDataError extends BayError {}
// oxlint-disable-next-line no-unused-vars -- exposed to user snippets evaluated after the prelude
class ForbiddenCommand extends BayError {}

const messageOf = (error) => (error instanceof Error ? error.message || error.name : String(error));

async function call(op, arg) {
  let answer;
  try {
    answer = JSON.parse(await __bayCall(op, arg === undefined ? "" : JSON.stringify(arg)));
  } catch {
    answer = { ok: false, kind: "internal", error: "the bay command gave a malformed answer" };
  }
  if (answer.ok) return answer.value;
  const error = new Error(answer.error || "the bay command failed");
  error.kind = answer.kind || "internal";
  throw error;
}

// MARK: inspect

function inspect(value, depth = 0, seen = []) {
  if (value === null || value === undefined) return String(value);
  const type = typeof value;
  if (type === "string") return depth === 0 ? value : JSON.stringify(value);
  if (type === "number" || type === "boolean" || type === "bigint") return String(value);
  if (type === "symbol") return value.toString();
  if (type === "function") return value.name ? `[Function: ${value.name}]` : "[Function (anonymous)]";
  if (seen.includes(value)) return "[Circular]";
  if (depth > 4) return Array.isArray(value) ? "[Array]" : "[Object]";
  seen = seen.concat([value]);
  if (value instanceof Error) return value.stack || `${value.name}: ${value.message}`;
  if (Array.isArray(value)) {
    const items = value.slice(0, 100).map((item) => inspect(item, depth + 1, seen));
    return `[ ${items.join(", ")}${value.length > 100 ? `, … ${value.length - 100} more` : ""} ]`;
  }
  if (value instanceof Map) {
    const items = [...value.entries()].slice(0, 50).map(([k, v]) => `${inspect(k, depth + 1, seen)} => ${inspect(v, depth + 1, seen)}`);
    return `Map(${value.size}) { ${items.join(", ")} }`;
  }
  if (value instanceof Set) {
    const items = [...value].slice(0, 100).map((item) => inspect(item, depth + 1, seen));
    return `Set(${value.size}) { ${items.join(", ")} }`;
  }
  const ctor = value.constructor?.name;
  const name = ctor && ctor !== "Object" ? `${ctor} ` : "";
  const entries = Object.keys(value)
    .slice(0, 100)
    .map((key) => `${key}: ${inspect(value[key], depth + 1, seen)}`);
  return `${name}{ ${entries.join(", ")} }`;
}

// oxlint-disable-next-line no-unused-vars -- called from engine.rs after running the snippet
function bayText(value) {
  if (value === undefined || value === null) return null;
  return typeof value === "string" ? value : inspect(value, 0);
}

// oxlint-disable-next-line no-unused-vars -- called from engine.rs after running the snippet
function bayJson(value) {
  try {
    return JSON.stringify(value, (_, nested) => (typeof nested === "bigint" ? nested.toString() : nested), 2) ?? null;
  } catch {
    return null;
  }
}

// MARK: console

const logLine = (args) => args.map((arg) => (typeof arg === "string" ? arg : inspect(arg, 0))).join(" ");
const logOut =
  (level) =>
  (...args) =>
    __bayLog(level, logLine(args));
const noop = () => {};

// oxlint-disable-next-line no-unused-vars -- shadows global console for bay exec snippets
const console = {
  log: logOut("log"),
  info: logOut("info"),
  debug: logOut("debug"),
  warn: logOut("warn"),
  error: logOut("error"),
  trace: logOut("warn"),
  group: logOut("log"),
  groupCollapsed: logOut("log"),
  groupEnd: noop,
  table: (value) => __bayLog("log", inspect(value, 0)),
  dir: (value) => __bayLog("log", inspect(value, 0)),
  assert: (condition, ...args) => {
    if (!condition) __bayLog("error", `Assertion failed: ${logLine(args)}`);
  },
  time: noop,
  timeEnd: noop,
};

// MARK: events

const connections = new Set();
let pumping = false;

async function pumpEvents() {
  for (;;) {
    let event;
    try {
      event = JSON.parse(await __bayNextEvent());
    } catch {
      break;
    }
    if (event?.closed) {
      for (const cdp of connections) cdp.markClosed();
      break;
    }
    for (const cdp of connections) cdp.dispatch(event);
  }
}

class Cdp {
  constructor(endpoint) {
    this.endpoint = endpoint;
    this.listeners = new Set();
    this.closedFlag = false;
    this.closedWaiters = new Set();
    connections.add(this);
  }

  get closed() {
    return this.closedFlag;
  }

  async open() {
    try {
      await call("connect", { ws: this.endpoint.ws });
    } catch (error) {
      this.markClosed();
      throw new CdpError(messageOf(error));
    }
    if (!pumping) {
      pumping = true;
      void pumpEvents();
    }
  }

  addListener(listener) {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  whenClosed() {
    return this.closedFlag ? Promise.resolve() : new Promise((resolve) => this.closedWaiters.add(resolve));
  }

  async send(method, params = {}, session = undefined, timeoutMs = 15000) {
    if (this.closedFlag) throw new ConnectionLost("the connection closed");
    let answer;
    try {
      answer = await call("send", { method, params, session: session ?? null, timeoutMs });
    } catch (error) {
      if (error.kind === "lost") {
        this.markClosed();
        throw new ConnectionLost();
      }
      throw new CdpError(messageOf(error));
    }
    if (typeof answer?.error?.message === "string" && answer.error.message) throw new CdpError(answer.error.message);
    return answer?.result && typeof answer.result === "object" ? answer.result : {};
  }

  async close() {
    this.markClosed();
  }

  dispatch(message) {
    if (typeof message?.method !== "string") return;
    const params = message.params && typeof message.params === "object" ? message.params : {};
    const sessionId = typeof message.sessionId === "string" ? message.sessionId : undefined;
    // oxlint-disable-next-line unicorn/no-useless-spread -- snapshot subscribers so changes during delivery affect the next event
    for (const listener of [...this.listeners]) {
      try {
        listener(message.method, params, sessionId);
      } catch {}
    }
  }

  markClosed() {
    if (this.closedFlag) return;
    this.closedFlag = true;
    for (const waiter of this.closedWaiters) waiter();
    this.closedWaiters.clear();
  }
}

// MARK: session and tabs

const PAGE_SCHEMES = ["http:", "https:", "about:", "data:", "blob:"];
const PROBE_TIMEOUT = 2000;
const NAVIGATION_TIMEOUT = 30000;
const ELEMENT_POLL = 100;

const isPage = (target) => target.type === "page" && PAGE_SCHEMES.some((scheme) => target.url.startsWith(scheme));
const sleep = (ms) => (ms > 0 ? call("sleep", { ms }) : Promise.resolve());

function parseTarget(item) {
  if (!item || typeof item !== "object" || typeof item.targetId !== "string" || typeof item.type !== "string" || typeof item.url !== "string") return null;
  return { targetId: item.targetId, type: item.type, url: item.url, title: typeof item.title === "string" ? item.title : "" };
}

async function pollUntil(timeout, step, check, onTimeout) {
  for (const deadline = Date.now() + timeout; Date.now() < deadline; await sleep(step)) {
    const result = await check();
    if (result !== undefined) return result;
  }
  throw onTimeout();
}

async function saveCdpFile(tab, path, method, params, timeout, label) {
  const target = expandPath(path);
  await call("mkdirp", { path: dirname(target) });
  const { data } = await tab.send(method, params, timeout);
  if (typeof data !== "string") throw new CdpError(`${method} returned no ${label}`);
  await call("writeFile", { path: target, base64: data });
  return target;
}

class Session {
  constructor(endpoint) {
    this.endpoint = endpoint;
    this.cdp = new Cdp(endpoint);
    this.tabs = new Map();
    this.opened = [];
  }

  async connect() {
    try {
      await this.cdp.open();
      await this.cdp.send("Target.getTargets", {}, undefined, 10000);
    } catch (error) {
      await this.cdp.close();
      throw new EndpointError(this.unreachable(error));
    }
  }

  unreachable(error) {
    return this.endpoint.explicit ? `can't connect to ${this.endpoint.source} (${messageOf(error)})` : NOT_REACHABLE;
  }

  lost() {
    return this.endpoint.source;
  }

  async getTargets() {
    const { targetInfos } = await this.cdp.send("Target.getTargets");
    return Array.isArray(targetInfos) ? targetInfos.map(parseTarget).filter(Boolean) : [];
  }

  tabFor(targetId) {
    let tab = this.tabs.get(targetId);
    if (!tab) {
      tab = new Tab(this, targetId);
      this.tabs.set(targetId, tab);
    }
    return tab;
  }

  async pageTabs(active) {
    return (await this.getTargets())
      .filter((t) => isPage(t) && (t.url !== "about:blank" || active === undefined || t.targetId === active))
      .map((t) => this.tabFor(t.targetId));
  }

  async newTab(url = "about:blank", background = true) {
    const { targetId } = await this.cdp.send("Target.createTarget", { url: "about:blank", background });
    if (typeof targetId !== "string") throw new CdpError("Target.createTarget returned no targetId");
    const tab = this.tabFor(targetId);
    this.opened.push(tab);
    if (url && url !== "about:blank") await tab.goto(url);
    return tab;
  }

  async currentTab(tabs, active) {
    if (active !== undefined) return tabs.find((tab) => tab.targetId === active) || null;
    const probes = await Promise.all(tabs.map(async (tab) => ({ tab, ...(await tab.probe()) })));
    return (probes.find((p) => p.visible && p.focused) ?? probes.find((p) => p.visible))?.tab ?? null;
  }

  async activeTarget() {
    if (!this.endpoint.active) return undefined;
    try {
      const answer = await call("activeTarget", { url: this.endpoint.active });
      return answer?.known === true ? answer.targetId : undefined;
    } catch {
      return undefined;
    }
  }

  async close() {
    await this.cdp.close();
  }
}

class Tab {
  constructor(session, targetId) {
    this.session = session;
    this.targetId = targetId;
    this.sessionId = null;
    this.loaded = false;
    this.inputReady = null;
  }

  get cdp() {
    return this.session.cdp;
  }

  async attach() {
    if (this.sessionId) return this.sessionId;
    const { sessionId } = await this.cdp.send("Target.attachToTarget", { targetId: this.targetId, flatten: true });
    if (typeof sessionId !== "string") throw new CdpError("Target.attachToTarget returned no sessionId");
    this.sessionId = sessionId;
    return sessionId;
  }

  async send(method, params = {}, timeoutMs = 15000) {
    const session = await this.attach();
    if (method.startsWith("Input.")) await this.prepareInput(session);
    return this.cdp.send(method, params, session, timeoutMs);
  }

  prepareInput(session) {
    this.inputReady ??= (async () => {
      try {
        await this.cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true }, session);
      } catch {
        return;
      }
      for (const deadline = Date.now() + 2000; Date.now() < deadline; await sleep(25)) {
        const reply = await this.cdp.send("Runtime.evaluate", { expression: "document.visibilityState", returnByValue: true }, session).catch(() => null);
        if (!reply || reply.result?.value === "visible") return;
      }
    })();
    return this.inputReady;
  }

  async info() {
    try {
      return parseTarget((await this.cdp.send("Target.getTargetInfo", { targetId: this.targetId })).targetInfo);
    } catch {
      return null;
    }
  }

  async url() {
    return (await this.info())?.url || String(await this.evaluate("location.href"));
  }

  async title() {
    return String(await this.evaluate("document.title"));
  }

  async pageSource() {
    return String(await this.evaluate("document.documentElement ? document.documentElement.outerHTML : ''"));
  }

  async evaluate(expression, options = {}) {
    const reply = await this.send(
      "Runtime.evaluate",
      {
        expression,
        returnByValue: options.returnByValue ?? true,
        awaitPromise: options.awaitPromise ?? true,
        userGesture: false,
      },
      options.timeoutMs ?? 15000,
    );
    const details = reply.exceptionDetails;
    if (details && typeof details === "object") {
      const exc = details.exception && typeof details.exception === "object" ? details.exception : null;
      const text =
        (typeof exc?.description === "string" && exc.description) ||
        (typeof exc?.value === "string" && exc.value) ||
        (typeof details.text === "string" ? details.text : "the script threw");
      throw new ScriptEvaluationError(`JavaScript error: ${clip(text)}`);
    }
    return reply.result && typeof reply.result === "object" ? reply.result.value : undefined;
  }

  async probe() {
    try {
      const value = await this.evaluate("[document.visibilityState === 'visible', document.hasFocus()]", { timeoutMs: PROBE_TIMEOUT });
      return { visible: Boolean(value?.[0]), focused: Boolean(value?.[1]) };
    } catch {
      return { visible: false, focused: false };
    }
  }

  async goto(url, options = {}) {
    const timeout = options.timeout ?? NAVIGATION_TIMEOUT;
    const waitUntil = options.waitUntil || "load";
    this.loaded = false;
    await this.send("Page.enable", {});
    await this.send("Page.setLifecycleEventsEnabled", { enabled: true });
    const sessionId = await this.attach();
    const loaded = new Set();
    const remove = this.cdp.addListener((method, params, session) => {
      if (session === sessionId && method === "Page.lifecycleEvent" && params.name === "load") {
        loaded.add(JSON.stringify([params.frameId, params.loaderId]));
      }
    });
    try {
      const reply = await this.send("Page.navigate", { url }, Math.max(timeout, 15000));
      if (typeof reply.errorText === "string" && reply.errorText) throw new NavigationError(`couldn't open ${url}: ${reply.errorText}`);
      // A same-document navigation has no loader and needs no new document load.
      if (waitUntil === "none" || !reply.loaderId) return;
      if (!reply.frameId) throw new NavigationError("Page.navigate returned no frameId");
      const doc = JSON.stringify([reply.frameId, reply.loaderId]);
      await pollUntil(
        timeout,
        100,
        () => {
          if (loaded.has(doc)) {
            this.loaded = true;
            return true;
          }
          if (this.cdp.closed) throw new ConnectionLost();
        },
        () => new PageLoadTimeout(`${url} didn't finish loading in ${timeout / 1000}s`),
      );
    } finally {
      remove();
    }
  }

  async reload(options = {}) {
    await this.goto(await this.url(), options);
  }

  async activate() {
    await this.cdp.send("Target.activateTarget", { targetId: this.targetId });
  }

  async close() {
    try {
      await this.cdp.send("Target.closeTarget", { targetId: this.targetId });
    } catch {}
  }

  async expectNavigation(action, timeout = NAVIGATION_TIMEOUT) {
    await this.send("Page.enable", {});
    await this.send("Page.setLifecycleEventsEnabled", { enabled: true });
    const initial = (await this.send("Page.getFrameTree", {})).frameTree?.frame;
    if (!initial || typeof initial.id !== "string") throw new NavigationError("Page.getFrameTree returned no main frame");
    let loader = null;
    let sameDocument = false;
    const loaded = new Set();
    const sessionId = await this.attach();
    const remove = this.cdp.addListener((method, params, session) => {
      if (session !== sessionId) return;
      if (method === "Page.frameNavigated" && params.frame?.id === initial.id && params.frame.loaderId !== initial.loaderId) {
        loader = params.frame.loaderId;
        sameDocument = false;
      } else if (method === "Page.navigatedWithinDocument" && params.frameId === initial.id) {
        sameDocument = loader === null;
      } else if (method === "Page.lifecycleEvent" && params.frameId === initial.id && params.name === "load") {
        loaded.add(params.loaderId);
      }
    });
    try {
      await action();
      await pollUntil(
        timeout,
        100,
        () => {
          if (sameDocument || (loader && loaded.has(loader))) return true;
          if (this.cdp.closed) throw new ConnectionLost();
        },
        () => new WaitTimeout(`the page didn't finish navigating in ${timeout / 1000}s`),
      );
    } finally {
      remove();
    }
  }

  async waitForUrl(pattern, timeout = NAVIGATION_TIMEOUT) {
    return pollUntil(
      timeout,
      100,
      async () => {
        const url = await this.url();
        return wildcardMatch(pattern, url) ? url : undefined;
      },
      () => new WaitTimeout(`the page's URL didn't become ${pattern} in ${timeout / 1000}s`),
    );
  }

  async waitForScript(expression, timeout = 10000) {
    return pollUntil(
      timeout,
      100,
      async () => (await this.evaluate(expression)) || undefined,
      () => new WaitTimeout(`${expression} didn't become truthy in ${timeout / 1000}s`),
    );
  }

  async waitForNetworkIdle(options = {}) {
    const timeout = options.timeout ?? 15000;
    const idleFor = options.idle ?? 500;
    await this.send("Network.enable", {});
    let lastActivity = Date.now();
    const sessionId = await this.attach();
    const requests = new Set();
    const remove = this.cdp.addListener((method, params, session) => {
      if (session !== sessionId || typeof params.requestId !== "string") return;
      if (method === "Network.requestWillBeSent") {
        requests.add(params.requestId);
        lastActivity = Date.now();
      } else if (method === "Network.loadingFinished" || method === "Network.loadingFailed") {
        requests.delete(params.requestId);
        lastActivity = Date.now();
      }
    });
    try {
      await pollUntil(
        timeout,
        100,
        () => (requests.size === 0 && Date.now() - lastActivity >= idleFor ? true : undefined),
        () => new WaitTimeout(`the page wasn't quiet for ${idleFor}ms within ${timeout / 1000}s`),
      );
    } finally {
      remove();
    }
  }

  async _waitQuery(selector, options, check, empty) {
    const timeout = options.timeout ?? 0;
    const deadline = Date.now() + timeout;
    for (;;) {
      const found = await check();
      if (found) return found;
      if (Date.now() >= deadline) break;
      await sleep(ELEMENT_POLL);
    }
    if (options.raiseExc === false) return empty;
    throw timeout > 0 ? new WaitElementTimeout(`no element matched ${selector} in ${timeout / 1000}s`) : new ElementNotFound(`no element matched ${selector}`);
  }

  async query(selector, options = {}) {
    return this._waitQuery(selector, options, async () => ((await exists(this, selector, 0)) ? new Element(this, selector, 0) : null), null);
  }

  async queryAll(selector, options = {}) {
    return this._waitQuery(
      selector,
      options,
      async () => {
        const count = await countOf(this, selector);
        return count > 0 ? Array.from({ length: count }, (_, i) => new Element(this, selector, i)) : null;
      },
      [],
    );
  }

  async find(options = {}) {
    return this.query(selectorFor(options), options);
  }

  async findAll(options = {}) {
    return this.queryAll(selectorFor(options), options);
  }

  async click(selector, options = {}) {
    await (await this.query(selector, options)).click();
  }

  async type(selector, text, options = {}) {
    await (await this.query(selector, options)).typeText(text);
  }

  async pressKey(key) {
    const named = KEYS.get(key.toLowerCase());
    if (!named) {
      if (key.length !== 1) throw new Error(`unknown key: ${key}`);
      await this.send("Input.dispatchKeyEvent", { type: "keyDown", text: key, key, unmodifiedText: key });
      await this.send("Input.dispatchKeyEvent", { type: "keyUp", key, unmodifiedText: key });
      return;
    }
    const base = { key: named.code, code: named.code, windowsVirtualKeyCode: named.keyCode, nativeVirtualKeyCode: named.keyCode };
    await this.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base });
    if (named.text) await this.send("Input.dispatchKeyEvent", { type: "char", text: named.text, ...base });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
  }

  async screenshot(path, options = {}) {
    const params = { format: "png" };
    if (options.fullPage) {
      const size = layoutSize((await this.send("Page.getLayoutMetrics")).cssContentSize);
      if (size?.width && size.height) {
        params.clip = { ...size, scale: 1 };
        params.captureBeyondViewport = true;
      }
    }
    return saveCdpFile(this, path, "Page.captureScreenshot", params, 30000, "image");
  }

  async pdf(path) {
    return saveCdpFile(this, path, "Page.printToPDF", { printBackground: true }, 60000, "document");
  }
}

class Element {
  constructor(tab, selector, index = 0) {
    this.tab = tab;
    this.selector = selector;
    this.index = index;
  }

  get ref() {
    return `(${matcher(this.selector)})[${this.index}]`;
  }

  async exists() {
    return exists(this.tab, this.selector, this.index);
  }

  async _rect() {
    const box = await this.tab.evaluate(`(() => {
      const el = ${this.ref};
      if (!el) return null;
      el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      const r = el.getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width, height: r.height };
    })()`);
    if (!box) throw new ElementNotFound(`no element matched ${this.selector}`);
    return box;
  }

  async click() {
    const box = await this._rect();
    const x = Math.round(box.x + box.width / 2);
    const y = Math.round(box.y + box.height / 2);
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) {
      await this.tab.send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: 1 });
    }
  }

  async text() {
    return String((await this.tab.evaluate(`(() => { const el = ${this.ref}; return el ? (el.innerText ?? el.textContent ?? "") : null; })()`)) ?? "");
  }

  async getAttribute(name) {
    return this.tab.evaluate(`(() => { const el = ${this.ref}; return el ? el.getAttribute(${JSON.stringify(name)}) : null; })()`);
  }

  async isVisible() {
    return Boolean(
      await this.tab.evaluate(`(() => {
        const el = ${this.ref};
        if (!el) return false;
        const r = el.getBoundingClientRect(), s = getComputedStyle(el);
        return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none" && Number(s.opacity) > 0;
      })()`),
    );
  }

  async waitUntil(options = {}) {
    const want = options.visible ?? true;
    const timeout = options.timeout ?? 10000;
    await pollUntil(
      timeout,
      ELEMENT_POLL,
      async () => ((await this.isVisible()) === want ? true : undefined),
      () => new WaitTimeout(`${this.selector} wasn't ${want ? "visible" : "hidden"} in ${timeout / 1000}s`),
    );
  }

  async focus() {
    await this.tab.evaluate(`(() => { const el = ${this.ref}; if (el) el.focus(); })()`);
  }

  async typeText(text) {
    const submit = text.endsWith("\r") || text.endsWith("\n");
    const body = submit ? text.slice(0, -1) : text;
    await this.focus();
    if (body) await this.tab.send("Input.insertText", { text: body });
    if (submit) await this.tab.pressKey("Enter");
  }

  async pressKey(key) {
    await this.focus();
    await this.tab.pressKey(key);
  }

  async screenshot(path) {
    const box = await this._rect();
    return saveCdpFile(this.tab, path, "Page.captureScreenshot", { format: "png", clip: { ...box, scale: 1 } }, 30000, "image");
  }
}

const KEY_SPECS = [
  ["ENTER", "Enter", 13, "\r"],
  ["TAB", "Tab", 9],
  ["ESCAPE", "Escape", 27],
  ["BACKSPACE", "Backspace", 8],
  ["DELETE", "Delete", 46],
  ["ARROW_LEFT", "ArrowLeft", 37],
  ["ARROW_UP", "ArrowUp", 38],
  ["ARROW_RIGHT", "ArrowRight", 39],
  ["ARROW_DOWN", "ArrowDown", 40],
  ["HOME", "Home", 36],
  ["END", "End", 35],
  ["PAGE_UP", "PageUp", 33],
  ["PAGE_DOWN", "PageDown", 34],
  ["SPACE", "Space", 32, " "],
];
const Key = Object.fromEntries(KEY_SPECS.map(([name, code]) => [name, code]));
const KEYS = new Map(KEY_SPECS.map(([, code, keyCode, text]) => [code.toLowerCase(), { code, keyCode, text }]));

const exists = async (tab, selector, index) => Boolean(await tab.evaluate(`Boolean((${matcher(selector)})[${index}])`));
const countOf = async (tab, selector) => Number(await tab.evaluate(`(${matcher(selector)}).length`)) || 0;

function matcher(selector) {
  const text = JSON.stringify(selector);
  if (selector.startsWith("/") || selector.startsWith("(")) {
    return `(() => { const found = document.evaluate(${text}, document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null); return Array.from({ length: found.snapshotLength }, (_, i) => found.snapshotItem(i)); })()`;
  }
  return `document.querySelectorAll(${text})`;
}

function selectorFor(options) {
  const { tagName, id, className, name, text: label, timeout: _t, raiseExc: _r, ...attributes } = options;
  if (id) return `#${cssEscape(id)}`;
  const tag = tagName || "*";
  if (label) return `//${tag}[contains(normalize-space(.), ${xpathLiteral(label)})]`;
  let selector = tag;
  if (className) selector += `.${cssEscape(className)}`;
  if (name) selector += `[name=${JSON.stringify(name)}]`;
  for (const [key, value] of Object.entries(attributes)) {
    if (value === undefined || key === "timeout" || key === "raiseExc") continue;
    const attribute = key.replace(/_/g, "-").replace(/[A-Z]/g, (char) => `-${char.toLowerCase()}`);
    selector += `[${attribute}=${JSON.stringify(String(value))}]`;
  }
  return selector;
}

const cssEscape = (value) => value.replace(/[^a-zA-Z0-9_-]/g, (char) => `\\${char}`);

function xpathLiteral(value) {
  if (!value.includes("'")) return `'${value}'`;
  if (!value.includes('"')) return `"${value}"`;
  return `concat(${value
    .split("'")
    .map((part) => `'${part}'`)
    .join(`, "'", `)})`;
}

const expandPath = (path) => (path === "~" ? __bayHome : path.startsWith("~/") ? `${__bayHome}/${path.slice(2)}` : path);

function dirname(path) {
  const index = path.lastIndexOf("/");
  return index <= 0 ? (index === 0 ? "/" : ".") : path.slice(0, index);
}

const clip = (text, max = 2000) => (text.length <= max ? text : `${text.slice(0, max)}… (${text.length - max} more characters)`);

function wildcardMatch(pattern, value) {
  const regex = pattern
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*/g, "[\\s\\S]*")
    .replace(/\?/g, "[\\s\\S]");
  return new RegExp(`^${regex}$`).test(value);
}

function layoutSize(value) {
  if (!value || typeof value !== "object" || typeof value.width !== "number" || typeof value.height !== "number") return undefined;
  return { x: typeof value.x === "number" ? value.x : 0, y: typeof value.y === "number" ? value.y : 0, width: value.width, height: value.height };
}

// The snake_case names the skill documents.
Object.assign(Tab.prototype, {
  current_url: Tab.prototype.url,
  page_source: Tab.prototype.pageSource,
  take_screenshot(path, options = {}) {
    return this.screenshot(path, { fullPage: options.fullPage ?? options.beyond_viewport });
  },
  print_to_pdf: Tab.prototype.pdf,
  go_to: Tab.prototype.goto,
  wait_for_url: Tab.prototype.waitForUrl,
  wait_for_script: Tab.prototype.waitForScript,
  wait_for_network_idle: Tab.prototype.waitForNetworkIdle,
});

Object.assign(Element.prototype, {
  type_text: Element.prototype.typeText,
  get_attribute: Element.prototype.getAttribute,
  is_visible: Element.prototype.isVisible,
  wait_until(options = {}) {
    return this.waitUntil({ visible: options.visible ?? options.is_visible, timeout: options.timeout });
  },
  take_screenshot: Element.prototype.screenshot,
});

function createNoTab(message = NO_PAGE_TAB) {
  return new Proxy(
    {},
    {
      get(_, prop) {
        if (prop === Symbol.toPrimitive || prop === "valueOf") return () => false;
        if (prop === "toString") return () => "<no web page tab>";
        if (prop === "then") return undefined;
        throw new NoPageTab(message);
      },
    },
  );
}

function buildNamespace(session, filename, root, current, pageTabs) {
  const tabs = [...pageTabs];
  const newTab = async (url = "about:blank", background = true) => {
    const tab = await session.newTab(url, background);
    tabs.push(tab);
    return tab;
  };
  const js = async (expression, tab) => {
    const target = tab ?? (namespace.tab instanceof Tab ? namespace.tab : session.opened.at(-1));
    if (!target) throw new NoPageTab(NO_PAGE_TAB);
    return target.evaluate(expression);
  };
  const namespace = {
    __filename: filename,
    browser: session,
    session,
    tabs,
    newTab,
    new_tab: newTab,
    js,
    pinned: async () => call("pinned", { root }),
    history: async (options = {}) => call("history", { root, options: { ...options, space: options.space ?? options.profile } }),
    Key,
    Tab,
    NoPageTab,
    ElementNotFound,
    WaitElementTimeout,
    WaitTimeout,
    PageLoadTimeout,
    NavigationError,
    ScriptEvaluationError,
    BrowsingDataError,
    tab: current ?? createNoTab(NO_VISIBLE_TAB),
  };
  return namespace;
}

// Connects and assembles the scope. Called once before the user's code.
// oxlint-disable-next-line no-unused-vars -- called from engine.rs before running the snippet
async function __bayPrepare() {
  const session = new Session(__bayEndpoint);
  await session.connect();
  const active = await session.activeTarget();
  const pageTabs = await session.pageTabs(active);
  const current = await session.currentTab(pageTabs, active);
  globalThis.__bayScope = buildNamespace(session, __bayFilename, __bayRoot, current, pageTabs);
}
