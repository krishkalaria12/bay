// Run with Node 24 after installing apps/telemetry's dependencies. Keep the
// complete local database and captured request bodies in a private scratch dir.
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdir, open, readFile, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { publicIssue } from "../../apps/telemetry/src/feedback.ts";

const {
  values: { local, port = "0" },
} = parseArgs({ options: { local: { type: "string" }, port: { type: "string" } } });
if (!local) throw new Error("Usage: node scripts/telemetry/local-collector.mjs --local DIR [--port PORT]");
const output = resolve(local);
await mkdir(output, { recursive: true, mode: 0o700 });
const state = join(output, ".wrangler");
process.chdir(fileURLToPath(new URL("../../apps/telemetry/", import.meta.url)));
const require = createRequire(join(process.cwd(), "package.json"));
const { unstable_dev } = require("wrangler");
execFileSync(process.execPath, ["node_modules/wrangler/bin/wrangler.js", "d1", "migrations", "apply", "bay-telemetry", "--local", "--persist-to", state], {
  stdio: ["ignore", "ignore", "inherit"],
});
const worker = await unstable_dev("src/index.ts", {
  config: "wrangler.jsonc",
  local: true,
  ip: "127.0.0.1",
  port: 0,
  persistTo: state,
  vars: { GITHUB_TOKEN: "", GITHUB_REPO: "" },
  experimental: { disableExperimentalWarning: true, watch: false, forceLocal: true },
});
async function record(path, bytes, response, part) {
  if (path === "/otel/v1/logs") {
    await writeFile(join(output, "otel-" + randomUUID() + ".json"), bytes, { mode: 0o600 });
  } else if (path === "/api/feedback") {
    const { id } = JSON.parse(response);
    const dir = join(output, id);
    await mkdir(join(dir, "files"), { recursive: true, mode: 0o700 });
    await writeFile(join(dir, "report.json"), bytes, { mode: 0o600 });
  } else {
    const [, id, file] = /^\/api\/feedback\/(FB-[A-F0-9]{16})\/(?:complete|files\/([A-Za-z0-9][\w.-]{0,79}))$/.exec(path);
    const dir = join(output, id);
    if (file && part) {
      const path = join(dir, "files", file);
      const handle = await open(path, "r+").catch(() => open(path, "wx+", 0o600));
      try {
        await handle.write(bytes, 0, bytes.length, (Number(part) - 1) * 5 * 1024 * 1024);
      } finally {
        await handle.close();
      }
    } else if (file) {
      try {
        await writeFile(join(dir, "files", file), bytes, { mode: 0o600, flag: "wx" });
      } catch (error) {
        if (error.code !== "EEXIST") throw error;
      }
    } else {
      const { kind } = JSON.parse(await readFile(join(dir, "report.json"), "utf8"));
      await writeFile(join(dir, "issue.json"), JSON.stringify(publicIssue(id, kind)), { mode: 0o600 });
    }
  }
}
const server = createServer(async (req, res) => {
  try {
    const [path, query] = req.url.split("?");
    if (!["POST", "PUT"].includes(req.method) || !(path === "/otel/v1/logs" || /^\/api\/feedback(?:\/[\w./-]+)?$/.test(path))) {
      res.writeHead(404).end();
      return;
    }
    const chunks = [];
    let size = 0;
    for await (const chunk of req) {
      size += chunk.length;
      if (size > (req.method === "PUT" ? 100_000_000 : 524288)) {
        res.writeHead(413).end();
        return;
      }
      chunks.push(chunk);
    }
    const bytes = Buffer.concat(chunks);
    const headers = new Headers();
    for (const key of ["authorization", "x-bay-key", "content-type"]) if (req.headers[key]) headers.set(key, req.headers[key]);
    const reply = await fetch(`http://127.0.0.1:${worker.port}${req.url}`, { method: req.method, body: bytes, headers });
    const response = await reply.text();
    if (reply.ok) await record(path, bytes, response, new URLSearchParams(query).get("part"));
    res.writeHead(reply.status, { "content-type": reply.headers.get("content-type") ?? "text/plain", "cache-control": "no-store" }).end(response);
  } catch (error) {
    console.error(error.message);
    res.writeHead(500).end();
  }
});
server.listen(Number(port), "127.0.0.1", () => {
  console.log(`BAY_TEST_TELEMETRY_ENDPOINT=http://127.0.0.1:${server.address().port}/otel/v1/logs`);
});
for (const signal of ["SIGINT", "SIGTERM"])
  process.once(signal, async () => {
    server.close();
    await worker.stop();
  });
