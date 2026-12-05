// Standard helpers used by command snippets. Browser-page JavaScript still runs in the page's own runtime.
/* oxlint-disable anti-slop/no-runtime-typeof -- this boundary accepts JavaScript values from snippets */
(() => {
  const unpack = (raw) => {
    const answer = JSON.parse(raw);

    if (!answer.ok) throw new TypeError(answer.error);

    return answer.value;
  };

  const sync = (op, arg) => unpack(__bayRuntime(op, JSON.stringify(arg)));
  const asyncCall = async (op, arg) => unpack(await __bayRuntimeAsync(op, JSON.stringify(arg)));
  const usv = (value) => String(value).replace(/[\uD800-\uDBFF][\uDC00-\uDFFF]|[\uD800-\uDFFF]/g, (part) => (part.length === 2 ? part : "\uFFFD"));

  class URLSearchParams {
    constructor(input = "") {
      if (input instanceof URLSearchParams) this._pairs = input._pairs.map((p) => [...p]);
      else if (typeof input === "object" && input !== null) {
        this._pairs = input[Symbol.iterator]
          ? Array.from(input, (pair) => {
              const values = Array.from(pair);

              if (values.length !== 2) throw new TypeError("URLSearchParams pairs must have two values");

              return values.map(usv);
            })
          : Object.entries(input).map(([key, value]) => [usv(key), usv(value)]);
      } else this._pairs = sync("queryParse", { input: usv(input).replace(/^\?/, "") });
    }
    get size() {
      return this._pairs.length;
    }
    append(name, value) {
      this._pairs.push([usv(name), usv(value)]);
      this._changed?.();
    }
    delete(name, value) {
      name = usv(name);
      this._pairs = this._pairs.filter(([key, item]) => key !== name || (arguments.length > 1 && item !== usv(value)));
      this._changed?.();
    }
    get(name) {
      return this._pairs.find(([key]) => key === usv(name))?.[1] ?? null;
    }
    getAll(name) {
      return this._pairs.filter(([key]) => key === usv(name)).map(([, value]) => value);
    }
    has(name, value) {
      return this._pairs.some(([key, item]) => key === usv(name) && (arguments.length < 2 || item === usv(value)));
    }
    set(name, value) {
      name = usv(name);
      value = usv(value);
      const at = this._pairs.findIndex(([key]) => key === name);

      if (at < 0) this._pairs.push([name, value]);
      else this._pairs = this._pairs.filter(([key], index) => key !== name || index === at).map((pair, index) => (index === at ? [name, value] : pair));
      this._changed?.();
    }
    sort() {
      this._pairs.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
      this._changed?.();
    }
    *entries() {
      yield* this._pairs.map((pair) => [...pair]);
    }
    *keys() {
      for (const [key] of this._pairs) yield key;
    }
    *values() {
      for (const [, value] of this._pairs) yield value;
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    forEach(callback, thisArg) {
      for (const [key, value] of this._pairs) callback.call(thisArg, value, key, this);
    }
    toString() {
      return sync("queryString", this._pairs);
    }
  }

  class URL {
    constructor(input, base) {
      this._parts = sync("url", { input: usv(input), base: base === undefined ? undefined : usv(base) });
      this._params = new URLSearchParams(this._parts.search);
      this._params._changed = () => {
        this._set("search", this._params.toString());
      };
    }
    _set(field, value) {
      this._parts = sync("url", { input: this.href, field, value: usv(value) });
      this._params._pairs = new URLSearchParams(this._parts.search)._pairs;
    }
    get origin() {
      return this._parts.origin;
    }
    get searchParams() {
      return this._params;
    }
    toString() {
      return this.href;
    }
    toJSON() {
      return this.href;
    }
    static canParse(input, base) {
      try {
        new URL(input, base);

        return true;
      } catch {
        return false;
      }
    }
    static parse(input, base) {
      try {
        return new URL(input, base);
      } catch {
        return null;
      }
    }
  }

  for (const field of ["href", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"]) {
    Object.defineProperty(URL.prototype, field, {
      enumerable: true,
      configurable: true,
      get() {
        return this._parts[field];
      },
      set(value) {
        this._set(field, value);
      },
    });
  }

  class TextEncoder {
    get encoding() {
      return "utf-8";
    }
    encode(input = "") {
      return new Uint8Array(sync("encode", { text: usv(input) }));
    }
    encodeInto(input, destination) {
      if (!(destination instanceof Uint8Array)) throw new TypeError("destination must be Uint8Array");

      let read = 0,
        written = 0;

      for (const character of usv(input)) {
        const bytes = this.encode(character);

        if (written + bytes.length > destination.length) break;
        destination.set(bytes, written);
        written += bytes.length;
        read += character.length;
      }

      return { read, written };
    }
  }

  const byteArray = (input) => {
    if (input instanceof ArrayBuffer) return new Uint8Array(input);

    if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
    throw new TypeError("expected an ArrayBuffer or typed array");
  };

  class TextDecoder {
    constructor(label = "utf-8", options = {}) {
      if (!["utf-8", "utf8", "unicode-1-1-utf-8"].includes(String(label).trim().toLowerCase())) throw new RangeError("the Rust CLI supports UTF-8 decoding");
      this.encoding = "utf-8";
      this.fatal = Boolean(options.fatal);
      this.ignoreBOM = Boolean(options.ignoreBOM);
    }
    decode(input = new Uint8Array(), options = {}) {
      if (options.stream) throw new TypeError("streaming TextDecoder is not available in the Rust CLI");

      return sync("decode", { bytes: [...byteArray(input)], fatal: this.fatal, ignoreBOM: this.ignoreBOM });
    }
  }

  let timerId = 0;
  const timers = new Map();

  const setTimeout = (callback, delay = 0, ...args) => {
    if (typeof callback !== "function") throw new TypeError("timer callback must be a function");
    const id = ++timerId;
    timers.set(id, true);
    asyncCall("sleep", { ms: Number(delay) }).then(() => {
      if (timers.delete(id)) callback(...args);
    });

    return id;
  };

  const clearTimeout = (id) => {
    timers.delete(Number(id));
  };

  const setInterval = (callback, delay = 0, ...args) => {
    if (typeof callback !== "function") throw new TypeError("timer callback must be a function");
    const id = ++timerId;
    timers.set(id, true);

    const tick = () =>
      asyncCall("sleep", { ms: Math.max(1, Number(delay) || 0) }).then(() => {
        if (!timers.has(id)) return;
        callback(...args);

        if (timers.has(id)) tick();
      });

    tick();

    return id;
  };

  class Headers {
    constructor(init = []) {
      this._values = new Map();
      const entries = init instanceof Headers ? init.entries() : init?.[Symbol.iterator] ? init : Object.entries(init);

      for (const pair of entries) {
        if (pair.length !== 2) throw new TypeError("invalid header pair");
        this.append(pair[0], pair[1]);
      }
    }
    _name(name) {
      name = String(name).toLowerCase();

      if (!/^[!#$%&'*+.^_`|~0-9a-z-]+$/.test(name)) throw new TypeError("invalid header name");

      return name;
    }
    _value(value) {
      value = String(value).trim();

      if (/[\r\n\0]/.test(value)) throw new TypeError("invalid header value");

      return value;
    }
    append(name, value) {
      name = this._name(name);
      value = this._value(value);
      this._values.set(name, this._values.has(name) ? `${this._values.get(name)}, ${value}` : value);
    }
    set(name, value) {
      this._values.set(this._name(name), this._value(value));
    }
    get(name) {
      return this._values.get(this._name(name)) ?? null;
    }
    has(name) {
      return this._values.has(this._name(name));
    }
    delete(name) {
      this._values.delete(this._name(name));
    }
    *entries() {
      yield* [...this._values.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    }
    *keys() {
      for (const [key] of this.entries()) yield key;
    }
    *values() {
      for (const [, value] of this.entries()) yield value;
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    forEach(callback, thisArg) {
      for (const [key, value] of this.entries()) callback.call(thisArg, value, key, this);
    }
  }

  class Response {
    constructor(body = null, init = {}) {
      this._bytes = body === null ? new Uint8Array() : typeof body === "string" ? new TextEncoder().encode(body) : byteArray(body).slice();
      this.status = init.status ?? 200;

      if (!Number.isInteger(this.status) || this.status < 200 || this.status > 599) throw new RangeError("invalid response status");
      this.statusText = String(init.statusText ?? "");
      this.headers = new Headers(init.headers);
      this.url = "";
      this.redirected = false;
      this.bodyUsed = false;
    }
    get ok() {
      return this.status >= 200 && this.status < 300;
    }
    async arrayBuffer() {
      if (this.bodyUsed) throw new TypeError("response body has already been consumed");
      this.bodyUsed = true;

      return this._bytes.slice().buffer;
    }
    async text() {
      return new TextDecoder().decode(await this.arrayBuffer());
    }
    async json() {
      return JSON.parse(await this.text());
    }
    clone() {
      if (this.bodyUsed) throw new TypeError("response body has already been consumed");
      const copy = new Response(this._bytes, this);
      copy.url = this.url;
      copy.redirected = this.redirected;

      return copy;
    }
    static json(data, init = {}) {
      const headers = new Headers(init.headers);

      if (!headers.has("content-type")) headers.set("content-type", "application/json");

      return new Response(JSON.stringify(data), { ...init, headers });
    }
  }

  const fetch = async (input, init = {}) => {
    if (init.signal !== undefined) throw new TypeError("fetch AbortSignal is not available in the Rust CLI");
    const method = String(init.method ?? "GET").toUpperCase();
    let body = init.body;
    const headers = new Headers(init.headers);

    if (body instanceof URLSearchParams) {
      body = body.toString();

      if (!headers.has("content-type")) headers.set("content-type", "application/x-www-form-urlencoded;charset=UTF-8");
    }

    if (body !== undefined && body !== null && ["GET", "HEAD"].includes(method)) throw new TypeError("GET and HEAD requests cannot have a body");

    if (typeof body === "string") {
      if (!headers.has("content-type")) headers.set("content-type", "text/plain;charset=UTF-8");
      body = new TextEncoder().encode(body);
    }

    const result = await asyncCall("fetch", {
      url: String(input),
      method,
      headers: [...headers],
      body: body == null ? null : [...byteArray(body)],
      redirect: init.redirect ?? "follow",
    });

    const response = new Response(new Uint8Array(result.bytes), result);
    response.url = result.url;
    response.redirected = result.redirected;

    return response;
  };

  const state = JSON.parse(__bayProcess);
  const process = { env: state.env, platform: state.platform, arch: state.arch, argv: state.argv, pid: state.pid, cwd: () => state.cwd };

  class BunFile {
    constructor(path) {
      this.name = String(path);
    }
    get size() {
      return sync("fileSize", { path: this.name });
    }
    async exists() {
      return sync("fileExists", { path: this.name });
    }
    async arrayBuffer() {
      return new Uint8Array(await asyncCall("readFile", { path: this.name })).buffer;
    }
    async text() {
      return new TextDecoder().decode(await this.arrayBuffer());
    }
    async json() {
      return JSON.parse(await this.text());
    }
  }

  const Bun = {
    sleep: (value) => asyncCall("sleep", { ms: value instanceof Date ? Math.max(0, value.getTime() - Date.now()) : Number(value) }),
    file: (path) => new BunFile(path),
    write: async (path, data) => {
      if (data instanceof BunFile || data instanceof Response) data = await data.arrayBuffer();

      if (typeof data === "string") data = new TextEncoder().encode(data);

      return asyncCall("writeFile", { path: path instanceof BunFile ? path.name : String(path), bytes: [...byteArray(data)] });
    },
  };

  Object.assign(globalThis, {
    URL,
    URLSearchParams,
    TextEncoder,
    TextDecoder,
    Headers,
    Response,
    fetch,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval: clearTimeout,
    process,
    Bun,
  });
})();
