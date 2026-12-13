import { readFileSync } from "node:fs";

// Use exactly the document-start guard and stylesheet the desktop renderer installs.
const page = readFileSync(new URL("../../chromium/macos/page_script.js", import.meta.url), "utf8");
const start = page.indexOf("// Image backdrop.");
const end = page.indexOf("// End image backdrop.");
if (start < 0 || end <= start) throw new Error("Missing image backdrop in desktop page script");
export const IMAGE_BACKDROP_SCRIPT = page.slice(start, end);
