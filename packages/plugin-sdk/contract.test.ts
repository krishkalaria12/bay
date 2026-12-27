// Compile with the repository's TypeScript version, using --strict --noEmit.
import "./manifest-fixtures.test";
import type { Capability, HostMethod, Manifest, ModManifest } from "./index";

const manifest = {
  manifestVersion: 2,
  apiVersion: 1,
  id: "example",
  name: "Example",
  version: "1",
  capabilities: [
    {
      kind: "browser.read",
      scope: {
        type: "browser",
        profile: "current",
        window: "current",
        private: false,
      },
    },
  ],
} satisfies Manifest;
void manifest;

// @ts-expect-error process authority must explicitly be trusted
const process: Capability = { kind: "processes", scope: { type: "executable", path: "tool", trusted: false } };
void process;

// @ts-expect-error browser access must explicitly declare private-window access
const browser: Capability = { kind: "browser.read", scope: { type: "browser", profile: "current", window: "current" } };
void browser;

// @ts-expect-error a named scope cannot authorize network access
const network: Capability = { kind: "network", scope: { type: "named", name: "all" } };
void network;

// @ts-expect-error v1 must not acquire v2 access through the legacy runtime
const legacy: Manifest = { manifestVersion: 1, id: "example", name: "Example", version: "1", capabilities: [] };
void legacy;

bay.commands.on("pin-active", async () => {
  const { window, profile } = await bay.browser.snapshot();
  if (window.activeTabId) {
    await bay.browser.mutate({ action: "pin", tabId: window.activeTabId, pinned: true, windowId: window.id, profileId: profile.id });
    const { session } = await bay.page.control({ action: "attach", tabId: window.activeTabId });
    const { text } = await bay.page.control({ action: "snapshot", tabId: window.activeTabId, session });
    await bay.tools.call("example", "index", { text });
  }
});
bay.events.on("browser.changed", (event) => event.name);
bay.tools.register("echo", (args) => args);
bay.settings.onChange((settings) => settings.enabled);
bay.hooks.on("example", () => null);

// @ts-expect-error desktop mutations require both scope IDs
bay.browser.mutate({ action: "close", tabId: "tab" });
// @ts-expect-error operations after attachment require a session
bay.page.control({ action: "snapshot", tabId: "tab" });
// @ts-expect-error there is no arbitrary engine dispatch
bay.page.control({ action: "Runtime.evaluate", tabId: "tab", session: "id" });
// @ts-expect-error tools exchange JSON
bay.tools.call("owner", "tool", () => null);

const resources: Capability[] = [
  { kind: "files", scope: { type: "root", name: "notes", access: "watch" } },
  { kind: "tcp", scope: { type: "named", name: "127.0.0.1:1234" } },
  { kind: "webSocket", scope: { type: "named", name: "wss://example.org" } },
  { kind: "localSocket", scope: { type: "named", name: "/tmp/example.sock" } },
  { kind: "timers", scope: { type: "named", name: "refresh" } },
];
void resources;

bay.files.onPicked(async ({ name, granted }) => {
  if (granted) await bay.files.watch({ root: name, path: "notes.txt" });
});
bay.timers.on(async ({ name, id }) => {
  await bay.storage.set({ scope: "profile", key: name, value: id });
});
bay.commands.on("tool", async () => {
  const child = await bay.process.spawn({ path: "/bin/echo", args: ["hello"] });
  const chunk = await bay.process.read(child);
  if (chunk && "data" in chunk) await bay.files.write({ root: "private", path: "output.txt", data: chunk.data });
  const stream = await bay.network.fetch({ url: "https://example.org" });
  try {
    const response = await bay.network.read(stream);
    if ("status" in response) await bay.storage.append({ line: String(response.status) });
  } finally {
    await bay.network.cancel(stream);
  }
});

// @ts-expect-error process handles cannot read a network stream
bay.network.read({ id: 1 });
// @ts-expect-error files require a named root
bay.files.read({ path: "notes.txt" });
// @ts-expect-error worker inputs must be serializable
bay.workers.run({ name: "compute", source: "value => value", input: () => null });
// @ts-expect-error secrets are text only
bay.secrets.set({ name: "token", value: 123 });
// @ts-expect-error storage migration requires the expected current version
bay.storage.migrate({ values: {} });

bay.ui.mount({ slot: "root", mode: "replace", windowId: "a", view: { type: "viewport", tabId: "first" } });
bay.ui.mount({ slot: "left", mode: "append", view: { type: "toggle", label: "Show", action: (checked) => !checked } });
bay.ui.element("column", { style: { background: "#1A2244", gap: 8, align: "start", grow: true } });
bay.ui.element("text", { text: "Ready", style: { foreground: "#CCDDFF", fontSize: 20, bold: true } });
// @ts-expect-error native pages are laid out by the host
bay.ui.element("viewport", { tabId: "first", style: { width: 70 } });
// @ts-expect-error styles never position content above the browser
bay.ui.element("row", { style: { position: "absolute" } });
bay.ui.onResult(({ id, value }) => [id, value]);
bay.ui.shortcut({ name: "ctrl-alt-shift-k", command: "show" });
bay.integrations.register({ origin: "https://example.org", world: "ISOLATED", script: "page.js" });
// @ts-expect-error root has no append mode
bay.ui.mount({ slot: "root", mode: "append", view: { type: "text", text: "hello" } });
// @ts-expect-error toggle actions receive a boolean
bay.ui.element("toggle", { label: "Toggle", action: (value: string) => value });
// @ts-expect-error recovery chord belongs to the host
bay.ui.shortcut({ name: "ctrl-alt-shift-escape", command: "show" });
// @ts-expect-error unknown execution world
bay.integrations.register({ origin: "https://example.org", world: "SYSTEM", script: "page.js" });
// @ts-expect-error an extension and loose scripts cannot share a registration
bay.integrations.register({ origin: "https://example.org", world: "ISOLATED", script: "page.js", extension: "ext/manifest.json" });

const cli: Capability = { kind: "cli.command", scope: { type: "named", name: "example" } };
void cli;

// @ts-expect-error the CLI invokes a plugin command, plugins cannot invoke the CLI
const outbound: HostMethod = "cli.command";
void outbound;

const mod: ModManifest = {
  manifestVersion: 2,
  apiVersion: 1,
  kind: "mod",
  id: "focus-stripe",
  name: "Focus Stripe",
  version: "1.0.0",
  capabilities: [],
  contributes: { styles: { "sidebar.tab.active": { indicator: "stripe" }, "sidebar.tab": { radius: 4 } } },
};
void mod;
const either: Manifest = mod;
void either;
// @ts-expect-error a mod has no script
const scripted: ModManifest = { ...mod, main: "main.js" };
void scripted;
const look: ModManifest = {
  ...mod,
  contributes: {
    styles: { window: { font: "JetBrains Mono", accent: "#88C0D0", colors: ["#5E81AC", "#4C566A"], intensity: "default" } },
  },
};
void look;
const muddle: ModManifest = {
  ...mod,
  // @ts-expect-error three colors at most
  contributes: { styles: { window: { colors: ["#111111", "#222222", "#333333", "#444444"] } } },
};
void muddle;
const glow: ModManifest = {
  manifestVersion: 2,
  apiVersion: 1,
  kind: "mod",
  id: "glow",
  name: "Glow",
  version: "1.0.0",
  capabilities: [],
  // @ts-expect-error only the looks Bay draws
  contributes: { styles: { "sidebar.tab.active": { indicator: "glow" } } },
};
void glow;
