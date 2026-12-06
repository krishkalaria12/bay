// Launch settings and process ownership for this benchmark only. instance.mjs retains its hidden-only contract.
import { commandIsBinary } from "../lib/instance.mjs";

export function benchEnvironment(inherited, scratch, { background = false, libraries = [] } = {}) {
  const env = { ...inherited };

  for (const key of [
    "BAY_BACKGROUND",
    "BAY_DEV_RENDER_HIDDEN",
    "BAY_CHROMIUM_SWITCHES",
    "DYLD_INSERT_LIBRARIES",
    "BAY_BENCH_LIBRARIES",
    "BAY_JS_LOCATION",
    "BAY_UPDATE_FEED_URL",
  ])
    delete env[key];

  Object.assign(env, scratch, { BAY_BENCH: "1", BAY_BENCH_MODE: background ? "background" : "foreground", BAY_BENCH_LIBRARIES: libraries.join(":") });

  if (background) Object.assign(env, { BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1", BAY_CHROMIUM_SWITCHES: "--disable-features=MacWebContentsOcclusion" });

  return env;
}

export function benchLaunchSpec(wrapper, binary, data, env, output) {
  if (env.BAY_DATA_DIR !== data || env.BAY_BENCH !== "1") throw new Error("benchmark launch requires its scratch data directory");

  return { command: "bash", args: [wrapper, binary], options: { cwd: data, env, stdio: ["ignore", output, output] } };
}

export function ownsProcess(info, expected) {
  return !!info && info.started === expected.started && commandIsBinary(info.command, expected.binary);
}

export function validForeground(evidence, pid) {
  return (
    Array.isArray(evidence?.windows) &&
    evidence.pid === pid &&
    evidence.frontPid === pid &&
    evidence.active === true &&
    evidence.windows.some(
      (window) =>
        window?.visible &&
        window.key &&
        window.occlusionVisible &&
        !window.miniaturized &&
        window.level === 0 &&
        window.alpha > 0 &&
        window.width >= 300 &&
        window.height >= 200 &&
        window.onScreen,
    )
  );
}
