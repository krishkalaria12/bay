// Writes the themes the React Native app computes (lib/theme.ts themeFor) for a set of keys: every preset colour in
// light and dark, solid and glass, private windows, custom themes, page colours and high contrast. The GPUI app's
// theme crate must compute the same (packages/rust/bay-theme/tests).
//
//   node --no-warnings --import ./src/test-loader.mjs scripts/theme-fixtures.mjs <out file>
import { writeFileSync } from "node:fs";

const out = process.argv[2];

if (!out) {
  console.error("usage: theme-fixtures.mjs <out file>");
  process.exit(2);
}

await import("../src/test-native-stub.mjs");

const { themeFor, spaceThemeKey, profileNameColor } = await import("../src/lib/theme.ts");
const { pageTint, isLightColor } = await import("../src/lib/windowTint.ts");

const colors = ["plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral"];
const keys = [];

for (const color of colors) for (const mode of ["dark", "light"]) for (const glass of ["", ":glass"]) keys.push(`${color}:${mode}${glass}`);

keys.push("incognito:dark", "incognito:dark:glass");

const customs = [
  { color: "blue", theme: { colors: ["#3A6073", "#733A43", "#736A3A"], intensity: 0.5, grain: 0.3 } },
  { color: "purple", theme: { colors: ["#7F5AF0"], intensity: 0.2, grain: 0 } },
];

for (const space of customs) for (const dark of [true, false]) for (const glass of [false, true]) keys.push(spaceThemeKey(space, dark, glass));

keys.push("plum:dark@#202124", "blue:light@#FEFEFE", "plum:dark!contrast", "green:light@#E0F0E0!contrast");

const themes = Object.fromEntries(keys.map((key) => [key, themeFor(key)]));
const names = Object.fromEntries(colors.flatMap((c) => [true, false].map((dark) => [`${c}:${dark ? "dark" : "light"}`, profileNameColor(c, dark)])));
const pages = ["#FFFFFF", "#202124", "#3366CC", "#F4B400", "#0B8043"];
const tints = Object.fromEntries(pages.flatMap((p) => [true, false].map((dark) => [`${p}:${dark ? "dark" : "light"}`, pageTint(p, dark)])));
const light = Object.fromEntries(pages.map((p) => [p, isLightColor(p)]));

writeFileSync(out, `${JSON.stringify({ themes, names, tints, light }, null, 2)}\n`);

console.log(`wrote ${keys.length} themes to ${out}`);
