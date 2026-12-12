let saved;
bay.events.on("browser.changed", ({ cursor }) => console.log("Layout changed", cursor));

bay.commands.on("save", async () => {
  const state = await bay.browser.snapshot();
  saved = state.splits.find((split) => split.tabIds.includes(state.window.activeTabId));
  if (!saved) throw new Error("Select a tab in a split first");
  return saved.tabIds;
});

bay.commands.on("restore", async () => {
  const { window, profile, tabs } = await bay.browser.snapshot();
  const pair = tabs.filter((tab) => !tab.pinned && tab.spaceId === window.spaceId).slice(0, 2);
  const layout = saved ?? { tabIds: pair.map((tab) => tab.id), orientation: "horizontal", sizes: [0.4, 0.6] };
  if (layout.tabIds.length < 2) throw new Error("Open two pages first");
  return bay.browser.mutate({
    action: "split",
    windowId: window.id,
    profileId: profile.id,
    tabIds: layout.tabIds,
    orientation: layout.orientation,
    sizes: layout.sizes,
  });
});

bay.hooks.on("address.suggest", async ({ query }) => {
  const { tabs } = await bay.browser.snapshot();
  return tabs
    .filter((tab) => tab.url && tab.title.toLowerCase().includes(query.toLowerCase()))
    .slice(0, 5)
    .map(({ title, url }) => ({ title, url }));
});
