import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, realpathSync } from "node:fs";
import { basename, join, resolve, sep } from "node:path";
import { homedir } from "node:os";
import { parseArgs } from "node:util";

const bundles = { bay: "Bay.app", chrome: "Google Chrome.app", dia: "Dia.app", helium: "Helium.app", ardia: "Ardia.app" };

export function prepare(args, defaultApps) {
  if (process.platform !== "darwin") throw new Error("App preparation requires macOS");
  const { values } = parseArgs({ args, options: { app: { type: "string", multiple: true, default: [] }, apps: { type: "string", default: defaultApps } } });
  const sources = Object.fromEntries(
    values.app.map((arg) => {
      const split = arg.indexOf("=");
      const name = arg.slice(0, split);
      if (split < 1 || !bundles[name]) throw new Error(`Expected --app browser=/path/to/App.app, got ${arg}`);
      return [name, resolve(arg.slice(split + 1))];
    }),
  );
  const copies = resolve(values.apps);
  // Resolve the nearest existing parent before writing, including symlinked parents.
  let ancestor = copies;
  const suffix = [];
  while (!existsSync(ancestor)) {
    suffix.unshift(basename(ancestor));
    ancestor = resolve(ancestor, "..");
  }
  const destination = join(realpathSync(ancestor), ...suffix);
  for (const installed of ["/Applications", join(homedir(), "Applications")]) {
    if (destination === installed || destination.startsWith(installed + sep)) throw new Error("Use a private copies directory outside Applications");
  }
  const jobs = Object.entries(bundles).map(([name, bundle]) => {
    const source = sources[name] ?? [join("/Applications", bundle), join(homedir(), "Applications", bundle)].find(existsSync);
    if (!source || !existsSync(join(source, "Contents/Info.plist"))) throw new Error(`Missing ${bundle}. Pass --app ${name}=/path/to/${bundle}`);
    const target = join(destination, name, bundle);
    if (existsSync(target)) throw new Error(`${target} already exists. Use a new --apps directory for a new comparison`);
    const realSource = realpathSync(source);
    if (destination === realSource || destination.startsWith(realSource + sep)) throw new Error("Copies directory cannot be inside a source app");
    return { name, source: realSource, target };
  });
  for (const { name, source, target } of jobs) {
    mkdirSync(resolve(target, ".."), { recursive: true });
    execFileSync("ditto", [source, target], { stdio: "inherit" });
    // A downloaded update leaves the quarantine flag, and each copy would stop at Gatekeeper's first-open prompt.
    // Read-only files without the flag make xattr exit non-zero, so check the result instead.
    spawnSync("xattr", ["-dr", "com.apple.quarantine", target], { stdio: "ignore" });
    if (spawnSync("xattr", ["-r", target], { encoding: "utf8" }).stdout.includes("com.apple.quarantine")) throw new Error(`${target} is still quarantined`);
    if (name === "dia") execFileSync("chmod", ["-R", "a-w", target]);
    console.log(`${name}: ${target}`);
  }
}
