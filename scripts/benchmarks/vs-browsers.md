# Bay against Chrome, Dia, Helium and Ardia

A cross-browser benchmark of Bay's GPUI build (PR 47) on the rows that can be measured the same way in any Chromium
browser. Harness: Ardia's xbench, copied into `scripts/benchmarks/desktop/xbench.mjs` (`pnpm bench:browsers options`).
Results: `~/bay-browser-bench/{bench.json,results.md,report.html}` (written by `pnpm bench:browsers report`).

## Results (2026-12-10)

Five rounds, interleaved and rotated. Each round has 2 launches of each kind and 1 session per browser. Values are the
median (min–max, n) over runs, measured with the Mac in normal use by the owner (see Method). Every browser shows its
tabs in a sidebar. Bay's column is a second, Bay-only run on PR 47 plus the restore-window fix below; the other four
columns are from the full run. Out dir: `~/bay-browser-bench`. Machine: MacBook Air (Mac17,3), Apple M5, 10 cores, 16 GB,
macOS 27.2.1.

| Row | Bay 0.1.0 (PR 47) | Google Chrome 157.0.8103.80 | Dia 1.60.1 | Helium 0.22.7.1 | Ardia 0.2.50 |
|---|---|---|---|---|---|
| Cold launch → page painted (link opened from another app) | **489 ms** (471–4610, n=10) | 518 ms (444–3998, n=10) | 779 ms (710–3237, n=10) | 587 ms (416–726, n=10) | 587 ms (517–785, n=10) |
| Cold launch → window on screen | 355 ms (337–374, n=10) | 477 ms (415–549, n=10) | 543 ms (526–597, n=10) | 455 ms (438–641, n=10) | **311 ms** (298–336, n=10) |
| Cold launch → restored tab painted | 439 ms (411–465, n=10) | 473 ms (428–547, n=10) | – (never, see Method) | 456 ms (433–632, n=10) | **376 ms** (365–396, n=10) |
| New tab → first paint | 91.5 ms (91.1–91.7, n=5) | **73.1 ms** (72.3–76.9, n=5) | 77.9 ms (77.5–109, n=5) | 93.8 ms (93.1–109, n=5) | 91 ms (90.4–106, n=5) |
| Tab switch → shown | 32 ms (32–32.5, n=5) | **16 ms** (16–16, n=5) | 32 ms (32–33, n=5) | **16 ms** (16–16, n=5) | **16 ms** (15.5–16, n=5) |
| New window → first paint | **101 ms** (92.2–122, n=5) | 118 ms (99.7–122, n=5) | 150 ms (141–158, n=5) | 116 ms (111–124, n=5) | 118 ms (111–128, n=5) |
| Memory, 1 tab | 258 MB (256–308, n=5) | **243 MB** (241–246, n=5) | 465 MB (454–470, n=5) | 320 MB (318–323, n=5) | 261 MB (257–267, n=5) |
| Memory, 10 tabs | 657 MB (651–712, n=5) | **568 MB** (564–570, n=5) | 1029 MB (919–1047, n=5) | 659 MB (657–661, n=5) | 638 MB (634–642, n=5) |
| Memory, 20 tabs | 1025 MB (1015–1067, n=5) | **788 MB** (784–790, n=5) | 1428 MB (1245–1446, n=5) | 882 MB (879–885, n=5) | 891 MB (887–894, n=5) |
| Memory, back to 1 tab after 20 | 408 MB (387–582, n=5) | **292 MB** (290–295, n=5) | 462 MB (462–484, n=5) | 359 MB (356–364, n=5) | 318 MB (297–324, n=5) |
| Idle CPU, 1 tab | 0.21 % (0.21–0.24, n=5) | 0.76 % (0.69–1.07, n=5) | 0.93 % (0.85–0.95, n=5) | 0.21 % (0.20–0.45, n=5) | **0.19 %** (0.17–0.26, n=5) |
| Idle CPU, 20 tabs | 0.78 % (0.74–0.82, n=5) | **0.65 %** (0.60–1.09, n=5) | 1.17 % (1.11–2.05, n=5) | 1.68 % (1.61–1.86, n=5) | 0.85 % (0.83–0.92, n=5) |
| Idle wakeups, 1 tab | 12.4 /s (8.2–12.8, n=5) | **8.3 /s** (8.0–18.4, n=5) | 23.4 /s (22.9–23.7, n=5) | 9.1 /s (8.7–13.1, n=5) | 8.4 /s (8.4–8.9, n=5) |
| Idle wakeups, 20 tabs | 38.9 /s (28.6–40.2, n=5) | 36.8 /s (35.8–45.1, n=5) | 53.5 /s (52.3–66.0, n=5) | 50.1 /s (38.5–61.4, n=5) | **23.3 /s** (22.1–25.6, n=5) |
| Idle CPU, 1 tab, settled (2 min after load) | 0.16 % (0.16–0.20, n=5) | 0.13 % (0.13–0.14, n=5) | 0.74 % (0.64–1.25, n=5) | **0.07 %** (0.06–0.44, n=5) | 0.08 % (0.08–0.08, n=5) |
| Idle CPU, 20 tabs, settled (2 min after the last load) | 0.65 % (0.55–0.75, n=5) | 0.46 % (0.40–0.76, n=5) | 1.16 % (1.03–1.51, n=5) | **0.43 %** (0.39–0.47, n=5) | 0.51 % (0.45–0.67, n=5) |
| Idle wakeups, 1 tab, settled | 10.7 /s (6.6–11.2, n=5) | 6.7 /s (6.6–7.0, n=5) | 20.2 /s (19.7–26.5, n=5) | 6.8 /s (6.3–21.8, n=5) | **5.2 /s** (5.0–5.5, n=5) |
| Idle wakeups, 20 tabs, settled | 33.9 /s (27.9–34.6, n=5) | 30.4 /s (30.2–35.6, n=5) | 53.2 /s (51.2–61.9, n=5) | 24.7 /s (18.4–26.2, n=5) | **17.5 /s** (14.8–17.9, n=5) |

Bold is the best median. Bay's median is best on link launch and new window, with ranges overlapping in both. It ties
Helium and Ardia on idle CPU at 1 tab. It beats Chrome, Dia and Helium on window on screen and restored tab painted,
but not Ardia. It loses outright (ranges apart from the best) on memory at every tab count, on tab switch and new tab,
and on idle wakeups at 20 tabs. Margins and diagnoses are below.

Two Bay runs stand out, and both are kept in the medians:
- Round 0's first link launch took 4610 ms: the first launch of the new build, which macOS checks before it runs.
  Chrome and Dia show the same first-launch outlier (3998 and 3237 ms).
- Round 4's session ran on its own an hour after the rest, with the owner at the Mac when it started. Bay's browser
  process was 140 MB at 1 tab, against 88–93 MB in rounds 0–3, and it set the maximum of every memory row.

Bay runs on Chromium 154.0.8037.58. The others are on 157 (Chrome) and 158 (Dia, Helium, Ardia).

Context, not a gate row:

| | Bay 0.1.0 | Chrome 157 | Dia 1.60.1 | Helium 0.22.7.1 | Ardia 0.2.50 |
|---|---|---|---|---|---|
| Download (DMG) | – (no DMG of PR 47) | 291 MB | 766 MB | 114 MB | – |
| App on disk | 641 MB (local build, symbols not stripped) | 1542 MB (universal) | 1388 MB | 349 MB | 416 MB |

### Where Bay loses or ties, and why

Margins are against the best competitor; "apart" means the ranges don't overlap.

| Row | Bay | Best | Margin | Verdict |
|---|---|---|---|---|
| Memory, back to 1 tab after 20 | 408 MB | Chrome 292 MB | +116 MB (+40 %) | loses, apart; Ardia 318 and Helium 359 also better (apart); beats Dia 462 on median (overlapping) |
| Memory, 20 tabs | 1025 MB | Chrome 788 MB | +237 MB (+30 %) | loses, apart; Helium 882 and Ardia 891 also better |
| Memory, 10 tabs | 657 MB | Chrome 568 MB | +89 MB (+16 %) | loses, apart; Ardia 638 also better (apart); ties Helium 659 |
| Tab switch → shown | 32 ms | Chrome 16 ms | +16 ms (2×) | loses, apart; Helium and Ardia also 16; Dia ties at 32 |
| New tab → first paint | 91.5 ms | Chrome 73.1 ms | +18 ms | loses, apart; Dia 77.9 also better; ties Ardia 91 and Helium 93.8 |
| Idle wakeups, 20 tabs | 38.9 /s | Ardia 23.3 /s | +15.6 /s | loses, apart; Chrome 36.8 overlaps |
| Idle wakeups, 1 tab | 12.4 /s | Chrome 8.3 /s | +4.0 /s (1.5×) | loses on median; every range overlaps through Bay's round 3 (8.2). Settled: 10.7 against Ardia's 5.2, apart |
| Idle CPU, 20 tabs | 0.78 % | Chrome 0.65 % | +0.13 points | loses on median, ranges overlap. Settled: 0.65 against Helium's 0.43, apart |
| Cold launch → restored tab painted | 439 ms | Ardia 376 ms | +63 ms | loses to Ardia, apart; beats Chrome 473 and Helium 456 on median (overlapping) |
| Cold launch → window on screen | 355 ms | Ardia 311 ms | +44 ms | loses to Ardia, apart; beats Chrome 477, Dia 543 and Helium 455 (apart) |
| Memory, 1 tab | 258 MB | Chrome 243 MB | +15 MB | loses, apart; ties Ardia 261 |
| Idle CPU, 1 tab | 0.21 % | Ardia 0.19 % | +0.02 points | ties (overlap); Helium 0.21 |
| App on disk (context) | 641 MB | Helium 349 MB | +292 MB | not comparable: an unstripped local build |

**Memory back to 1 tab (+116 MB).** Most of it is Bay's browser process. Per process, back at 1 tab after 20 (5
sessions): browser 183, 203, 206, 202 and 376 MB (round 4, above); GPU 96–97; renderers 64–66; network 24–25; storage
19–20. The same browser process was 122–127 MB with 20 tabs open (174 in round 4). So it grows by about 80 MB while
the 19 tabs close (200 MB in round 4), and it doesn't come back down within the 30 s before the reading. Chrome's
browser process is 136–140 MB at the same point, Ardia's 113–118 and Helium's 101–104. Bay's GPU process (97 MB) is
also above Chrome's (65–68) and Ardia's (45–69). Renderers go back down as they should. Not diagnosed yet. It is
something Bay's browser process does per closed tab (Rust state, GPUI views, engine-side tab teardown). The next step
is a heap profile of the browser process across the close. The first run, on the build without the fix, had the same
growth with a wider spread (157–404 MB).

**Memory at 10 and 20 tabs (+107 / +231 MB).** It's the renderers. At 20 tabs, per process: Bay's renderers are
707 MB, against 436 for Chrome, 421 for Helium and 452 for Ardia: about 35 MB per tab against about 22. Bay's browser
process (122 MB) and GPU process (145 MB) are both smaller than Chrome's (143 and 184). Every browser has one renderer
per tab. Suspects, in order:
- Bay's built-in content blocker (11 filter lists) in each renderer;
- the page script injected into every frame (`packages/chromium/macos/page_script.js`);
- a renderer-side switch that differs from Chrome's.

Turning each off for one run (`--env bay=…`) would isolate them.

**Tab switch (+16 ms).** In Chrome, Helium and Ardia, `Target.activateTarget` shows the page in one frame. In Bay it
changes Chrome's tab strip, and then:
- NNCore reports the change to the Rust app;
- the store updates;
- `Shell::sync` runs;
- `show_pages` (`crates/ui/bay-app/src/app.rs:1439`) calls `set_visible(true)` on the page.

The page is only shown at the end of that round trip, which costs a second frame. Dia, which also mirrors Chrome's
strip in its own UI, is at the same 32 ms. Not traced yet. A Chrome trace like Ardia's (CDP activate, visibilitychange,
two rAFs) would show which hop costs the frame.

**New tab (+18 ms against Chrome).** Bay is level with Ardia (91 ms) and Helium (94). Chrome is at 73 and Dia at 78.
`Target.createTarget` makes the tab in Chrome's strip, and Bay then adopts it into its own store and window. Not traced
yet. The same round trip as the switch is the first suspect.

**Idle wakeups (+4.0 /s at 1 tab, +15.6 /s at 20 tabs against the best).** Bay's extra wakeups are all in its browser
process. At 1 tab it wakes 8.0 /s, against Chrome's 2.5, Helium's 2.5 and Ardia's 2.2. At 20 tabs it's 9.2 /s against
Chrome's 4.0. Renderers wake the same as Chrome's (28.4 against 29.7 /s at 20 tabs). So the gap is about 6 /s of
browser-process timers, the same at 1 and 20 tabs. Ardia's lower 20-tab figure comes from its renderers (17.2 /s
against everyone else's 28–43), not its browser process.

Not traced yet, and the cause is open. GPUI's frame scheduling for a window macOS reports as covered was the first
suspect (PR 47's covered-window fix measured about 6 wakeups/s for an idle covered window). These runs can't confirm
it: Bay's window was covered in every session, so there is no uncovered session to compare.

Round 3 is lower on every Bay idle row (8.2 /s at 1 tab, 28.6 at 20 tabs). That drop isn't specific to the browser
process: every process kind woke about a third less (browser 5.2 against about 8, renderers 1.6 against about 2.4, GPU
0.7 against 1.1). The owner had been away from the Mac for 22 minutes by then, so the likely cause is the machine
(display asleep or timer coalescing), not Bay. Rounds 0–2 and 4, including round 4 with the owner present, agree
within 1 /s. The next step is a `sample` or wakeup trace of the browser process at 1 tab.

**Idle CPU at 20 tabs (+0.13 points, overlapping).** Browser process 0.25 % against Chrome's 0.18, renderers 0.50
against 0.45. Settled, Bay is 0.65 % against Helium's 0.43 and Chrome's 0.46. Probably the same causes as memory
(content blocker, page script) and wakeups (browser-process timers).

**Launch: window on screen and restored tab (+44 / +63 ms against Ardia).** Bay beats Chrome, Dia and Helium on both.
Its window is shown 70–110 ms after the engine starts ("engine started" to the window's show, from logs added for the
bug below). The engine makes the window, then the Rust app opens GPUI in it asynchronously, and only once that open
completes does the window come on screen. The restored page paints about 80 ms after the window (72–91 ms in these
runs).

**The restored window could stay off screen: a Bay bug, found here and fixed.** In the first run, 6 of Bay's 10
restore launches had no window time: the page painted, but the window was never on screen. Bay's test mode (`BAY_BACKGROUND=1`) moves the app to the prohibited
activation policy when the engine starts. A moment later macOS hides the app, with a system hide event rather than a
call. A window shown before that hide went with it and stayed off screen; one shown after it unhid the app. Since the
GPUI port opens windows asynchronously, the window often came first. Measured with a standalone repro (the
benchmark's template, launched 8–20 times):
- before the fix, 7 of 15 launches had no window when launched in front, and 6 of 10 in the background;
- with the fix, none did (0 of 20 in front, 0 of 10 in the background).

The fix (`packages/chromium/macos/NNCoreActivation.mm`): a test instance unhides itself without activating whenever it's
hidden. It affects test instances only, not a normal launch. Bay's column was then measured again on the build with
it: all 10 restore launches showed a window (337–374 ms). The first run's 4 launches with a window measured 349–355
ms, so the fix doesn't change the timing.

**App on disk (context).** The measured copy is a local `--release` build of PR 47 with the shared engine's Chromium
framework, whose 444 MB binary keeps its local symbols. Releases strip those (`strip -x`, AGENTS.md), so 641 MB is
not what Bay ships. There is no DMG of PR 47 to measure.

### Bugs found while running it

- **Bay: the restored window could stay off screen in test mode.** Above; fixed in `NNCoreActivation.mm`.
- **Bay: a page in a covered window didn't paint, and quitting crashed** (fixed in PR 47, `3e1a7b220` and
  `a0c5c92c2`). A covered GPUI window had stopped laying out its native page views. Quitting reopened a window the
  engine was tearing down.
- **Bay: `Target.createTarget({ newWindow: true })` opened a tab, not a window** (fixed in PR 47, `61cd1c960`). Chrome's
  own DevTools target handler navigates with NEW_WINDOW, which NNCore hosted in the existing window. The new-window row
  was null for Bay before it.
- **Harness: a run stopped partway left read-only folders behind.** Dia unpacks its agent skills read-only, and the
  next run's clean-up of the folder then failed. The run-folder clean-up now makes them writable first.

### Per process kind (medians over the 5 sessions)

| | Bay | Chrome | Dia | Helium | Ardia |
|---|---|---|---|---|---|
| memory at 1 tab, MB | browser 89, GPU 64, renderers 62, network 23, storage 19 | browser 109, GPU 52, renderers 64, network 11, storage 6 | browser 228, GPU 93, renderers 79, AI utility 50, network 12, storage 6 | browser 78, GPU 123, renderers 35, extension 64, network 10, storage 6 | browser 91, GPU 37, renderers 39, extension 78, network 10, storage 6 |
| memory at 20 tabs, MB | browser 122, GPU 145, renderers 707 | browser 143, GPU 184, renderers 436 | browser 305, GPU 476, renderers 563, extension 15, AI 50 | browser 112, GPU 258, renderers 421, extension 67 | browser 141, GPU 194, renderers 452, extension 83 |
| memory back at 1 tab, MB | browser 183–206 (376 in round 4), GPU 96–97, renderers 64–66 | browser 136–140, GPU 65–68, renderers 67–69 | – | browser 101–104, GPU 135–136, renderers 33–34, extension 66–67 | browser 113–118, GPU 45–69, renderers 35–37, extension 84–85 |
| idle wakeups/s at 1 tab | browser 8.0, renderers 2.3, GPU 1.1 | browser 2.5, renderers 2.7, GPU 1.2, network 1.3 | browser 15.1, renderers 3.2, GPU 1.8 | browser 2.5, renderers 2.4, GPU 1.4, extension 1.3 | browser 2.2, renderers 2.9, GPU 1.2, extension 1.3 |
| idle wakeups/s at 20 tabs | browser 9.2, renderers 28.4, GPU 0.8 | browser 4.0, renderers 29.7, GPU 1.2 | browser 14.8, renderers 33.9, GPU 2.3 | browser 5.4, renderers 42.6, GPU 1.2 | browser 4.5, renderers 17.2, GPU 0.8 |
| idle CPU % at 20 tabs | browser 0.25, renderers 0.50 | browser 0.18, renderers 0.45 | browser 0.56, renderers 0.49 | browser 0.23, renderers 1.37 | browser 0.46, renderers 0.36 |

## Method

- **One harness, from outside the app.** Each browser is launched with `open -n`. Bay is launched in front (`open`
  without `-g`); the others with `-g`. In its test mode Bay still never becomes the active app. The URL for a link
  launch is handed over by `open`. Each browser is driven over CDP (`Target.createTarget`, `activateTarget`,
  `closeTarget`, `Browser.getWindowForTarget`, `Runtime.evaluate`), and the test pages report their own paint timing.
- **Process measurements.** Memory, CPU and wakeups are `proc_pid_rusage` (acperf) over every process of the instance:
  its process tree plus anything running from inside its bundle (reported as `outside:<name>`, e.g. Chrome's and
  Helium's crashpad handlers).
- **The same pages for all.** A static page with 60 boxes, 120 paragraphs, a 1 s timer, and paint and visibility
  marks. It is served from 127.0.0.1 on a fixed port (9462); no row depends on the network.
- **The same profile state.** A template profile is made once per browser: one launch, the test page opened over CDP,
  every other page closed, 90 s to settle (components, filter lists, first-run work), quit. Every run starts from its
  own APFS clone of that template.
  - All five restore the same one-tab session. Bay, Ardia and Dia restore by default (Bay's template sets
    `restoreSession=true`, `launchTab=lastTab`). Chrome and Helium get `--restore-last-session`.
  - Bay's and Ardia's templates drop their blank tab and get the same 1280×800 frame.
  - Dia's template starts from a copy of a profile signed in once by hand with a throwaway account.
- **Sidebar tabs for all.** Bay and Ardia have `tabLayout=sidebar` in their template sessions. Chrome and Helium have
  vertical tabs turned on (expanded) in their template profiles. Dia's run refuses to start unless its windows use the
  sidebar tab layout (`persistedWindowData`).
- **The same flags.**
  - Every instance: HOME and CFFIXED_USER_HOME point into its run folder, so nothing reaches the real `~/Library`. It
    also gets `--disable-backgrounding-occluded-windows --mute-audio --no-first-run --no-default-browser-check
    --password-store=basic`.
  - Chromium competitors also get `--user-data-dir --remote-debugging-port --remote-allow-origins=*
    --use-mock-keychain --window-size=1280,800 --window-position=40,80`. Dia ignores the window size and opens at
    1512×949.
  - Bay gets `BAY_BACKGROUND=1`, a scratch `BAY_DATA_DIR`, `BAY_REMOTE_DEBUGGING_PORT`, the shared flags in
    `BAY_CHROMIUM_SWITCHES`, `BAY_UPDATE_FEED_URL` at the local server, and `-NSAppSleepDisabled YES`.
  - Ardia gets `ARDIA_BACKGROUND=1`, `ARDIA_DATA_DIR`, `ARDIA_REMOTE_DEBUGGING_PORT`, onboarding done, its update feed
    at the local server, and `-NSAppSleepDisabled YES`.
- **How each runs.**
  - **Chrome and Helium run as shipped.** They bring themselves to the front at launch and at every
    `Target.activateTarget`, and fetch their Finch seed and components as usual.
  - **Dia runs in view without taking focus.**
  - **Bay and Ardia run in their test modes.** They can't become the active app, their windows report themselves as
    not occluded, and App Nap is off.
- **Machine in use.** The owner was using this Mac throughout (it was not idle or locked). Browsers are interleaved
  item by item and rotated each round, so the owner's activity falls on all five alike. Every row is the median of 5–10
  runs with min–max. Items ran one at a time under the perflab lock.
- **Copies, never the installed apps.**
  - Bay is `scripts/gpui/build-app.sh --release` at PR 47's head (`5843345e9`) plus the restore-window fix, with the
    shared engine built from PR 47 (Chromium 154.0.8037.58), ad hoc signed.
  - Chrome is Google's universal DMG.
  - Dia is 1.60.1 from the vendor's DMG, `chmod a-w` so Sparkle can't replace it.
  - Helium and Ardia are clones of their installed apps.
- **Dia's defaults.** Dia writes its real defaults domain (`company.thebrowser.dia`) through cfprefsd, which ignores
  CFFIXED_USER_HOME. Each Dia instance runs between a `defaults export` and a `defaults delete` + `defaults import`, so
  the owner's domain ends as it started.
- **Dia's restored tab.** Dia opens its window on its own start view at launch and leaves restored tabs hidden, so
  "restored tab painted" is null for Dia. Its sessions activate the restored tab over CDP before measuring.
- **This run's history.**
  - The first attempt measured Bay in the background. It was stopped when Bay moved to the front, and Bay's samples
    from it were dropped.
  - Bay's four round-0 launches failed while the stopped run still held the port, and were measured after round 4
    with the same build. Dia's round-0 session was measured then too.
  - Bay was then measured again on its own (`--browsers bay`, all five rounds) on the build with the restore-window
    fix, and its samples from the first run were dropped. Its round-4 session was cut short by a pause and ran on its
    own an hour later.
- **Resumable.** Results append to `<out>/samples.jsonl` (one line per item). A failed item is logged and retried on
  the next run.

### Rows

| Row | How |
|---|---|
| Cold launch → page painted (link) | `open -a <app> <url>` with the browser closed → that page's first-contentful-paint, from just before `open` |
| Cold launch → window on screen | the pid's first on-screen window ≥ 300×200 with alpha > 0 (CGWindowList) |
| Cold launch → restored tab painted | `open -a <app>` → the restored page's FCP |
| New tab → first paint | `Target.createTarget(url)` → FCP, median of 5 per session |
| Tab switch → shown | `Target.activateTarget` → visibilitychange to visible + 2 rAFs, median of 16 among 20 tabs |
| New window → first paint | `Target.createTarget(url, newWindow: true)` → FCP, counted only if a new window opened |
| Memory, 1 / 10 / 20 tabs, back to 1 | phys_footprint summed over every process (1 tab 30 s after launch, 10 tabs +10 s, 20 tabs +15 s, closed +30 s) |
| Idle CPU, idle wakeups/s, 1 and 20 tabs | rusage deltas over 60 s, every process; settled: the same 2 minutes after the last load |
| Download, on disk (context) | the vendor's DMG for that version; `du` of the bundle |

## Running it

From the `bay-benchmarks` worktree. The apps go in `~/bay-browser-bench/apps/<name>/` (`pnpm bench:browsers prepare`),
Dia's signed-in home in `~/bay-browser-bench/dia-home`:

```sh
pnpm bench:browsers run --gate off --allow-focus --deadline 360 --base dia="$HOME/bay-browser-bench/dia-home"
pnpm bench:browsers report     # bench.json, results.md, report.html in ~/bay-browser-bench
```

- **Run time.** A full run takes about 3 h 15 min on this Mac, 38–40 min a round. Rerun the same command to resume
  after a stop; it retries failed items.
- **Bay alone.** For a new Bay build, replace `apps/bay/Bay.app`, delete Bay's lines from `samples.jsonl`, and run
  with `--browsers bay`. The other browsers' samples are kept.
- **Stopping a run.** In these runs `xbench.mjs` didn't stop on SIGTERM or SIGINT while an item was running. Quit the
  browser under test (the item fails and is retried on the next run), then kill `xbench.mjs`. A run killed outright
  leaves its perflab lock held for 30 minutes (`scripts/benchmarks/agent/locked perflab --release <holder>` frees it)
  and may leave a browser running on port 9461; quit that browser before the next run. If Dia was running, check its
  defaults domain was restored.
