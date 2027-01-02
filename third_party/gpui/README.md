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

On macOS a window draws as input arrives instead of at its display link's next frame: trackpad scrolls, keys, mouse
buttons, wheel ticks and pointer moves, at most once a refresh. What a key or click animates then follows the display's
refreshes, and the window goes back to the display link once it has been quiet for a quarter of a second. Until then it
has a third drawable, so that a frame needn't wait for the display to let go of one. `BAY_GPUI_GESTURE_PRESENT=scroll`
leaves drawing on input to trackpad scrolls and `=0` turns it off. `BAY_GPUI_LATENCY_LOG=<file>` logs how long each input
took to reach the screen, and `scripts/gpui/bench-frames.mjs` measures it from the window server's own frames.

Native views move in the same refresh as what GPUI draws around them. They move with a Core Animation commit, and a
display link's frame shows a refresh after one, so there they wait for the link's next update; a frame drawn on input is
presented in the transaction that moves them. Frames that move one, and those of a large motion
(`Window::request_steady_animation_frame`), start right after a refresh, which leaves the GPU time to finish before the
views move.

On a display with one refresh rate, fast input no longer keeps presenting frames that haven't changed; macOS is
the only platform that reports it.

Fixes to upstream's own code, each its own commit with a test, that upstream could take: a foreground journal records
again once it's enabled again, Tab reaches past a handle that is in the tab order twice, a key held down is one keyboard
click, pasting rich text moves on from a format with no text in it, and a window that went idle without parking its
drawables wakes at the next frame request.

Each `Cargo.toml` is the published crate's normalized manifest with its examples, tests, benchmarks and
dev-dependencies left out and `publish = false`; the `test-support` and `bench-support` features stay, empty, because
published crates name them. Source files are the published crate's, with Bay's changes; upstream's tests, examples,
benchmarks and test fonts are removed.

To see Bay's changes to a crate, diff its `src` against the published one (`cargo download` or
`https://crates.io/api/v1/crates/<crate>/0.3.0/download`, a gzipped tarball).
