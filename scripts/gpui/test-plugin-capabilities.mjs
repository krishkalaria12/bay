// Exercise real desktop brokers with disposable plugins, an empty profile,
// loopback servers, and /bin/cat. Secrets stay in the scratch folder. No clipboard grants.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createSocketServer } from "node:net";
import { join, resolve } from "node:path";
import { launch, sleep } from "../lib/instance.mjs";

const bundle = process.argv[2] ?? "target/gpui/Bay GPUI.app";
const cli = process.argv[3] ?? "target/debug/bay";
const scratch = mkdtempSync(resolve("target/plugin-capabilities-"));
const data = join(scratch, "profile");
const localDir = realpathSync(mkdtempSync("/tmp/bay-stream-"));
const socket = join(localDir, "echo.sock");
const echo = (client) => {
  client.on("error", () => client.destroy());
  client.pipe(client);
};
const tcp = createSocketServer(echo);
const local = createSocketServer(echo);
const http = createServer((req, res) => {
  if (req.url === "/redirect") return res.writeHead(302, { Location: "/payload" }).end();
  if (req.url === "/payload") return res.writeHead(200).end("Bay");
  if (req.url === "/post") return req.pipe(res);
  res.writeHead(404).end();
});
// Only the fixed single-frame masked text message "Bay" is expected here.
http.on("upgrade", (req, client) => {
  const accept = createHash("sha1")
    .update(req.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
    .digest("base64");
  client.on("error", () => client.destroy());
  client.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  let buffer = Buffer.alloc(0);
  client.on("data", (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    if (buffer.length < 9) return;
    if (buffer[0] !== 129 || buffer[1] !== 131) return client.destroy();
    const message = Buffer.from([0, 1, 2].map((i) => buffer[6 + i] ^ buffer[2 + i]));
    client.write(Buffer.concat([Buffer.from([129, 3]), message]));
    client.removeAllListeners("data");
  });
});

const id = "capabilities";
const named = (kind, name) => ({ kind, scope: { type: "named", name } });
const commands = ["storage", "files", "tasks", "policy", "process", "terminal", "redirect", "post", "websocket", "tcp", "local", "hold"];

// Serialized into the fixture. This function only uses desktop plugin globals.
function exercise({ origin, websocket, address, socket }) {
  const equal = (actual, expected) => {
    if (actual !== expected) throw Error("Expected " + expected + ", got " + actual);
  };
  const denied = async (request) => {
    try {
      await request();
    } catch {
      return;
    }
    throw Error("Unexpected permission");
  };
  const check = (name, test) =>
    bay.commands.on(name, async () => {
      try {
        await test();
        console.log("PASS " + name);
      } catch (error) {
        console.log("FAIL " + name + " " + error.message);
        throw error;
      }
    });
  const pause = () => bay.timers.sleep({ name: "tick", ms: 30 });
  const payload = "QmF5";
  bay.timers.on(({ name }) => console.log("timer " + name));
  check("storage", async () => {
    const store = bay.storage;
    const key = "fixture";
    await store.set({ key, value: "local" });
    await store.set({ scope: "profile", key, value: "profile" });
    equal(await store.get({ key }), "local");
    equal(await store.get({ scope: "profile", key }), "profile");
    equal(await store.version(), 0);
    equal(await store.migrate({ from: 0, values: { fixture: 42 } }), 1);
    equal(await store.get({ key }), 42);
    await denied(() => store.migrate({ from: 0, values: {} }));
    await store.append({ line: "ready" });
    equal(await store.rollback(), 0);
    equal((await store.log()).trim(), "ready");
    equal(await store.get({ key }), "local");
    await store.delete({ key });
    equal(await store.get({ key }), null);
  });
  check("files", async () => {
    for (const root of ["private", "profile"]) {
      const file = { root, path: "note.txt" };
      await bay.files.write({ ...file, data: payload });
      const first = await bay.files.watch(file);
      equal((await bay.files.watch({ ...file, cursor: first.cursor })).changed, false);
      await bay.files.write({ ...file, data: "SGVsbG8=" });
      equal((await bay.files.watch({ ...file, cursor: first.cursor })).changed, true);
      equal(await bay.files.read(file), "SGVsbG8=");
    }
    await denied(() => bay.files.read({ root: "private", path: "../outside.txt" }));
  });
  check("tasks", async () => {
    equal(await bay.workers.run({ name: "sum", source: "values => values.reduce((a,b)=>a+b,0)", input: [2, 3, 5] }), 10);
    const timer = await bay.timers.set({ name: "tick", ms: 5000 });
    equal(await bay.timers.cancel({ name: "tick", id: timer }), true);
    await pause();
    await bay.timers.set({ name: "tick", ms: 80 });
  });
  check("policy", async () => {
    await denied(() => bay.secrets.get({ name: "fixture" }));
    await denied(() => bay.clipboard.read());
    await denied(() => bay.files.pick({ name: "ungranted" }));
    await denied(() => bay.network.fetch({ url: origin + "/", headers: { Cookie: "blocked" } }));
    await denied(() => bay.workers.run({ name: "other", source: "()=>0" }));
    console.log("password=fixture-value");
  });
  check("process", async () => {
    const pipe = await bay.process.spawn({ path: "/bin/cat" });
    await bay.process.write({ ...pipe, data: payload });
    await bay.process.closeStdin(pipe);
    let output = "";
    for (let i = 0; i < 20; i++) {
      const chunk = await bay.process.read(pipe);
      if (chunk === null) continue;
      if ("exit" in chunk) {
        equal(chunk.exit, 0);
        equal(output, payload);
        return;
      }
      equal(chunk.stream, "stdout");
      output += chunk.data;
    }
    throw Error("Pipe did not exit");
  });
  check("terminal", async () => {
    const pty = await bay.process.spawn({ path: "/bin/cat", pty: { cols: 80, rows: 24 } });
    await bay.process.resize({ ...pty, cols: 90, rows: 30 });
    await bay.process.kill(pty);
  });
  const streams = {
    redirect: () => bay.network.fetch({ url: origin + "/redirect" }),
    post: () => bay.network.fetch({ url: origin + "/post", method: "POST", data: payload }),
    websocket: () => bay.network.websocket({ url: websocket }),
    tcp: () => bay.network.tcp({ address }),
    local: () => bay.network.local({ path: socket }),
  };
  for (const [name, open] of Object.entries(streams))
    check(name, async () => {
      const stream = await open();
      const fetch = name === "redirect" || name === "post";
      if (!fetch) await bay.network.write({ ...stream, data: payload, text: name === "websocket" });
      let received = false;
      let status;
      for (let i = 0; i < 24; i++) {
        const chunk = await bay.network.read(stream);
        if (chunk.pending) await pause();
        if (chunk.status) status = chunk.status;
        if (chunk.data) {
          equal(chunk.data, payload);
          if (!fetch) {
            await bay.network.cancel(stream);
            return;
          }
          received = true;
        }
        if (chunk.done) {
          equal(status, 200);
          equal(received, true);
          return;
        }
      }
      throw Error("Stream did not finish");
    });
  check("hold", async () => {
    await bay.timers.set({ name: "tick", ms: 60000 });
    await bay.network.tcp({ address });
    await bay.process.spawn({ path: "/bin/cat" });
  });
}

let app;
const ask = (body) => app.eval(JSON.stringify(body), { timeout: 7000 });
const plugins = (step = {}) => ask({ app: "plugins", ...step });
const entry = async (plugin = id) => (await plugins()).plugins.find((p) => p.id === plugin);
async function until(description, condition) {
  const end = Date.now() + 15000;
  do {
    const value = await condition();
    if (value) return value;
    await sleep(100);
  } while (Date.now() < end);
  throw Error("Timeout: " + description + " " + JSON.stringify((await plugins()).plugins));
}
async function approve(title) {
  const dialog = await until("approval", async () => (await ask({ app: "prompts" })).dialogs?.[0]);
  assert.match(dialog.title, title);
  await ask({ app: "prompts", dev: { answer: "dialog", accept: true } });
}
async function install(id, commands, capabilities, script) {
  const path = join(scratch, id);
  mkdirSync(path);
  const manifest = {
    manifestVersion: 2,
    apiVersion: 1,
    id,
    name: id,
    version: "1.0.0",
    capabilities,
    contributes: { commands: commands.map((id) => ({ id, title: id })) },
  };
  writeFileSync(join(path, "manifest.json"), JSON.stringify(manifest));
  writeFileSync(join(path, "main.js"), script);
  execFileSync(cli, ["plugins", "check", path]);
  await plugins({ do: "add", path });
  await approve(/Add/);
  if (capabilities.some((c) => c.kind === "processes")) await approve(/Trust/);
  await until("plugin started", async () => (await entry(id))?.status === "running");
}

// Secrets::for_process uses Connected Accounts.json when BAY_DATA_DIR is
// present. Require proof that the plugin sees this private fixture before
// allowing a write. A real keychain never contains the fresh marker.
async function secrets() {
  const plugin = "vault";
  const account = "plugin:vault:@v2:fixture";
  const path = join(data, "Connected Accounts.json");
  const marker = "only-" + randomUUID().slice(0, 13);
  const value = "opaque-" + marker;
  const accounts = () => JSON.parse(readFileSync(path, "utf8"));
  writeFileSync(path, JSON.stringify({ [account]: marker }), { flag: "wx", mode: 0o600 });
  await install(
    plugin,
    ["store", "clear"],
    [named("secrets", "fixture")],
    `
    const key = {name:"fixture"};
    bay.commands.on("store",async () => {
      if (await bay.secrets.get(key) !== ${JSON.stringify(marker)}) return;
      await bay.secrets.set({...key,value:${JSON.stringify(value)}});
      console.log(await bay.secrets.get(key));
    });
    bay.commands.on("clear",async () => {
      const saved = await bay.secrets.get(key);
      if (saved !== ${JSON.stringify(value)}) return;
      await bay.secrets.delete(key);
      if (await bay.secrets.get(key) === null) throw Error(saved);
    });
  `,
  );
  await plugins({ do: "command", id: plugin, command: "store" });
  await until("scratch secret saved", () => accounts()[account] === value);
  await plugins({ do: "command", id: plugin, command: "clear" });
  await until("private exception redacted", async () => (await entry(plugin)).diagnostics.includes("Log · Plugin failed (private diagnostics)"));
  assert(!Object.hasOwn(accounts(), account));
  assert.deepEqual(
    (await entry(plugin)).diagnostics.filter((line) => line.startsWith("Log · ")),
    ["Log · Plugin failed (private diagnostics)"],
  );
  assert(!JSON.stringify(await plugins()).includes(marker));
  assert(!readFileSync(join(data, "app.out.log"), "utf8").includes(marker));
  assert(!readFileSync(join(data, "plugins.json"), "utf8").includes(marker));
  console.log("PASS folder-backed secrets and private diagnostics");
}

let passed = false;
try {
  await Promise.all([
    new Promise((done) => http.listen(0, "127.0.0.1", done)),
    new Promise((done) => tcp.listen(0, "127.0.0.1", done)),
    new Promise((done) => local.listen(socket, done)),
  ]);
  const origin = "http://127.0.0.1:" + http.address().port;
  const address = "127.0.0.1:" + tcp.address().port;
  const websocket = origin.replace("http:", "ws:");
  const session = {
    version: 2,
    settings: { warnBeforeQuitting: false },
    spaces: { default: { id: "default", name: "Sandbox", color: "plum", createdAt: 0 } },
    spaceOrder: ["default"],
    windowOrder: ["w1"],
    focusedWindowId: "w1",
    windows: [{ id: "w1", incognito: false, sidebarOpen: true, frame: [80, 80, 1200, 800], createdAt: 1, spaceId: "default", tabIds: [], activeTabIds: {} }],
    tabs: [],
    groups: [],
    splits: [],
    closedTabs: [],
    closedWindows: [],
    closedGroups: [],
    cleanedTabs: [],
  };
  app = await launch(bundle, { data, session, js: "none", ready: false, onboarded: true, env: { BAY_DEV_RENDER_HIDDEN: "1" } });
  await until("plugin service", async () => (await plugins()).loaded);
  await secrets();
  await install(
    id,
    commands,
    [
      named("timers", "tick"),
      named("workers", "sum"),
      named("tcp", address),
      named("localSocket", socket),
      named("webSocket", websocket),
      { kind: "network", scope: { type: "origin", origin } },
      { kind: "processes", scope: { type: "executable", path: "/bin/cat", trusted: true } },
      ...["private", "profile"].flatMap((name) => ["read", "write", "watch"].map((access) => ({ kind: "files", scope: { type: "root", name, access } }))),
    ],
    `(${exercise.toString()})(${JSON.stringify({ origin, websocket, address, socket })});`,
  );
  const logged = async (message) => (await entry()).diagnostics.includes("Log · " + message);
  for (const command of commands) {
    await plugins({ do: "command", id, command });
    await until(command, async () => {
      const plugin = await entry();
      const failure = plugin.diagnostics.find((line) => line.includes("FAIL " + command));
      if (failure || plugin.status !== "running") throw Error(failure ?? plugin.error);
      return plugin.diagnostics.includes("Log · PASS " + command);
    });
    if (command === "tasks") await until("timer event", () => logged("timer tick"));
    if (command === "policy") {
      assert(!JSON.stringify((await entry()).diagnostics).includes("fixture-value"));
      assert(await logged("[private diagnostic]"));
    }
    console.log("PASS", command);
  }
  const diagnostics = (await entry()).diagnostics;
  assert.match(diagnostics[0], /^1 timers · 0 workers · 1 programs · 1 streams$/);
  const children = diagnostics.flatMap((line) => [...line.matchAll(/PID (\d+)/g)].map((match) => Number(match[1])));
  assert(children.length >= 3, diagnostics.join("\n"));
  await plugins({ do: "enable", id, on: false });
  await until("all children stopped", () =>
    children.every((pid) => {
      try {
        process.kill(pid, 0);
        return false;
      } catch (error) {
        if (error.code !== "ESRCH") throw error;
        return true;
      }
    }),
  );
  assert.deepEqual((await entry()).diagnostics, []);
  passed = true;
  console.log("PASS resource teardown");
} finally {
  await app?.quit();
  http.close();
  tcp.close();
  local.close();
  rmSync(localDir, { recursive: true, force: true });
  if (passed) rmSync(scratch, { recursive: true, force: true });
  else console.error("Retained profile", data);
}
