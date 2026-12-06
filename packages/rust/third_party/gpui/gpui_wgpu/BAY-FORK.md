# Bay's GPUI WGPU fork

Source: `crates/gpui_wgpu` from <https://github.com/zed-industries/zed>, revision
`a3ce8d5e88e35697b2ba1cf9cb3c6816089b8281`. The Apache-2.0 license is preserved
in `LICENSE-APACHE`. The source was copied without changing the Cargo checkout.
Dependency versions, git revisions and platform backend features match that revision.
Workspace dependency declarations are expanded; `gpui` refers to Bay's sibling fork.
Three constant-size pixel loops use `as_chunks_mut::<4>()` for Rust 1.100 clippy,
preserving their complete-pixel iteration and remainder handling.

The upstream text tests and benchmark use three fonts. Their unchanged files live
in `test_fonts`, with Lilex's OFL and IBM Plex Sans's license beside them. Their
include paths point to these local fixtures. Tests additionally enable GPUI's
`test-support` feature to construct native-view IDs and hitboxes.

## Offscreen integration

`WgpuOffscreenRenderer::new()` creates the shared WGPU renderer with transparent
clear and premultiplied-alpha pipelines. Use its `sprite_atlas()` when preparing
GPUI sprite data. Pass a finished `Scene` and `Size<DevicePixels>` to
`render_rgba8_blocking`. The returned `OffscreenFrame` owns `rgba: Vec<u8>` and
reports `pixel_width: u32`, `pixel_height: u32`, and `stride_bytes: usize`.

Bytes are top-left row-major RGBA8, with premultiplied alpha and sRGB-encoded
color channels. Rows are tight, even when the GPU copy needs 256-byte padding.
Upload as premultiplied RGBA; do not unpremultiply or composite onto a background.
Each frame clears transparent. Size changes replace the target. Headless adapter
selection enables all compiled backends, including Metal and DX12; windowed adapter
selection is unchanged. Device-loss and
uncaptured-device-error reporting, adapter fallback, size limits and mapping errors
use the upstream headless renderer's paths. A lost device requires recreating the
renderer and preparing atlas resources again.

This is **blocking readback**. Rendering submits GPU work; readback waits for its
submission and buffer mapping before copying pixels into owned memory. The GPU
wait and mapping-result wait each have a 30-second timeout. There is no async
completion API. The host must schedule this work away from a latency-sensitive UI
pump if it needs nonblocking delivery. `WgpuHeadlessRenderer` remains available,
and its existing test/benchmark trait path retains opaque black clear.

The offscreen renderer produces one overlay texture. It does not own native pages
or their placement records. The host must read full placements from
`scene.attached_native_views()`, preserving every placement field, and convert
ScaledPixels to DIP once. Corner radii already include scene scaling; do not multiply
them by the page scale again. `scene.native_views` contains erase fragments and special
cutouts, and must not be used as the page-placement list.

## Native-view erasure

The renderer uploads bounds and content masks from `scene.native_views` and draws
them at `PrimitiveBatch::NativeViews` in the existing scene order. Both storage
buffer and texture instance transports implement this. The vertex shader clips
against the content mask. GPUI's scene already expands rounded cutouts into
rectangular fragments, matching the pinned Metal renderer's `SurfaceBounds` path.
The fragment shader returns zero RGBA with blending disabled. It ignores placement
opacity, including zero opacity, because the native page underneath owns that fade.
The pipeline retains the normal greater-depth test and disables depth writes,
protecting later opaque geometry already drawn by the opaque-quad prepass.

## Root manifest wiring

The root `packages/rust/Cargo.toml` must add this under its existing
`[patch."https://github.com/zed-industries/zed"]` table:

```toml
gpui_wgpu = { path = "third_party/gpui/gpui_wgpu" }
```

Consumers may use the matching direct path dependency. If a workspace dependency
is convenient, add this under `[workspace.dependencies]`:

```toml
gpui_wgpu = { path = "third_party/gpui/gpui_wgpu" }
```

No production feature flag is required. Regenerate the root lockfile after wiring.
To test this otherwise excluded vendor crate, temporarily add
`"third_party/gpui/gpui_wgpu"` to root workspace `members`, retain the git patch,
then run `cargo test -p gpui_wgpu --lib` and `cargo clippy -p gpui_wgpu --all-targets
-- -D warnings`. Keep the vendor excluded from normal workspace membership if
following Bay's existing convention. Native Windows/Linux execution is deferred.

## Validation

Validated with Rust 1.100.0 on an Apple M5 using the Metal adapter:

- `cargo test -p gpui_wgpu --lib`: 55 passed, no ignored tests. This includes
  seven offscreen GPU regressions, the native-view payload layout regression,
  all upstream text/headless tests, and Naga validation of all four shader variants.
- `cargo check -p gpui_wgpu --no-default-features --lib`: passed, proving the
  production API builds without optional image or test features.
- `cargo clippy -p gpui_wgpu --all-targets -- -D warnings`: passed.
- `rustfmt --edition 2024 --check` on this crate's sources and benchmark: passed.
- Repository `pnpm lint`, `pnpm typecheck`, and `pnpm slop`: passed.

The GPU regressions exercise Metal's storage-buffer transport. The texture
transport is covered by WGSL validation and payload layout checks, not a GLES
runtime test. Native Windows/Linux runtime validation and whole-workspace
integration checks remain with the host integration. No Windows/Linux execution
was performed for this fork change.
