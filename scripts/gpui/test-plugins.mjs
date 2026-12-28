// One entry point for the isolated macOS plugin suite. No release signing keys required.
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { binaryOf } from "../lib/instance.mjs";

if (process.platform !== "darwin") throw Error("The capture and PTY checks require macOS.");
const bundle = resolve(process.argv[2] ?? "target/gpui/Bay GPUI.app");
const cli = resolve(process.argv[3] ?? "target/debug/bay");
const binary = binaryOf(bundle);
if (!binary.startsWith(resolve("target") + "/") || !existsSync(binary) || !existsSync(cli))
  throw Error("Build Bay GPUI and bay-cli under target before running the plugin suite.");

for (const name of ["distribution", "views", "browser", "capabilities", "legacy", "mods", "showcase"]) {
  const script = name === "showcase" ? "showcase-plugins.mjs" : "test-plugin-" + name + ".mjs";
  console.log("\nRunning", name);
  execFileSync(process.execPath, [join("scripts/gpui", script), name === "distribution" ? binary : bundle, cli], { stdio: "inherit" });
}
console.log("\nScreenshots saved to", resolve("target/plugin-gallery"));
