// Check a development bundle built with the current renderer. For a compatibility
// run against an older framework, pass --legacy after the build folder.
import assert from "node:assert/strict";
import { withScratchApp } from "./scratch.mjs";

await withScratchApp({ build: process.argv[2], tabs: ["Page input"] }, async ({ ask }) => {
  const [window] = Object.keys(await ask({ get: "ui" }));
  let supported;
  for (const end = Date.now() + 12000; Date.now() < end;) {
    const { snapshot } = await ask({ app: "overlays", do: "snapshot", window });
    supported = snapshot?.window?.chromiumPageInput;
    if (supported != null) break;
  }
  assert.equal(supported, !process.argv.includes("--legacy"), "isolated renderer input support");
  const settings = await ask({ get: "settings" });
  assert.notEqual(settings.rightDragNavigation, true);
  assert.notEqual(settings.scrollPictureInPicture, true);
});
