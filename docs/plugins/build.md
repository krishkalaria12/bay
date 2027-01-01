# Build a desktop plugin

## Start with the CLI

Run these commands in a terminal with Bay's CLI installed. They work offline.

```sh
bay plugins init demo
cd demo
bay plugins check dist
bay plugins test dist --command hello --input '"Ada"'
```

The last command reports `{"message":"Hello, Ada!","count":1}` in its `result` field.
Run it again and the count starts at one because each test uses a new temporary profile.
The project includes the TypeScript declarations, a JSON schema, a method catalog and
a short API guide. Use `--id my-plugin` if the folder name is unsuitable. The destination
must be new or empty. Run `bay plugins build` after editing the source and `tsc -p .`
to check the types if you have TypeScript installed.

## Scratch testing

`bay plugins test` validates a v2 package and runs its entry in a fresh QuickJS process without installing
it or changing approvals. Use trusted code. The child requires the
same [OS isolation as desktop plugins](../plugins.md#desktop-v2-runtime) before running the entry.
It checks grants against disposable storage, private files and simulated folder selection, clipboard and
secrets. Browser access, network, processes, timers and workers require desktop testing.

Without `--command`, startup simulates a user gesture. Picker callbacks and command tests have no activation.
With `--command`, the runner invokes a declared, page-independent command with `{source: "cli", input}`
after startup. It needs a matching named `cli.command` grant. JSON input defaults to null and can be up to 32 KiB.

The JSON report includes logs, result, error, elapsed time and heap usage. A secrets grant suppresses logs,
results and detailed errors. The CLI uses the adjacent source map for error locations when available.
Failures exit with status 1. Ctrl-C cancels the child.

The runner allows 1 MiB of source, a 16 MiB heap and a 512 KiB stack. Each turn gets 250 ms of JavaScript
execution. Waiting for the CLI to handle a request counts toward the two-second limit for the entire
exchange. Reports are limited to 128 KiB. Logs truncate after 32 lines and skip messages over 512 bytes.

## Manage plugins on the desktop

Enable local command control in Bay and run these commands from the generated project.

```sh
bay plugins dev dist
bay plugins list
bay plugins run demo:hello --input '"Ada"'
```

Approve the development folder in Bay, then rebuild after edits. Only the registered
package folder is watched. The list shows the source, enabled state, exported commands
and development status. The desktop keeps plugin storage between calls. A command name
is always `plugin-id:command`. The CLI sends JSON to the desktop over its authenticated
local control connection. It never evaluates the input as program text. The `BAY_DATA_DIR`
environment variable selects a different Bay data directory. Remote debugging endpoints
are ignored for plugin management.

| Command | Desktop request |
| --- | --- |
| `bay plugins install dist` | Review a local package |
| `bay plugins update dist` | Review a replacement local package |
| `bay plugins remove demo` | Request removal |
| `bay plugins catalog` | List available catalog entries |
| `bay plugins install --catalog ID` | Install a catalog entry |
| `bay plugins update --catalog ID` | Check the catalog for a replacement |
| `bay plugins update --catalog ID --url https://example.org/release.json` | Verify remote signed metadata and its payload |
| `bay plugins install --catalog ID release.json` | Verify local signed metadata and its sibling payload. The same syntax works with `update`. |

Use the ID from the catalog for signed releases. A queued request may still need consent.
Check the prompt in Bay and confirm the outcome with `bay plugins list`. Local folders
always go through review. Signed updates that expand access also need approval.

The catalog reports the signed version in `installed` only when the approval matches the
publisher and plugin ID. If a local or development copy occupies the same ID, Settings
shows **ID in use** and the CLI returns `"installed": null` and `"idInUse": true`.
Keep using that copy or remove it before installing from the catalog. Removal also deletes
the plugin’s settings, secrets and stored data.

## Create a minimal project by hand

Put a v2 `manifest.json` alongside `main.ts`, `main.tsx` or `main.js`. The manifest's `main`
names the **compiled JavaScript**, defaulting to `main.js`. For example, save the following manifest
in a folder named `demo`.

```json
{
  "manifestVersion": 2,
  "apiVersion": 1,
  "id": "demo",
  "name": "Demo",
  "version": "1.0.0",
  "capabilities": []
}
```

Save this as `demo/main.ts`.

```ts
const answer: number = 6 * 7;
console.log("Answer", answer);
```

Build and test the generated package.

```sh
bay plugins build demo
bay plugins check demo/dist
bay plugins test demo/dist
```

The last command should log `Answer 42`. It runs without desktop APIs. To use desktop features,
declare the relevant capabilities, register handlers with `bay` and add the generated `dist`
folder in Bay. Review the requested permissions before approving it.

## Inputs and output

The compiler looks for `main.ts`, `main.tsx`, then `main.js`. Override that choice with
`bay plugins build demo --entry src/plugin.ts`. Static relative imports must stay inside
the entry's directory, including after symlink resolution. Put asynchronous work inside a
function or handler. The module bundler uses synchronous wrappers and has no package resolver.
By default, JSX compiles to `bay.ui.element` and fragments become columns. See the
[focus dashboard](dashboard/main.tsx) for controls, function components and callbacks.
Existing local JSX runtimes can opt in with `/** @jsxImportSource ./render */` and
`render/jsx-runtime.ts`, or `/** @jsxRuntime classic */` and `/** @jsx render */` for a
local factory.

The compiler also copies the files named by `page.script`, `page.style` and `page.extension`
grants. Use paths relative to the plugin folder, including for scripts and styles referenced
by a nested extension manifest. For example, a manifest at `page/manifest.json` may list
`theme.css` and the corresponding `page.style` grant names `page/theme.css`. Symlinks, paths
under `dist` and collisions with generated files fail the build.

The build stages and checks the manifest, script and adjacent source map before replacing
previously generated output. If `dist` contains manual changes or unrelated files, move it
aside first. The hidden `.bay-build` file identifies intact build output and stays behind
when the package is installed.

**Source maps include the original imported source text.** Keep secrets out of plugin source.
The bundle uses relative module names. The build excludes unrelated assets and refuses compiled
scripts larger than 1 MiB.

## Type checking

Include [the SDK declarations](../../packages/plugin-sdk/index.d.ts) in your TypeScript project,
or use a triple-slash reference to that file. The compiler strips types. Run TypeScript separately
to check types. For example, from the repository root run

```sh
pnpm exec tsc --strict --noEmit --target es2022 --module nodenext packages/plugin-sdk/index.d.ts demo/main.ts
```

The [runtime types](../../packages/plugin-sdk/runtime.d.ts) describe the desktop `bay` global.
A type declaration never grants permission. Check the [method catalog](../../packages/plugin-sdk/host-methods.json)
for method availability and capability scopes.
