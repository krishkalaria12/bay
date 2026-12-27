// After scripts/gpui/build-app.sh, run node scripts/gpui/test-library-swipe.mjs.
// Send phased scroll events through GPUI hit testing, including the original tab list's scroll handler.
import assert from "node:assert/strict";
import { sleep } from "../lib/instance.mjs";
import { withScratchApp } from "./scratch.mjs";

const tabs = Array.from({ length: 36 }, (_, i) => `Tab ${i}`);
await withScratchApp({ tabs }, async ({ ask, run }) => {
  await ask({ app: "a11y", enabled: true });
  const browser = async () => (await ask({ get: "windows" }))[0];
  const tree = async () => (await ask({ app: "a11y" })).windows[0]?.tree;
  const find = (frame, id) => Object.values(frame?.nodes ?? {}).find((node) => node.element_id === `Name("${id}")`);
  async function until(name, check) {
    for (const end = Date.now() + 5000; Date.now() < end; await sleep(40)) {
      const frame = await tree();
      if (check(frame)) return frame;
    }
    throw new Error(`Timed out waiting for ${name}`);
  }
  function center(frame, id) {
    const { x, y, width, height } = find(frame, id).bounds;
    return { x: (x + width / 2) / frame.frame.scale_factor, y: (y + height / 2) / frame.frame.scale_factor };
  }
  const scroll = (at, phase, dx = 0, dy = 0) => ask({ app: "windowParity", do: "targetPointer", event: "wheel", ...at, phase, dx, dy });
  const onTabs = () => until("tabs", (f) => find(f, "sidebar-rows") && !find(f, "library-sidebar"));
  const inLibrary = () => until("Library", (f) => find(f, "library-back") && !find(f, "sidebar-rows"));
  async function click(frame, id) {
    const point = center(frame, id);
    await ask({ app: "mouse", steps: ["move", "down", "up"].map((type) => ({ type, ...point })) });
  }

  const first = await onTabs();
  const at = center(first, "sidebar-rows");
  const selected = (await browser()).shown;
  assert.equal(selected, "tab-0");
  const rowY = (frame) => find(frame, "t:tab-10")?.bounds.y;
  const initial = rowY(first);
  await scroll(at, "began", 0, -140);
  await scroll(at, "ended");
  const scrolled = await until("vertical scrolling", (f) => rowY(f) < initial);
  const y = rowY(scrolled);
  const width = find(scrolled, "sidebar-rows").bounds.width / scrolled.frame.scale_factor;

  for (const [distance, phase] of [
    [0.2, "ended"],
    [0.8, "cancelled"],
    [0.8, "ended"],
  ]) {
    await scroll(at, "began", distance * width);
    await until("both pages during the swipe", (f) => find(f, "library-sidebar") && find(f, "sidebar-rows"));
    await scroll(at, phase);
    if (distance > 0.5 && phase === "ended") {
      const library = await inLibrary();
      const back = center(library, "library-sidebar");
      await scroll(back, "began", -width);
      await scroll(back, "ended");
    }
    assert.equal(rowY(await onTabs()), y, "the tab list kept its scroll position");
    assert.equal((await browser()).shown, selected);
  }

  await click(await onTabs(), "sidebar-library");
  await click(await inLibrary(), "library-back");
  await onTabs();

  // A short two-finger swipe used to reveal the other page and then snap back.
  // Library precedes the first Space on either side of the window.
  async function shortSwipe(point, direction) {
    await scroll(point, "began", direction * 6);
    await scroll(point, "changed", direction * width * 0.35);
    await scroll(point, "ended");
  }
  for (const sidebarPosition of ["right", "left"]) {
    await run("updateSettings", { sidebarPosition });
    const frame = await until(`tabs on the ${sidebarPosition}`, (f) => {
      const rows = find(f, "sidebar-rows");
      if (!rows) return false;
      const side = rows.bounds.x > rows.bounds.width ? "right" : "left";
      return side === sidebarPosition;
    });
    await shortSwipe(center(frame, "sidebar-rows"), 1);
    await shortSwipe(center(await inLibrary(), "library-sidebar"), -1);
    assert.equal(rowY(await onTabs()), y, "short swipes kept the tab list position");
    assert.equal((await browser()).shown, selected);
  }

  const second = await run("createSpace", { name: "Second" });
  await scroll(at, "began", 6);
  await scroll(at, "changed", -width);
  await scroll(at, "ended");
  assert.equal((await browser()).spaceId, second);
  await scroll(at, "began", width);
  await scroll(at, "ended");
  assert.equal((await browser()).shown, selected);
  await scroll(at, "began", -6);
  await scroll(at, "changed", width);
  await scroll(at, "ended");
  const library = await inLibrary();

  // The Spaces section has its own horizontal scroller when the columns no longer fit.
  for (let i = 0; i < 5; i++) await run("createSpace", { name: `Extra ${i}` });
  await click(library, "library-rail-spaces");
  const columns = await until("Space columns", (f) => find(f, "library-col-default"));
  const column = center(columns, "library-col-default");
  const columnX = (frame) => find(frame, "library-col-default")?.bounds.x;
  await scroll(column, "began", -8);
  await scroll(column, "changed", -60);
  await scroll(column, "ended");
  await until("horizontal scrolling within the Library", (f) => columnX(f) < columnX(columns) - 20);
  await click(await inLibrary(), "library-back");
  await onTabs();

  await run("updateSettings", { libraryIn: "page" });
  await scroll(at, "began", width);
  await scroll(at, "ended");
  assert.equal((await browser()).shown, selected);
  await onTabs();
  console.log("Passed Library swipe, cancellation, scroll retention, button and Space navigation");
});
