import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync, readlinkSync } from "node:fs";

export function signalState(target, signal = (to, sig) => process.kill(to, sig)) {
  try {
    signal(target, 0);
    return "running";
  } catch (error) {
    return error?.code === "EPERM" ? "unsignalable" : "gone";
  }
}

const validPid = (pid) => Number.isSafeInteger(pid) && pid > 0 && pid <= 0x7fffffff;

export const isAlive = (pid) => validPid(pid) && signalState(pid) !== "gone";

const defaultProcDeps = {
  pid: () => process.pid,
  readdir: (path) => readdirSync(path),
  readFile: (path) => readFileSync(path, "utf8"),
  readlink: (path) => readlinkSync(path, "utf8"),
  spawn: (cmd, args, options) => spawnSync(cmd, args, options),
};

function resolveDeps(deps) {
  if (!deps) return defaultProcDeps;
  return {
    pid: typeof deps.pid === "number" ? () => deps.pid : (deps.pid ?? defaultProcDeps.pid),
    readdir: deps.readdir ?? defaultProcDeps.readdir,
    readFile: deps.readFile ?? defaultProcDeps.readFile,
    readlink: deps.readlink ?? defaultProcDeps.readlink,
    spawn: deps.spawn ?? defaultProcDeps.spawn,
  };
}

function procHidesSome(deps) {
  return deps
    .readFile("/proc/self/mountinfo")
    .split("\n")
    .some((line) => line.split(" ")[4] === "/proc" && /[ ,]hidepid=(?!(0|off)(,|$))/.test(line));
}

function procMatchesPidNamespace(deps) {
  const selfPid = String(deps.pid());
  if (deps.readlink("/proc/self") !== selfPid) return false;
  const nsPidLine = deps
    .readFile("/proc/self/status")
    .split("\n")
    .find((line) => line.startsWith("NSpid:"));
  if (!nsPidLine) return false;
  const nsPids = nsPidLine.slice("NSpid:".length).trim().split(/\s+/);
  return nsPids.length === 1 && nsPids[0] === selfPid;
}

function procUnavailable(deps) {
  return procHidesSome(deps) || !procMatchesPidNamespace(deps);
}

export function processTableHidden(deps) {
  const platform = deps?.platform ?? process.platform;
  if (platform !== "linux") return false;
  try {
    return procUnavailable(resolveDeps(deps));
  } catch {
    return true;
  }
}

function linuxProcessTable(deps) {
  if (procUnavailable(deps)) return null;
  const table = [];
  for (const name of deps.readdir("/proc")) {
    if (!/^\d+$/.test(name)) continue;
    let stat;
    try {
      stat = deps.readFile(`/proc/${name}/stat`);
    } catch (error) {
      if (error?.code === "ENOENT" || error?.code === "ESRCH") continue;
      throw error;
    }
    const end = stat.lastIndexOf(") ");
    if (end === -1) return null;
    const fields = stat.slice(end + 2).split(" ");
    const pgid = Number(fields[2]);
    const threads = Number(fields[17]);
    if (!Number.isSafeInteger(pgid) || !Number.isSafeInteger(threads)) return null;
    table.push({ pgid, zombie: fields[0] === "Z" && threads <= 1 });
  }
  return table;
}

function psProcessTable(deps) {
  const ps = deps.spawn("ps", ["-A", "-o", "pgid=,stat="], { encoding: "utf8", timeout: 2000 });
  if (ps.status !== 0 || typeof ps.stdout !== "string") return null;
  const output = ps.stdout.trim();
  if (!output) return null;
  return output.split("\n").map((line) => {
    const [pgid, stat = ""] = line.trim().split(/\s+/);
    return { pgid: Number(pgid), zombie: stat.startsWith("Z") };
  });
}

function groupMembers(pgid, deps) {
  const platform = deps?.platform ?? process.platform;
  if (platform === "win32") return null;
  const resolved = resolveDeps(deps);
  try {
    const table = platform === "linux" ? linuxProcessTable(resolved) : psProcessTable(resolved);
    return table?.filter((member) => member.pgid === pgid) ?? null;
  } catch {
    return null;
  }
}

export function groupAlive(pgid, deps) {
  if (!validPid(pgid) || pgid <= 1) return false;
  const probe = () => signalState(-pgid, deps?.signal);
  if (probe() === "gone") return false;
  const scan = () => {
    const members = deps?.members ? deps.members(pgid) : groupMembers(pgid, deps);
    if (members === null) return "inconclusive";
    if (members.length === 0) return probe() === "gone" ? "gone" : "inconclusive";
    return members.every((member) => member.zombie) ? "zombies" : "live";
  };
  const first = scan();
  if (first === "gone") return false;
  if (first !== "zombies") return true;
  const second = scan();
  return second !== "gone" && second !== "zombies";
}

export const signalable = (pid) => validPid(pid) && signalState(pid) === "running";

export function signalableFrom(pidFile) {
  try {
    return signalable(Number(readFileSync(pidFile, "utf8").trim()));
  } catch {
    return false;
  }
}

export function trySignal(pid, sig, report = (text) => process.stderr.write(`${text}\n`)) {
  try {
    process.kill(pid, sig);
    return true;
  } catch (error) {
    report(`couldn't send ${sig} to pid ${pid}: ${error?.code ?? error?.message ?? error}`);
    return false;
  }
}
