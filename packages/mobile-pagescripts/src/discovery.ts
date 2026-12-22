import { readFileSync } from "node:fs";

const discovery = readFileSync(new URL("../../../crates/core/bay-core/src/input/discovery.js", import.meta.url), "utf8");
export const DISCOVER_SITE_SCRIPT = `const desktopSiteSearch = false;
${discovery}`;
