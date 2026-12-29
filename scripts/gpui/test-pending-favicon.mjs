// Run against a development bundle with node scripts/gpui/test-pending-favicon.mjs.
// Hold each response until the sidebar has rendered the state under test.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { screen } from "./desktop-platform.mjs";
import { withScratchApp } from "./scratch.mjs";

const red = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAF0lEQVR4nGP4z8BAEiJN9aiGUQ1DSgMAkPn/Afnh+ngAAAAASUVORK5CYII=", "base64");
const blue = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFUlEQVR4nGNgYPhPIhrVMKph2GoAAJLb/wFh5Z4RAAAAAElFTkSuQmCC", "base64");
const held = new Map();
const server = createServer((req, res) => {
  res.setHeader("Cache-Control", "no-store");
  if (req.url === "/a.png" || req.url === "/again.png") return res.writeHead(200, { "Content-Type": "image/png" }).end(red);
  if (req.url === "/a" || req.url === "/again") {
    return res.writeHead(200, { "Content-Type": "text/html" }).end(`<title>Site A</title><link rel="icon" href="${req.url}.png">
      <script>onload = async () => { location.href = await (await fetch("/go")).text() }</script>`);
  }
  if (["/go", "/cancel", "/redirect", "/b", "/blue.png"].includes(req.url)) held.set(req.url, res);
  else res.writeHead(404).end();
});

await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const a = `http://127.0.0.1:${server.address().port}`;
const b = `http://localhost:${server.address().port}`;
try {
  await withScratchApp({ build: process.argv[2] }, async ({ ask, run, menu }) => {
    const { until } = screen(ask);
    const tab = () => ask({ get: "tab", id: "tab-0" });
    const nodes = async () => Object.values((await ask({ app: "a11y" })).windows[0]?.tree?.nodes ?? {});
    const globe = async () => (await nodes()).some((node) => node.aria?.label === "Loading another site");
    await ask({ app: "a11y", enabled: true });
    async function leave(path, destination) {
      await run("navigate", { id: "tab-0", url: a + path });
      await until("Site A's favicon", async () => held.has("/go") && (await tab()).favicon === a + path + ".png");
      held.get("/go").end(destination);
      held.delete("/go");
    }

    await leave("/a", b + "/cancel");
    await until("pending cross-site icon", () => held.has("/cancel") && globe());
    assert.equal((await tab()).url, a + "/a");
    await menu("stop");
    await until("restored site icon", async () => !(await globe()));
    assert.equal((await tab()).favicon, a + "/a.png");

    await leave("/again", a + "/redirect");
    await until(
      "same-site request",
      async () => held.has("/redirect") && (await nodes()).some((n) => n.aria?.role === "Tab" && n.aria.label.includes("loading")),
    );
    assert.ok(!(await globe()));
    held
      .get("/redirect")
      .writeHead(302, { Location: b + "/b" })
      .end();
    await until("pending redirected icon", () => held.has("/b") && globe());
    held.get("/b").writeHead(200, { "Content-Type": "text/html" }).end('<title>Site B</title><link rel="icon" href="/blue.png">');
    await until("Site B's placeholder", async () => held.has("/blue.png") && (await tab()).url === b + "/b" && !(await globe()));
    assert.equal((await tab()).favicon, null);
    held.get("/blue.png").writeHead(200, { "Content-Type": "image/png" }).end(blue);
    await until("Site B's favicon", async () => (await tab()).favicon === b + "/blue.png");
  });
} finally {
  server.close();
  server.closeAllConnections();
}
