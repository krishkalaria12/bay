#!/usr/bin/env node
// Takes a picture of every shared control in every state (bay://design, light and dark) and compares each with the one
// kept in scripts/gpui/fixtures/controls. Each system has its own set, since each draws text its own way; a new version
// of a system may too, and then the set is taken again. GPUI can't take a window's picture on Linux yet.
import {
  copyFileSync,
  lstatSync,
  readFileSync,
  renameSync,
  writeFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  realpathSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { sleep } from "../lib/instance.mjs";
import { defaultBuild, withScratchApp } from "./scratch.mjs";

const { values: opt } = parseArgs({
  options: {
    app: { type: "string", default: defaultBuild },
    kept: { type: "string", default: join(import.meta.dirname, "fixtures/controls", process.platform) },
    out: { type: "string", default: resolve(import.meta.dirname, "../../target/controls") },
    update: { type: "boolean", default: false },
    help: { type: "boolean", short: "h" },
  },
});

if (opt.help) {
  console.log("node scripts/gpui/control-pictures.mjs [--app <build folder>] [--update] [--kept <folder>] [--out <folder>]\n--update keeps the new pictures.");
  process.exit(0);
}

/** The window the pictures are of. It fits a small laptop's screen, and a part that doesn't fit in it takes several. */
const WINDOW = { width: 820, height: 780 };

const baseline = resolve(opt.kept);
const kept = existsSync(join(baseline, "pictures")) ? join(baseline, "pictures") : baseline;
const out = resolve(opt.out);
const pictures = (folder) => (existsSync(folder) ? readdirSync(folder).filter((name) => name.endsWith(".png")) : []);

/** Takes every picture into `folder`, and says how many pixels of each differ from the one in `before`. */
async function takeAll({ ask, run }, folder, before) {
  await run("updateSettings", { tabLayout: "sidebar", addressBar: "sidebar" });
  await ask({ app: "a11y", do: "preferences", reduceMotion: true, increaseContrast: false, reduceTransparency: false });
  await ask({ app: "windowParity", do: "resize", ...WINDOW });
  await run("toggleSidebar");
  await run("newTab", { url: "bay://design" });
  await sleep(1000);

  const { parts } = await ask({ app: "gallery" });
  const found = {};

  for (const part of parts) {
    for (const dark of [false, true]) {
      for (let page = 0, pages = 1; page < pages; page += 1) {
        const look = { app: "gallery", part, dark, page };
        await ask(look);
        await sleep(200);
        // Only a part that has been drawn knows how long it is, and so how far it scrolls.
        ({ pages } = await ask(look));
        await sleep(200);

        const name = `${part.toLowerCase()}-${dark ? "dark" : "light"}-${page + 1}.png`;
        const old = join(before, name);
        const answer = await ask({ ...look, save: join(folder, name), marked: join(folder, `differs-${name}`), ...(existsSync(old) && { kept: old }) });
        found[name] = answer.differs ?? "new";
      }
    }
  }

  return found;
}

// The app only works in here: macOS asks before it may use a checkout on the Desktop.
const folder = realpathSync(mkdtempSync(join(tmpdir(), "bay-control-pictures-")));

try {
  const before = join(folder, "before");
  mkdirSync(before);

  for (const name of pictures(kept)) copyFileSync(join(kept, name), join(before, name));
  const found = await withScratchApp({ build: opt.app }, (app) => takeAll(app, folder, before));
  const gone = pictures(kept).filter((name) => !(name in found));
  const changed = Object.entries(found).filter(([, differs]) => differs !== 0);
  const parent = opt.update ? baseline : out;
  mkdirSync(parent, { recursive: true });
  const target = join(parent, "pictures");
  const stage = mkdtempSync(join(parent, ".controls-"));
  const previous = join(stage, "previous");
  const next = join(stage, "next");
  mkdirSync(next);
  const names = pictures(folder).filter((name) => !opt.update || name in found);
  try {
    for (const name of names) copyFileSync(join(folder, name), join(next, name));
    writeFileSync(join(next, ".controls"), JSON.stringify(names));
    if (existsSync(target)) {
      if (!lstatSync(target).isDirectory()) throw new Error(`Not a picture directory: ${target}`);
      const owned = new Set(JSON.parse(readFileSync(join(target, ".controls"), "utf8")));
      for (const entry of readdirSync(target, { withFileTypes: true })) {
        if (!entry.isFile() || (entry.name !== ".controls" && !owned.has(entry.name))) throw new Error(`Unexpected file: ${entry.name}`);
      }
      renameSync(target, previous);
    }
    try {
      renameSync(next, target);
    } catch (error) {
      if (existsSync(previous)) renameSync(previous, target);
      throw error;
    }
  } finally {
    if (!existsSync(previous) || !existsSync(next)) rmSync(stage, { recursive: true, force: true });
  }

  for (const [name, differs] of changed) console.log(differs === "new" ? `${name} is new` : `${name}: ${differs} pixels differ`);
  for (const name of gone) console.log(`${name} is no longer drawn`);
  console.log(`${Object.keys(found).length} pictures, ${changed.length + gone.length} changed. ${target}`);
  process.exitCode = !opt.update && changed.length + gone.length ? 1 : 0;
} finally {
  rmSync(folder, { recursive: true, force: true });
}
