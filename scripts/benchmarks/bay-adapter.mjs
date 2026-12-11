// SPDX-License-Identifier: GPL-3.0-only
import { join } from "node:path";

export function bayEnvironment(home, port, feed) {
  return {
    BAY_BACKGROUND: "1",
    BAY_DATA_DIR: join(home, "data"),
    BAY_REMOTE_DEBUGGING_PORT: String(port),
    BAY_UPDATE_FEED_URL: feed,
    BAY_CHROMIUM_SWITCHES: "--no-first-run --no-default-browser-check --password-store=basic --disable-backgrounding-occluded-windows --mute-audio",
  };
}

// PR 47 writes version 2 sessions with spaceId/tabLists, unlike Ardia's older profileId/tabIds schema.
export function prepareBaySession(session, window, screenHeight) {
  const seed = session.tabs?.find((tab) => tab.url?.endsWith("id=seed"));
  if (session.version !== 2 || !seed) throw new Error("Bay's template must contain the painted seed tab in a version 2 session");
  const kept = session.tabs.filter((tab) => tab.url);
  const ids = new Set(kept.map((tab) => tab.id));
  return {
    ...session,
    settings: { ...session.settings, restoreSession: true, launchTab: "lastTab" },
    tabs: kept,
    tabLists: Object.fromEntries(Object.entries(session.tabLists ?? {}).map(([key, tabs]) => [key, tabs.filter((id) => ids.has(id))])),
    windows: (session.windows ?? []).map((entry) => ({
      ...entry,
      activeTabIds: { ...entry.activeTabIds, ...(entry.id === seed.windowId ? { [seed.spaceId]: seed.id } : {}) },
      ...(!entry.kind ? { frame: [window.x, screenHeight - window.y - window.h, window.w, window.h] } : {}),
    })),
  };
}
