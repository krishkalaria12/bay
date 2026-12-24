#!/usr/bin/env node
// Inspect a running scratch instance through its own AccessKit tree, without OS input or accessibility access.
import { mkdir, readFile, realpath, rename, writeFile } from "node:fs/promises";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { setTimeout as delay } from "node:timers/promises";
import { checkedBuild, launchDesktop, temporaryFixture } from "./desktop-platform.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
let target;

const { values: opt } = parseArgs({
  options: {
    "data-dir": { type: "string" },
    app: { type: "string" },
    out: { type: "string" },
    panes: { type: "string", default: "" },
    strict: { type: "boolean", default: false },
    keyboard: { type: "boolean", default: false },
    help: { type: "boolean", short: "h" },
  },
});

if (opt.help || !opt["data-dir"]) {
  console.log(
    "node scripts/gpui/a11y-check.mjs --data-dir target/<scratch> [--panes general,tabs,appearance] [--out <new-folder>] [--strict] [--keyboard] [--app <staged-gpui-dir>]\nWindows/Linux --app launches the staged build against the supplied scratch data.\nRun against a hidden BAY_BACKGROUND=1 instance on target data or a marked /private/tmp/bay-gpui-a11y-* fixture. Saves real AccessKit trees, missing names, focus actions and Tab stops.\nWithout --app, inspects an existing instance. Does not request permissions or write system preferences. --strict fails on unnamed controls or click targets without a role/id.",
  );
  process.exit(opt.help ? 0 : 2);
}

await mkdir(join(root, "target"), { recursive: true });

target = await realpath(join(root, "target"));

function underTarget(path) {
  const rel = relative(target, path);

  if (!rel || rel === ".." || rel.startsWith(`..${sep}`) || isAbsolute(rel)) throw new Error("Use a scratch path inside target");

  return path;
}

const data = await realpath(resolve(opt["data-dir"]));

const isTemporaryFixture =
  temporaryFixture(data, "bay-gpui-a11y-") && JSON.parse(await readFile(join(data, ".bay-a11y-scratch"), "utf8"))?.purpose === "gpui-accessibility-check";

if (!isTemporaryFixture) underTarget(data);

const out = underTarget(resolve(opt.out ?? join(target, "a11y", new Date().toISOString().replaceAll(":", "-"))));

await mkdir(out, { recursive: true });

const panes = opt.panes.split(",").filter(Boolean);
const allowed = new Set([
  "general",
  "askBefore",
  "appearance",
  "tabs",
  "previews",
  "links",
  "cleanUp",
  "search",
  "searchEngine",
  "siteShortcuts",
  "shortcuts",
  "privacy",
  "filters",
  "advanced",
  "siteRules",
  "streaming",
]);

for (const pane of panes) if (!allowed.has(pane)) throw new Error(`Pane ${pane} needs a separate fixture to avoid personal integrations`);

let sequence = 0;

async function ask(command, timeout = 15000) {
  const id = `a11y-${process.pid}-${++sequence}`;
  const temporary = join(data, "a11y-request.tmp");
  await writeFile(temporary, `// ${id}\n${JSON.stringify(command)}\n`);
  await rename(temporary, join(data, "dev-eval.js"));
  const deadline = Date.now() + timeout;

  while (Date.now() < deadline) {
    try {
      const answer = JSON.parse(await readFile(join(data, "dev-eval-result.json"), "utf8"));

      if (answer.id === id) {
        if (answer.error || answer.result?.error) throw new Error(answer.error ?? answer.result.error);

        return answer.result;
      }
    } catch (error) {
      if (error.code !== "ENOENT" && !(error instanceof SyntaxError)) throw error;
    }

    await delay(50);
  }

  throw new Error(`No response from scratch app for ${JSON.stringify(command)}`);
}

async function capture(name, expectedTitle) {
  const before = await ask({ app: "a11y", enabled: true });
  const frames = new Map(before.windows.map((w) => [w.window, w.tree?.frame?.frame_number ?? 0]));
  const deadline = Date.now() + 10000;
  let state;

  do {
    state = await ask({ app: "a11y" });
    const populated = state.windows?.filter((w) => w.tree?.frame?.node_count > 1 && w.tree.frame.frame_number > (frames.get(w.window) ?? 0)) ?? [];

    if (populated.length && (!expectedTitle || populated.some((w) => w.tree.frame.window_title?.includes(expectedTitle)))) break;
    await delay(50);
  } while (Date.now() < deadline);

  if (
    !state.windows?.some(
      (w) =>
        w.tree?.frame?.node_count > 1 &&
        w.tree.frame.frame_number > (frames.get(w.window) ?? 0) &&
        (!expectedTitle || w.tree.frame.window_title?.includes(expectedTitle)),
    )
  )
    throw new Error(`No fresh accessibility tree at ${name}`);
  await writeFile(join(out, `${name}.json`), `${JSON.stringify(state, null, 2)}\n`);

  return {
    screen: name,
    windows: state.windows
      .filter((w) => w.tree)
      .map((w) => ({
        title: w.tree.frame.window_title,
        controls: w.audit.controls,
        unnamed: w.audit.unnamed,
        notFocusable: w.audit.notFocusable,
        notTabStops: w.audit.notTabStops,
        unexposed: w.audit.unexposed ?? [],
      })),
  };
}

let launched;

try {
  if (opt.app) {
    if (process.platform === "darwin") throw new Error("--app is for Windows/Linux; use the existing macOS scratch launcher");
    launched = await launchDesktop(checkedBuild(opt.app, root), { data, background: true });
  }

  const readinessDeadline = Date.now() + 30000;
  let ready = false;

  while (!ready && Date.now() < readinessDeadline) {
    try {
      await ask({ app: "a11y" }, 500);
      ready = true;
    } catch (error) {
      if (!error.message.startsWith("No response from scratch app")) throw error;
    }
  }

  if (!ready) throw new Error("Scratch app did not initialize its harness");

  const rows = [];

  try {
    rows.push(await capture("window"));

    for (const pane of panes) {
      await ask({ app: "menu", id: `openSettings|${pane}` });
      const deadline = Date.now() + 10000;
      let destination;

      do {
        destination = await ask({ app: "settings" });

        if (destination.pane === pane) break;
        await delay(50);
      } while (Date.now() < deadline);

      if (destination.pane !== pane) throw new Error(`Settings did not reach ${pane}`);
      rows.push(await capture(`settings-${pane}`, "Settings"));
    }

    if (opt.keyboard) {
      const browser = (await ask({ get: "windows" }))[0];

      if (!browser) throw new Error("Keyboard check needs the sidebar fixture window");
      await ask({ app: "menu", id: "focusSidebar", window: browser.id });
      await ask({ app: "keys", keys: ["down"] });
      rows.push(await capture("keyboard-sidebar-arrow"));

      const sidebarTree = (state) =>
        state.windows
          .map((w) => w.tree)
          .find((tree) => Object.values(tree?.nodes ?? {}).some((n) => n.aria?.role === "Navigation" && n.aria?.label === "Sidebar"));

      const arrowTree = sidebarTree(await ask({ app: "a11y" }));
      const descendant = arrowTree?.nodes[arrowTree.active_descendant_focus];

      if (!descendant?.aria?.label) throw new Error("Sidebar arrows did not expose a named active descendant");
      await ask({ app: "keys", keys: ["tab"] });
      rows.push(await capture("keyboard-next-control"));
      const tabTree = sidebarTree(await ask({ app: "a11y" }));
      const focused = tabTree?.nodes[tabTree.gpui_focus];

      if (!focused?.tab_stop || focused.aria.role === "Navigation") throw new Error("Tab did not leave sidebar navigation for a control");
      await ask({ app: "keys", keys: ["shift-tab"] });
      rows.push(await capture("keyboard-previous-sidebar"));
      const previousTree = sidebarTree(await ask({ app: "a11y" }));
      const previous = previousTree?.nodes[previousTree.gpui_focus];

      if (!previous?.tab_stop || previous.aria.role !== "Navigation") throw new Error("Shift-Tab did not return to sidebar navigation");
    }

    const preferences = await ask({ app: "a11y", do: "preferences", reduceMotion: true, increaseContrast: true });

    if (!preferences.reduceMotion || !preferences.increaseContrast) throw new Error("Display preference overrides did not apply");
    rows.push(await capture("reduced-motion-increased-contrast"));
    const unnamed = rows.flatMap((r) => r.windows.flatMap((w) => w.unnamed));
    const unexposed = rows.flatMap((r) => r.windows.flatMap((w) => w.unexposed));

    const report = {
      scope:
        "Rendered AccessKit controls in these scratch screens only. OS screen readers, offscreen/virtualized controls and arrow traversal require separate acceptance.",
      rows,
      unnamed: unnamed.length,
      unexposed: unexposed.length,
    };

    await writeFile(join(out, "report.json"), `${JSON.stringify(report, null, 2)}\n`);
    console.log(JSON.stringify({ out, screens: rows.length, unnamed: unnamed.length, unexposed: unexposed.length }));

    if (opt.strict && (unnamed.length || unexposed.length)) process.exitCode = 1;
  } finally {
    await ask({ app: "a11y", do: "resetPreferences", enabled: false });
  }
} finally {
  if (launched) await launched.quit({ graceful: false });
}
