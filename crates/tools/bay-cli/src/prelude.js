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

function parseAnswer(raw) {
  try {
    return JSON.parse(raw);
  } catch {
    return { ok: false, kind: "internal", error: "the bay command gave a malformed answer" };
  }
}

async function call(op, arg) {
  const answer = parseAnswer(await __bayCall(op, arg === undefined ? "" : JSON.stringify(arg)));

  if (answer.ok) return answer.value;

  const error = new Error(answer.error || "the bay command failed");
  error.kind = answer.kind || "internal";
  throw error;
}

// MARK: inspect

/** An error with its message: QuickJS keeps only the place it was thrown in `stack`. */
function bayErrorText(error) {
  if (!(error instanceof Error)) return String(error);
  return `${error.name}: ${error.message}\n${error.stack || ""}`.trimEnd();
}

function inspect(value, depth = 0, seen = []) {
  if (value === null) return "null";

  if (value === undefined) return "undefined";

  const type = typeof value;

  if (type === "string") return depth === 0 ? value : JSON.stringify(value);

  if (type === "number" || type === "boolean" || type === "bigint") return String(value);

  if (type === "symbol") return value.toString();

  if (type === "function") return value.name ? `[Function: ${value.name}]` : "[Function (anonymous)]";

  if (seen.includes(value)) return "[Circular]";

  if (depth > 4) return Array.isArray(value) ? "[Array]" : "[Object]";

  seen = seen.concat([value]);

  if (value instanceof Error) return bayErrorText(value);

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

  const name = value.constructor && value.constructor.name && value.constructor.name !== "Object" ? value.constructor.name : "";
  const keys = Object.keys(value).slice(0, 100);
  const entries = keys.map((key) => `${key}: ${inspect(value[key], depth + 1, seen)}`);
  const body = entries.length ? entries.join(", ") : "";

  return `${name ? `${name} ` : ""}{ ${body} }`;
}

// oxlint-disable-next-line no-unused-vars -- called from engine.rs after running the snippet
function bayText(value) {
  if (value === undefined || value === null) return null;

  if (typeof value === "string") return value;

  return inspect(value, 0);
}

// oxlint-disable-next-line no-unused-vars -- called from engine.rs after running the snippet
function bayJson(value) {
  try {
    const text = JSON.stringify(value, (_, nested) => (typeof nested === "bigint" ? nested.toString() : nested), 2);

    return text === undefined ? null : text;
  } catch {
    return null;
  }
}

// MARK: console

function logLine(args) {
  return args.map((arg) => (typeof arg === "string" ? arg : inspect(arg, 0))).join(" ");
}

// oxlint-disable-next-line no-unused-vars -- shadows global console for bay exec snippets
const console = {
  log: (...args) => __bayLog("log", logLine(args)),
  info: (...args) => __bayLog("info", logLine(args)),
  debug: (...args) => __bayLog("debug", logLine(args)),
  warn: (...args) => __bayLog("warn", logLine(args)),
  error: (...args) => __bayLog("error", logLine(args)),
  trace: (...args) => __bayLog("warn", logLine(args)),
  group: (...args) => __bayLog("log", logLine(args)),
  groupCollapsed: (...args) => __bayLog("log", logLine(args)),
  groupEnd: () => {},
  table: (value) => __bayLog("log", inspect(value, 0)),
  dir: (value) => __bayLog("log", inspect(value, 0)),
  assert: (condition, ...args) => {
    if (!condition) __bayLog("error", `Assertion failed: ${logLine(args)}`);
  },
  time: () => {},
  timeEnd: () => {},
};

// MARK: events

const connections = new Set();
let pumping = false;

// The connection's events, from the moment it is open: one pump per run.
async function pumpEvents() {
  for (;;) {
    let raw;

    try {
      raw = await __bayNextEvent();
    } catch {
      break;
    }

    let event;

    try {
      event = JSON.parse(raw);
    } catch {
      continue;
    }

    if (event && event.closed) {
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
    if (this.closedFlag) return Promise.resolve();

    return new Promise((resolve) => this.closedWaiters.add(resolve));
  }

  async send(method, params = {}, session = undefined, timeoutMs = 15000) {
    if (this.closedFlag) throw new ConnectionLost("the connection closed");

    let answer;

    try {
      answer = await call("send", { method, params, session: session === undefined ? null : session, timeoutMs });
    } catch (error) {
      if (error.kind === "lost") {
        this.markClosed();
        throw new ConnectionLost();
      }

      throw new CdpError(messageOf(error));
    }

    const failure = answer && answer.error;

    if (failure && typeof failure === "object" && typeof failure.message === "string" && failure.message) {
      throw new CdpError(failure.message);
    }

    const result = answer && answer.result;

    return result && typeof result === "object" ? result : {};
  }

  async close() {
    this.markClosed();
  }

  dispatch(message) {
    const method = message.method;

    if (typeof method !== "string") return;

    const params = message.params && typeof message.params === "object" ? message.params : {};
    const sessionId = typeof message.sessionId === "string" ? message.sessionId : undefined;

    // oxlint-disable-next-line unicorn/no-useless-spread -- snapshot subscribers so changes during delivery affect the next event
    for (const listener of [...this.listeners]) {
      try {
        listener(method, params, sessionId);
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
    if (!this.endpoint.explicit) return NOT_REACHABLE;

    return `can't connect to ${this.endpoint.source} (${messageOf(error)})`;
  }

  lost() {
    return this.endpoint.source;
  }

  async getTargets() {
    const reply = await this.cdp.send("Target.getTargets");
    const list = reply.targetInfos;

    if (!Array.isArray(list)) return [];

    return list.flatMap((item) => {
      if (!item || typeof item !== "object") return [];

      const targetId = item.targetId;

      if (typeof targetId !== "string" || typeof item.type !== "string" || typeof item.url !== "string") return [];

      return [{ targetId, type: item.type, url: item.url, title: typeof item.title === "string" ? item.title : "" }];
    });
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
    const targets = (await this.getTargets()).filter(isPage);

    return targets
      .filter((target) => target.url !== "about:blank" || active === undefined || target.targetId === active)
      .map((target) => this.tabFor(target.targetId));
  }

  async newTab(url = "about:blank", background = true) {
    const reply = await this.cdp.send("Target.createTarget", { url: "about:blank", background });
    const targetId = reply.targetId;

    if (typeof targetId !== "string") throw new CdpError("Target.createTarget returned no targetId");

    const tab = this.tabFor(targetId);
    this.opened.push(tab);

    if (url && url !== "about:blank") await tab.goto(url);

    return tab;
  }

  async currentTab(tabs, active) {
    if (active !== undefined) return tabs.find((tab) => tab.targetId === active) || null;

    const probes = await Promise.all(tabs.map(async (tab) => ({ tab, ...(await tab.probe()) })));
    const focused = probes.find((probe) => probe.visible && probe.focused);

    if (focused) return focused.tab;

    const visible = probes.find((probe) => probe.visible);

    return visible ? visible.tab : null;
  }

  async activeTarget() {
    const url = this.endpoint.active;

    if (!url) return undefined;

    try {
      const answer = await call("activeTarget", { url });

      if (!answer || answer.known !== true) return undefined;

      return answer.targetId;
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

    const reply = await this.cdp.send("Target.attachToTarget", { targetId: this.targetId, flatten: true });
    const sessionId = reply.sessionId;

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
    this.inputReady ??= this.cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true }, session).catch(() => {});

    return this.inputReady;
  }

  async info() {
    try {
      const reply = await this.cdp.send("Target.getTargetInfo", { targetId: this.targetId });
      const info = reply.targetInfo;

      if (!info || typeof info !== "object" || typeof info.targetId !== "string" || typeof info.type !== "string" || typeof info.url !== "string") return null;

      return { targetId: info.targetId, type: info.type, url: info.url, title: typeof info.title === "string" ? info.title : "" };
    } catch {
      return null;
    }
  }

  async url() {
    const info = await this.info();

    if (info && info.url) return info.url;

    return String(await this.evaluate("location.href"));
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
      options.timeoutMs === undefined ? 15000 : options.timeoutMs,
    );

    const details = reply.exceptionDetails;

    if (details && typeof details === "object") {
      const exception = details.exception && typeof details.exception === "object" ? details.exception : null;
      const description = exception ? exception.description : undefined;
      const exceptionValue = exception ? exception.value : undefined;
      const detailText = details.text;

      const text =
        (typeof description === "string" && description) ||
        (typeof exceptionValue === "string" && exceptionValue) ||
        (typeof detailText === "string" ? detailText : "the script threw");

      throw new ScriptEvaluationError(`JavaScript error: ${clip(text)}`);
    }

    const remote = reply.result;

    if (!remote || typeof remote !== "object") return undefined;

    return remote.value;
  }

  async probe() {
    try {
      const value = await this.evaluate("[document.visibilityState === 'visible', document.hasFocus()]", { timeoutMs: PROBE_TIMEOUT });

      return { visible: Boolean(value && value[0]), focused: Boolean(value && value[1]) };
    } catch {
      return { visible: false, focused: false };
    }
  }

  async goto(url, options = {}) {
    const timeout = options.timeout === undefined ? NAVIGATION_TIMEOUT : options.timeout;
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
      const errorText = reply.errorText;

      if (typeof errorText === "string" && errorText) throw new NavigationError(`couldn't open ${url}: ${errorText}`);

      // A same-document navigation has no loader and needs no new document load.
      if (waitUntil === "none" || !reply.loaderId) return;
      if (!reply.frameId) throw new NavigationError("Page.navigate returned no frameId");

      const deadline = Date.now() + timeout;
      const document = JSON.stringify([reply.frameId, reply.loaderId]);

      while (Date.now() < deadline) {
        if (loaded.has(document)) {
          this.loaded = true;
          return;
        }
        if (this.cdp.closed) throw new ConnectionLost();

        await sleep(100);
      }

      throw new PageLoadTimeout(`${url} didn't finish loading in ${timeout / 1000}s`);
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
      const deadline = Date.now() + timeout;

      while (Date.now() < deadline) {
        if (sameDocument || (loader && loaded.has(loader))) return;
        if (this.cdp.closed) throw new ConnectionLost();

        await sleep(100);
      }

      throw new WaitTimeout(`the page didn't finish navigating in ${timeout / 1000}s`);
    } finally {
      remove();
    }
  }

  async waitForUrl(pattern, timeout = NAVIGATION_TIMEOUT) {
    const deadline = Date.now() + timeout;

    while (Date.now() < deadline) {
      const url = await this.url();

      if (wildcardMatch(pattern, url)) return url;

      await sleep(100);
    }

    throw new WaitTimeout(`the page's URL didn't become ${pattern} in ${timeout / 1000}s`);
  }

  async waitForScript(expression, timeout = 10000) {
    const deadline = Date.now() + timeout;

    while (Date.now() < deadline) {
      const value = await this.evaluate(expression);

      if (value) return value;

      await sleep(100);
    }

    throw new WaitTimeout(`${expression} didn't become truthy in ${timeout / 1000}s`);
  }

  async waitForNetworkIdle(options = {}) {
    const timeout = options.timeout === undefined ? 15000 : options.timeout;
    const idleFor = options.idle === undefined ? 500 : options.idle;
    await this.send("Network.enable", {});
    let inFlight = 0;
    let lastActivity = Date.now();
    const sessionId = await this.attach();
    const requests = new Set();

    const remove = this.cdp.addListener((method, params, session) => {
      const requestId = params.requestId;

      if (session !== sessionId || typeof requestId !== "string") return;

      if (method === "Network.requestWillBeSent") {
        requests.add(requestId);
        inFlight = requests.size;
        lastActivity = Date.now();
      } else if (method === "Network.loadingFinished" || method === "Network.loadingFailed") {
        requests.delete(requestId);
        inFlight = requests.size;
        lastActivity = Date.now();
      }
    });

    try {
      const deadline = Date.now() + timeout;

      while (Date.now() < deadline) {
        if (inFlight === 0 && Date.now() - lastActivity >= idleFor) return;

        await sleep(100);
      }

      throw new WaitTimeout(`the page wasn't quiet for ${idleFor}ms within ${timeout / 1000}s`);
    } finally {
      remove();
    }
  }

  async query(selector, options = {}) {
    const timeout = options.timeout === undefined ? 0 : options.timeout;
    const raise = options.raiseExc === undefined ? true : options.raiseExc;
    const deadline = Date.now() + timeout;

    for (;;) {
      if (await exists(this, selector, 0)) return new Element(this, selector, 0);

      if (Date.now() >= deadline) break;

      await sleep(ELEMENT_POLL);
    }

    if (!raise) return null;

    if (timeout > 0) throw new WaitElementTimeout(`no element matched ${selector} in ${timeout / 1000}s`);

    throw new ElementNotFound(`no element matched ${selector}`);
  }

  async queryAll(selector, options = {}) {
    const timeout = options.timeout === undefined ? 0 : options.timeout;
    const deadline = Date.now() + timeout;

    for (;;) {
      const count = await countOf(this, selector);

      if (count > 0) return Array.from({ length: count }, (_, index) => new Element(this, selector, index));

      if (Date.now() >= deadline) break;

      await sleep(ELEMENT_POLL);
    }

    if (options.raiseExc === false) return [];

    if (timeout > 0) throw new WaitElementTimeout(`no element matched ${selector} in ${timeout / 1000}s`);

    throw new ElementNotFound(`no element matched ${selector}`);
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
    const target = expandPath(path);
    await call("mkdirp", { path: dirname(target) });

    const params = { format: "png" };

    if (options.fullPage) {
      const metrics = await this.send("Page.getLayoutMetrics");
      const size = layoutSize(metrics.cssContentSize);

      if (size && size.width && size.height) {
        params.clip = { ...size, scale: 1 };
        params.captureBeyondViewport = true;
      }
    }

    const reply = await this.send("Page.captureScreenshot", params, 30000);
    const data = reply.data;

    if (typeof data !== "string") throw new CdpError("Page.captureScreenshot returned no image");

    await call("writeFile", { path: target, base64: data });

    return target;
  }

  async pdf(path) {
    const target = expandPath(path);
    await call("mkdirp", { path: dirname(target) });

    const reply = await this.send("Page.printToPDF", { printBackground: true }, 60000);
    const data = reply.data;

    if (typeof data !== "string") throw new CdpError("Page.printToPDF returned no document");

    await call("writeFile", { path: target, base64: data });

    return target;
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

  async click() {
    const box = await this.tab.evaluate(`(() => {
      const el = ${this.ref};
      if (!el) return null;
      el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      const rect = el.getBoundingClientRect();
      return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2, width: rect.width, height: rect.height };
    })()`);

    if (!box) throw new ElementNotFound(`no element matched ${this.selector}`);

    const x = Math.round(box.x);
    const y = Math.round(box.y);

    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) {
      await this.tab.send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: 1 });
    }
  }

  async text() {
    const value = await this.tab.evaluate(`(() => { const el = ${this.ref}; return el ? (el.innerText ?? el.textContent ?? "") : null; })()`);

    return String(value ?? "");
  }

  async getAttribute(name) {
    return this.tab.evaluate(`(() => { const el = ${this.ref}; return el ? el.getAttribute(${JSON.stringify(name)}) : null; })()`);
  }

  async isVisible() {
    return Boolean(
      await this.tab.evaluate(`(() => {
        const el = ${this.ref};
        if (!el) return false;
        const rect = el.getBoundingClientRect();
        const style = getComputedStyle(el);
        return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden" && style.display !== "none" && Number(style.opacity) > 0;
      })()`),
    );
  }

  async waitUntil(options = {}) {
    const want = options.visible ?? true;
    const timeout = options.timeout === undefined ? 10000 : options.timeout;
    const deadline = Date.now() + timeout;

    while (Date.now() < deadline) {
      if ((await this.isVisible()) === want) return;

      await sleep(ELEMENT_POLL);
    }

    throw new WaitTimeout(`${this.selector} wasn't ${want ? "visible" : "hidden"} in ${timeout / 1000}s`);
  }

  async focus() {
    const focused = await this.tab.evaluate(`(() => {
      const el = ${this.ref};
      if (!el?.isConnected || el.matches(":disabled")) return false;
      el.focus();
      return el.isConnected && !el.matches(":disabled") && el.getRootNode().activeElement === el;
    })()`);
    if (!focused) throw new ElementNotFound(`couldn't focus ${this.selector}`);
  }

  async typeText(text) {
    const { body, submit } = splitEnter(text);
    await this.focus();

    if (body) await this.tab.send("Input.insertText", { text: body });

    if (submit) await this.tab.pressKey("Enter");
  }

  async pressKey(key) {
    await this.focus();
    await this.tab.pressKey(key);
  }

  async screenshot(path) {
    const target = expandPath(path);
    await call("mkdirp", { path: dirname(target) });

    const box = await this.tab.evaluate(`(() => {
      const el = ${this.ref};
      if (!el) return null;
      el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      const rect = el.getBoundingClientRect();
      return { x: rect.x, y: rect.y, width: rect.width, height: rect.height };
    })()`);

    if (!box) throw new ElementNotFound(`no element matched ${this.selector}`);

    const reply = await this.tab.send("Page.captureScreenshot", { format: "png", clip: { ...box, scale: 1 } }, 30000);
    const data = reply.data;

    if (typeof data !== "string") throw new CdpError("Page.captureScreenshot returned no image");

    await call("writeFile", { path: target, base64: data });

    return target;
  }
}

const Key = {
  ENTER: "Enter",
  TAB: "Tab",
  ESCAPE: "Escape",
  BACKSPACE: "Backspace",
  DELETE: "Delete",
  ARROW_LEFT: "ArrowLeft",
  ARROW_UP: "ArrowUp",
  ARROW_RIGHT: "ArrowRight",
  ARROW_DOWN: "ArrowDown",
  HOME: "Home",
  END: "End",
  PAGE_UP: "PageUp",
  PAGE_DOWN: "PageDown",
  SPACE: "Space",
};

const KEYS = new Map([
  ["enter", { code: "Enter", keyCode: 13, text: "\r" }],
  ["tab", { code: "Tab", keyCode: 9 }],
  ["escape", { code: "Escape", keyCode: 27 }],
  ["backspace", { code: "Backspace", keyCode: 8 }],
  ["delete", { code: "Delete", keyCode: 46 }],
  ["arrowleft", { code: "ArrowLeft", keyCode: 37 }],
  ["arrowup", { code: "ArrowUp", keyCode: 38 }],
  ["arrowright", { code: "ArrowRight", keyCode: 39 }],
  ["arrowdown", { code: "ArrowDown", keyCode: 40 }],
  ["home", { code: "Home", keyCode: 36 }],
  ["end", { code: "End", keyCode: 35 }],
  ["pageup", { code: "PageUp", keyCode: 33 }],
  ["pagedown", { code: "PageDown", keyCode: 34 }],
  ["space", { code: "Space", keyCode: 32, text: " " }],
]);

async function exists(tab, selector, index) {
  return Boolean(await tab.evaluate(`(() => { const el = (${matcher(selector)})[${index}]; return !!el; })()`));
}

async function countOf(tab, selector) {
  return Number(await tab.evaluate(`(${matcher(selector)}).length`)) || 0;
}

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

  if (label) return `//${tag === "*" ? "*" : tag}[contains(normalize-space(.), ${xpathLiteral(label)})]`;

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

function cssEscape(value) {
  // QuickJS has no CSS global. Follow CSSOM's identifier serialization.
  const text = String(value);
  return Array.from(text, (char, index) => {
    const code = char.codePointAt(0);
    if (code === 0) return "\uFFFD";
    if (code < 32 || code === 127 || (/[0-9]/.test(char) && (index === 0 || (index === 1 && text[0] === "-")))) {
      return `\\${code.toString(16)} `;
    }
    if (char === "-" && text.length === 1) return "\\-";
    return code >= 128 || /[a-zA-Z0-9_-]/.test(char) ? char : `\\${char}`;
  }).join("");
}

function xpathLiteral(value) {
  if (!value.includes("'")) return `'${value}'`;

  if (!value.includes('"')) return `"${value}"`;

  return `concat(${value
    .split("'")
    .map((part) => `'${part}'`)
    .join(`, "'", `)})`;
}

function splitEnter(text) {
  const submit = text.endsWith("\r") || text.endsWith("\n");

  return { body: submit ? text.slice(0, -1) : text, submit };
}

function expandPath(path) {
  if (path === "~") return __bayHome;

  if (path.startsWith("~/")) return `${__bayHome}/${path.slice(2)}`;

  return path;
}

function dirname(path) {
  const index = path.lastIndexOf("/");

  if (index <= 0) return index === 0 ? "/" : ".";

  return path.slice(0, index);
}

function clip(text, max = 2000) {
  return text.length <= max ? text : `${text.slice(0, max)}… (${text.length - max} more characters)`;
}

function wildcardMatch(pattern, value) {
  let p = 0;
  let s = 0;
  let star = -1;
  let mark = 0;

  while (s < value.length) {
    if (p < pattern.length && (pattern[p] === value[s] || pattern[p] === "?")) {
      p += 1;
      s += 1;
    } else if (p < pattern.length && pattern[p] === "*") {
      star = p;
      mark = s;
      p += 1;
    } else if (star >= 0) {
      p = star + 1;
      mark += 1;
      s = mark;
    } else {
      return false;
    }
  }

  while (p < pattern.length && pattern[p] === "*") p += 1;

  return p === pattern.length;
}

function layoutSize(value) {
  if (!value || typeof value !== "object" || typeof value.width !== "number" || typeof value.height !== "number") return undefined;

  return { x: typeof value.x === "number" ? value.x : 0, y: typeof value.y === "number" ? value.y : 0, width: value.width, height: value.height };
}

// The snake_case names the skill documents.
Object.assign(Tab.prototype, {
  current_url() {
    return this.url();
  },
  page_source() {
    return this.pageSource();
  },
  take_screenshot(path, options = {}) {
    return this.screenshot(path, { fullPage: options.fullPage ?? options.beyond_viewport });
  },
  print_to_pdf(path) {
    return this.pdf(path);
  },
  go_to(url, options) {
    return this.goto(url, options);
  },
  wait_for_url(pattern, timeout) {
    return this.waitForUrl(pattern, timeout);
  },
  wait_for_script(expression, timeout) {
    return this.waitForScript(expression, timeout);
  },
  wait_for_network_idle(options) {
    return this.waitForNetworkIdle(options);
  },
});

Object.assign(Element.prototype, {
  type_text(text) {
    return this.typeText(text);
  },
  get_attribute(name) {
    return this.getAttribute(name);
  },
  is_visible() {
    return this.isVisible();
  },
  wait_until(options = {}) {
    return this.waitUntil({ visible: options.visible ?? options.is_visible, timeout: options.timeout });
  },
  take_screenshot(path) {
    return this.screenshot(path);
  },
});

function createNoTab(message = NO_PAGE_TAB) {
  return new Proxy(
    {},
    {
      get(_, prop) {
        if (prop === Symbol.toPrimitive) return () => false;

        if (prop === "toString") return () => "<no web page tab>";

        if (prop === "valueOf") return () => false;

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

  const pinned = async () => call("pinned", { root });

  const history = async (options = {}) => call("history", { root, options: { ...options, space: options.space ?? options.profile } });

  const namespace = {
    __filename: filename,
    browser: session,
    session,
    tabs,
    newTab,
    new_tab: newTab,
    js,
    pinned,
    history,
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
async function __bayPrepare() {
  const session = new Session(__bayEndpoint);
  await session.connect();
  const active = await session.activeTarget();
  const pageTabs = await session.pageTabs(active);
  const current = await session.currentTab(pageTabs, active);
  globalThis.__bayScope = buildNamespace(session, __bayFilename, __bayRoot, current, pageTabs);
}
