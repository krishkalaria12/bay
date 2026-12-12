# Plugin declarations

Include [index.d.ts](index.d.ts) in a TypeScript project for manifest types and the desktop `bay`
global. See [building a plugin](../../docs/plugins/build.md) for a complete example.

Edit `contract.json` to change capabilities and the manifest format. Edit `runtime.d.ts` for the
JavaScript API signatures. Run `python3 packages/plugin-sdk/generate.py` to generate these files.

- `manifest.schema.json` helps editors validate both manifest versions.
- `index.d.ts` exports capability requests, available privileged methods, manifests and runtime types.
- `host-methods.json` maps privileged methods to scopes and indicates desktop availability.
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
