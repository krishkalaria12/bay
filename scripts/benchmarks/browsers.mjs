#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { renderReport } from "./report.mjs";

const here = dirname(fileURLToPath(import.meta.url));
// Outside ~/Desktop, ~/Documents and ~/Downloads: macOS asks before a browser touches those, and Ardia stalls on that prompt.
const results = join(homedir(), "bay-browser-bench");
const defaults = ["--browsers", "bay,chrome,dia,helium,ardia", "--rounds", "5", "--launches", "2", "--out", results, "--apps", join(results, "apps")];
const args = process.argv.slice(2);
const command = args[0];

if (!command || args.includes("--help") || args.includes("-h")) {
  console.log(`Bay browser comparison against Chrome, Dia, Helium and Ardia.

pnpm bench:browsers prepare [--app bay=/path/to/Bay.app] [--apps <copies-dir>]
pnpm bench:browsers run --gate off --allow-focus [options]
pnpm bench:browsers report [--out <results-dir>] [options]
pnpm bench:browsers render --input <bench.json> --html <report.html>
pnpm bench:browsers options

Default: Bay, Chrome, Dia, Helium, Ardia; 5 rotated rounds, 2 launches per kind.
Results and private app copies: ~/bay-browser-bench/.
prepare only copies apps. run explicitly starts measurements. report generates
bench.json, results.md and report.html from saved samples. render only reads JSON.
Dia needs a signed-in scratch HOME, passed to run as --base dia=<home>.
See scripts/benchmarks/README.md for setup and the exact method.`);
  process.exit(command ? 0 : 64);
}

if (command === "prepare") {
  const { prepare } = await import("./prepare.mjs");
  prepare(args.slice(1), join(results, "apps"));
} else if (command === "render") {
  const { parseArgs } = await import("node:util");
  const { values } = parseArgs({ args: args.slice(1), options: { input: { type: "string" }, html: { type: "string" } } });
  if (!values.input || !values.html) throw new Error("render requires --input <bench.json> --html <report.html>");
  writeFileSync(resolve(values.html), renderReport(JSON.parse(readFileSync(resolve(values.input), "utf8"))));
} else {
  const allowed = new Set(["run", "check", "report", "clean", "signin", "prepare-bg", "options"]);
  if (!allowed.has(command)) throw new Error(`Unknown command ${command}`);
  if (command !== "options" && process.platform !== "darwin") throw new Error("The browser benchmark requires macOS");
  if (typeof WebSocket === "undefined") throw new Error("Use Node.js 22 or later for native WebSocket support");
  const value = (flag, fallback) => {
    for (let index = args.length - 1; index >= 0; index--) {
      if (args[index].startsWith(`${flag}=`)) return args[index].slice(flag.length + 1);
      if (args[index] === flag) return args[index + 1];
    }
    return fallback;
  };
  const out = resolve(value("--out", results));
  const json = resolve(value("--json", join(out, "bench.json")));
  const reportArgs = command === "report" && !args.some((arg) => arg === "--md" || arg.startsWith("--md=")) ? ["--md", join(out, "results.md")] : [];
  const childArgs = command === "options" ? ["--help"] : [command, ...defaults, ...args.slice(1), ...reportArgs];
  const result = spawnSync(process.execPath, [join(here, "desktop/xbench.mjs"), ...childArgs], { stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
  if (command === "report") {
    const html = join(out, "report.html");
    writeFileSync(html, renderReport(JSON.parse(readFileSync(json, "utf8"))));
    console.log(`Wrote ${html}`);
  }
}
