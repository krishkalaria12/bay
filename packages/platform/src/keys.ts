// Keyboard vocabulary, written once for both platforms.
//
// The app's key bindings are named in Bay's own vocabulary: a `mod` modifier means Command on macOS
// and Control on Windows, and labels are formatted per platform. macOS shows glyphs ("⇧⌘C"), Windows
// shows words joined with "+" ("Ctrl+Shift+C"). Everything here is pure: pass the platform in.

import type { PlatformOS } from "./types";
import desktopShortcuts from "./desktop-shortcuts.json";

export type Modifier = "mod" | "shift" | "alt" | "ctrl";

/**
 * A key combination, free of platform detail: `key` is the key's name as both keyboards spell it
 * (a letter, "Left", "F5", "Enter", "Tab", "[", ","); `mod` is the platform's command key.
 */
export type ShortcutStroke = {
  key: string;
  mod?: boolean;
  shift?: boolean;
  alt?: boolean;
  ctrl?: boolean;
};

/** The native modifier `mod` stands for, as the menus spell it (Menus.swift, Windows' ACCEL tables). */
export const modNativeName = (os: PlatformOS): "command" | "control" => (os === "macos" ? "command" : "control");

// The glyphs macOS hints are written with, and the modifier each stands for.
// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
const GLYPHS: Record<string, Modifier> = { "⌃": "ctrl", "⌥": "alt", "⇧": "shift", "⌘": "mod" };
const GLYPH_OF: Record<Modifier, string> = { ctrl: "⌃", alt: "⌥", shift: "⇧", mod: "⌘" };

// macOS spells some keys as glyphs; Windows spells them as words.
// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
const KEY_GLYPH_MAC: Record<string, string> = {
  return: "↩",
  enter: "↩",
  escape: "⎋",
  esc: "⎋",
  backspace: "⌫",
  delete: "⌦",
  tab: "⇥",
  space: "␣",
  left: "←",
  right: "→",
  up: "↑",
  down: "↓",
};

// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
const KEY_WORD_WINDOWS: Record<string, string> = {
  return: "Enter",
  enter: "Enter",
  escape: "Esc",
  esc: "Esc",
  backspace: "Backspace",
  delete: "Delete",
  tab: "Tab",
  space: "Space",
  left: "Left",
  right: "Right",
  up: "Up",
  down: "Down",
  "←": "Left",
  arrowleft: "Left",
  arrowright: "Right",
  arrowup: "Up",
  arrowdown: "Down",
  "→": "Right",
  "↑": "Up",
  "↓": "Down",
  "↩": "Enter",
  "⎋": "Esc",
  "⌫": "Backspace",
  "⌦": "Delete",
  "⇥": "Tab",
  "␣": "Space",
};

export const isApplePlatform = (os: PlatformOS): boolean => os === "macos";

const keyLabel = (key: string, os: PlatformOS): string => {
  if (isApplePlatform(os)) {
    const glyph = KEY_GLYPH_MAC[key.toLowerCase()];

    return glyph && key.length > 1 ? glyph : key;
  }

  return KEY_WORD_WINDOWS[key.toLowerCase()] ?? (key.length === 1 ? key.toUpperCase() : key);
};

/** "⇧⌘C" on macOS, "Ctrl+Shift+C" on Windows. */
export function formatShortcut(stroke: ShortcutStroke, os: PlatformOS): string {
  if (isApplePlatform(os)) {
    const parts: string[] = [];

    if (stroke.ctrl) parts.push(GLYPH_OF.ctrl);

    if (stroke.alt) parts.push(GLYPH_OF.alt);

    if (stroke.shift) parts.push(GLYPH_OF.shift);

    if (stroke.mod) parts.push(GLYPH_OF.mod);

    return parts.join("") + keyLabel(stroke.key, os);
  }

  // Windows: `mod` is Control, so a stroke with both is still one Ctrl.
  const parts: string[] = [];

  if (stroke.ctrl || stroke.mod) parts.push("Ctrl");

  if (stroke.alt) parts.push("Alt");

  if (stroke.shift) parts.push("Shift");
  parts.push(keyLabel(stroke.key, os));

  return parts.join("+");
}

/** A context-menu hint as the menus spell it (`key: "c"`, `modifiers: ["shift", "command"]`) as a stroke. */
export function menuShortcutStroke(key: string, modifiers: readonly ("command" | "shift" | "option" | "control")[] = []): ShortcutStroke {
  return {
    key,
    mod: modifiers.includes("command"),
    shift: modifiers.includes("shift"),
    alt: modifiers.includes("option"),
    ctrl: modifiers.includes("control"),
  };
}

// AppKit's characters for keys without a letter, which the menus' `key` and a recorded shortcut use. Where two
// characters are one key, the first is what a recording gives.
// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
const MENU_KEY_NAMES: Record<string, string> = {
  "\t": "Tab",
  "\r": "Enter",
  "\u0003": "Enter",
  "\u007f": "Backspace",
  "\u0008": "Backspace",
  "\u001b": "Escape",
  " ": "Space",
  "\uf700": "Up",
  "\uf701": "Down",
  "\uf702": "Left",
  "\uf703": "Right",
  "\uf728": "Delete",
  "\uf729": "Home",
  "\uf72b": "End",
  "\uf72c": "PageUp",
  "\uf72d": "PageDown",
};

const F1_MENU_KEY = 0xf704;

/** A menu's `key` by the name strokes use it by: "\uf700" is "Up", "\uf704" is "F1", and a letter stays itself. */
export function menuKeyName(key: string): string {
  const name = MENU_KEY_NAMES[key];

  if (name) return name;
  const f = key.charCodeAt(0) - F1_MENU_KEY + 1;

  return key.length === 1 && f >= 1 && f <= 20 ? `F${f}` : key;
}

/** A stroke's key as menus spell it: "Up" is "\uf700", "F1" is "\uf704", and "T" is "t". */
export function menuKeyOf(name: string): string {
  const lower = name.toLowerCase();
  const special = Object.entries(MENU_KEY_NAMES).find(([, known]) => known.toLowerCase() === lower);

  if (special) return special[0];
  const f = /^f([1-9]|1[0-9]|20)$/.exec(lower);

  return f ? String.fromCharCode(F1_MENU_KEY + Number(f[1]) - 1) : lower;
}

/** A stroke's modifiers as menus spell them. `mod` is "command", the name they share across platforms. */
export function menuModifiersOf(stroke: ShortcutStroke): ("control" | "option" | "shift" | "command")[] {
  return [
    ...(stroke.ctrl ? (["control"] as const) : []),
    ...(stroke.alt ? (["option"] as const) : []),
    ...(stroke.shift ? (["shift"] as const) : []),
    ...(stroke.mod ? (["command"] as const) : []),
  ];
}

/** A macOS hint ("⇧⌘C") as a stroke. Unknown keys pass through as they are. */
export function parseShortcut(hint: string): ShortcutStroke {
  const stroke: ShortcutStroke = { key: "" };
  let rest = hint;

  for (const [glyph, modifier] of Object.entries(GLYPHS)) {
    if (rest.includes(glyph)) {
      stroke[modifier] = true;
      rest = rest.split(glyph).join("");
    }
  }

  stroke.key = rest;

  return stroke;
}

const GLYPH_RUN = /([⌃⌥⇧⌘]+)([^\s()⌃⌥⇧⌘]{1,3})/g;

/**
 * Rewrites the ⌘-style hints inside a sentence for the platform: "Copy Link (⇧⌘C)" becomes
 * "Copy Link (Ctrl+Shift+C)" on Windows. Everywhere else the text is left alone, glyphs and all.
 */
export function relabelShortcuts(text: string, os: PlatformOS): string {
  if (isApplePlatform(os)) return text;

  return text.replace(GLYPH_RUN, (_all, glyphs: string, key: string) => formatShortcut({ ...parseShortcut(glyphs), key }, os));
}

/** A row of desktop-shortcuts.json, the table the Rust desktop app reads too. `note` is its comment. */
type DesktopShortcutRow = ShortcutStroke & { command: string; note?: string };

const tableStroke = ({ key, mod, shift, alt, ctrl }: DesktopShortcutRow): ShortcutStroke => ({
  key,
  ...(mod && { mod }),
  ...(shift && { shift }),
  ...(alt && { alt }),
  ...(ctrl && { ctrl }),
});

/**
 * Bay's Windows shortcut table, by `BrowserCommand` id (packages/desktop). Where Chrome on Windows has
 * a convention (chrome://settings/shortcuts), it wins; where Bay's macOS binding has no Windows
 * counterpart, the same key with Ctrl is kept. Conflicts with Chrome's own bindings are called out:
 * the app's menu model decides which one runs (Phase 5).
 */
// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
export const WINDOWS_SHORTCUTS: Record<string, ShortcutStroke> = Object.fromEntries(desktopShortcuts.map((row) => [row.command, tableStroke(row)]));

/**
 * Linux takes the Windows table plus the keys Linux desktops expect: Ctrl+Q quits, as GNOME and KDE apps
 * do, and F11 toggles full screen. Super belongs to the compositor, so no stroke uses it (a stroke has no
 * meta modifier to ask for it).
 */
// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
export const LINUX_SHORTCUTS: Record<string, ShortcutStroke> = {
  ...WINDOWS_SHORTCUTS,
  quit: { key: "Q", mod: true },
  toggleFullScreen: { key: "F11" },
};

// Windows virtual-key codes, which Chromium's key events carry on every desktop (ui::KeyboardCode).
// oxlint-disable-next-line anti-slop/no-known-value-widening -- The table is a lookup by name, so its open shape is the point.
const VIRTUAL_KEYS: Record<string, number> = {
  backspace: 0x08,
  tab: 0x09,
  enter: 0x0d,
  escape: 0x1b,
  esc: 0x1b,
  space: 0x20,
  pageup: 0x21,
  pagedown: 0x22,
  end: 0x23,
  home: 0x24,
  left: 0x25,
  up: 0x26,
  right: 0x27,
  down: 0x28,
  delete: 0x2e,
  ";": 0xba,
  "=": 0xbb,
  ",": 0xbc,
  "-": 0xbd,
  ".": 0xbe,
  "/": 0xbf,
  "`": 0xc0,
  "[": 0xdb,
  "\\": 0xdc,
  "]": 0xdd,
  "'": 0xde,
};

/** A table key's virtual-key code (a letter's or digit's is its capital ASCII), or null for a key it doesn't know. */
export function virtualKeyCode(key: string): number | null {
  if (/^[a-z0-9]$/i.test(key)) return key.toUpperCase().charCodeAt(0);
  const f = /^F([1-9]|1[0-9]|20)$/i.exec(key);

  if (f) return 0x6f + Number(f[1]);

  return VIRTUAL_KEYS[key.toLowerCase()] ?? null;
}

/** "Ctrl+Shift+T" for a command, or null when the table has none. */
export function windowsShortcutLabel(command: string, os: PlatformOS = "windows"): string | null {
  const stroke = (os === "linux" ? LINUX_SHORTCUTS : WINDOWS_SHORTCUTS)[command];

  return stroke ? formatShortcut(stroke, os) : null;
}

/** Whether a key event (React Native's shape) is this stroke, for the Windows shell's key handling. */
export function strokeMatches(
  stroke: ShortcutStroke,
  event: { key: string; metaKey?: boolean; ctrlKey?: boolean; altKey?: boolean; shiftKey?: boolean },
): boolean {
  const key = keyLabel(event.key, "windows");
  const wanted = keyLabel(stroke.key, "windows");
  const same = key === wanted || event.key === stroke.key;
  const command = event.metaKey ?? false;
  const control = event.ctrlKey ?? false;

  return (
    same &&
    !command &&
    control === !!(stroke.mod || stroke.ctrl) &&
    (stroke.shift ?? false) === (event.shiftKey ?? false) &&
    (stroke.alt ?? false) === (event.altKey ?? false)
  );
}
