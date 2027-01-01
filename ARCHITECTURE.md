# Architecture

Bay is one browser on five platforms. Logic is written once and shared. Each platform keeps only its own OS calls and UI.

| Platform | UI | Engine | Shared code it links |
| --- | --- | --- | --- |
| macOS | GPUI (`crates/ui/bay-app`) | Chromium as BayEngine (`engine/nncore`) | the Rust workspace, statically |
| Windows, Linux | the same GPUI app | Chromium with Bay's host (`engine/chromium`) | `crates/ffi/bay-desktop-app` |
| iPhone | SwiftUI (`apps/ios`) | WebKit | `bay-core` through UniFFI |
| Android | Compose (`apps/android`) | Bay's own Chromium (`engine/android`) | `bay-core` through UniFFI, `bay-adblock` through JNI |

## Repository

```
crates/        Bay's Rust: one Cargo workspace (root Cargo.toml, one Cargo.lock), in layers (below)
engine/        Chromium changes, kept as source here and copied into the Chromium tree (engine/chromium/apply.py)
  patches/     the patch series, by platform (series)
  nncore/      the macOS engine framework (BayEngine), the shared C++ in //bay/core:portable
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
layer below `ui`, keeps async runtimes and HTTP clients out of shipped code below `tools`, and rejects clock reads
(`SystemTime::now`, `Instant::now`, `.elapsed()` and the like) in what `core` ships. The few functions a foreign host
calls straight in the core, with no Rust host above to give the time, are listed with their reasons in
`crates/tools/xtask/src/clocks.rs`.

| Layer | What goes there | Crates |
| --- | --- | --- |
| `core` | Portable data work: parsing, formats, crypto, list bookkeeping, the store. No GPUI, no async runtime, no network, no clock. The host gives results, time and unlocked secrets. A crate may read and write its own files in a folder the host names. | bay-core, bay-state, bay-theme, bay-sync, bay-sync-protocol, bay-adblock, bay-lists, bay-import, bay-plugins, bay-live |
| `platform` | The OS and the engine, kept thin: the engine's interface and its BayEngine/Chromium implementation, and Keychain/DPAPI/Secret Service. | bay-engine-api, bay-engine, bay-secrets |
| `app` | The desktop app's headless orchestration: plans the store asks for (windows, pages, engine calls), sync, and the dev harness's in-app side (bay-dev, linked only with bay-app's `harness` feature, which no released build has). Deterministic and tested against the store alone. | bay-runtime, bay-script-engine, bay-sync-engine, bay-dev |
| `ui` | GPUI. The app, its widgets, and its host adapters. | bay-app, bay-calendar, bay-capture, bay-command-bar, bay-extensions, bay-host, bay-import-ui, bay-library, bay-live-ui, bay-media, bay-new-tab, bay-onboarding, bay-pages, bay-parts, bay-platform, bay-plugins-ui, bay-settings, bay-space-panel, bay-translate, bay-widgets |
| `ffi` | The static libraries the native hosts link. | bay-desktop (C ABI of the core crates), bay-desktop-app (that plus the GPUI app) |
| `tools` | Command-line programs. | bay-cli, bay-plugin-network, uniffi-bindgen, xtask |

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
     the host's services (files, dialogs, menus…)        (bay-engine: BayEngine or the Chromium host)
```

- **The store** (`bay-state`, built on `bay-core`) holds the browser's state and saves it. Commands change the
  store, and the store queues effects for anything outside it.
- **bay-runtime** turns effects into plain operations. `engine_requests` turns them into engine calls. Other
  modules plan the windows and pages to match the store, and turn host reports back into store commands. None of
  this needs GPUI or an engine, so it all runs in `cargo test`.
- **bay-platform** is each desktop's host adapter. On macOS it sits over BayEngine and Swift. On Windows and Linux it
  sits over the Chromium host. Each capability (files, dialogs, menus, services, …) is one module with the same items
  on every desktop. bay-platform does not depend on the app: the app passes its callbacks once at startup
  (`bay_platform::hooks`), before any host operation runs. On Windows and Linux the browser calls the app's
  `bay_gpui_app_start`, which bay-app defines.
- **bay-app** owns the window, sidebar, site toolbar, tab strip, menus and commands. Its `Shell` owns the browser
  store, windows and engine. Dialogs, toasts and the animation driver also live here.
- **bay-host** defines the shared `AppHost` services. At startup bay-app installs `ShellHost` before starting
  the features. Each browser window shares one reference-counted adapter across its views.
- **bay-parts** holds what more than one screen draws or does: a page's colors, icons and menus, the downloads list,
  the drawing tools, the share sheet and the import.
- **Feature crates** own their GPUI views. For example, bay-library groups Library, Boosts, Easels and sharing.
  A screen's crate never depends on another's (`cargo xtask layers` checks it): what they share is in bay-widgets or
  bay-parts, and what belongs to another feature is asked of the app, as Capture asks `CaptureHost` for an Easel.
  The app supplies plugin contributions to Live Folders, Extensions, the command bar and the space panel.

## Splitting a feature out of bay-app

A feature leaves bay-app by naming what it needs from the app as a trait, so it never touches `Shell`:

1. Move the decisions that need neither GPUI nor the app into `bay-runtime`, with tests.
2. Use `AppHost` for store changes, observations, engine calls, icons, prompts, commands and telemetry.
   Extend it only for feature-specific operations, as `SettingsHost` does. What another feature does is one of
   those: a feature crate never depends on another.
3. Let the app add to the feature through that trait. The app's `settings_host` supplies panes through
   `pane`, `sections` and `sheet`. Sync, Live Folders and Plugins live there.
4. Keep the feature's own bookkeeping in a GPUI global of its own (Settings' window registry), not on `Shell`.
5. Move the module into `crates/ui/<crate>`. bay-app implements the trait over `Shell` and calls the feature through
   it.

For a view embedded in the browser, pass the window ID, theme and host to a render function or GPUI entity.
When a view needs window operations, define a small trait in the feature crate, such as `CalendarWindow`.
Implement it on `BrowserWindow` in bay-app. Share rendering primitives through bay-widgets.

During a `Shell` update, pass borrowed state directly (see `Shell::with_media`) or defer the host call until
the update returns. Reading the same GPUI entity through its host during the update would panic. Use
`HostExt::observe_in` for window-bound subscriptions so releasing the view also removes the observer.

## How a screen looks

Every size, gap, corner, shadow, colour and animation length has a name in `bay_theme::design`, and `Theme::roles`
gives a control's colours on what's behind it, checked for contrast in every space's look. `bay_widgets::ui` draws the
shared controls with them. A screen uses those controls and names; it types no values of its own.

- `bay://design`, in development builds, shows every control in every state, in light, dark and high contrast.
  `pnpm gpui:controls` compares a picture of each with the one kept in `scripts/gpui/fixtures/controls`; `--update` keeps
  the new ones.
- `pnpm gpui:layout` opens Bay's screens in a hidden development build and fails on controls that overlap, text that is
  cut off, gaps that are slightly off, and screens that keep drawing while nothing happens.
- What floats (dialogs, sheets, popovers, palettes, toasts) is a `Surface`. `Theme::surface` decides what it's made of
  from its role, the Glass setting and what the window can show: only palettes and popovers are glass, a surface on
  glass is solid, and Reduce Transparency and Increase Contrast make everything solid. Glass sees web pages but not
  what the app draws, so over an app page a surface is told the page's colour (`Surface::behind`).
- `cargo xtask design` fails on a new typed-in value, and on glass drawn outside `Surface` and the window's backdrop. `crates/tools/xtask/design.txt` lists the ones from before the
  rule, and only gets shorter: after moving a screen to the shared controls, run `cargo xtask design --update`.
- A picture's own numbers (icons, the postcard, a power-up) aren't design values. `design.rs` names those files.

## Boundaries between languages

- **C ABI** (desktop engines): `bay-adblock`, `bay-lists`, `bay-import` and `bay-plugins` export `ffi.rs`. Their
  headers in `include/` are written by hand and documented for the C and C++ that include them.
  `cargo xtask headers` uses cbindgen to compare the headers with the Rust. A changed signature, a missing function,
  or a struct whose fields differ fails the check. `bay_blocker_hooks.h` is C++ the engines compile, not a
  declaration of Rust.
- **UniFFI** (phones): `bay-core` builds as a staticlib for iOS (`apps/ios/scripts/build-core.sh`) and as a cdylib for
  Android (Gradle's cargo-ndk task). `uniffi-bindgen` generates the bindings at the same UniFFI version.
- **Engine ABI**: BayEngine's stable `nn_*` services, versioned in `engine/nncore/src/bay/core/public/nncore_engine.h`.
  `crates/platform/bay-engine-api/src/calls.rs` declares each call once, with what it takes and answers. The app makes
  one with its Rust type (`ZoomSet { host, factor }.to(profile)`), and the engine reads and answers it through the C++
  types `cargo xtask engine-calls --update` writes from the same declaration (`nn_calls.g.h`, and the call table in
  `nn_dispatch.cc`). `cargo xtask check` fails when they're stale, when a declared call has no definition, or when the
  host glue names one that doesn't exist.
- **Service bus** (each desktop's own services): `crates/platform/bay-engine-api/src/verbs.rs` declares each verb and
  event once, with what answers it on macOS, Windows and Linux, or why nothing does. The app calls
  `bay_platform::services` with the verb and JSON. On macOS that reaches the Swift service or the importer in this
  process, and on Windows and Linux `services/routes.rs` turns each verb into the host's call.
  `cargo xtask service-verbs --update` writes the names Swift registers and sends (`ServiceNames.g.swift`) and the
  tables in bay-platform's `SERVICES.md`. `cargo xtask check` fails when they're stale or when nothing on macOS answers
  a declared verb. A bay-platform test compares the routes with the declaration.

## Checks

From the repository root:

```sh
cargo fmt --check --all
cargo clippy --locked --workspace --all-targets --features bay-app/chromium-host-tests -- -D warnings
cargo clippy --locked -p bay-app --all-targets --features harness -- -D warnings
cargo test --locked --workspace --features bay-app/chromium-host-tests --exclude bay-desktop --exclude bay-desktop-app
cargo xtask check        # layers, no dev harness in what ships, C headers, engine calls, service verbs and design values
```

The desktop UI libraries that link the engine framework disable library tests because the framework loads
inside the app bundle. Their portable decisions are tested in bay-runtime. The integration targets in
bay-app, bay-library and bay-platform also exercise engine-free modules directly.

## Plugin runtime integration

- **bay-plugins** validates manifests, grants and protocol messages. **bay-runtime** stages approved
  installs, supervises plugin processes and checks browser actions against the store. Each generation owns
  its disk grants, network streams, local programs, workers and timers through `plugin_resources`.
  **bay-plugin-network** runs the network transport in a helper process so HTTP and async runtime dependencies
  stay in the tools layer. It receives approved requests over private pipes. The Mac app bundles it as its own
  program. Windows and Linux start their bundled `bay`, which links the same crate.
- **bay-script-engine** runs v2 JavaScript in a child process and shares TypeScript transformation
  with the CLI. Browser access goes through requests to the parent.
- **bay-plugins-ui** owns the desktop plugin service, installation prompts, Settings pane, recovery,
  toolbar, sidebar and native layouts. It coordinates plugin events and requests using the process
  and resource services in bay-runtime. The runtime's `plugin_page` validates page targets and sessions.
- Mods are plugin packages without a script. **bay-plugins** checks their styles, `bay_runtime::mods` works out which mod
  decides each one, and the plugin service holds the finished `SidebarLook` per window. Sidebar rows read that value and
  never a package or a file. A mod's font and colors go to `bay_theme::set_window_styles`, where every theme key is made,
  and each window gives its text its font with `bay_widgets::fonts::follow` as it draws. The order is in
  `plugin-mods.json`, apart from `plugins.json`.
- **bay-app** implements `PluginHost` on `ShellHost` in `src/plugin_host.rs`. It supplies window handles,
  live pages and native surfaces, applies browser mutations and routes external links. The command bar
  requests plugin suggestions through `CommandBarHost` and checks the provider generation before showing results.
