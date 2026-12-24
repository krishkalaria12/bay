# Foreground benchmarks

Run the same fixture with minimal and full controls. Keep raw measurements outside the checkout so a later build can use them as a reference. Use the same device, display settings, power mode, engine and build configuration for both runs. Use optimized builds for release decisions.

For iOS and Android, see the [phone lab](mobile.md). The [initial measurements](measurements.md) include device details, observed budgets and comparison limits.

## Desktop

Use a staged GPUI development build and Node 22 or newer. The default on macOS is the bundle from `scripts/gpui/build-app.sh`. Use `--app` to pass a different staged bundle or a Windows/Linux build directory. The runner needs the dev harness, so a released Bay won't work: use `scripts/gpui/build-app.sh` (with `--release` for optimized), or a Windows/Linux engine built with `BAY_HARNESS=1`.

```sh
node scripts/benchmarks/foreground/desktop.mjs --runs 3 > before.jsonl
# Stage the candidate, keeping the same engine.
node scripts/benchmarks/foreground/desktop.mjs --runs 3 --stress > after.jsonl
node scripts/benchmarks/foreground/report.mjs after.jsonl --baseline before.jsonl
```

The runner starts one disposable profile per mode and repetition using the existing GPUI harness. It keeps downloads and the test clipboard there, serves only loopback pages, checks restored tab order, verifies empty cookie and local storage, and writes a canary for the next launch to detect. Only the owned process and temporary directory are removed. Full mode opens the sidebar. Minimal mode closes it. Each pair runs in alternating order.

A cold pass exercises each action once after startup. A warm pass repeats the actions in the same process. Each pass scrolls the local article by 1,536 CSS pixels, navigates, activates another tab, then switches Spaces. The runner checks which tab is visible. It samples 48 foreground page animation-frame intervals per action and browser-process resident memory after each action. Refresh rate is estimated from the warmup frame cadence. The build ID is a prefix of the executable SHA-256. Frame intervals measure page responsiveness and exclude the wait for the first frame. Raw desktop records also contain the delay from dispatch to the first sampled page frame in `latencyMs`. This includes test driver overhead.

After measurement, the runner collects GPUI row geometry for closing and reopening the last tab, then sidebar collapse. Optional `--stress` stalls the responses to eight background navigations. It checks the initial admission limit, closes a queued tab, promotes the last tab while the first requests are still blocked, then releases the queue and checks which requests arrived. Run this option against builds that include the background scheduler.

## Read a report

```sh
node scripts/benchmarks/foreground/report.mjs frames-*.json motion-*.json
node scripts/benchmarks/foreground/report.mjs after.jsonl --baseline before.jsonl --json > report.json
node --test scripts/benchmarks/foreground/report.test.mjs
```

The reader accepts JSON arrays, JSON objects and newline-delimited JSON. Pass every file for a run together. Repeat `--baseline` for a reference split over several files. A nonzero exit means invalid input, a failed motion check or a repeated regression. A run without a reference establishes budgets, with no claim about regression.

- Records identify platform, device, OS, refresh rate, build and scenario. Timing samples include the mode, phase, run number, `framesMs` and `memoryBytes`. Each scenario requires the same run numbers in both modes and phases. Different devices, OS versions, refresh rates or memory accounting methods cannot share a budget.
- The report computes the median and nearest-rank p95 frame interval within each run. It then takes the median of each metric across repetitions, weighting runs equally. The full UI cost is the median of the paired full-minus-minimal deltas. Memory is browser RSS on desktop, application RSS on iOS and application PSS on Android. These numbers exclude some engine processes and should only be compared within a device and platform.
- Each budget is the measured reference median plus the larger of 10% or three median absolute deviations. A strict majority of candidate runs must exceed the limit to flag a regression. Comparisons require at least two independent runs per build. Use more repetitions to resolve noisy results.
- Motion samples use elapsed milliseconds and logical points or dp. The reader checks exit direction, fade, card-center and bar movement, clipping, neighbor positions through settling, and one-result keyboard clearance after the intended inset. `interruptMs` marks a cancelled gesture's reversal. `detached` marks a grid removed during the fade. Reduced-motion and instant transitions still check final state. Deterministic test cases cover 60, 90 and 120 Hz and a deliberately reversed exit.

### Desktop Developer Mode startup

Run `cargo run --locked -p bay-runtime --example perf_bench -- --developer-startup` to time construction and the first store notification against the seeded 500-tab workspace with no developer sites. The benchmark excludes seeding and Chromium launch. The storage figure is the size of the Rust value before a developer session starts, excluding heap allocations.

On Apple silicon, the median of seven interleaved runs of 100,000 iterations each was 0.42 µs with the Phase 4 implementation and 0.29 µs with deferred initialization. Inline storage fell from 128 to 8 bytes. Both implementations ran in the same dev-profile executable against the same store. These are component measurements. They do not establish a measurable change in whole-app launch time or RSS.

The inspector and JSON viewer stay bundled and execute on demand. Chromium retains its per-window docking controller, which Chrome consults before opening docked DevTools. No separate package or updater is needed for this saving. The offline script tests in `packages/mobile-pagescripts/tests/developer.test.ts` exercise repeated activation and teardown without downloading components.
