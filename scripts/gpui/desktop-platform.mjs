// Windows/Linux launch of a staged GPUI build for scratch checks. No AppKit probes or installed profiles.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { tmpdir } from "node:os";
import { gpuiRequest, launch, sleep } from "../lib/instance.mjs";

export function inside(parent, child) {
  const rel = relative(parent, child);

  return !!rel && rel !== ".." && !rel.startsWith(`..${sep}`) && !isAbsolute(rel);
}

export function temporaryFixture(data, prefix) {
  // realpath handles macOS's /var -> /private/var and Windows junctions.
  data = realpathSync(data);
  const parents = [realpathSync(tmpdir()), ...(process.platform === "darwin" ? ["/private/tmp"] : [])];

  return parents.includes(dirname(data)) && data.split(sep).at(-1).startsWith(prefix);
}

export function checkedBuild(app, root) {
  app = realpathSync(resolve(app));

  if (!inside(realpathSync(root), app)) throw new Error("use a staged build inside this checkout");
  const manifest = JSON.parse(readFileSync(join(app, "app-manifest.json"), "utf8"));

  if (manifest.runtime !== "gpui") throw new Error(`expected a staged GPUI build at ${app}`);

  if (manifest.platform !== (process.platform === "win32" ? "windows" : "linux")) throw new Error("staged build platform does not match this host");

  execFileSync(
    process.platform === "win32" ? "python" : "python3",
    [join(root, "scripts", process.platform === "win32" ? "windows" : "linux", "build-app.py"), "--verify", app],
    { timeout: 120000, stdio: "pipe" },
  );

  return app;
}

export { gpuiRequest };

/** Turns on the accessibility tree, asking until the app that just started answers. */
export async function enableAccessibility(ask) {
  for (const end = Date.now() + 30000; ;) {
    try {
      await ask({ app: "a11y", enabled: true }, 1500);
      return;
    } catch (error) {
      if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
    }
  }
}

/** Waiting on, and finding elements in, the first window of the app that `ask` reaches. */
export function screen(ask) {
  return {
    /** The first answer from `check`, for up to 10 seconds. */
    async until(label, check) {
      for (const end = Date.now() + 10000; Date.now() < end; await sleep(40)) {
        const found = await check();
        if (found) return found;
      }
      throw new Error("Timed out waiting for " + label);
    },

    /** The middle of the element with this id, for a mouse step. */
    async point(id) {
      const tree = (await ask({ app: "a11y" })).windows[0]?.tree;
      const node = Object.values(tree?.nodes ?? {}).find((n) => n.element_id === `Name("${id}")` && n.bounds?.width > 0);
      if (!node) return;
      const { x, y, width, height } = node.bounds;
      return { x: (x + width / 2) / tree.frame.scale_factor, y: (y + height / 2) / tree.frame.scale_factor };
    },
  };
}

export function prepareDesktopDocuments(data, fixture) {
  // DocumentStore::DefaultDirectory appends BayDocuments to Chromium's user-data root.
  // The process record and GPUI dev harness still use the root passed as BAY_DATA_DIR.
  const documents = join(data, "BayDocuments");
  mkdirSync(documents, { recursive: true });

  if (fixture) writeFileSync(join(documents, "session.json"), JSON.stringify(fixture));
  writeFileSync(join(documents, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  writeFileSync(join(documents, "perf-probe"), "");
  writeFileSync(join(documents, "dev-harness"), "");

  return documents;
}

export async function launchDesktop(app, { data, background = false, fixture, env = {} }) {
  prepareDesktopDocuments(data, fixture);

  const inherited = Object.fromEntries(["DYLD_INSERT_LIBRARIES", "BAY_UPDATE_FEED_URL", "BAY_CHROMIUM_SWITCHES"].map((key) => [key, null]));

  const instance = await launch(app, {
    data,
    probe: true,
    onboarded: true,
    ready: false,
    env: { ...inherited, BAY_BACKGROUND: background ? "1" : null, BAY_DEV_RENDER_HIDDEN: null, ...env },
  });

  instance.ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive: () => instance.stillOwned() });

  try {
    // Harness::new ignores an old request. Only repeat this read-only handshake.
    for (const end = Date.now() + 60000; ;) {
      try {
        await instance.ask({ get: "session" }, 1500);
        break;
      } catch (error) {
        if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
      }
    }
  } catch (error) {
    await instance.quit({ graceful: false });
    throw error;
  }

  return instance;
}
