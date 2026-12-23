// Records Claude Code booking a table on the Harbor & Pine page through `bay mcp serve`.
// Run from the repository root with the filming copy started and the demo site served on 8765.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { activate, data, glide, menu, movie, rig, takes, tap } from "./live.mjs";

const bay = {
  command: resolve("target/debug/bay"),
  args: ["mcp", "serve", "--agent", "claude-code"],
  env: { BAY_DATA_DIR: data, BAY_BACKGROUND: "1" },
};
const config = rig + "/mcp.json";
writeFileSync(config, JSON.stringify({ mcpServers: { bay: { type: "stdio", ...bay } } }));
// First use: an agent's first request brings up Bay's consent dialog, answered on camera.
if (process.argv[2] === "consent") {
  const server = spawn(bay.command, bay.args, {
    env: { ...process.env, ...bay.env },
    stdio: ["pipe", "ignore", "inherit"],
  });
  const send = (o) => server.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...o }) + "\n");
  send({ id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "claude-code", version: "2" } } });
  await sleep(500);
  send({ method: "notifications/initialized" });
  await activate("table");
  await sleep(1500);
  await movie("consent", 6, async (mark) => {
    await sleep(600);
    mark("ask");
    send({ id: 2, method: "tools/call", params: { name: "list_tabs", arguments: {} } });
    await sleep(1100);
    await glide(832, 534, 40);
    await sleep(160);
    mark("allow");
    await tap(832, 534, 2);
    await sleep(1200);
  });
  server.kill();
  process.exit();
}
const prompt =
  "Book me a table at Harbor & Pine: 4 people, Friday the 15th at 19:30, by the window. Name Sam Rivera, sam@example.com. Mention it's a birthday. The page is open in Bay.";
await activate("table");
await menu("reload");
await sleep(2500);
const events = [];
await movie("agent", 75, async (t) => {
  await sleep(1500);
  events.push({ t: t(), kind: "prompt", text: prompt });
  const child = spawn(
    "claude",
    [
      "-p",
      prompt,
      "--mcp-config",
      config,
      "--strict-mcp-config",
      "--allowedTools",
      "mcp__bay__list_tabs,mcp__bay__read_page,mcp__bay__click,mcp__bay__type,mcp__bay__screenshot",
      "--disallowedTools",
      "Bash,Skill,Read,Write,Edit",
      "--output-format",
      "stream-json",
      "--verbose",
    ],
    { cwd: rig + "/agent", stdio: ["ignore", "pipe", "inherit"] },
  );
  for await (const line of createInterface({ input: child.stdout })) {
    try {
      events.push({ t: t(), event: JSON.parse(line) });
    } catch {}
  }
  events.push({ t: t(), kind: "exit" });
});
// Keep only Bay tool calls, results and replies; the raw stream holds session ids and screenshots.
const log = [];
for (const { t, kind, text, event } of events) {
  const at = Math.round(t * 100) / 100;
  if (kind === "prompt") log.push({ t: at, prompt: text });
  for (const c of event?.message?.content ?? []) {
    if (c.type === "tool_use" && c.name.startsWith("mcp__bay__")) {
      const { tab: _tab, ...input } = c.input;
      log.push({ t: at, tool: c.name.slice(10), input });
    } else if (c.type === "text" && event.type === "assistant") log.push({ t: at, say: c.text });
  }
}
writeFileSync(takes + "/agent.log.json", JSON.stringify(log, null, 1));
