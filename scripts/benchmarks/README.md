# Browser comparison

For matched Bay UI measurements and native motion traces, see [Foreground benchmarks](foreground/README.md).

Bay against Google Chrome, Dia, Helium and Ardia, on macOS. Based on PR 47 at
`e3d08d7d2b84aa84f9ebc7136a8e47d252ca07db`.

The benchmark code is copied into this repository, with Bay launch and session
support. The test pages, CDP commands, timings, process accounting, rotation
and aggregation follow Ardia's method. The scripts run directly from this
directory and can be edited here.

- [Original method](https://github.com/ardia-browser/ardia/blob/main/scripts/benchmarks/perf/vs-browsers.md#method)
- [Original source](https://github.com/ardia-browser/ardia/blob/main/scripts/benchmarks/desktop/xbench.mjs)
- [Presentation reference](https://ardia.dev/benchmarks/)

No comparison has been run and no measured scores are included.

## Prepare

Requires macOS, Node 22 or later, pnpm and Xcode command line tools with `swiftc`.
Use a **release GPUI Bay build from PR 47**, plus installed Chrome, Dia, Helium
and Ardia. Do not measure a debug build. Build Bay separately using the normal
`scripts/gpui/build-app.sh` workflow.

Copy the five apps to private bundles. This command does not launch them:

```sh
pnpm bench:browsers prepare --app bay=/absolute/path/to/release/Bay.app
```

It finds the other apps in `/Applications` or `~/Applications`. Override a source
with `--app chrome=/path/to/Google\ Chrome.app`, and similarly for `dia`, `helium`
and `ardia`. The copies go to `~/bay-browser-bench/apps`. Existing copies are
refused rather than replaced. Dia's copy is made read-only
to prevent self-updates. The installed bundles stay untouched.

Dia requires a scratch sign-in profile. When ready to set that up, open **only
its private copy**, sign in with a throwaway account and quit it with Command-Q:

```sh
pnpm bench:browsers signin --browsers dia --base dia="$HOME/bay-browser-bench/dia-home"
```

Dia sign-in can write an account to the login keychain. During runs,
the benchmark exports and restores Dia's real preferences domain because cfprefsd
ignores the redirected HOME. Use the scratch HOME above, never your normal HOME.

Results and copies live in `~/bay-browser-bench`, outside Desktop, Documents and
Downloads. macOS asks before a browser opens files in those folders, and Ardia
stalls on that prompt without opening its debugging port.

## Sidebar tabs

Every browser is measured with its tabs in a sidebar:

- Bay and Ardia: the template session sets `tabLayout` to `sidebar`, clears window
  overrides and keeps the sidebar open.
- Chrome and Helium: the template profile turns on `vertical_tabs.enabled`,
  expanded. A template that loses the setting is refused.
- Dia: the layout lives in its preferences domain, so the runner refuses to launch
  Dia unless every saved window uses the sidebar tab layout.

## Run later

These commands start the measurement. They have not been executed as part of
adding this code:

```sh
pnpm bench:browsers run --gate off --allow-focus --deadline 360 --base dia="$HOME/bay-browser-bench/dia-home"
pnpm bench:browsers report
```

The full comparison uses five rotated rounds, two launches of each kind per
round and one session per round, for ten cold launches and five sessions per
browser. Every browser uses the same harness, local page and sampling windows.
One browser runs at a time. Allow several hours. Chrome and Helium take focus,
which is why the command includes `--allow-focus`, just like the original run.
`--gate off` matches the published method's Mac-in-normal-use setup. Omit it to
use the away gate. An interrupted or deadline-limited run exits 75;
repeat the same command to resume completed items from `samples.jsonl`.

Keep the apps, versions, ports, round count and settings fixed when resuming.
Use a fresh `--out` directory for a different experiment. To use a new set of
app copies, pass the same `--apps` directory to prepare, signin, run and report.
Keep copies available until reporting, since the benchmark reads their version data.
Pass `--dmg bay=/path/to/Bay.dmg` to measure Bay's download size. The context
size rows appear in `results.md`, rather than the scored JSON.

`pnpm bench:browsers options` lists all runner options. `check` launches
and exercises browsers too; it is not a static check. `prepare-bg` is available
but is not used for this comparison, which measures competitors as
shipped. Do not merge published scores through `--rivals-from` for a fresh
five-browser comparison.

## Results

`report` reads existing samples and writes:

- `~/bay-browser-bench/samples.jsonl`: raw samples, written by `run`.
- `~/bay-browser-bench/bench.json`: medians, min/max, counts, versions, machine,
  method, source attribution and adapter identity.
- `~/bay-browser-bench/results.md`: full table and process breakdowns.
- `~/bay-browser-bench/report.html`: standalone metric cards, horizontal bars,
  CPU/wakeups/memory tables and method notes, following Ardia's presentation.

No web server or site deployment is needed. The HTML keeps all five browsers,
losses, ties, ranges and missing measurements. It names best **medians** without
turning overlapping ranges into a clear-win claim. Partial runs are allowed;
each cell shows its actual sample count. Run completion is reported by the
runner, so check that it says `all items done` before publishing a full result.

To render an existing JSON without apps or measurement:

```sh
pnpm bench:browsers render --input ~/bay-browser-bench/bench.json --html ~/bay-browser-bench/report.html
```

## Method and adaptation

The harness measures cold launch to link paint, window and restored paint; new
tab, new window and tab switch; memory at 1, 10 and 20 tabs and after closing
back to 1; initial and settled idle CPU and wakeups; bundle and DMG sizes.
Pages have 60 boxes, 120 paragraphs and a one-second timer. Each browser's
template settles for 90 seconds. Memory is physical footprint summed across
the browser's processes, not RSS. Idle windows last 60 seconds.

The Speedometer and power rows on Ardia's site were measured separately and
retained in its published dataset. xbench does not produce them. They are not
included here, and no older competitor measurements are imported.

Bay launches in front (`open` without `-g`; the others stay in the background)
with `BAY_BACKGROUND=1`, a scratch `BAY_DATA_DIR`, a private CDP port,
the same shared Chromium flags, a local update feed and App Nap disabled,
matching Ardia's setup. Its completed onboarding file and template session
use PR 47's version 2 schema. `restoreSession=true` and `launchTab=lastTab`
select the seeded page, equivalent to Chrome and Helium's restore switch.
The window frame is 1280×800. The adapter removes blank tabs from the template
and filters tab lists without changing spaces or unrelated settings.

The runner is `desktop/xbench.mjs`. Its measurement helpers are in `desktop/`,
launch helpers in `lib/`, and process lock in `agent/`. Attribution and license
details are in [NOTICE.md](NOTICE.md), with the GPL-3.0 text in [COPYING](COPYING).

One reporting fix keeps an unavailable DMG size unmeasured. The original code serializes
an unavailable size as null, then divides it by a million when reporting, which
otherwise displays a false zero-byte download for Bay without `--dmg bay=...`.

## Validate without running browsers

```sh
pnpm test:browser-bench
pnpm bench:browsers --help
```

Tests use synthetic sessions and samples. They check the integrated runner,
the Bay session migration and the report's handling of losses, ties, missing
values and HTML escaping. On macOS they exercise `report` with fake app bundles;
launch and Swift compilation commands are blocked during that test.
