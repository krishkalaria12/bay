bay.commands.on("count", async () => {
  const { window } = await bay.browser.snapshot();
  const tabId = window.activeTabId;
  const { session } = await bay.page.control({ action: "attach", tabId });
  try {
    const { text } = await bay.page.control({ action: "snapshot", tabId, session });
    const count = text.match(/\S+/gu)?.length ?? 0;
    console.log("Words in snapshot", count);
    return count;
  } finally {
    await bay.page.control({ action: "detach", tabId, session });
  }
});
