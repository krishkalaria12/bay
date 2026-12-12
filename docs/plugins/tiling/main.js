const restore = (windowId) => bay.ui.unmount({ windowId, slot: "root" });

async function tile(reference) {
  const { window, profile, tabs, splits } = await bay.browser.snapshot();
  const active = tabs.find((tab) => tab.id === window.activeTabId && tab.url);
  if (!active) throw new Error("Start on a web page");
  const existing = splits.find((split) => split.tabIds.includes(active.id));
  const ids = existing?.tabIds ?? [active.id];
  if (!existing && !reference) {
    const peer = tabs.find(
      (tab) =>
        tab.id !== active.id &&
        tab.url &&
        tab.spaceId === window.spaceId &&
        tab.pinned === active.pinned &&
        !splits.some((split) => split.tabIds.includes(tab.id)),
    );
    if (!peer) throw new Error("Open another web page in this space or select a split");
    ids.push(peer.id);
    await bay.browser.mutate({
      action: "split",
      windowId: window.id,
      profileId: profile.id,
      tabIds: ids,
      orientation: "horizontal",
      sizes: [0.5, 0.5],
    });
  }
  const panes = ids.map((tabId) => ({ type: "viewport", tabId }));
  if (reference) panes.push({ type: "web", url: "https://example.org/" });
  if (panes.length > 3) throw new Error("Choose a smaller split first");
  const show = (direction) =>
    bay.ui.mount({
      windowId: window.id,
      slot: "root",
      mode: "replace",
      view: {
        type: "column",
        children: [
          {
            type: "row",
            children: [
              { type: "button", label: "Side by side", action: () => show("row") },
              { type: "button", label: "Stack", action: () => show("column") },
              { type: "button", label: "Restore browser", action: () => restore(window.id) },
            ],
          },
          { type: direction, children: panes },
        ],
      },
    });
  return show("row");
}

bay.commands.on("tile", () => tile(false));
bay.commands.on("reference", () => tile(true));
bay.commands.on("restore", async () => restore((await bay.browser.snapshot()).window.id));
