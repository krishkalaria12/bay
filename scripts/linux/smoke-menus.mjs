// Pictures of the sidebar's and a page's right-click menus, for a person to look at.
import { execFileSync } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";
import { harness, waitFor, xdotool } from "./smoke-harness.mjs";

const [, , data, window, pictures] = process.argv;
const { ask, button } = harness(data);
const menus = () => execFileSync("xwininfo", ["-root", "-children"], { encoding: "utf8" }).match(/^ +0x\S+/gm).length;

async function picture(name, x, y) {
  const before = menus();
  xdotool("mousemove", "--window", window, x, y, "click", "3");
  await waitFor(`the ${name} menu`, () => menus() > before);
  // Over a row, so the picture shows its highlight.
  xdotool("mousemove_relative", "40", "60");
  await delay(1000);
  execFileSync("import", ["-window", "root", `${pictures}/${name}-menu.png`]);
  xdotool("key", "Escape");
  await waitFor(`the ${name} menu to close`, () => menus() <= before);
}

const url = "data:text/html,<title>Menu</title><h1>A page</h1>";
const id = await ask({ run: "newTab", args: { url } });
await waitFor("the page to load", async () => (await ask({ get: "tab", id })).title === "Menu");
const { width, height } = JSON.parse(xdotool("getwindowgeometry", "--shell", window).replace(/[^]*WIDTH=(\d+)\s+HEIGHT=(\d+)[^]*/, '{"width":$1,"height":$2}'));
await ask({ app: "a11y", enabled: true });
const [sidebar] = await button("Open search", window);
await picture("sidebar", sidebar, String(Math.round(height * 0.6)));
await picture("page", String(Math.round(width / 2)), String(Math.round(height / 3)));
