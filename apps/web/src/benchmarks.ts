// Bay against four other Mac browsers: what the landing page's Speed section shows.
// Bay is the 2026-12-14 run on its own (the build of commit 3854c816d); the others are the 2026-12-10 run in
// scripts/benchmarks/vs-browsers.md. The same Mac, harness and pages for both. Lower is better in every row.

export const browsers = [
  { id: "bay", name: "Bay" },
  { id: "chrome", name: "Chrome" },
  { id: "dia", name: "Dia" },
  { id: "helium", name: "Helium" },
  { id: "ardia", name: "Ardia" },
] as const;

type BrowserId = (typeof browsers)[number]["id"];

/** Each browser's median; null where it never got there. */
export type Row = Record<BrowserId, number | null>;

export const rows = {
  // Cold launch → page painted (link opened from another app)
  launchLink: { bay: 422, chrome: 518, dia: 779, helium: 587, ardia: 587 },
  // Cold launch → window on screen
  launchWindow: { bay: 309, chrome: 477, dia: 543, helium: 455, ardia: 311 },
  // Cold launch → restored tab painted
  launchRestore: { bay: 370, chrome: 473, dia: null, helium: 456, ardia: 376 },
  // New tab → first paint
  newTab: { bay: 91.2, chrome: 73.1, dia: 77.9, helium: 93.8, ardia: 91 },
  // Tab switch → shown
  tabSwitch: { bay: 16.5, chrome: 16, dia: 32, helium: 16, ardia: 16 },
  // New window → first paint
  newWindow: { bay: 121, chrome: 118, dia: 150, helium: 116, ardia: 118 },
  // Memory, 1 tab
  memory1: { bay: 189, chrome: 243, dia: 465, helium: 320, ardia: 261 },
  // Memory, 10 tabs
  memory10: { bay: 475, chrome: 568, dia: 1029, helium: 659, ardia: 638 },
  // Memory, 20 tabs
  memory20: { bay: 694, chrome: 788, dia: 1428, helium: 882, ardia: 891 },
  // Memory, back to 1 tab after 20
  memoryBack: { bay: 251, chrome: 292, dia: 462, helium: 359, ardia: 318 },
  // Idle CPU, 1 tab
  cpu1: { bay: 0.12, chrome: 0.76, dia: 0.93, helium: 0.21, ardia: 0.19 },
  // Idle CPU, 20 tabs
  cpu20: { bay: 0.59, chrome: 0.65, dia: 1.17, helium: 1.68, ardia: 0.85 },
  // Idle wakeups, 1 tab
  wake1: { bay: 5.97, chrome: 8.3, dia: 23.4, helium: 9.1, ardia: 8.4 },
  // Idle wakeups, 20 tabs
  wake20: { bay: 14.76, chrome: 36.8, dia: 53.5, helium: 50.1, ardia: 23.3 },
  // Idle CPU, 1 tab, settled (2 min after load)
  cpu1Settled: { bay: 0.07, chrome: 0.13, dia: 0.74, helium: 0.07, ardia: 0.08 },
  // Idle CPU, 20 tabs, settled (2 min after the last load)
  cpu20Settled: { bay: 0.31, chrome: 0.46, dia: 1.16, helium: 0.43, ardia: 0.51 },
  // Idle wakeups, 1 tab, settled
  wake1Settled: { bay: 4.26, chrome: 6.7, dia: 20.2, helium: 6.8, ardia: 5.2 },
  // Idle wakeups, 20 tabs, settled
  wake20Settled: { bay: 10.87, chrome: 30.4, dia: 53.2, helium: 24.7, ardia: 17.5 },
} satisfies Record<string, Row>;

export type Unit = "ms" | "MB" | "%" | "/s";

/** Times and memory as the report has them (16.5 ms isn't 17); the idle rows to the same decimals all along. */
export function format(value: number, unit: Unit): string {
  if (unit === "%") return value.toFixed(2);
  if (unit === "/s") return value.toFixed(1);

  return value.toLocaleString("en-US");
}

/** How far below another browser Bay's median is, as a share of the other's: 189 MB against 243 is 22%. */
export function below(row: Row, other: BrowserId): string {
  const [bay, theirs] = [row.bay, row[other]];

  if (!bay || !theirs) throw new Error(`No result to compare with ${other}`);

  return `${Math.round((1 - bay / theirs) * 100)}%`;
}
