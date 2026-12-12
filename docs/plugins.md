# Bay plugins

A plugin is a folder with a `manifest.json` and a script. Settings › Plugins › Add Plugin… copies the folder into
Bay's plugins folder, says what the plugin may do, and turns it on. Changing the original folder changes nothing until
you add it again (which updates it in place).

[`plugins/hello-bay`](plugins/hello-bay) uses every part of the format; start from a copy of it.

## Where it runs

Each plugin runs in a web page of its own: WebKit's on the Mac, a `chrome-untrusted://bay-plugin/` frame of Bay's own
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

The existing format remains `manifestVersion: 1`. Its defaults, permissions and bridge are retained. The normalized
v1 manifest passed to native consumers still omits `manifestVersion`. Existing enabled v1 installations acquire a
host approval record on their next start, using their existing permission choices. If that write fails, startup stops
until the host can save the approval. The plugin enable/settings document keeps its existing shape.

`manifestVersion: 2` opts into declarations and requires the separate `apiVersion: 1`. It uses `capabilities` instead
of `permissions`. An example is [`v2-declarations`](plugins/v2-declarations/manifest.json). These packages can be
checked, reviewed and installed now. Desktop execution remains disabled. The legacy host page, file bridge, host-call
validator and app startup reject v2 execution. Future APIs and their isolation runtime are separate work.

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
Scope names are declarations only in Phase 1. There is no effectful v2 implementation or SDK runtime shim.

[`packages/plugin-sdk/contract.json`](../packages/plugin-sdk/contract.json) is the declaration source. Run
`python3 packages/plugin-sdk/generate.py` to regenerate the editor schema, TypeScript declarations, Rust types,
reserved host-method catalog and denial fixtures. `--check` detects drift and is included in `cargo xtask check`.
Generated methods are marked unavailable. The schema helps editors; `bay plugins check` remains the authoritative
static validator, including contribution references and canonical origin checks.

## Run a v2 scratch test

Run `bay plugins test docs/plugins/v2-scratch` from the repository root. The example logs `Answer 42`.
The command validates the package, captures the exact JavaScript entry used in its digest and sends only those
bytes to a fresh QuickJS process. It neither installs the plugin nor changes approvals. Use a self-contained
JavaScript module. There is no import resolver, browser bridge, network API, filesystem API or timer.
Declared capabilities grant no access here. The child runs with a cleared environment in a temporary directory.
This prototype has no OS-level sandbox. Use it for development with code you trust.

The JSON report includes logs, an error or null, elapsed milliseconds, and QuickJS heap usage at the end of the
run. The command exits with status 1 on failure. Package or process failures go to stderr. An unresolved
top-level await fails immediately when there are no runnable jobs. Ctrl-C cancels the child.

Initial limits are 1 MiB of source, a 16 MiB QuickJS heap, a 512 KiB JavaScript stack, a 250 ms execution
budget and a two-second parent timeout for the exchange. The parent accepts one reply up to 128 KiB.
The runner drops messages longer than 512 bytes or beyond 32 lines and marks the report as truncated.
These are development defaults. The heap limit does not cap total process memory.

## Approval and updates

Add Plugin stages and validates a copy before asking for consent. Declining leaves the installed code, grants and
enable choice unchanged. Approval is saved under `PluginApprovals`, beside `Plugins` and `plugins.json`, before the
candidate can replace executable files. Plugin settings, code and storage cannot supply their own approval.

Each record binds the plugin id, author, manifest/API versions, canonical local source folder, package SHA-256 and
requested scopes. Local source paths are provenance, not authenticated publisher identities. Signature verification
belongs to the later package-verification work. Identity or source changes and added access require review. An
update with unchanged or reduced access can retain the remaining grants. Scope comparisons are conservative:
removing exact declarations retains the rest; rewriting a scope, including narrowing a wildcard, requests review.
The Add Plugin UI still offers confirmation for every update.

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
