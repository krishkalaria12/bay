#!/usr/bin/env node
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const workspace = fileURLToPath(new URL("../../../packages/rust/", import.meta.url));
const bin = join(homedir(), ".cargo", "bin");
const rustup = join(bin, process.platform === "win32" ? "cargo.exe" : "cargo");
const command = existsSync(rustup) ? rustup : "cargo";
const environment = { ...process.env, PATH: `${bin}${delimiter}${process.env.PATH || ""}` };

function invoke(executable, args, cwd, onLine) {
  return new Promise((resolve) => {
    const child = spawn(executable, args, {
      cwd,
      env: environment,
      stdio: ["inherit", onLine ? "pipe" : "inherit", "inherit"],
    });

    if (onLine) createInterface({ input: child.stdout }).on("line", onLine);

    const interrupt = () => child.kill("SIGINT");
    const terminate = () => child.kill("SIGTERM");

    process.on("SIGINT", interrupt);
    process.on("SIGTERM", terminate);
    child.on("error", (error) => console.error(`bay: couldn't start ${executable}: ${error.message}`));
    child.on("close", (status, signal) => {
      process.off("SIGINT", interrupt);
      process.off("SIGTERM", terminate);
      resolve(status ?? (signal === "SIGINT" ? 130 : signal === "SIGTERM" ? 143 : 1));
    });
  });
}

export function cargo(args) {
  return invoke(command, args, workspace);
}

export async function runCli(args) {
  let executable;

  const status = await invoke(
    command,
    ["build", "--quiet", "--locked", "-p", "bay-cli", "--bin", "bay", "--message-format=json-render-diagnostics"],
    workspace,
    (line) => {
      const message = JSON.parse(line);

      if (message.reason === "compiler-artifact" && message.target.name === "bay" && message.executable) executable = message.executable;
    },
  );

  if (status !== 0) return status;

  if (!executable) {
    console.error("bay: Cargo did not report the built executable");

    return 1;
  }

  return invoke(executable, args, process.cwd());
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exitCode = await cargo(process.argv.slice(2));
