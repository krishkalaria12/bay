import test from "node:test";
import assert from "node:assert/strict";
import {
  formatShortcut,
  LINUX_SHORTCUTS,
  menuKeyName,
  menuKeyOf,
  menuModifiersOf,
  menuShortcutStroke,
  parseShortcut,
  relabelShortcuts,
  strokeMatches,
  virtualKeyCode,
  windowsShortcutLabel,
  WINDOWS_SHORTCUTS,
} from "./keys.ts";
import { capabilitiesFor } from "./capabilities.ts";

test("desktop shortcut labels preserve Mac glyphs and spell Windows modifiers", () => {
  const stroke = parseShortcut("⌥⇧⌘C");
  assert.equal(formatShortcut(stroke, "macos"), "⌥⇧⌘C");
  assert.equal(formatShortcut(stroke, "windows"), "Ctrl+Alt+Shift+C");
  assert.equal(relabelShortcuts("Copy Link (⇧⌘C)", "windows"), "Copy Link (Ctrl+Shift+C)");
  assert.equal(relabelShortcuts("⌘-click to select", "windows"), "Ctrl+-click to select");
});

test("Windows shortcut matches Control, Alt navigation and explicit Control strokes", () => {
  assert.equal(strokeMatches(WINDOWS_SHORTCUTS.newTab, { key: "t", ctrlKey: true }), true);
  assert.equal(strokeMatches(WINDOWS_SHORTCUTS.newTab, { key: "t", metaKey: true }), false);
  assert.equal(strokeMatches(WINDOWS_SHORTCUTS.back, { key: "ArrowLeft", altKey: true }), true);
  assert.equal(strokeMatches({ key: "Tab", ctrl: true }, { key: "Tab", ctrlKey: true }), true);
});

test("Windows opens the same space menu command as macOS", () => {
  assert.equal(windowsShortcutLabel("openSpaceMenu"), "Ctrl+Shift+P");
  assert.equal(strokeMatches(WINDOWS_SHORTCUTS.openSpaceMenu, { key: "p", ctrlKey: true, shiftKey: true }), true);
  assert.equal(WINDOWS_SHORTCUTS.openProfileMenu, undefined);
});

test("Linux keeps every Windows shortcut and adds Ctrl+Q and F11", () => {
  for (const [command, stroke] of Object.entries(WINDOWS_SHORTCUTS)) assert.deepEqual(LINUX_SHORTCUTS[command], stroke, command);
  assert.equal(windowsShortcutLabel("quit", "linux"), "Ctrl+Q");
  assert.equal(windowsShortcutLabel("toggleFullScreen", "linux"), "F11");
  assert.equal(windowsShortcutLabel("quit"), null); // Windows quits with Alt+F4, which the frame owns
  assert.equal(strokeMatches(LINUX_SHORTCUTS.quit, { key: "q", ctrlKey: true }), true);
  assert.equal(strokeMatches(LINUX_SHORTCUTS.toggleFullScreen, { key: "F11" }), true);
});

test("no web desktop shortcut uses Super, which the compositor owns", () => {
  const modifiers = new Set(["key", "mod", "shift", "alt", "ctrl"]);

  for (const [command, stroke] of Object.entries(LINUX_SHORTCUTS)) {
    for (const field of Object.keys(stroke)) assert.ok(modifiers.has(field), `${command} uses ${field}`);
    assert.equal(
      strokeMatches(stroke, { key: stroke.key, metaKey: true, ctrlKey: !!(stroke.mod || stroke.ctrl), shiftKey: !!stroke.shift, altKey: !!stroke.alt }),
      false,
      command,
    );
  }
});

test("Windows never advertises Apple-only features, even if a bridge shares module names", () => {
  const windows = capabilitiesFor("windows", () => true);

  for (const key of [
    "liquidGlass",
    "vibrancy",
    "shaders",
    "dock",
    "dockSelection",
    "calendar",
    "translation",
    "appleScript",
    "handoff",
    "introMusic",
    "trafficLights",
  ])
    assert.equal(windows[key], false, key);
  assert.equal(windows.keychain, true);
  const mac = capabilitiesFor("macos", () => false);
  assert.equal(mac.shaders, false);
  assert.equal(mac.keychain, false);
});

test("Linux desktop uses the web host without Apple services", () => {
  const linux = capabilitiesFor("linux", () => true);
  assert.equal(linux.windowBackdrop, true);
  assert.equal(linux.introScreen, true);
  assert.equal(linux.hover, true);

  for (const key of [
    "liquidGlass",
    "vibrancy",
    "shaders",
    "dock",
    "dockSelection",
    "calendar",
    "translation",
    "appleScript",
    "handoff",
    "introMusic",
    "trafficLights",
    "menuBar",
  ])
    assert.equal(linux[key], false, key);
  assert.equal(linux.keychain, true);
});

test("Windows draws caption buttons without native modules, Linux none, while macOS keeps traffic lights", () => {
  for (const os of ["windows", "linux"]) {
    const desktop = capabilitiesFor(os, () => false);
    assert.equal(desktop.captionButtons, os === "windows", os);
    assert.equal(desktop.trafficLights, false, os);
    assert.equal(desktop.menuBar, false, os);
  }

  const mac = capabilitiesFor("macos", () => true);
  assert.equal(mac.captionButtons, false);
  assert.equal(mac.trafficLights, true);
  assert.equal(mac.menuBar, true);
});

test("context-menu hints read as strokes on every desktop", () => {
  const copyLink = menuShortcutStroke("c", ["shift", "command"]);
  assert.equal(formatShortcut(copyLink, "windows"), "Ctrl+Shift+C");
  assert.equal(formatShortcut(copyLink, "linux"), "Ctrl+Shift+C");
  assert.equal(formatShortcut(menuShortcutStroke("2", ["control"]), "linux"), "Ctrl+2");
  assert.equal(formatShortcut(menuShortcutStroke("w", ["option", "command"]), "windows"), "Ctrl+Alt+W");
  assert.deepEqual(menuShortcutStroke("x"), { key: "x", mod: false, shift: false, alt: false, ctrl: false });
});

test("global coordinates default to desktop support only on macOS and Windows", () => {
  for (const os of ["macos", "windows"]) assert.equal(capabilitiesFor(os, () => false).globalWindowCoordinates, true);
  assert.equal(capabilitiesFor("linux", () => true).globalWindowCoordinates, false);
});

test("every Windows and Linux shortcut key has the virtual-key code Chromium's key events carry", () => {
  assert.equal(virtualKeyCode("C"), 0x43);
  assert.equal(virtualKeyCode("c"), 0x43);
  assert.equal(virtualKeyCode("9"), 0x39);
  assert.equal(virtualKeyCode("F6"), 0x75);
  assert.equal(virtualKeyCode("Left"), 0x25);
  assert.equal(virtualKeyCode("="), 0xbb);
  assert.equal(virtualKeyCode("Pause"), null);

  for (const [command, stroke] of Object.entries(LINUX_SHORTCUTS)) assert.notEqual(virtualKeyCode(stroke.key), null, command);
});

test("menu keys and stroke names read each other", () => {
  for (const [key, name] of [
    ["\uf700", "Up"],
    ["\uf702", "Left"],
    ["\uf704", "F1"],
    ["\uf717", "F20"],
    ["\uf728", "Delete"],
    ["\uf72c", "PageUp"],
    ["\t", "Tab"],
    ["\r", "Enter"],
    ["\u007f", "Backspace"],
    [" ", "Space"],
    ["t", "t"],
    ["[", "["],
  ]) {
    assert.equal(menuKeyName(key), name);
    assert.equal(menuKeyOf(name), key);
  }

  assert.equal(menuKeyOf("T"), "t");
  assert.equal(menuKeyName("\u0008"), "Backspace");
  assert.equal(menuKeyName("\uf727"), "\uf727", "a key strokes have no name for stays itself");
});

test("every key the recorder can give has a virtual key and a label", () => {
  for (const key of [
    "\uf700",
    "\uf703",
    "\uf704",
    "\uf717",
    "\uf728",
    "\uf729",
    "\uf72b",
    "\uf72c",
    "\uf72d",
    "\t",
    "\r",
    "\u007f",
    " ",
    "a",
    "0",
    ";",
    "=",
    ",",
    "-",
    ".",
    "/",
    "`",
    "[",
    "\\",
    "]",
    "'",
  ]) {
    assert.notEqual(virtualKeyCode(menuKeyName(key)), null, JSON.stringify(key));
    assert.ok(formatShortcut({ key: menuKeyName(key), mod: true }, "linux").startsWith("Ctrl+"));
  }

  assert.equal(formatShortcut(menuShortcutStroke(menuKeyName("\uf700"), ["shift", "command"]), "linux"), "Ctrl+Shift+Up");
  assert.equal(formatShortcut(menuShortcutStroke(menuKeyName("\uf709")), "linux"), "F6");
});

test("a stroke's modifiers spell as menus spell them", () => {
  assert.deepEqual(menuModifiersOf({ key: "t", mod: true, shift: true, alt: true, ctrl: true }), ["control", "option", "shift", "command"]);
  assert.deepEqual(menuModifiersOf({ key: "F6" }), []);
});

test("the desktop table keeps the shortcut table's commands, strokes and order", () => {
  const baseline = {
    newTab: { key: "T", mod: true },
    newWindow: { key: "N", mod: true },
    newIncognitoWindow: { key: "N", mod: true, shift: true },
    reopenClosedTab: { key: "T", mod: true, shift: true },
    reopenClosedWindow: { key: "T", mod: true, shift: true },
    restoreClosed: { key: "T", mod: true, shift: true },
    focusCommandBar: { key: "L", mod: true },
    closeTab: { key: "W", mod: true },
    closeAllTabs: { key: "K", mod: true, shift: true },
    print: { key: "P", mod: true },
    copyUrl: { key: "C", mod: true, shift: true },
    findInPage: { key: "F", mod: true },
    findNext: { key: "G", mod: true },
    findPrevious: { key: "G", mod: true, shift: true },
    useSelectionForFind: { key: "E", mod: true },
    reload: { key: "R", mod: true },
    forceReload: { key: "R", mod: true, shift: true },
    bookmarkPage: { key: "D", mod: true },
    bookmarkAllTabs: { key: "D", mod: true, shift: true },
    manageBookmarks: { key: "O", mod: true, shift: true },
    toggleBookmarksBar: { key: "B", mod: true, shift: true },
    showHistory: { key: "H", mod: true },
    downloads: { key: "J", mod: true },
    clearBrowsingData: { key: "Delete", mod: true, shift: true },
    devTools: { key: "I", mod: true, shift: true },
    toggleDevTools: { key: "I", mod: true, shift: true },
    javaScriptConsole: { key: "J", mod: true, shift: true },
    inspectElements: { key: "C", mod: true, shift: true },
    viewSource: { key: "U", mod: true },
    savePage: { key: "S", mod: true },
    capture: { key: "S", mod: true, shift: true },
    zoomIn: { key: "=", mod: true },
    zoomOut: { key: "-", mod: true },
    zoomReset: { key: "0", mod: true },
    back: { key: "Left", alt: true },
    forward: { key: "Right", alt: true },
    nextTab: { key: "PageDown", mod: true },
    previousTab: { key: "PageUp", mod: true },
    selectTab: { key: "1", mod: true },
    selectLastTab: { key: "9", mod: true },
    focusNextPane: { key: "F6" },
    focusPreviousPane: { key: "F6", shift: true },
    toggleFullUrl: { key: "L", mod: true, shift: true },
    openSettings: { key: ",", mod: true },
    searchTabs: { key: "A", mod: true, shift: true },
    toggleSidebar: { key: "B", mod: true },
    tabSwitcher: { key: "Tab", mod: true },
    taskManager: { key: "Escape", shift: true },
    showOnboarding: { key: "F1" },
    keyboardShortcuts: { key: "/", mod: true },
    showAppMenu: { key: "F10" },
    openFile: { key: "O", mod: true },
    newLittleBay: { key: "N", mod: true, alt: true },
    openSpaceMenu: { key: "P", mod: true, shift: true },
    moveTabUp: { key: "Up", mod: true, shift: true },
    moveTabDown: { key: "Down", mod: true, shift: true },
    moveTabToWindow: { key: "N", mod: true, shift: true },
    togglePin: { key: "P", mod: true, alt: true },
    toggleMute: { key: "M", mod: true },
    duplicateTab: { key: "K", mod: true },
    returnToPinnedUrl: { key: "Enter", mod: true },
  };

  assert.deepEqual(Object.keys(WINDOWS_SHORTCUTS), Object.keys(baseline));
  assert.deepEqual(WINDOWS_SHORTCUTS, baseline);
  assert.deepEqual(LINUX_SHORTCUTS, { ...baseline, quit: { key: "Q", mod: true }, toggleFullScreen: { key: "F11" } });
});
