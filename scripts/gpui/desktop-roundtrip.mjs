import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { session, sleep } from "../lib/instance.mjs";
import { checkedBuild, launchDesktop } from "./desktop-platform.mjs";

export async function desktopRoundtrip(root, webui, gpui) {
  webui = checkedBuild(webui, root, "webui");
  gpui = checkedBuild(gpui, root, "gpui");
  const resultRoot = join(root, "packages/rust/target/roundtrip");
  mkdirSync(resultRoot, { recursive: true });
  const out = mkdtempSync(join(resultRoot, "run-"));
  const scratch = mkdtempSync(join(tmpdir(), "bay-gpui-roundtrip-"));
  const data = join(scratch, "data");

  const evidence = {
    platform: process.platform,
    data,
    webui,
    gpui,
    stages: [],
    builds: [webui, gpui].map((app) => JSON.parse(readFileSync(join(app, "app-manifest.json"), "utf8"))),
    limitations: [
      "Generated scratch documents only. Credentials, installed-profile upgrades, native accessibility and packaged updates require separate acceptance.",
    ],
  };

  let app;
  const save = () => writeFileSync(join(out, "result.json"), JSON.stringify(evidence, null, 2) + "\n");

  const stop = async () => {
    await app.quit({ graceful: false });
    app = null;
  };

  const state = () => app.eval("return { tabs: Object.keys(nn.store.getState().tabs).sort(), appearance: nn.store.getState().settings.appearance };");

  try {
    app = await launchDesktop(webui, "webui", {
      data,
      background: true,
      fixture: session({
        tabs: [
          { id: "roundtrip-a", url: "about:blank", title: "First" },
          { id: "roundtrip-b", url: "about:blank", title: "Second" },
        ],
        settings: { tabLayout: "sidebar", appearance: "light" },
      }),
    });
    await app.eval('nn.store.getState().updateSettings({ appearance: "dark" }); return true;');
    await sleep(1500);
    const first = await state();
    assert.equal(first.appearance, "dark");

    for (const id of ["roundtrip-a", "roundtrip-b"]) assert.ok(first.tabs.includes(id));
    await stop();
    evidence.stages.push({ stage: "webui-write", ...first });
    app = await launchDesktop(gpui, "gpui", { data, background: true });
    const loaded = await app.ask({ get: "session" });
    assert.equal(loaded.settings.appearance, "dark");

    for (const id of first.tabs) assert.ok(loaded.tabs.some((tab) => tab.id === id));
    await app.ask({ run: "updateSettings", args: { appearance: "light" } });
    await sleep(1500);
    assert.equal((await app.ask({ get: "session" })).settings.appearance, "light");
    await stop();
    evidence.stages.push({ stage: "gpui-read-write", tabs: loaded.tabs.map((tab) => tab.id).sort(), appearance: "light" });
    app = await launchDesktop(webui, "webui", { data, background: true });
    const last = await state();
    assert.equal(last.appearance, "light");

    for (const tab of loaded.tabs) assert.ok(last.tabs.includes(tab.id));
    await stop();
    evidence.stages.push({ stage: "webui-read", ...last });
    evidence.passed = true;
    save();
    console.log(`PASS WebUI -> GPUI -> WebUI: ${join(out, "result.json")}`);
  } catch (error) {
    evidence.passed = false;
    evidence.error = String(error);
    save();
    throw error;
  } finally {
    if (app) await app.quit({ graceful: false });
  }
}
