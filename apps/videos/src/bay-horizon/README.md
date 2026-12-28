# Fast and beautiful

Bay's launch film: 53.5 s, 2560 × 1440 at 60 fps, with an original score. It opens as cinema: 24 frames a second, 2.2:1,
one grade. One circle is locked in the middle of the frame, in a new place at every cut, faster and faster, from an eye
to the Sun; then the Moon covers it, and it is quiet. The light comes back as the sun over a bay, in the same circle, the
frame opens to its full height, and from there nothing cuts. The sun goes down into Bay's mark, the mark becomes the icon
in the dock, and the window it opens stays for the whole tour, in Center Cut's colours and type.

One sentence is said on the way, across the circle: "Everything you see. / you make. / you play. / you explore. Everything
under the sun opens here." The next word is Bay.

Times are the film's clock, which every file here uses. The video starts at 0.5 (`START` in `opening.ts`).

| Seconds | What happens | What is on screen |
| --- | --- | --- |
| 0.5–3 | An eye opens. Clay on the wheel, a ball through a hoop, a free kick | `rounds` |
| 3–5 | A drum, coffee, a watch, Volvox; a parachute opens at Mars, and the Webb telescope's mirror | `rounds` |
| 5–6.5 | Eleven more, from a sea urchin to the Earth from above, the Moon and the Sun | `rounds` |
| 6.5–8 | A total eclipse, and the first light after it | `rounds` |
| 8–9.3 | The sun, in the same circle. The camera backs away and there is a bay under it | `rounds` |
| 9.3–12 | The sun sets into the mark; "Bay" | drawn |
| 12–14.7 | The mark becomes the dock's icon; the window opens in the time Bay takes | `tour` |
| 14.7–19 | The window folds into its own result: a race in real time, then the weigh-in | drawn |
| 19–35 | Bay's bar floods the picture. Peek, Split View, ⌘T, Boosts: one recording, never cut | `tour` |
| 35–38.5 | Two spaces: the sidebar comes up as Personal slides out, Work slides in, and back again | `tour` |
| 38.5–47.5 | Still in Personal: an agent asks to use that space, then books a table | `tour`, `consent`, `agent` |
| 47.5–54 | The other features run past the mark; Center Cut's last card | drawn |

## Build

From `apps/videos`:

```bash
npx remotion studio                                                    # preview, without motion blur
npx remotion still src/index.ts bay-horizon out/still.png --frame=540 --gl=angle
pnpm run render:horizon                                                # → out/bay-horizon.mp4
python scripts/music/bay-horizon.py                                    # → public/music/bay-horizon.wav
```

- `opening.ts` holds the picture up to 12 s, `film.ts` the rest, `sky.ts` the backdrop, `mark.ts` the mark and the line it leads.
  `scripts/music/bay-horizon.py` makes the sound (numpy, scipy, ffmpeg). All use the same clock: 120 BPM, so a beat is 0.5 s.
- `footage.ts` decodes the clips in `public/bay-horizon` frame by frame (WebCodecs, through mediabunny), since the edit
  plays the takes at changing speeds. A pass that lacks a frame notes it; `index.tsx` loads it and draws again.
- `shutter.ts` averages 8 or 18 passes into one frame for motion blur. Move a fast scene and its times there move too.
- `pen.ts` has the drawing and type helpers, `camera.ts` the window's moves, `time.ts` the easing.
- The type is Helvetica Neue, as in Center Cut, so render on a Mac.

## Recording

Every window is a recording of Bay 1.8.3. `scripts/bay-horizon/live.mjs` starts a re-signed copy with its own bundle id
and a scratch profile, so the installed Bay is untouched, and drives it through the app's harness (`dev-eval.js`),
without system input. Run the scripts in `scripts/bay-horizon` from the repository root.

- `~/Movies/bay-horizon-rec` holds the raw takes and needs `Bay Film.app`, `winid` (from `winid.swift`), `window`
  (`swiftc -O -D ISOLATED scripts/capture/winrec.swift -o window`) and `offscreen.dylib` (from `parked.m`: it parks the
  window at the right edge of the screen with 4 points showing).
- Serve `site` on port 8765 (`python3 -m http.server 8765`). `live.mjs start`, then `scenes.mjs tour`; `agent.mjs consent` and
  `agent.mjs` record the agent.
- `prepare.mjs` turns the takes into the film's clips. ScreenCaptureKit writes the display's P3 values untagged, so it
  converts them to sRGB. It also draws a badge over the traffic lights; the edit paints those back and draws the pointer
  from the logged input. `prepare.mjs sunset` makes the sunset clip, with frames interpolated from 30 to 60 fps.
- `rounds.py` (OpenCV) shoots the opening from the clips in `~/Movies/bay-horizon-rec/rounds`: each shot has its start,
  speed, length and exposure, and where its circle is. It opens the shutter for half of each 24th of a second and prints
  every shot on the same made-up film: halation, a soft shoulder, blue shadows, gold light, grain. `--check sheet.png` draws
  every shot under the guide circle. `20962-open.mp4` is frames 104–117 of that clip, 116–109 and 110–116: the eye opens,
  and doesn't blink again.
- A click on the Boost editor's own close button crashes Bay 1.8.3, so the take leaves by changing tabs.
- Leave `BAY_DEV_RENDER_HIDDEN` unset: it moves GPUI to a frame clock that stalls while a page animates.

## What is real, and what is not

- Harbor & Pine, Field Guide and the Spring launch plan are pages made for this film, and both spaces were set up for it. Sam Rivera is made up. The Wikipedia pages are the live site.
- The agent is a real Claude Code run using only Bay's tools. It took 40 s; the edit shows its actions in 3 s and leaves
  out the prompt's last sentence, "The page is open in Bay."
- The window that opens from the dock is an edit, timed to the median below. The takes are sped up in places.
- The numbers are the site's published medians (`apps/web/src/benchmarks.ts`), all on the same M5 MacBook Air in December
  2026: a cold launch to a painted page (Bay 422 ms, Chrome 518, Ardia 587, Dia 779) and memory with one tab open (Bay 189 MB,
  Chrome 243, Ardia 261, Dia 465). Bay's come from a test build made just before 1.8, measured four days after the others.
- `tour` is one unbroken recording, played faster and slower, less the two or three blank frames before a space's page paints; `consent` and `agent` were filmed separately on the same page.
- The opening is film and photographs, not renderings, graded to look like one film. Shots are cropped so that the circle is in
  the middle, and some are sped up. Around the plane and the Moon there is more plain sky than in the picture. The eclipse is
  two photos from one camera, and the light between them is the film's. The parachute and the heat shield are
  Perseverance's own cameras, landing on Mars.

## Credits

The icon and lines come from `apps/web`, the dock's icons from Center Cut. The music and every sound are synthesised by
`scripts/music/bay-horizon.py`. NASA's pictures are in the public domain; NASA asks to be
named as the source, and that nothing suggests it endorses a product. The Volvox needs its credit wherever the film is shown:

> Pictures: NASA, NASA/JPL-Caltech, NASA/SDO, Mixkit. Volvox: Alexander Klepnev, CC BY 4.0.

| Shot | Source | By | Licence |
| --- | --- | --- | --- |
| eye, clay, hoop, free kick, drum, coffee, watch, dandelion | Clips 20962, 32085, 13733, 43494, 45565, 4992, 39822, 36242 (`mixkit.co/free-stock-video/<id>`) | Mixkit | Mixkit Stock Video Free License |
| sea urchin | Red Sea Urchin by Lawson Harbour (Wikimedia Commons) | Extemporalist | CC0 |
| Volvox | [Вольвокс.webm](https://commons.wikimedia.org/wiki/File:Вольвокс.webm) | Alexander Klepnev | CC BY 4.0 |
| parachute, heat shield | JPL-20210222-M2020f-0001, Perseverance Rover's Descent and Touchdown on Mars | NASA/JPL-Caltech | Public domain |
| Webb telescope | Webb_Telescope_Mirror_Beauty_Shot_Resource_Reel | NASA | Public domain |
| Richat Structure, atoll, hurricane's eye, cupola window | iss075e0274930, iss064e026165, iss069e090102, iss029e043374 | NASA | Public domain |
| fire without gravity | jsc2019m000710, Designing Flames Aboard ISS | NASA | Public domain |
| red moon, plane across the Moon | NHQ201712030002, NHQ201712030003 | NASA | Public domain |
| eclipse, and its first light | AFRC2017-0233-007 and -009, the 2017 total eclipse from a NASA jet | NASA | Public domain |
| Sun | GSFC_20150211_SDO_m11742_Year5 | NASA/SDO | Public domain |
| sunset | [Clip 4477](https://mixkit.co/free-stock-video/4477/) | Mixkit | Mixkit Stock Video Free License |

Field Guide shows star trails from the Space Station (NASA, iss073e0427643), an SR-71 (NASA, EC98-44440-4), a dahlia (Victoria Stauffenberg) and a hurricane's eye (NASA,
iss069e090102), all in the public domain, and a spiral stair in Hong Kong (lumoplank, CC0).
