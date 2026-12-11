# bay-core

Bay's shared Rust core: the browser store, persistence, sync and input. The phone apps (`apps/ios`, `apps/android`)
call it through UniFFI; the desktop's `bay-state`, `bay-runtime` and `bay-sync-engine` build on it.

- The library is a `staticlib` for iOS and a `cdylib` for Android. Export with `#[uniffi::export]`; names in
  `uniffi.toml`. `crates/tools/uniffi-bindgen` is UniFFI's generator at the same version.
- iOS: `apps/ios/scripts/build-core.sh` writes `apps/ios/BayCore/lib/<platform>/libbay_core.a`,
  `BayCore/include/BayCoreFFI/` and `BayCore/Sources/BayCore.swift` (git-ignored).
- Android builds through `apps/android/core/bindings` (cargo-ndk + UniFFI Kotlin).
- `strings/<locale>.json`: the apps' words, served by `i18n`. Edit the JSON; it is the catalog.
- `sync/`: phone ↔ computer sync, ported from the former TypeScript relay sync and the Expo app's sync. Checked
  against the Mac's golden vector (`packages/sync/fixtures/golden.json`), a recorded pairing (`fixtures/pairing.json`),
  and the phone's run (`fixtures/phone-sync.json`), recorded before the TypeScript packages were removed.
- `input/`: address input, IDN display, the calculator, emoji and quick-create rows, and the search field's
  suggestions, ported from the former `@bay/core` and the Expo app's address helpers. `data/units.json`,
  `data/emoji.json` and `data/bangs.txt` were exported before `@bay/core` was removed. `site_search.rs`, `bangs.rs`
  and `scope_suggest.rs` are the chip a site name or bang turns the field into, and the results that site gives.
- Fixtures: `fixtures/<suite>.jsonl` hold every distinct call the TypeScript code made in its tests, recorded before
  the Expo app was removed; `tests/<suite>_fixtures.rs` replays them against the Rust port. Nothing records them any
  more: when the core changes an answer on purpose, change the fixture with it.

Checks, from the repo root: `cargo fmt --check --all`, `cargo clippy -p bay-core --all-targets -- -D warnings`,
`cargo test -p bay-core`.
