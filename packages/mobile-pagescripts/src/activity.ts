import { readFileSync } from "node:fs";

// WebKit injects in every frame at document start. Chromium uses its existing isolated-world page bridge.
const observer = readFileSync(new URL("../../../crates/core/bay-core/src/activity.js", import.meta.url), "utf8");
export const WATCH_ACTIVITY_SCRIPT = `${observer}
watchPageActivity((message) => {
  const bridge = window.webkit?.messageHandlers?.bayActivity;
  if (bridge) bridge.postMessage(message);
  else post(message);
});`;
