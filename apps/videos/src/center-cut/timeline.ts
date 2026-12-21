// Cut positions use the reference's 30 fps clock. Both the picture and the
// 48 kHz score use these positions, even when the output runs at 60 fps.
export const clock = 30;
export const duration = 7 * clock;
// Keep sound accents attached to their shots when the edit is retimed.
type Cue = { opening?: boolean; accent?: boolean; hit?: "bass" | "sweep" };
export const cuts = [
  [0, "draft"],
  [2, "dusk", { opening: true }],
  [4, "search"],
  [6, "dock", { opening: true }],
  [8, "name"],
  [10, "shortcut", { opening: true }],
  [12, "raster"],
  [14, "type", { opening: true }],
  [16, "globe", { accent: true, hit: "bass" }],
  [19, "Peek"],
  [22, "Split"],
  [25, "Spaces"],
  [29, "shortcut", { accent: true, hit: "bass" }],
  [33, "raster"],
  [37, "coast"],
  [42, "stack"],
  [47, "orbit", { accent: true, hit: "sweep" }],
  [52, "people"],
  [58, "tabs"],
  [65, "url", { hit: "bass" }],
  [72, "light", { accent: true, hit: "bass" }],
  [80, "dark"],
  [89, "dusk", { accent: true, hit: "sweep" }],
  [98, "surf", { hit: "bass" }],
  [109, "dock", { accent: true, hit: "bass" }],
  [120, "signature", { hit: "bass" }],
  [133, "type", { accent: true, hit: "sweep" }],
  [148, "bits", { hit: "bass" }],
  [161, "stack", { accent: true, hit: "bass" }],
  [177, "end", { hit: "sweep" }],
] as const satisfies readonly (readonly [number, string, Cue?])[];

export const shots = cuts.map(([start, name, cue = {}], i) => ({
  cue: cue as Cue,
  start,
  name,
  length: (cuts[i + 1]?.[0] ?? duration) - start,
}));
export const wordmark = shots.find((s) => s.name === "end")!.start + 13;
export const bassChange = shots.find((s) => s.name === "dusk" && !s.cue.opening)!.start;
export type Shot = (typeof shots)[number];

// A separate stream per layer keeps seeking and parallel frame rendering deterministic.
export function randomStream(seed: number) {
  return () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return seed / 4294967296;
  };
}
