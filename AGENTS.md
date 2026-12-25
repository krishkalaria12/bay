# Releases

- Package macOS DMGs with LZMA: `-format ULMO -imagekey udif-chunk-size=8192`.
- Strip local Chromium symbols with `strip -x` on the private release copy before final signing and notarization. Retain matching unstripped binaries outside the app; verify UUIDs and exports remain unchanged. Never strip shared engine outputs, caches or installed apps.
- Preserve browser features and resources. Validate the signed candidate and Sparkle update before shipping; size reductions must not remove locales, codecs or GPU fallbacks.
- After landing a proper feature or a very important fix, ship a nightly: push `main`, then `gh workflow run release.yml` (docs/releasing.md).

# Shared desktop code

Write logic once for macOS, Windows and Linux (the layers are in ARCHITECTURE.md; `cargo xtask layers` checks them):

- Code that calls Chromium's C++ API goes in `//bay/core:portable` (engine/nncore), which both hosts link.
- Platform-neutral data work in native code (parsing, crypto, file formats, list bookkeeping) goes in a crate in
  `crates/core`, linked through `bay-desktop`; check it against shared fixtures.
- Desktop UI logic lives in `crates/ui/bay-app` with GPUI; portable state and orchestration live in
  `bay-state` and `bay-runtime`. Each desktop's host adapters (macOS over NNCore, Windows/Linux over the Chromium
  host) live in `crates/ui/bay-platform`, which calls the app back only through `bay_platform::hooks`. The phone apps use their native UI and shared mobile Rust core.
- Only OS calls (Keychain, DPAPI, Secret Service, pickers) stay per platform, kept thin.
- Portable data crates receive network results, scheduling, unlocked secrets and the current time from their host.
  App and CLI runtime layers own those effects. A portable crate may read and write its own files in a folder the host names.
- On macOS, put rustup first in each shell that runs Rust commands (`export PATH="$HOME/.cargo/bin:$PATH"`).
  This matches the app build and pre-push hook. A system compiler can compile a second copy of every dependency.
  For feedback while editing, scope formatting and tests to the affected package, e.g. `cargo fmt --check -p bay-live`
  and `cargo test --locked -p bay-live`. Keep the final workspace checks.
- Rust changes pass `cargo fmt --check --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace` and `cargo xtask check` at the repo root (the pre-push hook runs them). `cargo xtask layers`
  keeps each crate to its layer; the C headers in `crates/*/*/include` are hand-written and `cargo xtask headers`
  checks them against the Rust FFI with cbindgen.

# Parallel validation

- Assign one owner to the final workspace checks per worktree. Group focused Rust tests in one Cargo invocation
  with repeated `-p` flags. Reuse the worktree's target directory so parallel tasks share compiled dependencies.
- When running concurrent tasks on one Mac, use `scripts/agent/locked cargo -- cargo test --locked -p <crate>`
  for expensive Rust commands and `scripts/agent/locked cargo -- .githooks/pre-push` for the final checks.
  Keep searches and formatting independent. See BUILDING.md for the job limit and timeout.

# Rules
- Before committing, run linting and type checking commands and if any error, fix it before moving forward
- If the checks the pre-push hook runs (`.githooks/pre-push`) have already passed on the exact code being pushed, don't run the
  hook again: push with `git push --no-verify`. If any of them hasn't, run it first.

# Waiting for local work

- Use the completion notification for a background command. If a local file or log signals readiness earlier,
  use a bounded probe such as `scripts/agent/await --timeout 60 --pid "$pid" -- test -s "$result"` in place of a
  fixed sleep. Check the file belongs to this run. Use `--every` for expensive probes.

# Telemetry

- For features and fixes, add consent-gated counters, timings, enums or flags where they measure the behavior. Register fields and their What's Sent disclosure in `crates/core/bay-telemetry/events.json`. Name the metric to watch in the PR. Keep URLs, user text, paths and secrets out of diagnostics.
