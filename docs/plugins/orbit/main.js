// Every page here is an existing browser tab. Orbit never reads its contents.
const colors = {
  dusk: ["#10121D", "#1B1E2D", "#292D41", "#F2F0FF", "#ABB1CA", "#C5B9FF", "#A1EFCE"],
  day: ["#E3E7DC", "#F3F5ED", "#D6E0CC", "#182D28", "#536958", "#305949", "#246149"],
};
const column = (style, ...children) => ({ type: "column", style, children: children.flat().filter(Boolean) });
const row = (style, ...children) => ({ ...column(style, ...children), type: "row" });
const label = (text, foreground, fontSize = 13, bold = false) => ({ type: "text", text, style: { foreground, fontSize, bold } });
const button = (label, action, background, foreground) => ({ type: "button", label, action, style: { background, foreground } });
const state = new Map();
const pending = new Map();
async function forget(id) {
  const w = state.get(id);
  state.delete(id);
  if (w && w.clock !== null) await bay.timers.cancel({ name: "focus", id: w.clock }).catch(() => {});
}
const unmount = (windowId, slot) => bay.ui.unmount({ windowId, slot });
async function restore(id) {
  await forget(id);
  await unmount(id, "root");
  await unmount(id, "right");
}
async function render(mode, expected) {
  const { window, profile, tabs, spaces, splits } = await bay.browser.snapshot();
  const id = window.id;
  if (expected && id !== expected) return;
  const w = state.get(id) ?? { mode: "open", clock: null, day: false };
  const title = (t) =>
    Array.from((t.title || t.url.split("/")[2] || "Web page").replace(/\p{Cc}/gu, " "))
      .slice(0, 30)
      .join("");
  const pages = tabs.filter((t) => t.spaceId === window.spaceId && /^https?:\/\//.test(t.url));
  const current = pages.find((t) => t.id === window.activeTabId);
  const split = splits.find((s) => s.tabIds.includes(window.activeTabId));
  const mutate = (change) => bay.browser.mutate({ windowId: id, profileId: profile.id, ...change });
  const show = (next) => render(next, id);
  const redraw = () => show(w.mode);
  const [base, panel, chip, ink, muted, accent, mint] = w.day ? colors.day : colors.dusk;
  const action = (title, fn, on = false) => button(title, fn, on ? accent : chip, on ? base : ink);
  const mount = async (slot, view) => {
    await bay.ui.mount({ slot, windowId: id, mode: slot === "root" ? "replace" : "append", view });
    state.set(id, w);
  };
  const store = { scope: "profile", key: "notebook" };
  const notes = mode === "notes" || mode === "overview" ? ((await bay.storage.get(store).catch(() => [])) ?? []) : [];
  const save = async (value) => {
    await bay.storage.set({ ...store, value });
    await redraw();
  };
  const clear = async () => {
    const key = await bay.ui.dialog({ title: "Clear notebook?", message: "Remove all Orbit notes in this profile?", confirm: "Clear" });
    pending.set(key, (ok) => ok && save([]));
  };
  const notebook = column(
    { padding: 12, gap: 14 },
    row(
      { justify: "between", align: "center" },
      { type: "text", text: "Notebook", style: { fontSize: 19, bold: true } },
      action("Close", () => restore(id)),
    ),
    { type: "text", text: "Private to this profile", color: "muted" },
    {
      type: "input",
      label: "New note",
      key: "entry",
      clearOnSubmit: true,
      placeholder: "Type a note and press Enter",
      action: async (value) => {
        const text = Array.from(value.trim()).slice(0, 120).join("");
        if (!text) return;
        const latest = (await bay.storage.get(store)) ?? [];
        if (latest.length >= 24) return bay.ui.notify({ message: "Notebook full. Clear your notes before adding more." });
        await save([{ text, done: false }, ...latest]);
      },
    },
    notes.length
      ? {
          type: "list",
          children: notes.map((note, i) => ({
            type: "toggle",
            key: "note-" + i,
            label: note.text,
            checked: note.done,
            action: (done) => save(notes.map((n, j) => (i === j ? { ...n, done } : n))),
          })),
        }
      : { type: "text", text: "No notes yet", color: "muted" },
    notes.length && action("Clear notebook", clear),
  );
  if (mode === "notes") {
    w.mode = mode;
    w.mounted = false;
    await unmount(id, "root");
    return mount("right", notebook);
  }
  if (!current && w.mounted) return restore(id);
  if (!current) return bay.ui.notify({ message: "Open a web page before starting Orbit." });
  if (mode === "pair" && !split) {
    const peer = pages.find((t) => t.id !== current.id && t.pinned === current.pinned && !splits.some((s) => s.tabIds.includes(t.id)));
    if (!peer) return bay.ui.notify({ message: "Open another unpaired tab in this space." });
    await mutate({ action: "split", tabIds: [current.id, peer.id], orientation: "horizontal", sizes: [0.5, 0.5] });
    return show("open");
  }
  w.mode = mode === "pair" ? "open" : mode;
  await unmount(id, "right");
  const ids = split?.tabIds ?? [current.id];
  const select = async (tabId) => {
    await mutate({ action: "activate", tabId });
    await show("open");
  };
  const choose = async () => {
    // Prompt results carry no activation. Only change Orbit's own presentation.
    const layouts = new Map([
      ["Reading room", "open"],
      ["Workspace overview", "overview"],
      ["Focus", "focus"],
      ["Notebook", "notes"],
    ]);
    const key = await bay.ui.quickPick({ title: "Choose layout", items: [...layouts.keys()] });
    pending.set(key, (value) => layouts.has(value) && show(layouts.get(value)));
  };
  const clock = async () => {
    if (w.clock !== null) {
      await bay.timers.cancel({ name: "focus", id: w.clock });
      w.clock = null;
    } else w.clock = await bay.timers.set({ name: "focus", ms: 25 * 60000 });
    await redraw();
  };
  const brand = row({ align: "center", gap: 9 }, label("◉", accent, 26, true), label("Orbit", ink, 22, true));
  const space = title({ title: spaces.find((s) => s.id === window.spaceId)?.name || "Workspace" });
  if (mode === "overview") {
    // Render the whole workspace with native controls, even the orbit plot.
    const shapes = [];
    const dot = (x, y, d, color) => shapes.push({ type: "circle", x: x - d / 2, y: y - d, width: d, height: 2 * d, color });
    for (let orbit = 1; orbit <= 3; orbit++) {
      for (let j = 0; j < 66; j++) {
        const t = (2 * Math.PI * j) / 66;
        dot(0.5 + orbit * 0.145 * Math.cos(t), 0.5 + orbit * (0.094 * Math.sin(t) - 0.102 * Math.cos(t)), 0.004, "muted");
      }
      dot(
        0.5 + orbit * 0.145 * Math.cos(orbit * 2),
        0.5 + orbit * (0.094 * Math.sin(orbit * 2) - 0.102 * Math.cos(orbit * 2)),
        0.022 * orbit,
        ["", "success", "accent", "danger"][orbit],
      );
    }
    dot(0.5, 0.5, 0.103, "warning");
    const heading = row(
      { justify: "between", align: "center" },
      brand,
      row(
        { gap: 10, align: "center" },
        { type: "image", label: "Bay", data: bayIcon, width: 24, height: 24 },
        action("Exit Orbit", () => restore(id)),
      ),
    );
    const intro = row(
      { background: panel, radius: 20, padding: 28, justify: "between", align: "center" },
      column(
        { gap: 14 },
        label("Workspace overview", mint, 15, true),
        label(space, ink, 42, true),
        label(pages.length + " open pages    /    " + notes.length + " notes", muted, 16),
        row(
          { gap: 10 },
          action("Resume reading", () => show("open"), true),
          action("Compare tabs", () => show("pair")),
        ),
      ),
      { type: "canvas", width: 410, height: 205, shapes, animate: "fade" },
    );
    const pageList = column(
      { background: panel, padding: 20, gap: 14, radius: 16, grow: true },
      { type: "group", label: "Open pages", style: { fontSize: 17, foreground: ink } },
      { type: "list", children: pages.slice(0, 100).map((t) => ({ type: "hover", label: title(t), detail: t.url.split("/")[2], action: () => select(t.id) })) },
    );
    const tools = column(
      { background: panel, padding: 20, gap: 14, radius: 16, grow: true },
      { type: "folder", label: "Workspace tools", style: { fontSize: 17, bold: true, foreground: ink } },
      row(
        { gap: 10 },
        ...["Focus", "Notebook", "Layout"].map((label, i) => ({
          type: "tile",
          label,
          style: { grow: true },
          action: [() => show("focus"), () => show("notes"), choose][i],
        })),
      ),
      { type: "markdown", text: "**Keyboard**   ·   Ctrl + Alt + Shift + O opens Orbit." },
      action(w.clock === null ? "Start a 25 minute session" : "Cancel timer", clock, true),
    );
    await mount("root", column({ background: base, padding: 28, gap: 22, grow: true }, heading, intro, row({ gap: 16, grow: true }, pageList, tools)));
    w.mounted = true;
    return;
  }
  const rail = column(
    { width: 228, padding: 16, background: panel, radius: 16, gap: 18 },
    brand,
    row({ justify: "between", align: "center" }, label(space, accent, 14, true), label(String(pages.length) + " tabs", muted, 12)),
    column(
      { gap: 5 },
      pages
        .slice(0, 7)
        .map((t) =>
          column(
            { background: ids.includes(t.id) ? chip : panel, radius: 8 },
            { type: "tab", style: { foreground: ink }, label: title(t), action: () => select(t.id) },
          ),
        ),
    ),
    action("Layout…", choose),
    action("Overview", () => show("overview")),
    column({ grow: true }),
    column(
      { gap: 10, padding: 13, radius: 12, background: base },
      label(w.clock === null ? "Focus session" : "●   Session in progress", mint, 13, true),
      label("25 min", ink, 26, true),
      action(w.clock === null ? "Start timer" : "Cancel timer", clock, true),
    ),
    action("Notebook", () => show("notes")),
  );
  const focus = mode === "focus";
  const toolbar = row(
    { align: "center", justify: "between", height: 44 },
    focus ? brand : label(split ? "Compare" : "Reading room", ink, 18, true),
    row(
      { align: "center", gap: 7 },
      action(focus ? "Sidebar" : "Focus", () => show(focus ? "open" : "focus"), focus),
      action(
        split ? "Unsplit" : "Compare",
        async () => {
          if (!split) return show("pair");
          await mutate({ action: "unsplit", splitId: split.id });
          await show("open");
        },
        !!split,
      ),
      split &&
        action(w.stack ? "Columns" : "Stack", async () => {
          w.stack = !w.stack;
          await redraw();
        }),
      action(w.day ? "Dusk" : "Day", async () => {
        w.day = !w.day;
        await redraw();
      }),
      action("Exit Orbit", () => restore(id)),
    ),
  );
  const panes = ids.map((tabId) =>
    column(
      { grow: true, background: panel, radius: 12, gap: 0 },
      !focus &&
        row(
          { padding: 10, align: "center", gap: 8 },
          label(tabId === current.id ? "●" : "○", mint, 12),
          label(title(pages.find((t) => t.id === tabId) ?? current), ink, 13, true),
        ),
      { type: "viewport", tabId },
    ),
  );
  const body = column(
    { grow: true, gap: 10 },
    toolbar,
    (w.stack ? column : row)({ grow: true, gap: 12 }, panes),
    !focus &&
      row(
        { justify: "between", align: "center" },
        label("●   " + (w.clock === null ? "Ready" : "Focusing"), mint, 12),
        label(ids.length + " live " + (ids.length === 1 ? "page" : "pages") + "    /    " + space, muted, 12),
      ),
  );
  await mount("root", row({ grow: true, background: base, padding: 14, gap: 18 }, !focus && rail, body));
  w.mounted = true;
}
bay.ui.onDisposed(async ({ windowId, slot }) => {
  const w = state.get(windowId);
  if (w && (slot === "root" || w.mode === "notes")) {
    await forget(windowId);
  }
});
bay.events.on("browser.changed", async () => {
  const { window } = await bay.browser.snapshot();
  const w = state.get(window.id);
  if (w?.mounted) await render(w.mode, window.id);
});
bay.ui.onResult(async ({ id, value }) => {
  const fn = pending.get(id);
  pending.delete(id);
  if (fn) await fn(value);
});
bay.timers.on(async ({ id }) => {
  for (const [windowId, w] of state)
    if (w.clock === id) {
      w.clock = null;
      await bay.ui.notify({ message: "Focus session complete. Take a break." });
      if (w.mode !== "notes" && w.mounted) await render(w.mode, windowId);
    }
});
for (const name of ["open", "pair", "focus", "notes", "overview"]) bay.commands.on(name, () => render(name));
bay.commands.on("restore", async () => restore((await bay.browser.snapshot()).window.id));
await bay.ui.shortcut({ name: "ctrl-alt-shift-o", command: "open" });

// Inline copy of Bay’s 32 px application icon.
const bayIcon =
  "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";
