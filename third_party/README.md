# Third-party code Bay changes

Crates Bay carries with its own changes, swapped in by `[patch.crates-io]` in the root `Cargo.toml`. They are path
dependencies, not workspace members, so the workspace's fmt, clippy and tests leave them alone.

## gpui

GPUI 0.3.0's crates that Bay changes: see `gpui/README.md`.

## adblock

Brave's [adblock-rust](https://github.com/brave/adblock-rust) 0.13.5 from crates.io (MPL-2.0, `adblock/LICENSE`). One
change: `Engine::deserialize_shared` reads a serialized engine's rules in place instead of copying them to the heap, so
a mapped `engine.dat` costs no dirty memory. It asks the owner for its bytes once, so the ones it checked are the ones it
reads. It's confined to `src/flatbuffers/unsafe_tools.rs`, `src/engine.rs` and `HEADER_PREFIX_LENGTH`'s visibility in
`src/data_format/mod.rs`.

To update: take the new version's crate, reapply that change, and drop `.cargo-ok`, `.cargo_vcs_info.json`,
`.gitattributes`, `Cargo.toml.orig`, `Cargo.lock` and `rust-toolchain.toml`.
