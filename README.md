<p align="center">
  <img src="crates/ui/bay-parts/assets/app-icon.png" width="128" height="128" alt="Bay's icon: the sun going down over the bay">
</p>

<h1 align="center">Bay</h1>

<p align="center">
  <b>Your tabs, finally in order.</b><br>
  A beautiful, fast browser for Mac and Linux that brings everything you loved about Arc.<br>
  Built on Chrome's own engine, so every site works the way it does in Chrome.
</p>

<p align="center">
  <a href="https://baybrowser.in/downloads/">Download</a> ·
  <a href="https://baybrowser.in">Website</a> ·
  <a href="https://github.com/krishkalaria12/bay/releases">Releases</a> ·
  <a href="#reporting-issues">Report an issue</a> ·
  <a href="#contributing">Contribute</a>
</p>

![Bay with its sidebar: favorites, pinned tabs, a folder of docs and today's tabs beside a Wikipedia page](docs/screenshots/sidebar.png)

## What Bay is

Bay is a browser for Mac and Linux built around a sidebar. Your favorites sit on top, pinned tabs and folders under
them, and the day's tabs below. Spaces keep work and home apart, each with its own theme and its own
sign-ins. Tabs you stop using are put away for you, but you can still find them with a search.

Under the window is Chrome's own framework, a patched Chromium. Pages render, sign in and behave as
they do in Chrome, and Chrome Web Store extensions install as they would there. Everything you touch is
Bay's own: the window, sidebar, command bar, menus and animations.

## Download

[baybrowser.in/downloads](https://baybrowser.in/downloads/) picks the right download for your computer.

### Mac

[**Download Bay for Mac**](https://baybrowser.in/download): a Mac with Apple silicon, running macOS 14 Sonoma or
later. Bay updates itself. Want the newest changes first? Get the [Nightly](https://baybrowser.in/nightly); it may
have bugs.

<details>
<summary><b>From the terminal</b></summary>

```bash
curl -fsSL -o /tmp/Bay.dmg https://baybrowser.in/download
mnt=$(mktemp -d) && hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mnt" /tmp/Bay.dmg
ditto "$mnt/Bay.app" /Applications/Bay.app && hdiutil detach -quiet "$mnt"
open -a Bay
```

</details>

### Linux

Bay runs on x86_64 distributions with glibc. Install it from Bay's signed repository and it updates with the rest
of your system. Every package is signed with [Bay's key](https://baybrowser.in/linux/bay.asc).

<details open>
<summary><b>Ubuntu, Debian, Linux Mint, Pop!_OS</b></summary>

```bash
curl -fsSL https://baybrowser.in/linux/bay.gpg | sudo tee /usr/share/keyrings/bay.gpg >/dev/null
echo "deb [arch=amd64 signed-by=/usr/share/keyrings/bay.gpg] https://baybrowser.in/linux/apt ./" \
  | sudo tee /etc/apt/sources.list.d/bay.list
sudo apt update && sudo apt install bay-browser
```

</details>

<details>
<summary><b>Fedora, RHEL, CentOS Stream</b></summary>

```bash
sudo curl -fsSL -o /etc/yum.repos.d/bay.repo https://baybrowser.in/linux/bay.repo
sudo dnf install bay-browser
```

</details>

<details>
<summary><b>openSUSE</b></summary>

```bash
sudo zypper addrepo https://baybrowser.in/linux/bay.repo
sudo zypper install bay-browser
```

</details>

<details>
<summary><b>Arch, Manjaro, EndeavourOS (AUR)</b></summary>

Bay is [`bay-browser-bin`](https://aur.archlinux.org/packages/bay-browser-bin) in the AUR:

```bash
yay -S bay-browser-bin
# or: paru -S bay-browser-bin
```

</details>

<details>
<summary><b>AppImage, .deb, .rpm, tarball or NixOS</b></summary>

Download them from [baybrowser.in/downloads](https://baybrowser.in/downloads/#linux) or the
[Linux releases](https://github.com/krishkalaria12/bay/releases?q=linux-v&expanded=true) on GitHub.
[docs/linux-install.md](docs/linux-install.md) covers each one and how to check a download.

</details>

## Features

**From Arc, kept**

- **Sidebar.** Favorites as tiles on top, pinned tabs under them, today's tabs below. It can sit on
  either side, auto-hide, or turn into a top tab bar. Hold Option to see a hidden sidebar, and use a mouse's side
  buttons over it to change space. Favorites show unread counts from Gmail, Slack, X and other sites.
- **Spaces.** Each has its own icon, colour theme and profile, so sign-ins stay apart. Swipe between them.
- **Pinned tabs and folders.** Kept open a click away, and never closed by tidying. ⌘. focuses the sidebar;
  arrows move through its rows and folders, Return opens, Space peeks, and Escape returns to the page.
- **Sidebar undo.** ⌘Z reverses closes, clearing, moves, pinning, names, icons and themes in the window where
  you edited them. Page editors and text fields keep their own Undo.
- **Finder files.** Drop files or folders into the pinned section. Folders expand in place; PDFs, images and
  HTML open in tabs. Drag a file row into a website to upload it. Synced pins ask for local access on another Mac.
- **Old tabs put away.** Unused tabs leave after a time you choose for each space, say twelve hours for
  work and a week for home. They stay one search away.
- **Peek.** A link opens over the page. Keep it as a tab or move it beside the page.
- **Split View.** Two or more tabs side by side in one tab.
- **Little Bay.** Links from Slack, Mail or Discord open in a small window of their own. Open one from any app
  with a shortcut or the menu bar (Settings › Tabs & Windows › Links and Little Bay). Use the Space picker to switch Spaces in Little Bay
  or choose Open in Bay to send the page to a Space in the main window. Idle windows move to the Library's
  archive after six hours.
- **Command bar.** One place for addresses, searches, open tabs and the ones put away (⌘L, or ⌘T for a
  new tab). ⇧↩ on a search opens its top result.
- **Capture.** ⇧⌘2 lights up the part of the page under the pointer. Click it, or drag over any area, then copy,
  save to Library, add to an Easel, share or mark up the picture. Capture Full Page saves the whole page to Downloads,
  and Capture in Portrait frames the page on your space's colours.
- **Easels.** Local whiteboards for captures, images, links, text and drawings. Move and resize objects, pan and
  zoom, undo edits, or make a capture live. Create one with ⌃⇧E or “New Easel” in the command bar. Export as PNG
  or a self-contained HTML file. Closing its pinned tab keeps the Easel in Library.
- **Library.** The books button at the foot of the sidebar gathers saved media, downloads, Easels, Spaces and
  archived tabs. Hover it to drag recent files, or type “Open Library” in the command bar.
- **Previews.** Hover a folder, a Gmail or GitHub tab, or a calendar to see what's inside without
  opening it. ⌃⌘J joins the meeting that's on now.
- **Boosts.** Change how a site looks: tint it from a colour wheel or your space's colours, invert it, pick a font,
  size and case, zap away what you don't want (or keep one part alone with Focus), and add your own CSS, live as you
  edit. Boost This Site is in Site Controls, the command bar and a tab's menu; Library › Boosts lists them all.
  Boosts sync; a Boost's JavaScript stays on the Mac where you turned it on, off in private windows unless you allow it.
- **Developer Mode.** Local servers get the full address, an inspector and DevTools a click away. JSON responses
  show as a tree you can fold, with the raw text a click away.

**Bay's own**

- **Ad blocking built in**: Bay's own blocker on Brave's adblock-rust, with uBlock Origin's default filter lists.
- **Chrome extensions** from the Chrome Web Store, with their toolbar buttons and side panels.
- **Import** from Arc (spaces, pinned tabs, folders, favorites), Chrome, Safari, Firefox, Dia, Brave,
  Opera and Helium: bookmarks, history and passwords too.
- **Encrypted sync** through a folder you choose, like one in iCloud Drive. Only your devices hold the
  key.
- **⌃Tab** switches between your most recent tabs, across spaces.
- **Picture in picture** that follows a video when you switch tabs, and media controls in the sidebar.
- **Touch ID** before saved passwords or card numbers show, or passwords are exported.
- **Passkeys** from Touch ID, your phone or a security key.
- **Sits still.** Idles under half a percent of CPU with a tab open.
- **Updates** arrive on their own through Sparkle.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/command-bar.png" alt="The command bar searching for golden gate, with the open tab first and search suggestions below"></td>
    <td width="50%"><img src="docs/screenshots/peek.png" alt="A Wikipedia link opened as a Peek over the page, with buttons to close it, keep it or open it beside the page"></td>
  </tr>
  <tr>
    <td align="center"><b>Command bar.</b> Open tabs, history and search in one list.</td>
    <td align="center"><b>Peek.</b> A link opens over the page without leaving it.</td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/split-view.png" alt="Split View: a Wikipedia article and Apple's MacBook Pro page side by side in one tab"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><b>Split View.</b> Two tabs side by side, shown as one row in the sidebar.</td>
  </tr>
</table>

### Shortcuts

<details open>
<summary><b>Tabs</b></summary>

| Shortcut | Action |
|---|---|
| ⌘T | New tab (command bar) |
| ⌘W / ⇧⌘T | Close tab / reopen it |
| ⌘1 – ⌘8 | Select a tab |
| ⌃Tab | Switch between recent tabs |
| ⌃⇧= | Add a split pane |

</details>

<details>
<summary><b>Command bar</b></summary>

| Shortcut | Action |
|---|---|
| ⌘L | Command bar for the current tab |
| ⇧↩ | Open a search's top result |

</details>

<details>
<summary><b>Sidebar</b></summary>

| Shortcut | Action |
|---|---|
| ⌘. | Focus sidebar, then use arrow keys |
| ⌘Z | Undo a sidebar edit |
| ⌘S | Auto-hide the sidebar |
| ⇧⌘S | Tabs in the sidebar or along the top |

</details>

<details>
<summary><b>Pages</b></summary>

| Shortcut | Action |
|---|---|
| ⌘[ / ⌘] | Back / forward |
| ⌘R / ⇧⌘R | Reload / reload without the cache |

</details>

<details>
<summary><b>Everything else</b></summary>

| Shortcut | Action |
|---|---|
| ⌃⌘J | Join the meeting that's on now |
| ⌥⇧⌘I | Send feedback |

</details>

## Reporting issues

Found a bug or have an idea? [Open an issue](https://github.com/krishkalaria12/bay/issues/new). In the
app, **Help › Send Feedback…** (⌥⇧⌘I) opens one with your Bay, engine and macOS versions filled in.

A good report has:

- Your Bay version (**Bay › About Bay**) and macOS version.
- What you did, what you expected, and what happened instead.
- The site, if it only happens on one. Check whether the same thing happens in Chrome: if it does, it's
  probably the site or Chromium rather than Bay.
- A screenshot or screen recording if it's visual. Crash reports are in Console.app, under
  **Crash Reports**.

Before opening a new issue, search the existing ones for the same problem.

**Security issues:** please don't open a public issue. Report them privately through
[GitHub's private vulnerability reporting](https://github.com/krishkalaria12/bay/security/advisories/new)
so they can be fixed before anyone else knows about them.

## Contributing

Contributions are welcome: bug fixes, features, docs and testing. For anything bigger than a small
fix, open an issue first so we can agree on the approach before you spend time on it.

1. Fork the repository and create a branch from `main`.
2. Set up the project ([Building from source](#building-from-source) below). `pnpm install` also turns
   on the git hooks: a commit formats supported files with oxfmt, and a push checks lint, formatting
   and affected desktop Rust code.
3. Make your change. Keep it focused: one fix or feature per pull request.
4. Use focused checks while editing, then run the relevant CI gates before submitting:
   ```bash
   pnpm typecheck
   pnpm test
   pnpm lint
   pnpm fmt:check
   ```
   Rust checks run from the repo root (one Cargo workspace): `cargo fmt --check --all`,
   `cargo clippy --locked --workspace --all-targets -- -D warnings`, the same for `-p bay-app --features harness`,
   `cargo xtask check` (the crate layers, no dev harness in what ships, and C headers against the Rust FFI), and the
   affected crate's tests. Native builds and platform acceptance are separate checks.
5. Commit with a [Conventional Commits](https://www.conventionalcommits.org) message on one line, such
   as `feat(sidebar): show previews for folders` or `fix(peek): keep the page's scroll position`.
6. Open a pull request against `main`. Say what changed and why, and add a screenshot or recording
   for anything visual.

Some things to know:

- **Desktop UI** lives in `crates/ui`. The GPUI window and browser chrome in `bay-app` compose feature views
  through `bay-host`. Portable orchestration lives in `bay-runtime` and saved browser state in `bay-state`.
- **Native adapters** live in `crates/platform/bay-engine`, `crates/ui/bay-platform` (GPUI on each desktop's
  windows and services), `packages/*/macos` and the Chromium host.
  Rebuild the app after changing Rust, Swift or Objective-C++.
- **Engine code is mirrored.** Edit `engine/<layer>/src` in this repo, never the Chromium tree:
  `apply.sh` copies the repo's copy in, and `apply.sh --check` fails when the two drift apart.
- **Test against a separate profile.** Development bundles have a separate `.gpui` identity and
  scratch data. Set `BAY_DATA_DIR` explicitly for disposable fixture runs.
- **Tests** live in Rust modules and crate `tests/` directories, plus the retained JavaScript,
  Python and native suites. Add a focused regression for a serious bug.

## Building from source

For macOS, use Xcode 26+, Node 24+, pnpm 11 and rustup. Cargo selects the pinned toolchain in
`rust-toolchain.toml`. Building Chromium from source also needs the disk space and
tools described in [BUILDING.md](BUILDING.md).

```
crates/               One Cargo workspace (root Cargo.toml); layers in ARCHITECTURE.md
  core/               Portable data work: the shared core (bay-core), state, sync, blocker, import, lists, plugins
  app/                The desktop app's headless orchestration: runtime, sync engine, the engine's interface
  platform/           OS and engine adapters: Chromium/NNCore, secrets
  ui/                 The GPUI desktop app, its widgets, and its host adapters (bay-platform)
  ffi/                The C libraries the native hosts link
  tools/              The bay CLI, the plugins' network helper, the dev harness, UniFFI's generator, xtask
third_party/          adblock-rust and GPUI crates with Bay's changes
apps/
  cli/                Packaging for the Rust bay command
  ios/, android/      Native phone apps, using the shared Rust core (crates/core/bay-core)
  sync-relay/         The sync relay, a Cloudflare Worker (in the Cargo workspace)
  web/                The website, Astro + React + Tailwind (its own pnpm workspace)
engine/
  chromium/           Our Chromium code: src/chrome/browser/bay, copied in by apply.sh
  nncore/             The layer: src/bay/core, plus the hooks that make Chrome's framework link it
  patches/            The patch series (series, series.py) and the source-build steps
packages/
  design/             The phone apps' design tokens, icons and page fonts
  mobile-pagescripts/ Page scripts embedded by the phone apps
  chromium/           Native engine glue, page scripts, content-blocker resources and engine staging
  desktop/            Retained macOS services, including updates and on-device models
packaging/
  macos/              Distribution plist, entitlements, icons and native bundle resources
```

```bash
pnpm install
```

The app needs an NNCore Chromium framework. By default, its builder stages the framework from the
local Chromium output through `packages/chromium/scripts/stage-framework.sh`; `NNCORE_FRAMEWORK` can name an existing framework.
To build the engine yourself, `scripts/download-engine` fetches the pinned source tree under
`~/chromium-build`. Follow [BUILDING.md](BUILDING.md) for the initial build. The incremental loop is:

```bash
scripts/agent/engine-build
```

That command applies Bay's engine sources and builds `chrome_framework` under the Chromium lock.
It expects an existing configured engine output; the first source build takes much longer.

```bash
pnpm dev:app
```

`pnpm dev:app`, `pnpm start` and `pnpm gpui` all build and launch the development GPUI bundle, with
its log in the terminal. There is no Metro server or CocoaPods step for the desktop. Build without launching:

```bash
scripts/gpui/build-app.sh
```

Use the optimized app profile when measuring a local build:

```bash
scripts/gpui/build-app.sh --release
```

Both commands produce an ad-hoc development bundle at `target/gpui/Bay GPUI.app`. Both include the dev harness, which
test scripts, films and benchmarks use to drive the app; released builds don't (bay-app's `harness` feature).
Windows and Linux build and stage the GPUI app through their native Chromium hosts (`scripts/engine.py --runtime
gpui`). The standalone Cargo executable is the macOS launcher.

Other tasks: `pnpm typecheck`, `pnpm test`, `pnpm lint` (oxlint), `pnpm fmt` / `pnpm fmt:check` (oxfmt).
`pnpm build` runs package build tasks; use `scripts/gpui/build-app.sh` for a macOS app bundle. CI workflows select
checks for the changed components. Swift tests and native macOS builds require full Xcode; set `DEVELOPER_DIR` to
select it.

The desktop app is the GPUI app above; the code and commands for it are listed above.

Signed releases (DMG, Sparkle zip and appcast): `scripts/release.sh <version>`, which reads its
notes from `release-notes/mac/<version>.md` and needs a Developer ID certificate, notarytool credentials
(`scripts/.notary.env` or the `bay` keychain profile) and the Sparkle key in the login keychain
(account `bay`). The app checks `baybrowser.in/appcast.xml` for updates and links to
`baybrowser.in/mac/release-notes/`. A nightly of `main` ships every night the app changed, on its own update
channel (`baybrowser.in/nightly`); stable releases ship only when asked for. Both run in GitHub Actions:
[docs/releasing.md](docs/releasing.md).

### Environment variables

Most are for tests and hidden instances rather than normal use.

| Variable | Effect |
|---|---|
| `BAY_DATA_DIR` | The app's data directory. A test instance gets its own, so it never touches your real profile |
| `BAY_BACKGROUND` | `1` launches without taking focus, for smoke tests |
| `BAY_REMOTE_DEBUGGING_PORT` | The port DevTools attaches to. Like `BAY_CHROMIUM_SWITCHES` and the app's arguments, it only reaches Chrome on a scratch `BAY_DATA_DIR` or an ad hoc build, never on your real profile |
| `BAY_TEST_REAUTH` | `granted` answers Touch ID prompts in a hidden instance of a Debug or ad hoc build on a scratch profile. Shipped builds always ask |
| `BAY_RELEASE_NOTES` | `1` shows the after-update notes even when the version matches |
| `BAY_ALLOW_AUDIO`, `BAY_ALLOW_OCCLUSION` | Let a hidden instance play sound and be treated as occluded |
| `BAY_PA_RECLAIM=fixed`, `BAY_CPU_HEALTH_SAMPLING=on`, `BAY_DISK_CHECK_SECONDS=5`, `BAY_BLUETOOTH_POLL_ON_DEMAND=off`, `BAY_HYBRID_SCAN_ON_DEMAND=off` | Put back one of Chrome's idle timers that Bay slows down, to compare idle cost |
| `BAY_IMPORT_SOURCE_DIR`, `BAY_IMPORT_SAFARI_HOME`, `BAY_IMPORT_TEST_SECRET` | Point the importer at fixture folders and a test Safe Storage key instead of the real Keychain |

### The icon

Dusk: the sun going down over the bay, three lines of water under it. The sources are in
`crates/ui/bay-app/assets/`:

| File | What it's for |
|---|---|
| `app-icon.svg` | Dusk in Paper, the default icon on every platform. Used from 64px up and in the app's own UI |
| `app-icon-small.svg` | The same mark cut heavier: a bigger sun and two thick lines. Three thin lines blur together at 16-32px, which is the size the Finder and favicons use |
| `app-icons/*.svg` | The icons people can switch to in Settings › Appearance: Navy, Coral, Noir, Cobalt and Bridge (the Golden Gate, Bay's first icon) |
| `new-tab-bay.svg` | The mark in one colour, on tabs with no page yet |

`crates/ui/bay-parts/assets/app-icon.png` is the rasterised full mark, used by the onboarding, the check-in banner and the
task manager. `packaging/macos/Assets.xcassets/AppIcon.appiconset/` is the macOS set: the small cut
for the 16 and 32 slots, the full mark from 128 up. The alternates sit beside it as
`AppIcon<Name>.imageset`, which the app and the Dock tile plug-in read by name. The website's icons
and the phone apps' are drawn from the same sources (full-bleed for iOS, inside the safe zone for
Android's adaptive icon, one of each per alternate).

## License

Bay is open source under the [Apache License 2.0](LICENSE). You may use, modify and distribute it,
including commercially, as long as you keep the copyright and license notices, state the files you
changed, and pass on the [NOTICE](NOTICE) file. Contributions are accepted under the same license.

Bay builds on Chromium, the Chromium Embedded Framework and ungoogled-chromium, and ships adblock-rust,
Sparkle and GPUI, each under its own license. [NOTICE](NOTICE) lists them, and
`chrome://credits` in the app has Chromium's full list.

Bay is an independent browser. It isn't affiliated with or endorsed by The Browser Company, makers of
Arc, or by Google.
