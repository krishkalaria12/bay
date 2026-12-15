import { readFileSync } from "node:fs";

const outline = readFileSync(new URL("../../../crates/core/bay-core/src/outline.js", import.meta.url), "utf8");
export const PAGE_OUTLINE_SCRIPT = `${outline}\nreturn bayOutline(typeof args === "undefined" ? null : args);`;
