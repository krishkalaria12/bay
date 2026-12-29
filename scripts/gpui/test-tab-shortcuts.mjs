// macOS, after scripts/gpui/build-app.sh. Check the text GPUI actually draws while Command is held.
import assert from "node:assert/strict";
import { sleep } from "../lib/instance.mjs";
import { screen } from "./desktop-platform.mjs";
import { withScratchApp } from "./scratch.mjs";

const tabs = ["Mail", "Work", "News", "Calendar", "Maps", "Books", "Notes", "Photos", "Music", "Weather"];

await withScratchApp({ build: process.argv[2], tabs }, async ({ ask, menu, run }) => {
  const { until } = screen(ask);
  const tree = async () => (await ask({ app: "a11y" })).windows[0]?.tree;
  const active = async () => (await ask({ get: "windows" }))[0].shown;
  const modifiers = (held = {}) => ask({ app: "overlays", do: "modifiers", ...held });
  const digits = async () => (await tree()).texts.map(({ text }) => text).filter((text) => /^[1-9]$/.test(text));

  await ask({ app: "a11y", enabled: true });
  await run("updateSettings", { sidebarPosition: "right" });
  await run("createSpace", { name: "Research" });
  await menu("togglePin");
  await run("activate", { id: "tab-1" });
  await menu("togglePinRow");
  await run("activate", { id: "tab-2" });

  async function checkIcons(...ids) {
    await until(ids.join(", "), async () => {
      const nodes = Object.values((await tree())?.nodes ?? {});
      return ids.every((id) => nodes.some((node) => node.element_id === `Name("${id}")`));
    });
    await modifiers({ platform: true });
    await sleep(600); // Hold beyond the 350 ms shortcut hint delay.
    assert.deepEqual(await digits(), []);
    await modifiers();
  }

  await checkIcons("tile:tab-0", "t:tab-1", "t:tab-2");
  await modifiers({ control: true });
  await until("Space shortcut", async () => (await digits()).includes("1"));
  await modifiers();
  await until("Space shortcut dismissed", async () => !(await digits()).length);

  for (let n = 1; n <= 9; n++) {
    await ask({ app: "nativeKeys", keys: [`cmd-${n}`] });
    const expected = n === 9 ? tabs.length - 1 : n - 1;
    await until(`Command-${n}`, async () => (await active()) === `tab-${expected}`);
  }
  await run("updateSettings", { tabLayout: "top" });
  await checkIcons("strip-pinned:tab-0", "strip:tab-2");
});
