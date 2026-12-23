import { H, T, cover, even, gradient, c, mix, peach, type Color } from "./pen";
import { swing } from "./time";

// One backdrop for the whole film, from the sunset on. It never cuts: each new sky washes over the last.

type Sky = readonly Color[];
const flat = (color: Color): Sky => Array<Color>(8).fill(color);

/** The air of the sunset footage, from the top of the picture to the bottom. */
const SUNSET: Sky = [0xa0432f, 0x8c4132, 0x8d3f30, 0x833c2d, 0x813a2b, 0x7e3929, 0x74352a, 0x6b3028];
/** The last of the light. */
const GLOW: Sky = [0x5a1c2f, 0x7f2738, 0xa5313e, 0xcb3f33, 0xe84b2a, 0xf65225, 0xf8622f, 0xfa7541];
const DUSK: Sky = [0x190f21, 0x432041, 0xa53244, 0xf85529, 0xff8550, 0xffc28c, 0xffe6c9, 0xfff8ee];

/** When each sky starts to come, how long it takes, its colours, and the edge it comes from. */
const SKIES: readonly (readonly [at: number, lasts: number, sky: Sky | "page", from?: "top" | "bottom"])[] = [
  [0, 0, SUNSET],
  [9.4, 1.2, GLOW, "bottom"],
  [11.25, 1.35, DUSK, "bottom"],
  [14.65, 0.8, flat(0xfff9ef), "bottom"],
  [19.45, 0, flat(0xf65225)],
  [24.75, 1, DUSK, "top"],
  [28.3, 1.1, "page", "bottom"],
  [47.45, 0.75, flat(0xf65225), "bottom"],
  [50.3, 0.8, flat(0x100f10), "top"],
];

/** Fills the picture. `page` is the colour of a site being boosted, for the skies that follow it. */
export function sky(page: Color = peach) {
  const stops = Array.from({ length: 8 }, (_, i) =>
    SKIES.reduce<Color>((color, [at, lasts, next, from]) => {
      if (T < at) return color;
      const wait = lasts * 0.4 * (from === "bottom" ? 1 - i / 7 : i / 7);
      return mix(color, next === "page" ? page : next[i]!, lasts ? swing((T - at - wait) / (lasts * 0.6)) : 1);
    }, 0),
  );
  cover(gradient(c.createLinearGradient(0, 0, 0, H), even(...stops)));
}
