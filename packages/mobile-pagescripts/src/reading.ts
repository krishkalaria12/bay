import { readFileSync } from "node:fs";

// Bundle the same isolated-world observer as the desktop shell. BayCore supplies the current entry's saved positions.
const observer = readFileSync(new URL("../../../crates/core/bay-core/src/reading.js", import.meta.url), "utf8");
export const WATCH_READING_SCRIPT = `const readingOptions = { ...JSON.parse(args.options), nativeIndex: args.nativeIndex };
${observer}`;
