//! Shared Chromium-owned window renderer, independent of native window systems.
use gpui::{DevicePixels, HostedFrame, HostedRenderer, PlatformAtlas, Scene, Size};
#[cfg(not(target_os = "macos"))]
use gpui_renderer_wgpu::WgpuOffscreenRenderer;
use std::sync::Arc;

/// The production transparent-overlay renderer used by `gpui::HostedWindow`.
/// Readback currently blocks on GPU completion; the host must account for this
/// baseline cost when scheduling frames on its UI sequence.
#[cfg(not(target_os = "macos"))]
pub struct WgpuHostedRenderer(WgpuOffscreenRenderer);

#[cfg(not(target_os = "macos"))]
impl WgpuHostedRenderer {
    /// Creates GPU resources without creating an OS window or display connection.
    pub fn new() -> gpui::Result<Self> {
        WgpuOffscreenRenderer::new().map(Self)
    }
}

#[cfg(not(target_os = "macos"))]
impl HostedRenderer for WgpuHostedRenderer {
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.sprite_atlas()
    }

    fn render(&mut self, scene: &Scene, size: Size<DevicePixels>) -> gpui::Result<HostedFrame> {
        let frame = self.0.render_rgba8_blocking(scene, size)?;
        Ok(HostedFrame {
            pixel_width: frame.pixel_width,
            pixel_height: frame.pixel_height,
            stride_bytes: frame.stride_bytes,
            rgba: frame.rgba,
        })
    }
}

/// Compile-time stand-in for `chromium-host-tests` on macOS so macOS builds never need `wgpu`/`naga`.
#[cfg(target_os = "macos")]
pub struct WgpuHostedRenderer;

#[cfg(target_os = "macos")]
impl WgpuHostedRenderer {
    pub fn new() -> gpui::Result<Self> {
        anyhow::bail!("WgpuHostedRenderer is only available on Windows and Linux")
    }
}

#[cfg(target_os = "macos")]
impl HostedRenderer for WgpuHostedRenderer {
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        unreachable!("WgpuHostedRenderer::new always fails on macOS")
    }

    fn render(&mut self, _scene: &Scene, _size: Size<DevicePixels>) -> gpui::Result<HostedFrame> {
        unreachable!("WgpuHostedRenderer::new always fails on macOS")
    }
}
