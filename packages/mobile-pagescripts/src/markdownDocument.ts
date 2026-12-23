import { readFileSync } from "node:fs";

// Desktop embeds this same renderer alongside its document observer.
const renderer = readFileSync(new URL("../../../crates/core/bay-core/src/markdown.js", import.meta.url), "utf8");
export const MARKDOWN_DOCUMENT_SCRIPT = renderer + "\nreturn bayMarkdown(args.contents);";
