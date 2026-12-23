# Fast and beautiful

Bay's launch film: 54 s, 2560 × 1440 at 60 fps, with an original score. It is one shot from the first frame to the last;
nothing cuts. The camera backs away from the sun, through real photographs of light, to a sunset over a bay. The sun goes
down into Bay's mark, the mark becomes the icon in the dock, and the window it opens stays for the whole tour, in Center
Cut's colours and type.

| Seconds | What happens | What is on screen |
| --- | --- | --- |
| 0–4.4 | Away from the sun; the moon covers it: "Light is fast. Light is beautiful." | `sun`, `eclipse`, `diamond` |
| 4.4–7.3 | The black of the eclipse is a pupil, and the eye is inside a window, a galaxy, a sky, a dome, a ring of sparks | the other `light/` photos |
| 7.3–12 | "What if a browser were both?" The sun sets into the mark; "Bay" | `sunset`, then drawn |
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
npx remotion still src/index.ts bay-horizon out/still.png --frame=570 --gl=angle
pnpm run render:horizon                                                # → out/bay-horizon.mp4
python scripts/music/bay-horizon.py                                    # → public/music/bay-horizon.wav
```

- `opening.ts` holds the picture up to 12 s, `film.ts` the rest, `sky.ts` the backdrop, `mark.ts` the mark and the line it leads.
  `scripts/music/bay-horizon.py` makes the sound (numpy, scipy, ffmpeg). All use the same clock: 120 BPM, so a beat is 0.5 s.
- `footage.ts` decodes the clips in `public/bay-horizon` frame by frame (WebCodecs, through mediabunny), since the edit
  plays the takes at changing speeds. A pass that lacks a frame or a photo notes it; `index.tsx` loads it and draws again.
- `shutter.ts` averages 8 or 18 passes into one frame for motion blur. Move a fast scene and its times there move too.
- `pen.ts` has the drawing and type helpers, `camera.ts` the window's moves, `time.ts` the easing.
- The type is Helvetica Neue, as in Center Cut, so render on a Mac.

## Recording

Every window is a recording of Bay 1.8.3. `scripts/bay-horizon/live.mjs` starts a re-signed copy with its own bundle id
and a scratch profile, so the installed Bay is untouched, and drives it through the app's harness (`dev-eval.js`),
without system input. Run the scripts in `scripts/bay-horizon` from the repository root.

- `~/Movies/bay-horizon-rec` holds the raw takes and needs `Bay Film.app`, `window` and `winid` (built from the Swift
  files) and `offscreen.dylib` (from `parked.m`: it parks the window at the right edge of the screen with 4 points showing).
- Serve `site` on port 8765 (`python3 -m http.server 8765`). `live.mjs start`, then `scenes.mjs tour`; `agent.mjs consent` and
  `agent.mjs` record the agent.
- `prepare.mjs` turns the takes into the film's clips. ScreenCaptureKit writes the display's P3 values untagged, so it
  converts them to sRGB. It also draws a badge over the traffic lights; the edit paints those back and draws the pointer
  from the logged input. `prepare.mjs sunset` makes the sunset clip, with frames interpolated from 30 to 60 fps.
- `plates.py` (OpenCV) puts each photo's circle in the middle of its plate and lets it melt away past that.
- A click on the Boost editor's own close button crashes Bay 1.8.3, so the take leaves by changing tabs.
- Leave `BAY_DEV_RENDER_HIDDEN` unset: it moves GPUI to a frame clock that stalls while a page animates.

## What is real, and what is not

- Harbor & Pine, Field Guide and the Spring launch plan are pages made for this film, and both spaces were set up for it. Sam Rivera is made up. The Wikipedia pages are the live site.
- The agent is a real Claude Code run using only Bay's tools. It took 40 s; the edit shows its actions in 3 s and leaves
  out the prompt's last sentence, "The page is open in Bay."
- The window that opens from the dock is an edit, timed to the median below. The takes are sped up in places.
- The numbers are the site's published medians (`apps/web/src/benchmarks.ts`), all on the same M5 MacBook Air in December
  2026: a cold launch to a painted page (Bay 422 ms, Chrome 518, Dia 779) and memory with one tab open (Bay 189 MB,
  Chrome 243, Dia 465). Bay's come from a test build made just before 1.8, measured four days after the others.
- `tour` is one unbroken recording, played faster and slower, less the two or three blank frames before a space's page paints; `consent` and `agent` were filmed separately on the same page.
- The photos are recropped, the rose window is stretched to a true circle, and all fade out past their own edges.

## Credits

The icon and lines come from `apps/web`, the dock's icons from Center Cut. The music and every sound are synthesised by
`scripts/music/bay-horizon.py`. **Post these three with the film; their licences ask for it:**

> Photos: Lizapopova143 (CC BY 4.0), Doc Searls (CC BY 2.0), Dominik Brygier (CC BY 2.0), cropped and edited.

| Plate | Photo | By | Licence |
| --- | --- | --- | --- |
| sun | GSFC_20171208_Archive_e001661, the filament eruption of August 31, 2012, from SDO | NASA | Public domain |
| eclipse, diamond | AFRC2017-0233-007 and -009, the 2017 total eclipse from a NASA jet | NASA | Public domain |
| iris | Beautiful iris, Wikimedia Commons | Lizapopova143 | CC BY 4.0 |
| rose | Strasbourg cathedral's rose window, Wikimedia Commons | Doc Searls | CC BY 2.0 |
| galaxy | GSFC_20171208_Archive_e001925, the Whirlpool Galaxy | NASA | Public domain |
| dome | The Vatican Museums' staircase and skylight, Wikimedia Commons | Wilfredo Rodríguez (Wilfredor) | CC0 |
| stars | iss073e0427643, star trails from the Space Station | NASA | Public domain |
| sparks | Silscheder Tunnel, Sparks-1, Wikimedia Commons | Dominik Brygier | CC BY 2.0 |
| sunset | [Clip 4477](https://mixkit.co/free-stock-video/4477/) | Mixkit | Mixkit Stock Video Free License |

Field Guide also shows an SR-71 (NASA, EC98-44440-4), a dahlia (Victoria Stauffenberg) and a hurricane's eye (NASA,
iss069e090102), all in the public domain, and a spiral stair in Hong Kong (lumoplank, CC0).
