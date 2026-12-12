# Plugin declarations

This is the Phase 1 contract, not an executable v2 SDK. Use manifest v1 for plugins that run in the current Bay.

Edit `contract.json`, then run `python3 packages/plugin-sdk/generate.py`. It produces:

- `manifest.schema.json`, editor assistance for both manifest versions
- `index.d.ts`, typed capability requests and the v2 access envelope
- `host-methods.json`, reserved host entries, all unavailable in Phase 1
- `denial-fixtures.json`, requests that every legacy entry point must refuse
- `crates/core/bay-plugins/src/capabilities_generated.rs`, shared typed declarations

Run `python3 packages/plugin-sdk/generate.py --check` to detect drift. `cargo xtask check` includes it. Generation
requires Python 3 and the repository's Rust toolchain for formatting. The Rust validator adds canonical origin,
path, size and contribution-reference checks. See [plugin documentation](../../docs/plugins.md) for approval,
recovery, transition and rollback behavior.
