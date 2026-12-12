// Installed before the module runs. Keep the raw transport and dispatcher out of globalThis.
// The parent rechecks every request against the live generation, grant and invocation.
Object.freeze((exchange, write) => {
  "use strict";
  const { parse, stringify } = JSON;
  const { freeze } = Object;

  function request(method, args) {
    const reply = parse(exchange(method, stringify(args)));
    if (Object.hasOwn(reply, "error")) throw new Error(reply.error);
    return reply.ok;
  }

  const log = (...args) => write(args.map(String).join(" "));
  Object.defineProperty(globalThis, "console", { value: freeze({ log, info: log, warn: log, error: log }) });

  const handlers = {
    command: new Map(),
    source: new Map(),
    item: new Map(),
    hook: new Map(),
    tool: new Map(),
  };
  const events = new Map();
  const settings = new Set();

  function validate(name, handler) {
    if (typeof name !== "string" || !name || name.length > 256) throw new TypeError("Invalid handler name");
    if (typeof handler !== "function") throw new TypeError("Expected a function");
  }

  const register = (map, method) => (name, handler) => {
    validate(name, handler);
    if (method && !map.has(name)) request(method, { name });
    map.set(name, handler);
    return () => {
      if (map.get(name) === handler) map.delete(name);
    };
  };

  function listen(listeners, handler) {
    listeners.add(handler);
    return () => {
      listeners.delete(handler);
    };
  }

  // Each resource group exposes only this fixed set of wire methods. Handles are
  // local to the current plugin instance and the parent checks every operation.
  function resource(group, methods, listeners = {}) {
    for (const method of methods) {
      const wireName = `${group}.${method}`;
      listeners[method] = async (options = {}) => request(wireName, options);
    }
    return freeze(listeners);
  }

  const localEvents = new Map();
  function localListener(name) {
    const handlers = new Set();
    localEvents.set(name, handlers);
    return (handler) => {
      validate(name, handler);
      return listen(handlers, handler);
    };
  }

  // Native TSX uses the classic factory. Components produce descriptions only.
  // The parent validates the entire view and retains no JavaScript references.
  function element(type, props, ...children) {
    const { children: supplied, ...attributes } = props ?? {};
    const items = (children.length ? children : [supplied]).flat(16).filter((child) => child != null && typeof child !== "boolean");
    if (typeof type === "function") return type(items.length ? { ...attributes, children: items } : attributes);
    const node = { ...attributes, type };
    if (["column", "row", "list"].includes(type)) {
      node.children = items;
    } else if (items.length) {
      if (!["text", "markdown", "button"].includes(type) || items.some((item) => !["number", "string"].includes(typeof item))) {
        throw new TypeError("Invalid children for " + type);
      }
      const field = type === "button" ? "label" : "text";
      if (node[field] !== undefined) throw new TypeError("Use children or " + field);
      node[field] = items.join("");
    }
    return node;
  }

  const mounted = new Map();
  // A window can close without an explicit unmount from the plugin.
  const onDisposed = localListener("ui.disposed");
  onDisposed(({ windowId, slot }) => {
    mounted.delete(stringify([windowId, slot]));
  });
  let nextAction = 0;
  async function mount({ slot, windowId, mode, view }) {
    const actions = new Map();
    function encode(node) {
      const result = { ...node };
      if (result.action !== undefined) {
        if (typeof result.action !== "function") throw new TypeError("Expected an action handler");
        const id = "v" + ++nextAction;
        actions.set(id, result.action);
        result.action = id;
      }
      if (Array.isArray(result.children)) result.children = result.children.map(encode);
      return result;
    }
    // Keep the previous handlers if the host rejects a replacement. Never
    // reuse an action ID, including for a new node with the same layout key.
    const owner = request("ui.mount", { version: 1, windowId, slot, mode, view: encode(view) });
    mounted.set(stringify([owner.windowId, slot]), actions);
    return true;
  }

  async function unmount({ slot, windowId }) {
    const owner = request("ui.unmount", { slot, windowId });
    mounted.delete(stringify([owner.windowId, slot]));
    return true;
  }

  const hook = register(handlers.hook, "hooks.register");
  const bay = freeze({
    ui: resource("ui", ["dialog", "quickPick", "notify", "shortcut"], {
      element,
      Fragment: "column",
      mount,
      unmount,
      onResult: localListener("ui.result"),
      onDisposed,
    }),
    integrations: resource("integrations", ["register"]),
    storage: resource("storage", ["get", "set", "delete", "version", "migrate", "rollback", "append", "log"]),
    files: resource("files", ["pick", "read", "write", "watch"], { onPicked: localListener("files.picked") }),
    clipboard: resource("clipboard", ["read", "write"]),
    secrets: resource("secrets", ["get", "set", "delete"]),
    network: resource("network", ["fetch", "websocket", "tcp", "local", "read", "write", "cancel"]),
    process: resource("process", ["spawn", "read", "write", "closeStdin", "resize", "kill"]),
    workers: resource("workers", ["run"]),
    timers: resource("timers", ["sleep", "set", "cancel"], { on: localListener("timer") }),
    commands: freeze({ on: register(handlers.command) }),
    liveSources: freeze({ on: register(handlers.source) }),
    views: freeze({ onSelect: register(handlers.item) }),
    links: freeze({ decide: (handler) => hook("links.decide", handler) }),
    browser: freeze({
      snapshot: async (options = {}) => request("browser.snapshot", options),
      mutate: async (action) => request("browser.mutate", action),
    }),
    page: freeze({ control: async (action) => request("page.control", action) }),
    settings: freeze({
      get: async () => request("settings.get", {}),
      onChange(handler) {
        validate("settings", handler);
        return listen(settings, handler);
      },
    }),
    events: freeze({
      since: async (cursor) => request("events.since", { cursor }),
      on(name, handler) {
        validate(name, handler);
        if (!events.has(name)) {
          request("events.subscribe", { name });
          events.set(name, new Set());
        }
        return listen(events.get(name), handler);
      },
    }),
    hooks: freeze({ on: hook }),
    tools: freeze({
      register: register(handlers.tool, "tools.register"),
      call: async (plugin, name, args = null) => request("tools.call", { plugin, name, args }),
    }),
  });
  Object.defineProperty(globalThis, "bay", { value: bay, enumerable: true });

  return async (text) => {
    const turn = parse(text);
    if (turn.kind === "event" || turn.kind === "settings") {
      const changes = turn.kind === "settings" || turn.event.name === "settings";
      const local = localEvents.get(turn.event?.name);
      const listeners = local ?? (changes ? settings : events.get(turn.event.name));
      const data = changes || local ? (turn.settings ?? turn.event?.data) : turn.event;
      // A listener can add another listener during dispatch. Defer it to the next event.
      const snapshot = [...(listeners || [])];
      for (const listener of snapshot) await listener(data);
      return "null";
    }
    if (turn.kind === "view") {
      const { slot, windowId, version, value } = turn.args;
      const handler = version === 1 && mounted.get(stringify([windowId, slot]))?.get(turn.id);
      if (handler) await handler(value);
      return "null";
    }
    const id = turn.kind === "links" ? "links.decide" : turn.id;
    const handler = handlers[turn.kind === "links" ? "hook" : turn.kind]?.get(id);
    if (!handler) throw new Error(`No ${turn.kind} handler for ${id}`);
    return stringify((await handler(turn.args)) ?? null);
  };
});
