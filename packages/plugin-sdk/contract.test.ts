// Compile with the repository's TypeScript version, using --strict --noEmit.
import type { Capability, Manifest } from "./index";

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
