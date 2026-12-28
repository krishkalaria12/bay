//! Shrinks a hidden window's drawables so their memory goes back to the system.
//!
//! A `CAMetalLayer` keeps a pool of full-window drawables. Changing its
//! `drawableSize` releases the pooled drawables of the old size, while the one
//! on screen stays the layer's contents until the next frame replaces it. So a
//! hidden window parks at a tiny drawable size and keeps showing its last frame,
//! and it gets its full size back before drawing again.

use super::renderer::{self, Renderer};
use gpui::{DevicePixels, Size, size};

/// The drawable size of a window that is not visible.
pub(super) const PARKED_DRAWABLE_SIZE: Size<DevicePixels> = size(DevicePixels(1), DevicePixels(1));

const PARK_DRAWABLES_ENV: &str = "ARDIA_GPUI_PARK_DRAWABLES";

/// Remembers the full drawable size of a parked window.
#[derive(Debug)]
pub(super) struct DrawableParking {
    enabled: bool,
    full_size: Option<Size<DevicePixels>>,
    link_stopped: bool,
}

impl Default for DrawableParking {
    fn default() -> Self {
        Self {
            enabled: true,
            full_size: None,
            link_stopped: false,
        }
    }
}

impl DrawableParking {
    /// Parking is on unless `ARDIA_GPUI_PARK_DRAWABLES=0`.
    pub(super) fn from_env() -> Self {
        Self {
            enabled: std::env::var(PARK_DRAWABLES_ENV).map_or(true, |value| value != "0"),
            ..Self::default()
        }
    }

    pub(super) fn is_parked(&self) -> bool {
        self.full_size.is_some()
    }

    /// Notes whether the display link was stopped because the window went idle.
    pub(super) fn set_link_stopped(&mut self, stopped: bool) {
        self.link_stopped = stopped;
    }

    /// Whether a frame request must start the display link again: it stops for an idle window even when the
    /// drawables don't park.
    pub(super) fn needs_wake(&self) -> bool {
        self.link_stopped || self.is_parked()
    }

    /// Parks a layer whose drawables are `current`. Returns the size to give
    /// the layer, or `None` when it is already parked or has nothing to free.
    pub(super) fn park(&mut self, current: Size<DevicePixels>) -> Option<Size<DevicePixels>> {
        if !self.enabled || self.is_parked() || area(current) <= area(PARKED_DRAWABLE_SIZE) {
            return None;
        }
        self.full_size = Some(current);
        Some(PARKED_DRAWABLE_SIZE)
    }

    /// Ends parking. Returns the size to give the layer back, if it was parked.
    pub(super) fn unpark(&mut self) -> Option<Size<DevicePixels>> {
        self.full_size.take()
    }

    /// Takes a new drawable size. Returns the size to give the layer now: a
    /// parked layer keeps its tiny size and restores to `new_size` instead.
    pub(super) fn resize(&mut self, new_size: Size<DevicePixels>) -> Option<Size<DevicePixels>> {
        match &mut self.full_size {
            Some(full_size) => {
                *full_size = new_size;
                None
            }
            None => Some(new_size),
        }
    }
}

/// Parks `renderer`'s layer and lets the shared instance buffers shrink back
/// to their starting size; the next large frame grows them again.
pub(super) fn park_layer(
    parking: &mut DrawableParking,
    renderer: &mut Renderer,
    instance_buffer_pool: &renderer::Context,
) {
    let Some(layer) = renderer.layer() else {
        return;
    };
    let current = layer.drawableSize();
    let current = size(
        DevicePixels(current.width.round() as i32),
        DevicePixels(current.height.round() as i32),
    );
    if let Some(parked_size) = parking.park(current) {
        renderer.update_drawable_size(parked_size);
        *instance_buffer_pool.lock() = renderer::InstanceBufferPool::default();
    }
}

/// Gives a parked layer its full drawable size back. Returns whether it was
/// parked.
pub(super) fn unpark_layer(parking: &mut DrawableParking, renderer: &mut Renderer) -> bool {
    match parking.unpark() {
        Some(full_size) => {
            renderer.update_drawable_size(full_size);
            true
        }
        None => false,
    }
}

fn area(size: Size<DevicePixels>) -> i64 {
    i64::from(size.width.0.max(0)) * i64::from(size.height.0.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_window_wakes_whether_or_not_it_parked() {
        let full = size(DevicePixels(800), DevicePixels(600));
        for enabled in [true, false] {
            let mut parking = DrawableParking {
                enabled,
                ..Default::default()
            };
            assert!(!parking.needs_wake());
            parking.set_link_stopped(true);
            assert_eq!(parking.park(full).is_some(), enabled);
            assert!(parking.needs_wake());
            parking.unpark();
            parking.set_link_stopped(false);
            assert!(!parking.needs_wake());
        }
    }
}
