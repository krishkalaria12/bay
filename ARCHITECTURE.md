# Architecture

Bay is one browser on five platforms. Logic is written once and shared. Each platform keeps only its own OS calls and UI.

| Platform | UI | Engine | Shared code it links |
| --- | --- | --- | --- |
| macOS | GPUI (`crates/ui/bay-app`) | Chromium as NNCore (`engine/nncore`) | the Rust workspace, statically |
| Windows, Linux | the same GPUI app | Chromium with Bay's host (`engine/chromium`) | `crates/ffi/bay-desktop-app` |
| iPhone | SwiftUI (`apps/ios`) | WebKit | `bay-core` through UniFFI |
| Android | Compose (`apps/android`) | Bay's own Chromium (`engine/android`) | `bay-core` through UniFFI, `bay-adblock` through JNI |

## Repository

```
crates/        Bay's Rust: one Cargo workspace (root Cargo.toml, one Cargo.lock), in layers (below)
engine/        Chromium changes, kept as source here and copied into the Chromium tree (engine/chromium/apply.py)
  patches/     the patch series, by platform (series)
  nncore/      the macOS engine framework (NNCore), the shared C++ in //bay/core:portable
  chromium/    the Windows and Linux host, and the files apply.py copies into Chromium
  android/     Android's engine additions
apps/          ios/ and android/ (phone apps), sync-relay/ (a Cloudflare Worker), cli/, web/, videos/
packages/      non-Rust assets shared across apps: design tokens and fonts, fixtures, Swift and Objective-C++ hosts
packaging/     installers and store packaging, by OS
scripts/       builds (engine.py, gpui/, android/, windows/, linux/), releases and benchmarks
third_party/   vendored GPUI and adblock-rust with Bay's changes (path dependencies, outside the workspace)
```

## Crate layers

Every crate sits in `crates/<layer>/<crate>`. A crate may depend only on its own layer and the layers above it in
this list. `cargo xtask layers` enforces this rule in CI and in the pre-push hook. It also keeps GPUI out of every
layer below `ui`, and keeps async runtimes and HTTP clients out of shipped code below `tools`.

| Layer | What goes there | Crates |
| --- | --- | --- |
| `core` | Portable data work: parsing, formats, crypto, list bookkeeping, the store. No GPUI, no async runtime, no network, no clock. The host gives results, time and unlocked secrets. A crate may read and write its own files in a folder the host names. | bay-core, bay-state, bay-theme, bay-sync, bay-sync-protocol, bay-adblock, bay-lists, bay-import, bay-plugins, bay-live |
| `platform` | The OS and the engine, kept thin: the engine's interface and its NNCore/Chromium implementation, and Keychain/DPAPI/Secret Service. | bay-engine-api, bay-engine, bay-secrets |
| `app` | The desktop app's headless orchestration: plans the store asks for (windows, pages, engine calls), sync, and the dev harness's in-app side. Deterministic and tested against the store alone. | bay-runtime, bay-sync-engine, bay-dev |
| `ui` | GPUI. The app, its widgets, and its host adapters. | bay-app, bay-settings, bay-widgets, bay-platform |
| `ffi` | The static libraries the native hosts link. | bay-desktop (C ABI of the core crates), bay-desktop-app (that plus the GPUI app) |
| `tools` | Command-line programs. | bay-cli, uniffi-bindgen, xtask |

The sync relay (`apps/sync-relay`) may depend only on `core`. It shares its wire format with every device through
`bay-sync-protocol`.

## How the desktop app runs

```
input / host events ─▶ bay-app (GPUI views) ─▶ bay-state store ─▶ effects
                                                        │
                    ┌───────────────────────────────────┴────────────────────────┐
                    ▼                                                            ▼
     bay-runtime: plans (windows, pages, saving)          bay-runtime::engine_requests: engine calls
                    │                                                            │
                    ▼                                                            ▼
     bay-platform: GPUI on the host's windows,            bay-engine-api::Engine
     the host's services (files, dialogs, menus…)        (bay-engine: NNCore or the Chromium host)
```

- **The store** (`bay-state`, built on `bay-core`) holds the browser's state and saves it. Commands change the
  store, and the store queues effects for anything outside it.
- **bay-runtime** turns effects into plain operations. `engine_requests` turns them into engine calls. Other
  modules plan the windows and pages to match the store, and turn host reports back into store commands. None of
  this needs GPUI or an engine, so it all runs in `cargo test`.
- **bay-platform** is each desktop's host adapter. On macOS it sits over NNCore and Swift. On Windows and Linux it
  sits over the Chromium host. Each capability (files, dialogs, menus, services, …) is one module with the same items
  on every desktop. bay-platform does not depend on the app: the app passes its callbacks once at startup
  (`bay_platform::hooks`), before any host operation runs. On Windows and Linux the browser calls the app's
  `bay_gpui_app_start`, which bay-app defines.
- **bay-app** is the GPUI app. `Shell` holds the store, the windows and the engine, and the views read and update
  it.
- **Feature crates** such as bay-settings hold one feature's GPUI views without depending on bay-app. They reach the
  app only through a host trait of their own (below).

## Splitting a feature out of bay-app

A feature leaves bay-app by naming what it needs from the app as a trait, so it never touches `Shell`:

1. Move the decisions that need neither GPUI nor the app into `bay-runtime`, with tests.
2. Give the feature a host trait: the store it reads and edits, the engine calls it makes, and the app services it
   uses. Settings' is `SettingsHost`, and bay-settings holds it as `Host`.
3. Let the app add to the feature through that trait. Panes that depend on other app features (Sync, Live Folders,
   Plugins) stay in bay-app's `settings_host` and are offered through `pane`, `sections` and `sheet`. They keep their
   state in the window's typed slots.
4. Keep the feature's own bookkeeping in a GPUI global of its own (Settings' window registry), not on `Shell`.
5. Move the module into `crates/ui/<crate>`. bay-app implements the trait over `Shell` and calls the feature through
   it.

Code that needs neither GPUI nor `Shell` goes in `bay-runtime` (portable) or `bay-widgets` (GPUI building blocks),
not bay-app.

## Boundaries between languages

- **C ABI** (desktop engines): `bay-adblock`, `bay-lists`, `bay-import` and `bay-plugins` export `ffi.rs`. Their
  headers in `include/` are written by hand and documented for the C and C++ that include them.
  `cargo xtask headers` uses cbindgen to compare the headers with the Rust. A changed signature, a missing function,
  or a struct whose fields differ fails the check. `bay_blocker_hooks.h` is C++ the engines compile, not a
  declaration of Rust.
- **UniFFI** (phones): `bay-core` builds as a staticlib for iOS (`apps/ios/scripts/build-core.sh`) and as a cdylib for
  Android (Gradle's cargo-ndk task). `uniffi-bindgen` generates the bindings at the same UniFFI version.
- **Engine ABI**: NNCore's `nn_*` services, versioned in `engine/nncore/src/bay/core/public/nncore_engine.h`. The
  app may call only the services in `bay_engine_api::SERVICES`, and `scripts/windows/generate-engine-calls.py`
  generates the Windows/Linux call table from that list.

## Checks

From the repository root:

```sh
cargo fmt --check --all
cargo clippy --locked --workspace --all-targets --features bay-app/chromium-host-tests -- -D warnings
cargo test --locked --workspace --features bay-app/chromium-host-tests --exclude bay-desktop --exclude bay-desktop-app
cargo xtask check        # layers and C headers
```

bay-app, bay-settings and bay-platform link the engine framework, which loads only from inside the app bundle. Their
libraries are therefore not unit-tested. bay-app's and bay-platform's engine-free code runs in each crate's
`tests/integration.rs`, included by path. Settings' testable decisions live in bay-runtime.

## Known structural debt

- **Most features still live in bay-app** (about 87k lines), and they read and update `Shell` directly. Each one can
  leave the same way Settings did (above), one feature at a time.
