// Windows/Linux launch and process accounting for Phase 5. No AppKit probes or installed profiles.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, renameSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { tmpdir } from "node:os";
import { launch, sleep } from "../lib/instance.mjs";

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

export function checkedBuild(app, root, runtime) {
  app = realpathSync(resolve(app));

  if (!inside(realpathSync(root), app)) throw new Error("use a staged build inside this checkout");
  const manifest = JSON.parse(readFileSync(join(app, "app-manifest.json"), "utf8"));

  if ((manifest.runtime ?? "webui") !== runtime) throw new Error(`expected a staged ${runtime} build at ${app}`);

  if (manifest.platform !== (process.platform === "win32" ? "windows" : "linux")) throw new Error("staged build platform does not match this host");

  execFileSync(
    process.platform === "win32" ? "python" : "python3",
    [join(root, "scripts", process.platform === "win32" ? "windows" : "linux", "build-app.py"), "--verify", app],
    { timeout: 120000, stdio: "pipe" },
  );

  return app;
}

export async function gpuiRequest(data, command, { timeout = 15000, alive = () => true } = {}) {
  const id = `desktop-${process.pid}-${Date.now()}-${Math.random()}`;
  const next = join(data, "dev-eval.next");
  writeFileSync(next, `// ${id}\n${JSON.stringify(command)}\n`);
  renameSync(next, join(data, "dev-eval.js"));

  for (const end = Date.now() + timeout; Date.now() < end; await sleep(50)) {
    if (!alive()) throw new Error("GPUI exited while waiting for its harness");

    try {
      const answer = JSON.parse(readFileSync(join(data, "dev-eval-result.json"), "utf8"));

      if (answer.id !== id) continue;

      if (answer.error || answer.result?.error) throw new Error(answer.error ?? answer.result.error);

      return answer.result;
    } catch (error) {
      if (error.code !== "ENOENT" && !(error instanceof SyntaxError)) throw error;
    }
  }

  throw new Error("GPUI harness timed out");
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

export async function launchDesktop(app, runtime, { data, background = false, fixture, env = {} }) {
  prepareDesktopDocuments(data, fixture);

  const inherited = Object.fromEntries(
    ["DYLD_INSERT_LIBRARIES", "BAY_BENCH_LIBRARIES", "BAY_JS_LOCATION", "BAY_UPDATE_FEED_URL", "BAY_CHROMIUM_SWITCHES"].map((key) => [key, null]),
  );

  const instance = await launch(app, {
    data,
    probe: true,
    js: "none",
    onboarded: true,
    ready: runtime === "webui",
    env: { ...inherited, BAY_BACKGROUND: background ? "1" : null, BAY_DEV_RENDER_HIDDEN: null, ...env },
  });

  instance.ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive: () => instance.stillOwned() });

  if (runtime === "gpui") {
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
  }

  return instance;
}

export function linuxStat(text, ticks, pageBytes, at) {
  // comm may contain spaces and parentheses; fields after its last ')' start at state.
  const match = text.match(/^(\d+) \((.*)\) (.*)$/s);

  if (!match) throw new Error("invalid /proc stat");
  const fields = match[3].trim().split(/\s+/);

  return {
    pid: Number(match[1]),
    ppid: Number(fields[1]),
    started: fields[19],
    cpuNs: ((Number(fields[11]) + Number(fields[12])) * 1e9) / ticks,
    rssBytes: Number(fields[21]) * pageBytes,
    at,
  };
}

export function processTree(rows, pid) {
  const found = rows.filter((row) => row.pid === pid);
  const seen = new Set(found.map((row) => row.pid));

  for (let i = 0; i < found.length; i++) {
    for (const row of rows)
      if (row.ppid === found[i].pid && !seen.has(row.pid)) {
        seen.add(row.pid);
        found.push(row);
      }
  }

  if (!found.length) throw new Error(`measured process ${pid} exited`);

  return found;
}

const command = (binary, args) => execFileSync(binary, args, { encoding: "utf8", timeout: 30000, maxBuffer: 32 << 20 }).trim();
const powershell = (script) => command("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; " + script]);

export function windowsProcesses(rows, at) {
  return rows.map((row) => ({
    pid: row.ProcessId,
    ppid: row.ParentProcessId,
    started: row.CreationDate,
    cpuNs: (Number(row.KernelModeTime) + Number(row.UserModeTime)) * 100,
    rssBytes: Number(row.WorkingSetSize),
    at,
  }));
}

export function processSampler(platform = process.platform) {
  if (platform === "linux") {
    const ticks = Number(command("getconf", ["CLK_TCK"]));
    const pageBytes = Number(command("getconf", ["PAGESIZE"]));

    return (pid) => {
      const at = Date.now();

      const rows = readdirSync("/proc")
        .filter((name) => /^\d+$/.test(name))
        .flatMap((name) => {
          try {
            return [linuxStat(readFileSync(`/proc/${name}/stat`, "utf8"), ticks, pageBytes, at)];
          } catch (error) {
            if (["ENOENT", "ESRCH", "EACCES"].includes(error.code)) return [];
            throw error;
          }
        });

      return processTree(rows, pid);
    };
  }

  if (platform === "win32")
    return (pid) => {
      const rows = JSON.parse(
        powershell(
          "@(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,CreationDate,KernelModeTime,UserModeTime,WorkingSetSize) | ConvertTo-Json -Compress",
        ),
      );

      const at = Date.now();

      return processTree(windowsProcesses(rows, at), pid);
    };

  throw new Error(`unsupported measurement platform: ${platform}`);
}

export function memorySample(rows, pid) {
  return {
    metric: process.platform === "win32" ? "working-set bytes" : "resident-set bytes",
    browserBytes: rows.find((row) => row.pid === pid).rssBytes,
    treeBytes: rows.reduce((sum, row) => sum + row.rssBytes, 0),
    raw: rows,
  };
}

export function cpuSample(before, after) {
  const matched = after.filter((row) => before.some((first) => first.pid === row.pid && first.started === row.started));

  const cpuPercent = matched.reduce((sum, row) => {
    const first = before.find((candidate) => candidate.pid === row.pid);
    const seconds = (row.at - first.at) / 1000;

    if (!(seconds > 0) || row.cpuNs < first.cpuNs) throw new Error("invalid process CPU interval");

    return sum + ((row.cpuNs - first.cpuNs) / 1e9 / seconds) * 100;
  }, 0);

  return {
    cpuPercent,
    matchedPids: matched.map((row) => row.pid),
    startedOrExited: before.length !== matched.length || after.length !== matched.length,
    idleWakeupsPerSecond: null,
    interruptWakeupsPerSecond: null,
  };
}

export function foregroundEvidence(pid, platform = process.platform) {
  if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error("invalid measured PID");

  if (platform === "win32") {
    const front = Number(
      powershell(
        'Add-Type -TypeDefinition \'using System; using System.Runtime.InteropServices; public class BayForeground { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid); }\'; [uint32]$frontPid=0; [void][BayForeground]::GetWindowThreadProcessId([BayForeground]::GetForegroundWindow(), [ref]$frontPid); $frontPid',
      ),
    );

    return { method: "GetForegroundWindow", frontPid: front, active: front === pid, occlusionVerified: false };
  }

  if (platform === "linux" && process.env.DISPLAY && !process.env.WAYLAND_DISPLAY && process.env.XDG_SESSION_TYPE !== "wayland") {
    const window = command("xdotool", ["getactivewindow"]);
    const front = Number(command("xdotool", ["getwindowpid", window]));

    return { method: "X11 active window", frontPid: front, active: front === pid, occlusionVerified: false };
  }

  return { method: "unavailable on native Wayland", active: null, occlusionVerified: false };
}

export function readJsonLines(path) {
  if (!existsSync(path)) return [];

  return readFileSync(path, "utf8")
    .split("\n")
    .filter(Boolean)
    .flatMap((line) => {
      try {
        return [JSON.parse(line)];
      } catch {
        return [];
      }
    });
}
