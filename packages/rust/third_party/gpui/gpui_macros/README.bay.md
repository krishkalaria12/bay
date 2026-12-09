Vendored from zed-industries/zed a3ce8d5e88e35697b2ba1cf9cb3c6816089b8281, crates/gpui_macros, under Apache-2.0.

The workspace dependencies are explicit here, as in the adjacent GPUI crates. Doc comment normalization uses `strip_prefix(...).unwrap_or(...)` in place of unstable `trim_prefix` so the pinned Rust 1.100.0 toolchain compiles it. No macro behavior changes.
