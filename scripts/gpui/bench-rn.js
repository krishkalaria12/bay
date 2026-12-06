// Evaluated in the RN reference build's existing dev harness. Measurements exclude its file polling interval.
const state = () => nn.store.getState();
const windowId = () => state().ui.focusedWindowId;
const frame = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));

globalThis.bayGpuiBench = {
  async switch(tab) {
    const start = performance.now();
    state().activate(tab);
    const operationMs = performance.now() - start;
    await frame();

    return { operationMs, twoRafMs: performance.now() - start };
  },
  async open() {
    state().openPanel(windowId());

    for (let n = 0; n < 100; n++) {
      if (nn.omnibox.get(`${windowId()}:palette`)) return true;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }

    throw new Error("address bar driver did not appear");
  },
  async type(text) {
    const driver = nn.omnibox.get(`${windowId()}:palette`);

    if (!driver) throw new Error("address bar driver missing");
    const start = performance.now();
    driver.type(text);
    const operationMs = performance.now() - start;
    await frame();

    const typed = driver.state().typed;

    if (typed !== text) throw new Error(`address bar contains ${JSON.stringify(typed)}, expected ${JSON.stringify(text)}`);

    return { operationMs, twoRafMs: performance.now() - start, typed };
  },
  status() {
    const s = state();

    return { tabs: Object.keys(s.tabs).length, live: nn.webviews.size, shown: s.windows[windowId()].activeTabIds };
  },
};

return true;
