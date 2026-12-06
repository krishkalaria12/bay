#!/usr/bin/env node
// Writes src/lucideSymbols.web.ts: the Lucide icons (https://lucide.dev, ISC) the Linux host draws for the SF Symbol
// names the app uses. Windows draws its caption buttons in Segoe Fluent Icons (fluentGlyphs.web.ts) and the rest from here.
//
//   mkdir /tmp/lucide && cd /tmp/lucide && npm pack lucide && tar xzf lucide-*.tgz
//   node packages/desktop/scripts/lucide-symbols.mjs /tmp/lucide/package
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

// SF Symbol name → a Lucide icon, or a list of parts: a Lucide icon, a Lucide icon without its outline
// ({ inner }), or nodes of our own.
const SYMBOLS = {
  "arrow.left": "arrow-left",
  "arrow.right": "arrow-right",
  "arrow.up": "arrow-up",
  "arrow.down": "arrow-down",
  "arrow.up.left": "arrow-up-left",
  "arrow.up.right": "arrow-up-right",
  "arrow.clockwise": "rotate-cw",
  "arrow.counterclockwise": "rotate-ccw",
  "arrow.uturn.backward": "undo-2",
  "arrow.uturn.forward": "redo-2",
  "arrow.triangle.2.circlepath": "refresh-cw",
  "arrow.down.circle": "circle-arrow-down",
  "arrow.right.circle": "circle-arrow-right",
  "arrow.uturn.backward.circle": "circle-arrow-left",
  "arrow.left.arrow.right": "arrow-left-right",
  "arrow.up.arrow.down": "arrow-up-down",
  "arrow.up.forward.app": "square-arrow-up-right",
  "arrow.up.forward.square": "square-arrow-out-up-right",
  "arrow.up.left.and.arrow.down.right": "maximize-2",
  "arrow.down.doc": "file-down",
  checkmark: "check",
  "checkmark.circle": "circle-check",
  "checkmark.seal": "badge-check",
  "chevron.left": "chevron-left",
  "chevron.right": "chevron-right",
  "chevron.up": "chevron-up",
  "chevron.down": "chevron-down",
  "chevron.up.chevron.down": "chevrons-up-down",
  "chevron.right.2": "chevrons-right",
  "chevron.left.forwardslash.chevron.right": "code-xml",
  "info.circle": "info",
  "questionmark.circle": "circle-question-mark",
  "minus.circle": "circle-minus",
  "ellipsis.circle": "circle-ellipsis",
  "xmark.circle": "circle-x",
  "exclamationmark.circle": "circle-alert",
  "exclamationmark.triangle": "triangle-alert",
  "exclamationmark.icloud": "cloud-alert",
  "equal.circle": "circle-equal",
  "stop.circle": "circle-stop",
  "play.circle": "circle-play",
  "dollarsign.circle": "circle-dollar-sign",
  nosign: "ban",
  circle: "circle",
  "circle.dashed": "circle-dashed",
  "circle.lefthalf.filled": "contrast",
  app: "square",
  "app.badge": [
    [
      ["path", { d: "M13 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-8" }],
      ["circle", { cx: "18.5", cy: "5.5", r: "2.5" }],
    ],
  ],
  "app.dashed": "square-dashed",
  "questionmark.app.dashed": ["square-dashed", { inner: "circle-question-mark" }],
  "play.rectangle": "tv-minimal-play",
  equal: "equal",
  "plus.magnifyingglass": "zoom-in",
  "minus.magnifyingglass": "zoom-out",
  power: "power",
  command: "command",
  "slider.horizontal.3": "sliders-horizontal",
  target: "target",
  scope: "crosshair",
  location: "navigation",
  cursorarrow: "mouse-pointer-2",
  sparkles: "sparkles",
  "wand.and.stars": "wand-sparkles",
  plus: "plus",
  minus: "minus",
  xmark: "x",
  "xmark.square": "square-x",
  ellipsis: "ellipsis",
  "line.3.horizontal": "menu",
  "line.3.horizontal.decrease": "list-filter",
  "camera.viewfinder": "focus",
  curlybraces: "braces",
  "hand.draw": "signature",
  "scribble.variable": "spline",
  highlighter: "highlighter",
  "pencil.tip": "pen-tool",
  "pencil.tip.crop.circle": "pen-tool",
  pencil: "pencil",
  "square.and.pencil": "square-pen",
  "photo.on.rectangle": "images",
  photo: "image",
  rectangle: "rectangle-horizontal",
  magnifyingglass: "search",
  "text.magnifyingglass": "text-search",
  globe: "globe",
  house: "house",
  folder: "folder",
  "folder.badge.plus": "folder-plus",
  "folder.badge.minus": "folder-minus",
  "folder.badge.questionmark": "folder-search",
  finder: "folder-open",
  doc: "file",
  "doc.text": "file-text",
  "doc.zipper": "file-archive",
  "doc.on.doc": "copy",
  "doc.on.clipboard": "clipboard-paste",
  "square.and.arrow.up": "share",
  "square.and.arrow.down": "import",
  printer: "printer",
  "text.alignleft": "text-align-start",
  "text.badge.checkmark": "spell-check",
  "text.bubble": "message-square-text",
  "quote.bubble": "message-square-quote",
  textformat: "a-large-small",
  "character.cursor.ibeam": "text-cursor-input",
  translate: "languages",
  archivebox: "archive",
  tray: "inbox",
  newspaper: "newspaper",
  book: "book-open",
  "book.closed": "book",
  "books.vertical": "library",
  "list.bullet": "list",
  checklist: "list-checks",
  paintbrush: "paintbrush",
  "paintbrush.pointed": "brush",
  paintpalette: "palette",
  link: "link",
  tag: "tag",
  "square.on.square": "copy",
  "square.stack": "layers",
  "square.grid.2x2": "layout-grid",
  "window.minimize": "minus",
  "window.maximize": "square",
  "window.restore": "copy",
  "window.close": "x",
  "rectangle.split.2x1": "columns-2",
  "rectangle.split.1x2": "rows-2",
  "rectangle.split.3x1": "columns-3",
  "rectangle.split.2x1.slash": ["columns-2", [["path", { d: "m2 2 20 20" }]]],
  "rectangle.stack": "gallery-vertical-end",
  "rectangle.on.rectangle": "square-stack",
  "rectangle.inset.filled": "picture-in-picture-2",
  "rectangle.inset.filled.on.rectangle": "picture-in-picture",
  "rectangle.inset.filled.and.person.filled": "square-user-round",
  "plus.rectangle.on.rectangle": "copy-plus",
  "plus.square.on.square": "copy-plus",
  "rectangle.bottomhalf.inset.filled": "panel-bottom",
  "rectangle.righthalf.inset.filled": "panel-right",
  "rectangle.lefthalf.inset.filled.arrow.left": "panel-left-close",
  "rectangle.righthalf.inset.filled.arrow.right": "panel-right-close",
  "rectangle.portrait.and.arrow.right": "log-out",
  "sidebar.left": "panel-left",
  "sidebar.right": "panel-right",
  macwindow: "app-window",
  "macwindow.badge.plus": "square-plus",
  "macwindow.on.rectangle": "app-window-mac",
  "menubar.rectangle": "panel-top",
  "dock.rectangle": "panel-bottom",
  "m.square": "square-menu",
  display: "monitor",
  desktopcomputer: "monitor",
  laptopcomputer: "laptop",
  iphone: "smartphone",
  "tv.and.mediabox": "monitor-speaker",
  tv: "tv",
  clock: "clock",
  "clock.arrow.circlepath": "rotate-ccw-clock",
  lock: "lock",
  "lock.open": "lock-open",
  "lock.shield": "shield-ellipsis",
  shield: "shield",
  "shield.lefthalf.filled": "shield-half",
  key: "key-round",
  person: "user",
  "person.2": "users",
  "person.crop.circle": "circle-user",
  "person.crop.circle.badge.plus": "user-round-plus",
  "person.crop.circle.badge.clock": "user-round-cog",
  "person.badge.key": "user-round-key",
  "figure.run": "footprints",
  "figure.2.and.child.holdinghands": "baby",
  pin: "pin",
  "pin.slash": "pin-off",
  "hand.raised": "hand",
  eye: "eye",
  "eye.slash": "eye-off",
  eyeglasses: "glasses",
  visionpro: "view",
  bell: "bell",
  alarm: "alarm-clock",
  envelope: "mail",
  phone: "phone",
  calendar: "calendar",
  "calendar.badge.plus": "calendar-plus",
  "mappin.and.ellipse": "map-pin",
  map: "map",
  "face.smiling": "face-slightly-smiling",
  keyboard: "keyboard",
  cpu: "cpu",
  externaldrive: "hard-drive",
  internaldrive: "hard-drive",
  "server.rack": "server",
  network: "network",
  "battery.100.bolt": "battery-charging",
  "battery.25": "battery-low",
  "dot.radiowaves.left.and.right": "radio",
  "antenna.radiowaves.left.and.right.slash": "wifi-off",
  gyroscope: "orbit",
  airplane: "plane",
  anchor: "anchor",
  ant: "bug",
  ladybug: "bug",
  "beach.umbrella": "umbrella",
  bicycle: "bike",
  bird: "bird",
  bolt: "zap",
  car: "car",
  cat: "cat",
  dog: "dog",
  fish: "fish",
  pawprint: "paw-print",
  cloud: "cloud",
  drop: "droplet",
  flame: "flame",
  leaf: "leaf",
  tree: "tree-pine",
  snowflake: "snowflake",
  "sun.max": "sun",
  moon: "moon",
  "moon.stars": "moon-star",
  "moon.zzz": "bed",
  "mountain.2": "mountain-snow",
  "building.2": "building",
  safari: "compass",
  heart: "heart",
  flag: "flag",
  gift: "gift",
  cart: "shopping-cart",
  bag: "shopping-bag",
  briefcase: "briefcase",
  "cross.case": "briefcase-medical",
  shippingbox: "package",
  banknote: "banknote",
  creditcard: "credit-card",
  "bubble.left": "message-circle",
  "bubble.left.and.bubble.right": "messages-square",
  crown: "crown",
  trophy: "trophy",
  lightbulb: "lightbulb",
  hammer: "hammer",
  "wrench.and.screwdriver": "wrench",
  terminal: "square-terminal",
  dice: "dices",
  gamecontroller: "gamepad-2",
  pianokeys: "piano",
  guitars: "guitar",
  basketball: "volleyball",
  soccerball: "goal",
  sportscourt: "land-plot",
  dumbbell: "dumbbell",
  graduationcap: "graduation-cap",
  "cup.and.saucer": "coffee",
  "fork.knife": "utensils",
  wineglass: "wine",
  flask: "flask-conical",
  "testtube.2": "test-tubes",
  atom: "atom",
  brain: "brain",
  "brain.head.profile": "brain-circuit",
  stethoscope: "stethoscope",
  "chart.bar": "chart-column",
  "chart.line.uptrend.xyaxis": "chart-line",
  "chart.pie": "chart-pie",
  bookmark: "bookmark",
  star: "star",
  play: "play",
  pause: "pause",
  forward: "fast-forward",
  backward: "rewind",
  "forward.end": "skip-forward",
  "backward.end": "skip-back",
  mic: "mic",
  video: "video",
  camera: "camera",
  film: "film",
  waveform: "audio-lines",
  "music.note": "eighth-note",
  headphones: "headphones",
  "pip.enter": "picture-in-picture-2",
  "pip.exit": "picture-in-picture",
  pip: "picture-in-picture-2",
  "speaker.slash": "volume-x",
  "speaker.wave.2": "volume-2",
  "speaker.wave.3": "volume-2",
  "puzzlepiece.extension": "puzzle",
  // oxlint-disable-next-line anti-slop/no-shape-in-symbol-names -- The name is the icon set's own, not a shape this code describes.
  gearshape: "settings",
  trash: "trash",
};

const root = process.argv[2];

// The checked-in web table already contains every Lucide vector. Rebundle it without fetching npm packages.
if (root === "--widgets-from-web") {
  const source = readFileSync(new URL("../src/lucideSymbols.web.ts", import.meta.url), "utf8");
  const version = source.match(/from lucide ([\d.]+)/)?.[1];

  const symbols = Object.fromEntries(
    [...source.matchAll(/^\s*("[^"\n]+"):\s*(\[.*\]),\s*$/gm)].map(([, name, nodes]) => [JSON.parse(name), JSON.parse(nodes)]),
  );

  if (!version || !symbols["exclamationmark.circle"]) throw new Error("unrecognized generated Lucide table");

  writeWidgets(symbols, version);
} else {
  if (!root) throw new Error("usage: lucide-symbols.mjs <lucide package directory> | --widgets-from-web");

  const v = await import("valibot");
  const { version } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
  const icon = async (name) => (await import(pathToFileURL(join(root, "dist/esm/icons", `${name}.mjs`)).href)).default;

  const lines = [];
  const symbols = {};

  for (const [symbol, spec] of Object.entries(SYMBOLS)) {
    const nodes = [];

    for (const part of v.is(v.string(), spec) ? [spec] : spec) {
      if (v.is(v.string(), part)) nodes.push(...(await icon(part)));
      else if (Array.isArray(part)) nodes.push(...part);
      else nodes.push(...(await icon(part.inner)).slice(1));
    }

    lines.push(`  ${JSON.stringify(symbol)}: ${JSON.stringify(nodes)},`);
    symbols[symbol] = nodes;
  }

  const out = new URL("../src/lucideSymbols.web.ts", import.meta.url);

  writeFileSync(
    out,
    `// Generated by packages/desktop/scripts/lucide-symbols.mjs from lucide ${version}. Do not edit.
// Lucide icons, ISC License, Copyright (c) Lucide Icons and Contributors: https://lucide.dev/license
export type SymbolNode = readonly [tag: string, attributes: Readonly<Record<string, string>>];
export const symbolNodes: Readonly<Record<string, readonly SymbolNode[]>> = {
${lines.join("\n")}
};
`,
  );

  console.log(`${lines.length} symbols → ${out.pathname}`);
  writeWidgets(symbols, version);
}

function writeWidgets(symbols, version) {
  const out = new URL("../../rust/bay-widgets/assets/lucide-symbols.json", import.meta.url);

  const rows = Object.entries(symbols).map(([name, nodes]) => `    ${JSON.stringify(name)}: ${JSON.stringify(nodes)}`);

  writeFileSync(out, `{\n  "version": ${JSON.stringify(version)},\n  "symbols": {\n${rows.join(",\n")}\n  }\n}\n`);
  console.log(`${Object.keys(symbols).length} widget symbols → ${out.pathname}`);
}
