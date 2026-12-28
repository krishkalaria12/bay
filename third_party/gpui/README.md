# Bay's GPUI forks

Bay uses GPUI 0.3.0 from crates.io (<https://github.com/zed-industries/gpui>, tag `v0.3.0`). The crates Bay changes
are forked here from their published 0.3.0 packages and swapped in by `[patch.crates-io]` in `../../Cargo.toml`:
`gpui`, `gpui_platform`, `gpui_platform_apple`, `gpui_platform_macos`, `gpui_platform_windows`, `gpui_platform_linux`,
`gpui_renderer_d3d11` and `gpui_renderer_wgpu`. Every other GPUI crate (`gpui_macros`, `gpui_util`, `gpui_scheduler`
and the rest) comes from crates.io unchanged. Keep each fork's version at 0.3.0: the published crates depend on one
another with `=0.3.0`.

What the forks add: native views drawn under GPUI and hit-tested with it, hosting in another app's windows and run
loop (the Chromium host on Windows and Linux, the attached NSApp on macOS), Liquid Glass and system materials (glass can
fade as real glass with the element it's on, have a color behind it, and be light or dark whatever the window is),
shadows kept outside the element that casts them, elements that fade with their children as one picture
(`group_opacity`, in all three renderers), a default font family for each window (`Window::set_font_family`), gestures,
input latency and frame timing, and Bay's image atlas and text changes.

On macOS, upstream's switch from CAMetalDisplayLink to CADisplayLink (#67486) and the display-link rebuild on show
(#67878) are reverted: Bay presents its frames from CAMetalDisplayLink's drawables.

Each `Cargo.toml` is the published crate's normalized manifest with its examples, tests, benchmarks and
dev-dependencies left out and `publish = false`; the `test-support` and `bench-support` features stay, empty, because
published crates name them. Source files are the published crate's, with Bay's changes; upstream's tests, examples,
benchmarks and test fonts are removed.

To see Bay's changes to a crate, diff its `src` against the published one (`cargo download` or
`https://crates.io/api/v1/crates/<crate>/0.3.0/download`, a gzipped tarball).
