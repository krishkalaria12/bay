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
