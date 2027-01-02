# Videos

Release videos for Bay, in Remotion: real recordings of the app on the site's paper, with captions, highlighter marks
and an original score. A standalone project (its own lockfile; the root workspace leaves it out).

```bash
pnpm install
npx remotion studio                       # preview
npx remotion render src/index.ts bay-1-5-4 out/bay-1-5-4-music-1440p60.mp4 \
  --codec=h264 --crf=12 --x264-preset=slow --image-format=png --audio-codec=aac --audio-bitrate=320k
```

## Bay 1.10 for Mac

The [42-second film](src/bay-1.10/README.md) shows the new looks and their preview in Settings, the interface font and scale, the tab archive, Search Tabs across Spaces and the translated menus. Run `pnpm run render:1.10` for the 1440p60 master, or open `bay-1-10` in Studio.

## Bay 1.9 for Mac

The [48-second film](src/bay-1.9/README.md) shows an aurora moving behind the glass sidebar and Command Bar, followed by four-pane Split View, Easels, Library and All Spaces. Run `pnpm run render:1.9` for the 1440p60 master, or open `bay-1-9` in Studio.

## Fast and beautiful

`src/bay-horizon` (composition `bay-horizon`): the 54 s launch film, one unbroken shot at 1440p60, drawn on a canvas over real photographs and
recordings of the released app. `pnpm run render:horizon` exports `out/bay-horizon.mp4`. Its
[README](src/bay-horizon/README.md) covers the timeline, how it was recorded, what is staged, and the photo credits.

## Bay center cut

Select `bay-center-cut` in Studio to preview the seven-second logo film. With Node 24, run
`pnpm run render:center-cut` to synthesize the stereo score and export `out/bay-center-cut.mp4` at 1080p60.

- [Timeline](src/center-cut/timeline.ts) sets each shot's start in 30ths of a second. After timing changes, run
  `pnpm run score:center-cut` and refresh Studio to preview the updated [score](scripts/music/center-cut.ts).
- [Scenes](src/center-cut/scenes.ts) draws the keyboard, staged profiles, app icons and type around the fixed sunset.
  [Plates](src/center-cut/plates.ts) generates the moving water, gradients and halftone patterns.
- [Artwork](public/center-cut/) includes the [Bay SVG](https://baybrowser.in/_astro/app-icon.iO4g6hEj.svg),
  resized icons from installed Mac apps and Pablo Stanley’s [Open Peeps via DiceBear](https://www.dicebear.com/styles/open-peeps/) (CC0).
  The original lettering uses Helvetica Neue, Apple Symbols and Arial Black.

## Bay 1.5.4

`src/bay-1.5.4`: 60 fps at 2560 × 1440, laid out at 1080p and timed in 30ths of a second (`useBeat`). The scenes are
recordings in `public/clips` (one drawn scene: the update channel, since a dev build has updates off).

- **Score:** `scripts/music/bay-1.5.4.py` synthesizes it (numpy, scipy, ffmpeg) into `public/music/bay-1.5.4.wav`: a lo-fi
  groove at 85.7 BPM, so a bar is the intro's 2.8 s and the film is 16 bars, with a swell into every scene change.
- **Recordings:** made in a development build (`scripts/gpui/build-app.sh --release`) with a staged profile, driven by
  `scripts/capture`: `ev` sends the app a JSON command through its dev harness (`ev '{"get": "windows"}'`), `drag` makes a
  real drag with `cliclick`. Return, Escape and arrows only arrive through
  `osascript -e 'tell application "System Events" to key code …'`.

## Bay 1.6

`src/bay-1.6` (composition `bay-1-6`): the same paper, captions and timing as 1.5.4 (it reuses `bay-1.5.4/ui.tsx`), with
the recordings in `public/clips-1.6` and the score from `scripts/music/bay-1.6.py` (1.5.4's voices on a progression in D,
its swells on this edit's cuts).

```bash
npx remotion render src/index.ts bay-1-6 out/bay-1-6-1440p60.mp4 \
  --codec=h264 --crf=12 --x264-preset=slow --image-format=png --audio-codec=aac --audio-bitrate=320k
```

- **Recordings:** `scripts/capture/winrec.swift` (`swiftc -O` it once) records the screen under the app's window by its
  id with ScreenCaptureKit, at 2x and 60 fps, without the pointer, while the dev harness (`ev`) drives the app: no
  clicks or typing, so nothing lands in another window. The app still has to be in front: a covered Chromium window
  stops painting. A filter that names the window makes macOS draw a "being shared" badge over its traffic lights, so
  it captures the display cropped to the window instead. The takes only hold frames that changed: convert each to
  constant 60 fps with its last frame held (`ffmpeg -vf "fps=60,tpad=stop_mode=clone:stop_duration=8"`) before the
  edit. The pointer in the edit is drawn (`Click`).
