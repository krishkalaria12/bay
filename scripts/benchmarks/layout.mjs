// SPDX-License-Identifier: GPL-3.0-only
// Every browser is measured with its tabs in a sidebar (vertical tabs), never a top strip.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

// Chrome and Helium: the vertical tab strip, expanded, from the profile's Preferences.
export function enableVerticalTabs(preferencesFile) {
  const prefs = existsSync(preferencesFile) ? JSON.parse(readFileSync(preferencesFile, "utf8")) : {};
  prefs.vertical_tabs = { ...prefs.vertical_tabs, enabled: true, collapsed_state: false };
  mkdirSync(dirname(preferencesFile), { recursive: true });
  writeFileSync(preferencesFile, JSON.stringify(prefs));
}

export function usesVerticalTabs(preferencesFile) {
  if (!existsSync(preferencesFile)) return false;
  const tabs = JSON.parse(readFileSync(preferencesFile, "utf8")).vertical_tabs;
  return tabs?.enabled === true && tabs?.collapsed_state !== true;
}

// Bay and Ardia: the session's tab layout setting, with no window overriding it and the sidebar open.
export function sidebarSession(session) {
  return {
    ...session,
    settings: { ...session.settings, tabLayout: "sidebar" },
    windows: (session.windows ?? []).map(({ tabLayout: _tabLayout, ...entry }) => ("sidebarOpen" in entry ? { ...entry, sidebarOpen: true } : entry)),
  };
}

// Dia keeps its layout in its preferences domain (cfprefsd ignores the scratch HOME), per window.
export function diaUsesSidebar(persistedWindowData) {
  if (!persistedWindowData) return false;
  const windows = JSON.parse(persistedWindowData).windows ?? [];
  return windows.length > 0 && windows.every((entry) => entry.tabLayoutStyle && "sidebar" in entry.tabLayoutStyle);
}
