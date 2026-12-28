# Plugin declarations

Include [index.d.ts](index.d.ts) in a TypeScript project for manifest types and the desktop `bay`
global. See [building a plugin](../../docs/plugins/build.md) for a complete example.

Edit `contract.json` to change capabilities and the manifest format. Edit `runtime.d.ts` for the
JavaScript API signatures. Run `python3 packages/plugin-sdk/generate.py` to generate these files.

- `manifest.schema.json` helps editors validate both manifest versions.
- `index.d.ts` exports capability requests, available privileged methods, manifests and runtime types.
- `host-methods.json` maps privileged methods to scopes and indicates desktop availability.
- `mod-fixtures` holds [mods](../../docs/plugins/mods.md) for the tests: one that overlaps Bay's own and one it refuses.
- `crates/core/bay-plugins/src/styles_generated.rs` lists the styles a mod may set, from `styles` in the contract.
- `denial-fixtures.json` lists requests that every legacy entry point must refuse.
- `crates/core/bay-plugins/src/capabilities_generated.rs` contains the shared Rust declarations.

Run `python3 packages/plugin-sdk/generate.py --check` to detect drift. `cargo xtask check` includes it.
Generation requires Python 3 and the repository's Rust toolchain for formatting. Run
`pnpm exec tsc --strict --noEmit --lib es2022 packages/plugin-sdk/contract.test.ts` to validate
positive and negative examples. The Rust validator adds canonical origin, path, size and
contribution-reference checks. See [plugin documentation](../../docs/plugins.md) for approval and recovery.

Run `node --test packages/plugin-sdk/bridge.test.mjs` to check resource method forwarding,
denials and event delivery against the JavaScript bootstrap. The catalog includes one entry
per granting capability. For example, a stream read uses the grant that opened its handle.
Private `storage` operations require no extra capability and are omitted from the privileged
method catalog. The resource interfaces in [runtime.d.ts](runtime.d.ts) describe each request
and response, including binary chunks encoded as Base64.

## Native views

The [dashboard](../../docs/plugins/dashboard/main.tsx) uses the built-in TSX factory. Run
`bay plugins build docs/plugins/dashboard` to compile it. To check the types separately, run
`pnpm exec tsc --strict --noEmit --lib es2022 --target es2022 --module nodenext --jsx preserve docs/plugins/dashboard/main.tsx`.

Call `bay.ui.mount` with a complete tree each time the view changes. Stable keys identify
controls across renders. An input submits text on Enter, a toggle supplies its new boolean
value and a button supplies null. The SDK keeps callback functions in the plugin process.
Only a successful mount replaces callbacks for the same window and slot. To remove the
view and its callbacks, call `bay.ui.unmount({ slot: "right" })`. Both methods default to
the focused window and accept an explicit `windowId` to guard against a focus change.

Declare `ui.append` or `ui.replace` for the named slot. The four edge slots support both
modes. The `root` slot requires `ui.replace`. Dialogs and quick picks return a request ID.
Register `bay.ui.onResult(({id, value}) => { ... })` before opening a prompt to receive
the decision in a later event. Shortcuts bind a declared command to a granted chord
such as `ctrl-alt-shift-k`. The final key must be a lowercase ASCII letter.

Live tab viewports can show the active tab or every pane in the current split. A web surface
uses a sandboxed frame with an exact HTTPS origin covered by an `embed` grant. HTTP loopback
origins are excluded. Keep these surfaces on the root outside lists, with at most three per view.
