# Plugin resources

Use `manifestVersion: 2` and `apiVersion: 1`. Add only the grants you need to the manifest's
`capabilities` array. The [SDK](../../packages/plugin-sdk/runtime.d.ts) lists request and reply types.
All binary data uses standard padded Base64. Byte limits below refer to decoded binary or UTF-8 text.

Bay checks the running plugin, approval, focused public window and profile on each request.
Return to the original window and profile or reload the plugin to bind a different one. Delegated tool
calls cannot use these APIs. Disabling, restarting or removing a plugin drops its handles, selected
folders, timers and workers. Keep handles in memory. Only persist data needed across launches.

## Local data

`bay.storage` needs no extra grant. Each plugin has a local store and can request a separate one
for the bound profile. Omit `scope` for the plugin store or pass `scope: "profile"` on every operation.

```js
const item = { scope: "profile", key: "visits" };
const visits = (await bay.storage.get(item)) ?? 0;
await bay.storage.set({ ...item, value: visits + 1 });
```

- `get` returns JSON or `null` for an absent key. `delete` removes a key. Each store holds 1,024 keys
  up to 128 bytes each, 64 KiB per serialized value and 1 MiB per serialized snapshot.
- `version()` starts at zero. `migrate({ from: 0, values: { visits: 0 } })` replaces the entire map
  only if the version still matches, increments the version and saves one previous snapshot.
  `rollback()` restores that snapshot and consumes it. Both calls return the resulting version.
  A migration must also fit the [bridge message limits](../plugins.md#desktop-v2-runtime).
- `append({ line })` adds a single line of up to 4 KiB to a separate log. `log()` returns the text.
  The log rejects appends beyond 16 KiB including newlines. Schema rollback leaves the log intact.

Profile deletion removes its store, log and private files. Removing a plugin clears its local data,
settings and named secrets. Files written to user-selected folders remain there.

## Files and folder selection

Request each operation separately. For example, a plugin importing a file from a folder named
`reports` needs this entry.

```json
{ "kind": "files", "scope": { "type": "root", "name": "reports", "access": "read" } }
```

Register a listener before requesting the folder from a user command. The command must finish
successfully before the chooser opens. A successful `pick` queues the request. The callback reports
the decision and has no user activation.

```js
bay.files.onPicked(async ({ name, granted }) => {
  if (name !== "reports" || !granted) return;
  const data = await bay.files.read({ root: name, path: "summary.csv" });
  console.log("Base64 characters", data.length);
});
bay.commands.on("import", () => bay.files.pick({ name: "reports" }));
```

- The reserved roots `private` and `profile` use plugin and profile storage respectively. Each holds
  up to 128 flat files totaling 4 MiB. Each still needs a manifest grant.
- Other roots require a user choice each run. Bay allows one pending chooser and 16 selected roots.
  Use relative paths with at most eight components under existing directories. Bay rejects traversal,
  symlinks, multiply linked files, hidden paths and protected locations including its data directory.
- `read({ root, path })` returns Base64. `write({ root, path, data })` requires `"access": "write"`
  and replaces a file. Each file read or write is limited to 64 KiB.
- `watch({ root, path, cursor })` requires `"access": "watch"`. Omit the cursor on the first call
  and pass the returned cursor on the next check. The result is `{ cursor, changed }`. This compares
  metadata on demand. Intermediate changes can be missed. Use a timer if periodic checks are needed.

## Secrets and clipboard

```json
[
  { "kind": "secrets", "scope": { "type": "named", "name": "token" } },
  { "kind": "clipboard", "scope": { "type": "clipboard", "access": "write" } }
]
```

Use `bay.secrets.set({ name: "token", value })` with a nonempty string up to 4 KiB.
`get({ name: "token" })` returns the value or `null` when absent. A locked or unavailable store can
reject the request. Use `delete({ name: "token" })` to remove it. Bay uses the system secret store
in normal desktop sessions and suppresses plugin logs and custom exception text for plugins with
secret grants. Keep credentials out of storage, files, tool results and other output.

Clipboard access requires a user invocation and a separate `read` or `write` grant per direction.
`bay.clipboard.read()` returns text or `null`. `bay.clipboard.write({ text })` writes plain text.
Both operations have a 64 KiB limit.

## Network streams

Each row needs its own capability. Bay brokers connections outside the JavaScript process.

| Method on `bay.network` | Capability kind | Example scope |
| --- | --- | --- |
| `fetch({ url })` | `network` | `{"type":"origin","origin":"https://example.org"}` |
| `websocket({ url })` | `webSocket` | `{"type":"named","name":"wss://example.org"}` |
| `tcp({ address })` | `tcp` | `{"type":"named","name":"example.org:443"}` |
| `local({ path })` | `localSocket` | `{"type":"named","name":"/tmp/demo.sock"}` |

An open request returns `{ handle }`. Keep that object and pass it to `read(stream)`. A read
can reject even after opening succeeded. Read short batches across turns to stay within the execution
budget. Stop scheduling reads on failure or completion.

- `{ pending: true }` means try again later. `{ status, url }` carries HTTP response metadata.
  `{ data, text? }` carries a Base64 chunk. `{ done: true }` retires the stream.
- `cancel(stream)` closes a live stream. On sockets, `write({ ...stream, data })` queues a chunk.
  Use `text: true` with Base64-encoded UTF-8 for WebSocket text messages. A full queue rejects writes.
- Each generation allows four streams. Chunks, WebSocket messages and HTTP uploads are limited to
  32 KiB each. Fetch responses are capped at 16 MiB. Allow up to 45 seconds per HTTP hop and
  five minutes per stream.
- Fetch accepts GET, HEAD, POST, PUT, PATCH and DELETE. Use `headers` and Base64 `data` as needed.
  GET and HEAD reject bodies. Browser cookies and reserved headers are unavailable. Use HTTPS
  except on loopback. Bay checks up to five redirects against grants, clears headers across origins
  and rejects cross-origin body replay. WebSocket handshakes reject redirects.
- TCP carries raw bytes. Local sockets require a canonical Unix socket path or a Windows local
  named pipe. Grant only endpoints you trust.

## Local programs

**Grant process access only to a plugin and executable you trust.** The executable runs with your
own file and network access and can launch other programs. Bay asks for separate confirmation.
The grant matches an absolute executable path and permits plugin-supplied arguments.

```json
{ "kind": "processes", "scope": { "type": "executable", "path": "/bin/cat", "trusted": true } }
```

Try the [local stream demo](local-tool/main.js) on a Unix desktop with `/bin/cat`. Choose **Start
Local Stream** and inspect the first chunk in Settings › Extensions & Apps › Plugins. **Finish Local Stream** sends a
second line and closes stdin. Start again and choose **Cancel Local Stream** to kill the program.

- `bay.process.spawn({ path, args })` requires a user invocation and returns `{ id }`. Bay allows
  four handles, 128 arguments and 32 KiB of arguments per launch. The tool starts in a temporary
  directory with a cleared environment.
- `write({ id, data })` queues Base64 stdin. `closeStdin({ id })` signals EOF on pipes.
  `read({ id })` returns `{ stream, data }`, `null` when no output is ready within 20 ms, or
  `{ exit }` after draining output. The exit code can be null. Chunks are limited to 16 KiB.
- `kill({ id })` retires the handle. Bay uses Unix process groups and Windows job objects for
  cleanup. A program that deliberately leaves its Unix group can escape group cleanup.
- On Unix, pass `pty: { cols, rows }` at launch for merged terminal output and call
  `resize({ id, cols, rows })` with both dimensions between 1 and 1,000. PTYs cannot half-close
  stdin. Windows currently supports pipes only.

## Timers and workers

```json
[
  { "kind": "timers", "scope": { "type": "named", "name": "refresh" } },
  { "kind": "workers", "scope": { "type": "named", "name": "sum" } }
]
```

```js
bay.timers.on(async ({ name }) => {
  if (name !== "refresh") return;
  const total = await bay.workers.run({
    name: "sum",
    source: "values => values.reduce((a, b) => a + b, 0)",
    input: [2, 3, 5],
  });
  console.log("Total", total);
});
await bay.timers.set({ name: "refresh", ms: 500 });
```

Timers are one-shot. `set` returns a numeric ID. Use `cancel({ name, id })` before delivery.
A timer fires in a fresh turn without user activation. Up to 16 timers can be pending, with delays
from 10 ms to 24 hours. `sleep({ name, ms })` waits 1–100 ms within the current turn's budget.

Each worker runs a function expression in a fresh QuickJS child with JSON input and no host API
access or captured variables. Source, input and returned JSON are limited to 64 KiB each. Bay permits
up to two active workers per plugin. Keep work short because the caller's deadline still applies.

## Scratch testing

`bay plugins test` uses disposable storage and files, a simulated picker, clipboard and secret store.
It checks the declared grants and treats module startup as a user invocation. Real desktop resources,
network connections, processes, timers and workers require desktop testing.
