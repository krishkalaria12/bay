# Vendored GPUI

`gpui`, `gpui_macos`, `gpui_platform`, `gpui_windows`, `gpui_linux` and `gpui_wgpu` from
<https://github.com/zed-industries/zed> at `a3ce8d5e88e35697b2ba1cf9cb3c6816089b8281`, with Bay's changes (Liquid
Glass, the Chromium host, attached NSApp) applied in place. Upstream's examples, benchmarks, tests and test-support
code are removed; the `test-support` and `bench-support` features stay, empty, because Zed's git crates name them.

To see Bay's changes, diff a crate against the same crate at that revision.
