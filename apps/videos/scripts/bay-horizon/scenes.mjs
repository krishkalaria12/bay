// The film's takes: node apps/videos/scripts/bay-horizon/scenes.mjs <name>…
import { activate, ask, drag, glide, keys, menu, mouse, movie, run, sleep, tabs, tap, type } from "./live.mjs";

const away = () => mouse([{ type: "move", x: 900, y: 885 }]);
const ui = async () => (await ask({ get: "ui" })).w1;
const boosts = (command = {}) => ask({ app: "boosts", window: "w1", ...command });
/** Closes what an earlier take left open and shows `tab`. */
const calm = async (tab) => {
  for (let i = 0; i < 3 && ((await ui()).panel.open || (await ui()).shownPeek); i++) {
    await keys("escape");
    await sleep(400);
    const peek = (await ui()).shownPeek;
    if (peek) await run("closeTab", { id: peek });
  }
  await activate(tab);
  const split = (await ui()).split;
  if (split) for (const id of split.tabs.filter((t) => t !== tab)) await run("closeTab", { id });
  await activate(tab);
  await away();
  await sleep(1500);
};

const scenes = {
  /** Visits every tab, so each has its icon and loads from the cache. */
  async warm() {
    for (const space of ["work", "default"]) {
      await run("switchSpace", { space });
      await sleep(800);
      for (const { id } of tabs.filter(({ spaceId }) => spaceId === space)) {
        await activate(id);
        await sleep(1500);
      }
    }
    await run("switchSpace", { space: "work" });
    await sleep(800);
    await activate("plan");
    await sleep(800);
    await run("switchSpace", { space: "default" });
    await sleep(800);
    await activate("guide");
  },
  // The film's one take: a link opens over the page and moves beside it, ⌘T goes to an open tab, that site takes another
  // colour and typeface, the next tab is the one the agent is given, and between the two there is a look into Work.
  async tour() {
    const old = Object.keys((await boosts()).document?.boosts ?? {});
    for (const tab of ["bridge", "table"]) await calm(tab);
    for (const id of old) await boosts({ do: "patch", id, patch: { color: null, font: "" } });
    await calm("guide");
    await movie("tour", 36, async (mark) => {
      await sleep(600);
      await glide(402, 640, 36);
      await sleep(200);
      mark("peek");
      await tap(402, 640, 2, { modifiers: ["shift"] });
      await sleep(1900);
      await glide(1347, 105, 34);
      await sleep(120);
      mark("keep");
      await tap(1347, 105, 2);
      await sleep(1300);
      await glide(830, 520, 34);
      mark("drag");
      await drag(700, 520, 52);
      await sleep(1300);
      mark("command");
      await menu("newTab");
      await sleep(800);
      mark("type");
      await type("gol", 150);
      await sleep(800);
      mark("enter");
      await keys("enter");
      await sleep(1800);
      mark("boost");
      await boosts({ do: "open", fresh: !old.length });
      await sleep(900);
      await glide(1252, 135, 34);
      mark("wheel");
      await drag(1216, 196, 26, true);
      await drag(1262, 222, 22, true);
      await drag(1318, 212, 22, true);
      await drag(1352, 118, 30, true);
      await drag(1374, 156, 34);
      await sleep(350);
      await glide(1268, 305, 26);
      mark("font");
      await tap(1268, 305, 2);
      await sleep(1500);
      // Not the editor's own close button: a click on it crashes Bay 1.8.3.
      await glide(110, 527, 44);
      await sleep(120);
      mark("table");
      await tap(110, 527, 2);
      await sleep(1100);
      await glide(130, 878, 34);
      await sleep(120);
      mark("work");
      await tap(130, 878, 2);
      await sleep(2200);
      await glide(98, 878, 16);
      await sleep(120);
      mark("personal");
      await tap(98, 878, 2);
      await sleep(2200);
      mark("done");
    });
  },
};
for (const name of process.argv.slice(2)) await scenes[name]();
