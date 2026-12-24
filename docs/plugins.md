# Bay plugins

A plugin is a folder with a `manifest.json` and a script. Settings › Extensions & Apps › Plugins › Add Plugin… copies the folder into
Bay's plugins folder, says what the plugin may do, and turns it on. Changing the original folder changes nothing until
you add it again, unless you explicitly register it with `bay plugins dev`.

Follow the [authoring guide](plugins/build.md) to create a typed starter, test it in a scratch profile,
install it and invoke a named command from the terminal. Settings › Extensions & Apps › Plugins also offers the bundled
Focus dashboard and Tiling shell. Both are available offline.

Start with [a v2 organizer](plugins/organizer) or [the original v1 example](plugins/hello-bay).
For the current API, see [Desktop v2 runtime](#desktop-v2-runtime).

## Where v1 runs

Each v1 plugin runs in a web page of its own, WebKit's on the Mac, a `chrome-untrusted://bay-plugin/` frame of Bay's own
document on Windows and Linux. Either way it's a renderer process apart from Bay and from your pages, sandboxed into a
unique origin, under a content security policy that allows only the plugin's own files: no network, no frames, no
workers, no storage of its own. Everything else goes through `bay`, which Bay checks against the manifest.

The page loads Bay's runtime and then the manifest's `main` script. There's no DOM to show; register handlers at the
top level, and Bay runs them when the person uses what the plugin adds.

## manifest.json

```json
{
  "manifestVersion": 1,
  "id": "hello-bay",
  "name": "Hello Bay",
  "version": "1.0.0",
  "description": "What it does, in a sentence.",
  "author": "You",
  "main": "main.js",
  "permissions": { "hosts": ["https://api.github.com"], "tabs": true, "links": false },
  "settings": [],
  "contributes": {}
}
```

- `id`: 2 to 40 lowercase letters, digits and dashes, from a letter. It's also the folder's name once added.
- `main`: the script, relative to the folder (`main.js` when left out).
- `permissions.hosts`: the origins `bay.fetch` may reach, like `https://api.example.com` or `https://*.example.com:8443`
  (a wildcard takes the domain and its subdomains). Only https, except `http://localhost` and `127.0.0.1`.
- `permissions.tabs`: commands get the address and title of the page they run on (never a private window's).
- `permissions.links`: the plugin may decide where links from other apps open.

Fields Bay doesn't know are refused, so a typo shows in Settings rather than doing nothing. Bay's own manifest check is
`crates/core/bay-plugins/src/manifest.rs`.

### settings

Each is `{ "key", "title", "type", "description"?, "default"? }`, shown in the plugin's Details in Settings.

| type | value |
| --- | --- |
| `text` | a line of text |
| `secret` | text kept in the system's keychain (the Keychain, Credential Manager, the desktop keyring); never has a default |
| `toggle` | true or false |
| `choice` | one of `options: [{ "value", "title" }]` |

### contributes

| field | each one | what it is |
| --- | --- | --- |
| `commands` | `{ id, title, icon?, keywords?, needs?: "page" }` | Command bar entries; `needs: "page"` shows it only on a web page |
| `toolbar` | `{ id, title, icon?, command }` or `{ id, title, icon?, view }` | Toolbar buttons that run a command or open a sidebar view |
| `tabMenu` | `{ id, title, command }` | Tab menu items that run a command on that tab |
| `sidebarViews` | `{ id, title, icon? }` | A panel beside the page with a list the plugin fills |
| `liveSources` | `{ id, name, kind: "pullRequests" \| "documents", site? }` | Sources for live folders, chosen in a folder's menu |
| `themes` | `{ id, name, colors: ["#RRGGBB", …] }` | One to three colours, offered in a space's theme editor |

Icons are symbol names, like `star`, `tray.full` or `hand.wave`. Up to 20 of each.

## The `bay` object

Everything is a promise; a call Bay refuses rejects with the reason.

| call | does |
| --- | --- |
| `bay.commands.on(id, async ({ source, tab }) => …)` | Runs when the person runs command `id`. `tab` is `{ url, title }` with `permissions.tabs`, else null |
| `bay.liveSources.on(id, async () => items)` | Answers a live folder's refresh: up to 200 `{ id, url, title, subtitle?, icon?, updatedAt? }` |
| `bay.liveSources.refresh(id)` | Asks the folders showing source `id` to refresh now |
| `bay.views.set(id, items)` | Fills sidebar view `id`: up to 200 `{ id, title, subtitle?, icon?, url? }` |
| `bay.views.onSelect(id, async ({ item }) => …)` | Runs when the person chooses an item without a `url` (one with a `url` opens it) |
| `bay.toolbar.set(id, { badge?, title? })` | Changes a button's badge (four characters at most) or title |
| `bay.links.decide(async ({ url, sourceApp, spaces }) => …)` | With `permissions.links`: answer `{ space }` (an id or a name), `{ littleBay: true }`, `{ newWindow: true }` or null. A plugin has 400 ms |
| `bay.fetch(url, { method?, headers?, body? })` | A request to a listed host, without your cookies; answers like `fetch` (`ok`, `status`, `headers.get`, `text()`, `json()`). Text bodies up to 5 MB |
| `bay.tabs.open(url, { background? })` | Opens a tab, only while a command or item the person chose runs |
| `bay.tabs.active()` | With `permissions.tabs`: the page in the front window |
| `bay.settings.get()` | The plugin's settings, secrets included |
| `bay.settings.onChange(listener)` | Called with the settings when the person changes one |
| `bay.storage.get(key)`, `bay.storage.set(key, value)` | A small JSON store of the plugin's own: 64 KB a value, 1 MB in all; `null` deletes |
| `bay.notify(message)` | A system notification, at most every ten seconds |

A handler that takes longer than 30 seconds is stopped. Uncaught errors show as the plugin's last error in Settings.

## Limits

A plugin's folder holds at most 500 files and 25 MB, each file at most 10 MB, and no links. Hidden files (`.git`) are
left out when it's added. Bay can turn plugins off for a release with a kill switch (the feature `plugins`, signed by
`scripts/release/sign-switches.mjs`).

## Static checking and v2 declarations

`bay plugins check ./my-plugin` checks a package offline. It reads no browser data and never runs the script.
Use `--json` for a report containing `valid`, the manifest/API versions, the package SHA-256 and whether the existing
runtime supports it. Exit status is 0 for a valid static package, 1 for a refusal or unreadable package. A valid
package still needs host consent before installation. Checking includes contribution references, safe relative
paths, main-script presence, symlinks, file-count/size limits and typed capabilities. It does not compile JavaScript,
verify a publisher signature, prove runtime behavior or exercise a future API.

The original format remains `manifestVersion: 1`. Its defaults, permissions and bridge are retained. The normalized
v1 manifest passed to native consumers still omits `manifestVersion`. Existing enabled v1 installations acquire a
host approval record on their next start, using their existing permission choices. If that write fails, startup stops
until the host can save the approval. The plugin enable/settings document keeps its existing shape.

`manifestVersion: 2` opts into declarations and requires the separate `apiVersion: 1`. It uses `capabilities` instead
of `permissions`. An example is [`v2-declarations`](plugins/v2-declarations/manifest.json). These packages can be
checked, reviewed and installed in Settings › Extensions & Apps › Plugins. Approved v2 entries run in a dedicated QuickJS process.
The v1 host page, file bridge and host-call validator still reject v2. The declaration example intentionally throws
when executed. Use [Workspace organizer](plugins/organizer/manifest.json) or [Page reader](plugins/page-reader/manifest.json)
for runnable examples.

Each capability has a `kind` and a typed `scope`:

```json
{
  "kind": "browser.read",
  "scope": { "type": "browser", "profile": "current", "window": "current", "private": false }
}
```

Browser read, mutation and page control are separate declarations. Browser scopes name a profile and window and
require an explicit private-access boolean. Other scopes name network origins, file roots and operations, trusted
executables, clipboard operations, secrets, workers, shortcuts or UI replacement targets. A process request must
say `trusted: true`. This records the request for executable authority; it does not promise a process sandbox.
Bay asks separately before granting process trust. A program can use your account’s files and network
outside the plugin API. Re-add plugins with older process declarations to review this authority.
See [Local data, streams and background work](plugins/resources.md) for the resource APIs.
Private browsing scopes remain unavailable. See [Native views and window layouts](plugins/views.md) for
shortcuts, native controls and replacement permissions. The [page integration example](plugins/page-integration/)
covers separately reviewed origins, scripts, styles and execution worlds.

[`packages/plugin-sdk/contract.json`](../packages/plugin-sdk/contract.json) is the declaration source. Run
`python3 packages/plugin-sdk/generate.py` to regenerate the editor schema, TypeScript declarations, Rust types,
host-method catalog and denial fixtures. `--check` detects drift and is included in `cargo xtask check`.
The generated catalog marks availability per method. The schema helps editors; `bay plugins check` remains the authoritative
static validator, including contribution references and canonical origin checks.

## Desktop v2 runtime

[Build a plugin](plugins/build.md) from TypeScript or TSX, or supply a self-contained JavaScript module.
Each enabled plugin gets a child process with an empty working directory, a cleared environment and no native
module loader. QuickJS exposes the documented bridge and console. This is process isolation with a restricted
JavaScript API. The process itself has no additional OS sandbox. Install only code you trust.

Each start rechecks the approved digest. Calls are tied to the live generation and invocation. Reload and disable
discard pending work, listeners, the JS heap and page attachments. The host allows 16 queued turns, 64 bridge
calls per turn, 1 MiB of source, 1 MiB of ordinary inbound data and 256 KiB of outbound data per frame.
QuickJS has a 16 MiB heap, 512 KiB stack and 250 ms wall-clock budget, including bridge calls. The supervisor
allows two seconds to start and one second per ordinary turn. A stalled child is terminated. Idle children sleep.

In Settings › Extensions & Apps › Plugins, expand a plugin for recent logs, errors, denied calls, heap and resource counts.
Reload starts a new generation. Safe Mode stops every plugin while preserving enable choices. Start with
`BAY_PLUGIN_SAFE_MODE=1` to force it on for a launch. An unreadable Safe Mode preference pauses plugins.

Press **Ctrl + Alt + Shift + Esc** (Control + Option + Shift + Esc on macOS) in Bay to restore the
standard window and enter Safe Mode. A replacement window also has a **Restore Bay** button.
Bay records a startup marker before the first window replacement. If Bay exits unexpectedly in
the next 15 seconds, it starts in Safe Mode and stays there until you resume plugins in Settings.
Disable the problematic plugin before resuming. A normal quit clears the marker immediately.
If Bay cannot write the marker, it keeps the standard window.

### Browser events and integrations

- [Browser actions](plugins/browser.md) address the public window and profile bound at start. Reload to bind
  another window or profile. Mutations and [page control](plugins/page.md) require a user-started invocation.
  Page control can read authenticated content and perform actions with the user's access.
- `bay.events.on("browser.changed", listener)` requires `browser.read`. Notifications contain a cursor.
  Busy subscribers receive a coalesced notification. `await bay.events.since(cursor)` returns up to 64
  invalidations. On expiry, restart or first use, `resync` requests a new snapshot. Store the returned cursor.
  The journal retains no history text, page addresses or profile files. Deleting history clears the affected
  process and starts fresh. Deleting a profile also removes its profile-scoped storage and files.
- Manifest commands appear in the command bar and can be referenced by tab menu items. Register with
  `bay.commands.on(id, handler)`. Settings changes go to `bay.settings.onChange`. V2 secret fields return
  null. Use `bay.liveSources.on` for live folders. Existing v1 installations keep their original sandbox.
- Declare `hooks.register` with a named scope of `address.suggest` for `bay.hooks.on("address.suggest", handler)`.
  Type `!organizer example` with the organizer installed. Only that provider receives `{query:"example"}`.
  Replies may contain five HTTP(S) results with a title and URL. Suggestions require enabled search suggestions
  and a public window. Stale replies are discarded and the provider has 180 ms.
- A named `links.decide` grant enables `bay.links.decide(handler)`. Deciders run concurrently in manifest
  order. The first valid decision in that order wins. Bay falls back to normal routing after 400 ms.
- A plugin named `sorter` can export `bay.tools.register("sort", handler)` with a named `tools.register`
  grant for `sort`. Callers need a named `tools.call` grant for `sorter.sort` to use
  `await bay.tools.call("sorter", "sort", args)`. Tool calls have 200 ms, no activation and no nested host
  access. Only pass data you intend to share with the other plugin.

## Run a v2 scratch test

Run `bay plugins test docs/plugins/v2-scratch` from the repository root. The example logs `Answer 42`.
The command validates the package, captures the exact JavaScript entry used in its digest and sends only those
bytes to a fresh QuickJS process. It neither installs the plugin nor changes approvals. Use a self-contained
JavaScript module. The frozen `bay` bridge supports disposable storage, private files and simulated folder
selection, clipboard and secrets. It checks the manifest grants. The initial module simulates a user gesture
and the folder callback runs without one. The scratch profile disappears when the command exits.
Real browser access, network, processes, timers and workers are unavailable. The child runs with a cleared
environment in a temporary directory. Plugins with secret access have their logs and custom errors suppressed.
This prototype has no OS-level sandbox. Use it for development with code you trust.

The JSON report includes logs, an error or null, elapsed milliseconds, and QuickJS heap usage at the end of the
run. The command exits with status 1 on failure. Package or process failures go to stderr. An unresolved
top-level await fails immediately when there are no runnable jobs. Ctrl-C cancels the child.

Initial limits are 1 MiB of source, a 16 MiB QuickJS heap, a 512 KiB JavaScript stack, a 250 ms execution
budget and a two-second parent timeout for the exchange. The final report is limited to 128 KiB.
The runner drops messages longer than 512 bytes or beyond 32 lines and marks the report as truncated.
These are development defaults. The heap limit does not cap total process memory.

## Approval and updates

Add Plugin stages and validates a copy before asking for consent. Declining leaves the installed code, grants and
enable choice unchanged. Approval is saved under `PluginApprovals`, beside `Plugins` and `plugins.json`, before the
candidate can replace executable files. Plugin settings, code and storage cannot supply their own approval.

Each record binds the plugin id, author, manifest/API versions, source, package SHA-256 and requested scopes.
A local folder identifies where the copy came from. Add Plugin asks for confirmation on every folder update.
Identity or source changes and added access require review. Removing exact declarations retains the rest.
Rewriting a scope, including narrowing a wildcard, requests review.

For catalog entries, Bay checks the publisher against a pinned key, verifies the signed metadata, checks
desktop, Bay and API compatibility, then verifies the payload length, digest and signature before activation.
A signed update must advance the version on the same publisher and plugin channel. Bay activates an update
automatically only when the existing approval covers all requested access. A first install still needs consent.
Remote releases use anonymous HTTPS requests without redirects and a 5 MiB payload limit. A queued CLI
request reports submission. Check Bay for review prompts or verification failures and use `bay plugins list`
to confirm the installed version. See [offline signing and key rotation](../scripts/plugins/README.md)
for the fixture key and production signing requirements.

Development access persists across restarts. Bay scans enabled, registered folders every 500 ms, waits for
a stable save and periodically hashes the contents again. An invalid save leaves the approved copy running.
Fixing the files resumes reload. Run `bay plugins dev` again to review expanded access. Disable the plugin
to pause watching or install a regular copy through Add Plugin to end the registration.

The plugin inspector shows resource counts, recent access activity and view timings. Its bounded, redacted
history is intended for diagnosis. Mute a contribution to isolate it while keeping the rest of the plugin active.

A versioned journal keeps the old approval during replacement. On startup, a candidate already at its final path
must match its durable pending approval before recovery can finish it. If replacement stopped after moving the
previous copy aside, recovery restores that approved copy. Staging alone never authorizes execution. Recovery and
retries are idempotent. Malformed approval files, unavailable storage and changed managed packages fail closed.
Restore the approved package or host-owned journal backup before retrying a managed package that was edited in
place. Keep release copies immutable and add updates from their source folder.

Desktop startup also binds native file loading to the verified package's per-file hashes. Every returned script or
asset must match its approved bytes; newly added files are refused. Stopping the plugin releases the hashes and
denies late native file requests until the next approved start. Existing native hosts that own their own consent
flow retain the legacy file API until they opt into this binding.

The legacy installer API remains available for hosts that own their own consent flow. The desktop Add flow uses the
new approval transaction. Older Bay versions can continue reading installed v1 code and `plugins.json`; they ignore
the separate approval journals and reject v2 manifests. After rolling forward again, changes made by an older host
to a managed package need review/restoration. Hidden interrupted staging or backup folders are inert and excluded
from plugin discovery. They are not grants.
