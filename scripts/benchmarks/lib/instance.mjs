import { execFileSync } from "node:child_process";
import { basename, join } from "node:path";
import { forBuild, launchVariables, mergeLaunchEnv } from "./launchEnv.mjs";
import { isAlive } from "./pid.mjs";

export { isAlive, launchVariables, mergeLaunchEnv };

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const binaryOf = (app) =>
  join(
    app,
    "Contents/MacOS",
    execFileSync("plutil", ["-extract", "CFBundleExecutable", "raw", join(app, "Contents/Info.plist")])
      .toString()
      .trim(),
  );
export const appEnv = (app, env) => {
  const binary = binaryOf(app);
  const forThisBuild = forBuild(binary, env);
  if (basename(binary) !== "Netnyahoo") return forThisBuild;
  const legacy = Object.fromEntries(
    Object.entries(forThisBuild)
      .filter(([k]) => k.startsWith("ARDIA_"))
      .map(([k, v]) => [`NETNYAHOO_${k.slice("ARDIA_".length)}`, v]),
  );
  return { ...forThisBuild, ...legacy };
};
