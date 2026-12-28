#!/usr/bin/env node
// Opens Bay's screens in a hidden instance and checks how each is laid out: controls that overlap, text that is cut
// off, gaps that are slightly off, and screens that keep drawing while nothing happens. What counts as wrong is in
// crates/ui/bay-widgets/src/layout_audit.rs.
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { sleep } from "../lib/instance.mjs";
import { defaultBuild, withScratchApp } from "./scratch.mjs";

const { values: opt } = parseArgs({
  options: {
    app: { type: "string", default: defaultBuild },
    out: { type: "string", default: resolve(import.meta.dirname, "../../target/layout") },
    only: { type: "string", default: "" },
    font: { type: "string", default: "" },
    mod: { type: "string", default: "" },
    help: { type: "boolean", short: "h" },
  },
});

/** A screen that settled draws at most this often in a second: a text cursor blinks twice. */
const IDLE_FRAMES = 3;
const KINDS = ["overlaps", "cutTexts", "unevenGaps", "idleFrames"];

const TITLES = [
  "Mail",
  "Harbor survey",
  "A tab with a title far too long for any sidebar, strip or list to show in full",
  "Train times",
  "Recipes",
  "Night watch",
];

const PANES = [
  "general",
  "appearance",
  "tabs",
  "search",
  "spaces",
  "privacy",
  "apps",
  "advanced",
  "askBefore",
  "previews",
  "links",
  "cleanUp",
  "searchEngine",
  "siteShortcuts",
  "shortcuts",
  "liveFolders",
  "filters",
  "sitePermissions",
  "appLinks",
  "extensions",
  "plugins",
  "codingAgents",
  "siteRules",
  "streaming",
];

/** The browser window's screens: how to open each, words that show it did, and how to put it away again. */
function windowScreens({ ask, run, menu, keys }) {
  const page = (url) => () => run("newTab", { url });
  const set = (settings) => run("updateSettings", settings);
  const size = (width, height = 800) => ask({ app: "windowParity", do: "resize", width, height });
  const start = () => run("activate", { id: "tab-0" });
  const escape = () => keys("escape");
  const site = (popover) => () => ask({ app: "site", do: "toggle", tab: "tab-0", ...(popover && { popover }) });
  const space = (open) => () => ask({ app: "spacePanel", open });
  const still = (reduceMotion) => ask({ app: "a11y", do: "preferences", reduceMotion });
  const closeSpace = () => ask({ app: "spacePanel", do: "close" });
  const split = () => run("createSplit", { tabs: ["tab-0", "tab-1"] }).then(start);
  const strip = { tabLayout: "top" };
  const bar = { addressBar: "toolbar", bookmarksBar: "always" };
  const usual = { tabLayout: "sidebar", addressBar: "sidebar", bookmarksBar: "never", sidebarPosition: "left", density: "comfortable" };

  return [
    ["window", start, "Address"],
    ["window-narrow", () => size(560), "Address", () => size(1280)],
    ["sidebar-right", () => set({ sidebarPosition: "right" }), "Address", () => set(usual)],
    ["sidebar-compact", () => set({ density: "compact" }), "Address", () => set(usual)],
    ["toolbar", () => set(bar), "Import Bookmarks"],
    ["toolbar-narrow", () => set(bar).then(() => size(560)), "Import Bookmarks", () => size(1280).then(() => set(usual))],
    ["top-tabs", () => set(strip), "Tab Strip"],
    ["top-tabs-narrow", () => set(strip).then(() => size(560)), "Tab Strip", () => size(1280).then(() => set(usual))],
    ["split", split, "Resize panes", () => menu("removeFromSplit")],
    ["split-narrow", () => split().then(() => size(640)), "Resize panes", () => size(1280).then(() => menu("removeFromSplit"))],
    ["command-bar", () => menu("focusCommandBar"), "Search or enter address", escape],
    ["new-tab-bar", () => menu("newTab"), "Recent Tabs", escape],
    ["search-tabs", () => menu("searchTabs"), "Search Tabs", escape],
    ["find", () => menu("findInPage"), "Next match", escape],
    ["find-replace", () => menu("findAndReplace"), "Replace All", escape],
    [
      "peek-find",
      () =>
        start()
          .then(() => run("openPeek", { from: "tab-0", url: "http://pages.example/Preview" }))
          .then(() => menu("findInPage")),
      "Next match",
      () => escape().then(() => menu("closeTab")),
    ],
    ["site-panel", site(), "This site", site()],
    ["zoom", site("zoom"), "Zoom: 100%", site("zoom")],
    ["new-menu", () => ask({ app: "newMenu", do: "toggle" }), "New Folder", () => ask({ app: "newMenu", do: "close" })],
    ["downloads-panel", () => menu("downloads"), "Show All Downloads", escape],
    ["space-look", space("look"), "Color hue", closeSpace],
    ["space-new", space("new"), "Take this tab", closeSpace],
    ["clear-data", () => menu("clearBrowsingData"), "Time range", escape],
    ["history", page("bay://history"), "Search history"],
    ["bookmarks", page("bay://bookmarks"), "Search bookmarks"],
    ["downloads", page("bay://library?q=downloads"), "Search downloads"],
    ["media", page("bay://library?q=media"), "Library"],
    ["easels", page("bay://library?q=easels"), "New Easel"],
    ["easel", () => menu("newEasel"), "Untitled Easel"],
    // It has controls that wait for something, which turn for as long as motion is allowed.
    ["controls", () => still(true).then(page("bay://design")), "Destructive", () => still(false).then(start)],
    ["library", () => menu("openLibrary|downloads"), "Archived Tabs"],
    ["library-spaces", () => menu("openLibrary|spaces"), "Archived Tabs"],
  ];
}

function settingsScreens({ ask, menu }) {
  const open = async (pane) => {
    await menu(`openSettings|${pane}`);

    for (const end = Date.now() + 5000; (await ask({ app: "settings" }))?.pane !== pane; await sleep(50)) {
      if (Date.now() > end) throw new Error(`Settings didn't go to ${pane}`);
    }
  };

  const mod = (step) => ask({ app: "plugins", do: "mod", step, id: "ghost-tabs" });
  // The preview before it adds the mod, when that screen is walked too.
  const previewed = !wanted.length || wanted.includes("settings-mod-preview");

  return [
    ...PANES.map((pane) => [`settings-${pane}`, () => open(pane), "Search Settings"]),
    // Previewing a mod shows the plugins page's Mods, which stay up once it's added.
    ["settings-mod-preview", () => open("plugins").then(() => mod("choose")), "What it changes", () => mod("apply")],
    ["settings-mods", () => (previewed ? open("plugins") : addMod(ask, "ghost-tabs").then(() => open("plugins"))), "Mods you added"],
  ];
}

/** Waits until the screen stops changing, and says how often it still draws. */
async function settled(ask) {
  const frames = async () => {
    const { windows } = await ask({ app: "a11y" });

    return new Map(windows.map((w) => [w.window, w.tree?.frame?.frame_number ?? 0]));
  };

  let before;
  let after = await frames();
  let drawn;

  for (const end = Date.now() + 5000; ;) {
    await sleep(500);
    before = after;
    after = await frames();
    drawn = [...after].map(([window, frame]) => ({ window, frames: 2 * (frame - (before.get(window) ?? 0)) })).filter((w) => w.frames > IDLE_FRAMES);

    if (!drawn.length || Date.now() > end) return drawn;
  }
}

/** Whether `words` name anything the windows drew. */
const shows = (windows, words) =>
  windows.some(
    ({ tree }) => tree?.texts.some(({ text }) => text === words) || Object.values(tree?.nodes ?? {}).some(({ drawn, aria }) => drawn && aria?.label === words),
  );

async function walk(app, screens) {
  const report = {};

  for (const [name, open, words, close] of screens.filter(([name]) => !wanted.length || wanted.includes(name))) {
    await open();
    // A window that has just opened isn't inspected until it is asked to be.
    for (const end = Date.now() + 8000; !shows((await app.ask({ app: "a11y", enabled: true })).windows, words); await sleep(100)) {
      if (Date.now() > end) throw new Error(`${name} didn't open: nothing says “${words}”`);
    }

    const idleFrames = await settled(app.ask);
    const { windows } = await app.ask({ app: "a11y" });
    const layouts = windows.map((w) => w.layout).filter((layout) => layout?.ready);
    const found = Object.fromEntries(KINDS.map((kind) => [kind, layouts.flatMap((layout) => layout[kind] ?? [])]));
    report[name] = { ...found, idleFrames };
    await close?.();
    // Let it finish leaving.
    await sleep(300);
  }

  return report;
}

const describe = {
  overlaps: ({ one, other }) => `${one.name ?? one.element} covers ${other.name ?? other.element}`,
  cutTexts: ({ text, why }) => `“${text.slice(0, 60)}” is ${why}`,
  unevenGaps: ({ controls, gaps }) => `gaps of ${gaps.join(", ")} between ${controls.map((c) => c.name ?? c.element).join(", ")}`,
  idleFrames: ({ frames }) => `draws ${frames} times a second while nothing happens`,
};

if (opt.help) {
  console.log("node scripts/gpui/layout-check.mjs [--app <build folder>] [--only window,history] [--font serif] [--mod paper] [--out <folder>]");
  process.exit(0);
}

/** Adds one of the mods Bay comes with. */
async function addMod(ask, id) {
  const mod = (step) => ask({ app: "plugins", do: "mod", step, id });
  await mod("choose");

  for (const end = Date.now() + 10000; !(await ask({ app: "plugins" })).mods.preview; await sleep(50)) {
    if (Date.now() > end) throw new Error(`No mod ${id}`);
  }

  await mod("apply");
}

/** Walks the screens in another font, or in one of the looks Bay comes with. */
async function dress({ ask, run }) {
  if (opt.font) await run("updateSettings", { interfaceFont: opt.font });
  if (opt.mod) await addMod(ask, opt.mod);
}

const wanted = opt.only.split(",").filter(Boolean);
const groups = [windowScreens, settingsScreens];
const names = new Set(groups.flatMap((screens) => screens({}).map(([name]) => name)));
for (const name of wanted) {
  if (!names.has(name)) throw new Error(`Unknown screen: ${name}`);
}

const walks = groups.map((screens) =>
  withScratchApp({ build: opt.app, tabs: TITLES }, async (app) => {
    await dress(app);

    return walk(app, screens(app));
  }),
);
// Both close their app before a failure in either ends the check.
await Promise.allSettled(walks);
const report = Object.assign({}, ...(await Promise.all(walks)));
mkdirSync(opt.out, { recursive: true });
writeFileSync(join(opt.out, "report.json"), `${JSON.stringify(report, null, 2)}\n`);
let problems = 0;

for (const [name, found] of Object.entries(report)) {
  for (const kind of KINDS) {
    for (const problem of found[kind]) {
      problems += 1;
      console.log(`${name}: ${describe[kind](problem)}`);
    }
  }
}

console.log(`${Object.keys(report).length} screens, ${problems} problems. ${join(opt.out, "report.json")}`);
process.exitCode = problems ? 1 : 0;
