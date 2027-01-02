# Bay 1.10 for Mac

A 42-second release film at 2560 × 1440, 60 fps, in the format of the [1.9 film](../bay-1.9/README.md): the same score, backdrops, type and centered mark, with new recordings. The composition is `bay-1-10`. The version on screen is `VERSION` in `design.ts`.

## Render

Run these commands in the video project on a Mac with Node 24, pnpm and Helvetica Neue.

```sh
pnpm install --frozen-lockfile
pnpm exec tsc --noEmit
pnpm run render:1.10
```

The master goes to `out/bay-1.10-1440p60.mp4`.

- `film.ts` sets the copy, camera moves and playback timing. `CUTS` maps the edit's seconds to each recording's own. A cut can play two recordings together, as the Settings preview does.
- `design.ts` draws the montages, the four looks side by side, the languages and the closing logo. It shares the 1.9 film's type, backdrops and logo.
- `pointer.json` holds the input tracks in window points, on the recordings' clock.
- `public/bay-1.10` contains the six recordings, the stills and the stereo mix.

## Cut

| Time | Action |
| --- | --- |
| 0–4 s | The montage resolves into the Bay 1.10 title |
| 4–12 s | One window takes the Nord, Catppuccin, Paper and Terminal looks |
| 12–16.75 s | Settings previews Nord in the front window, switches to the original and back, then applies it |
| 16.75–19 s | The four looks side by side. Bay comes with eight mods |
| 19–24.5 s | The interface font and the interface scale change |
| 24.5–29 s | Seven tabs are archived, and undo brings them back |
| 29–34 s | Search Tabs finds a tab in another Space and goes to it |
| 34–38 s | The Settings sidebar in English, Japanese, Spanish, Hindi, French, German and Brazilian Portuguese |
| 38–42 s | The last montage cuts to the Bay logo and download address |

## Capture and credits

The footage shows a local Mac build of `97a36af23`, the commit of `v1.9.2-nightly.2`, with Chromium 159. It was filmed in a separate profile through the GPUI development harness and a single-window ScreenCaptureKit recorder, at 2688 × 1612 for the browser and 1640 × 1280 for Settings. The main window and the Settings window of the preview scene were filmed in two passes through the same steps and play side by side.

Atlas is a set of example pages made for the shoot. The tab names, Spaces and search are staged. Undo in the archive scene is the Undo command. Camera moves, pointer playback, traffic lights over the recording indicator, cropping, timing and title graphics are editorial. Two short cuts skip the frames in which the page has not caught up with a new interface scale. Only the menus, the Settings navigation and common prompts are translated, which is what the title says and the crops show.

Space imagery: NASA, ESA, S. Beckwith (STScI) and the Hubble Heritage Team (Whirlpool galaxy), NASA/Bill Anders (*Earthrise*), NASA, ESA, CSA and STScI (Webb's First Deep Field), NASA ISS imagery (the eye of a storm, star trails), NASA/Carla Thomas (2017 total solar eclipse), NASA/SDO (Sun), the Apollo 17 crew (*The Blue Marble*) and NASA Goddard Scientific Visualization Studio (Moon). The imagery illustrates the demo content. No agency endorsement is implied.

The score is the 1.9 film's without its bars from 30 to 36 s, with key presses, movements and clicks mixed for this cut.
