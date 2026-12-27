# Bay 1.9 for Mac

A 48-second release film at 2560 × 1440, 60 fps. The composition is `bay-1-9`. The four views in the opening montage come from the same Split View that the film builds on screen.

## Render

Run these commands in the video project on a Mac with Node 24, pnpm and Helvetica Neue.

```sh
pnpm install --frozen-lockfile
pnpm exec tsc --noEmit
pnpm run render:1.9
```

The master goes to `out/bay-1.9-1440p60.mp4`. For the editable timeline run `pnpm run studio` and select `bay-1-9`. Studio skips camera motion blur while scrubbing.

- `film.ts` sets the copy, camera moves and playback timing. The first column in each time map gives the edit time in seconds, the second gives the source time.
- `design.ts` draws the titles, artwork and cuts around the centered Bay mark. It shares the logo geometry and procedural backdrops with the earlier Bay films.
- `pointer.json` holds the input tracks in window points. `index.tsx` handles decoding and the motion blur passes.
- `public/bay-1.9` contains all six recordings, six stills, the sidebar crop and the stereo mix. Rendering works without a running copy of Bay, the demo site or the original filming profile.

## Cut

| Time | Action | Implementation in the release |
| --- | --- | --- |
| 0–4 s | Four views resolve into the Bay 1.9 title | |
| 4–8 s | The glass sidebar slides over an animated aurora | `bafb70716`, `7ee15101c` |
| 8–16.75 s | The aurora moves behind the glass Command Bar. A search shows page titles first and switches to Moon | `1ba5328f5` |
| 16.75–28 s | Earth, Moon and Stars join Sun in a single tab. The right divider moves while the left stack stays put. | `e21004955`, `84c130c4f` |
| 28–34 s | The Eclipse tab lands on the Orbit Easel in the background | `0e02b90e2` |
| 34–38 s | Swiping past the first Space reveals the Library | `5a34c1034` |
| 38–44 s | The Eclipse tab moves from Atlas to Research in All Spaces | `e096473db` |
| 44–48 s | The last montage cuts to the Bay logo and download address | |

## Capture and credits

The feature comparison starts at stable `v1.8.3` and runs through the 1.9.0 Mac release preparation on main (`9a25efdea`). The footage shows a local Mac development build of Bay with Chromium and GPUI. All the demonstrated features were checked against main. The browser was filmed using a separate profile, the GPUI development harness and a single-window ScreenCaptureKit recorder at 2688 × 1612. The timeline combines multiple takes. The aurora is an animated page made for the shoot, with a star field from the Webb image. The browser applies its own glass effect. During the sidebar entrance, a crop of the open panel from the same recording slides over the page for 0.42 seconds. Live footage takes over once the controls and glass settle.

Atlas is a set of example pages made for the shoot. The tab names, Spaces, saved media, Easel and search are staged. The demo profile already allowed moving tabs between Spaces without a confirmation. The overview shot ends on the change in membership and tab counts. Camera moves, pointer playback, traffic lights over the recording indicator, cropping, timing and title graphics are editorial. The browser interface and its responses come from Bay.

The space imagery in the demo pages and media thumbnails comes from the project's existing visual archives. Credits include NASA/SDO, NASA Goddard Scientific Visualization Studio (*Evolution of the Moon*), the Apollo 17 crew (*The Blue Marble*), NASA/Bill Anders (*Earthrise*), NASA/Carla Thomas (2017 total solar eclipse), NASA ISS imagery (star trails and the eye of a storm), and NASA, ESA, CSA and STScI (Webb's First Deep Field). The imagery illustrates the demo content. No agency endorsement is implied.

The instrumental score was generated for this cut with Sound at 120 BPM. Key presses, movements and drop sounds were mixed separately. The reference movie supplied the visual direction. Its soundtrack is absent from this export.
