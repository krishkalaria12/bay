# Bay plugins

A plugin is a folder with a `manifest.json` and a script. Settings › Extensions & Apps › Plugins › Add Plugin… copies the folder into
Bay's plugins folder, says what the plugin may do, and turns it on. Changing the original folder changes nothing until
you add it again, unless you explicitly register it with `bay plugins dev`.

Follow the [authoring guide](plugins/build.md) to create a typed starter, test it in a scratch profile,
install it and invoke a named command from the terminal. Settings › Extensions & Apps › Plugins also offers the bundled
Focus dashboard and Tiling shell. Both are available offline.

To change the font, colors and sidebar of Bay's own windows, a [mod](plugins/mods.md) needs only a manifest. It runs no code.

For v2, see [declarations](#static-checking-and-v2-declarations), the [desktop runtime](#desktop-v2-runtime)
and [approval and updates](#approval-and-updates). The [Hello Bay example](plugins/hello-bay) uses v1.

## Where v1 runs

Each v1 plugin runs in a web page of its own, WebKit's on the Mac, a `chrome-untrusted://bay-plugin/` frame of Bay's own
document on Windows and Linux. Either way it's a renderer process apart from Bay and from your pages, sandboxed into a
unique origin, under a content security policy that allows only the plugin's own files: no network, no frames, no
workers, no storage of its own. Everything else goes through `bay`, which Bay checks against the manifest.

The page loads Bay's runtime and then the manifest's `main` script. There's no DOM to show; register handlers at the
top level, and Bay runs them when the person uses what the plugin adds.

## v1 manifest.json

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

## The v1 `bay` object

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

A plugin folder can hold up to 500 files and 25 MB in total, with a 10 MB limit per file.
Name the manifest exactly `manifest.json` and use UTF-8 filenames. Use regular copies of files.
Bay rejects symbolic links and files with multiple hard links. It skips hidden files and folders
such as `.git` during installation.

Bay can turn plugins off for a release with a kill switch (the feature `plugins`, signed by
`scripts/release/sign-switches.mjs`). The feature `mods` turns off only [mods](plugins/mods.md).

## Static checking and v2 declarations

`bay plugins check ./my-plugin --json` validates the manifest, contribution references, paths and package
limits offline without running the script. It reports the versions, package SHA-256 and whether the v1
host can run it (`legacyRuntime`). A valid package still needs approval. Use the
[scratch runner](plugins/build.md#scratch-testing) to exercise v2 code.

V2 uses `manifestVersion: 2`, `apiVersion: 1` and a `capabilities` array in place of v1 permissions.
Each capability specifies a `kind` and a typed `scope`. See the [organizer manifest](plugins/organizer/manifest.json)
for a working example. [v2-declarations](plugins/v2-declarations/) is a static validation fixture that
deliberately throws if executed.

- [Browser actions](plugins/browser.md) and [page control](plugins/page.md) require separate grants.
  Scope each to a public window and profile. Private browsing is unavailable.
- The [resource guide](plugins/resources.md) covers files, secrets, clipboard, network, timers and workers.
  [Local programs](plugins/resources.md#local-programs) require separate approval and run with your account's access.
- The [native views guide](plugins/views.md) covers shortcuts, controls and window replacement.
- [Page integration](plugins/page-integration/) covers reviewed origins, scripts, styles and execution worlds.

See the [SDK](../packages/plugin-sdk/README.md) for the schema, generated types and method catalog.

## Desktop v2 runtime

[Build a plugin](plugins/build.md) from TypeScript or TSX, or supply a self-contained JavaScript module.
Each enabled plugin gets a child process with no native module loader. Bay clears the environment
except for `LOCALAPPDATA`, which Windows requires to locate the AppContainer profile. QuickJS
exposes the documented bridge and console. Plugin hosts and workers require OS isolation before running
plugin code. If setup fails, the plugin stops. Approved operations go through the parent over pipes and
remain subject to grant checks. Install only code you trust.

- On macOS, the child closes inherited descriptors and applies a sandbox that denies access by default.
- On Linux, the child closes extra descriptors and uses seccomp to allow only the system calls needed
  for the protocol and JavaScript runtime. This requires kernel support for `close_range` and seccomp filters.
- On Windows, each host runs in a fresh AppContainer with no added capabilities. Windows blocks child
  process creation. The host verifies these restrictions before reading the startup message.

Each start rechecks the approved digest. Calls are tied to the live generation and invocation. Reload and disable
discard pending work, listeners, the JS heap and page attachments. The host allows 16 queued turns, 64 bridge
calls per turn, 1 MiB of source, 1 MiB of ordinary inbound data and 256 KiB of outbound data per frame.
QuickJS has a 16 MiB heap, 512 KiB stack and 250 ms wall-clock budget, including bridge calls. The supervisor
allows two seconds to start and one second per ordinary turn. A stalled child is terminated. Idle children sleep.

In Settings › Extensions & Apps › Plugins, expand a plugin for recent logs, errors, denied calls, heap and resource counts.
Reload starts a new generation. Mute a contribution in the inspector to isolate it while keeping the rest of the plugin active.

### Safe Mode

Safe Mode stops every plugin and bypasses every mod while preserving enable choices. Start with `BAY_PLUGIN_SAFE_MODE=1` to force it
on for a launch. An unreadable Safe Mode preference pauses plugins.

Press **Ctrl + Alt + Shift + Esc** (Control + Option + Shift + Esc on macOS) in Bay to restore the
standard window and enter Safe Mode. A replacement window also has a **Restore Bay** button.
Bay records a startup marker before the first window replacement. If Bay exits unexpectedly in
the next 15 seconds, it starts in Safe Mode and stays there until you resume plugins in Settings.
Disable the problematic plugin before resuming. A normal quit clears the marker immediately.
If Bay cannot write the marker, it keeps the standard window.

### Browser events and integrations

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

If an update stops midway, Bay checks the pending approval before accepting the new copy or restores the
previously approved copy. Startup and native file requests check the approved hashes. If a managed plugin
was edited in place, restore the approved copy and update from the source folder. Hidden staging and
backup folders never authorize execution.

Enabled v1 plugins retain their permission choices when Bay first records approval. Older hosts ignore the
approval journal and reject v2 manifests. Changes made by an older host may require review or restoration.
