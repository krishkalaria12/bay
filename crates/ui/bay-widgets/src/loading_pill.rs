//! The loading indicator at the top center of a page without a toolbar.

use std::time::Duration;

use gpui::{Animation, AnimationExt, AnyElement, Rgba, div, prelude::*, px};

pub const HEIGHT: f32 = 3.;
pub const TURN: Duration = Duration::from_millis(560);

fn width(t: f32) -> f32 {
    30. + 34. * gpui::pulsating_between(0., 1.)(t)
}

// Linear interpolation stays within 0.05 pt of the GPUI curve even at 125% interface scale.
const STEPS: usize = 72;

pub fn widths(scale: f32) -> [f64; STEPS + 1] {
    std::array::from_fn(|i| f64::from(width(i as f32 / STEPS as f32) * scale))
}

/// GPUI also handles Reduce Motion here, holding the first frame of a repeating animation.
pub fn drawn(color: Rgba) -> AnyElement {
    div()
        .absolute()
        .top(px(HEIGHT))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .h(px(HEIGHT))
                .rounded(px(HEIGHT / 2.))
                .bg(color)
                .with_animation("load-glow", Animation::new(TURN).repeat(), |pill, t| {
                    pill.w(px(width(t)))
                }),
        )
        .into_any_element()
}

#[cfg(target_os = "macos")]
pub use macos::animate_on_page;

#[cfg(target_os = "macos")]
mod macos {
    use std::{ffi::c_void, ptr::NonNull};

    use gpui::{Rgba, Window};

    use super::{HEIGHT, TURN, widths};

    unsafe extern "C" {
        fn bay_loading_pill_new(
            page: *mut c_void,
            color: Rgba,
            widths: *const f64,
            count: usize,
            height: f64,
            seconds: f64,
        ) -> *mut c_void;
        fn bay_loading_pill_remove(layer: *mut c_void);
    }

    struct Pill {
        layer: NonNull<c_void>,
        color: Rgba,
        scale: f32,
    }

    impl Drop for Pill {
        fn drop(&mut self) {
            // SAFETY: The layer is retained by bay_loading_pill_new and only owned here on the UI thread.
            unsafe { bay_loading_pill_remove(self.layer.as_ptr()) };
        }
    }

    /// Animate on the page's backing layer without requesting window redraws. Returns false if
    /// the page has no backing layer. The first frame without this page's pill drops its layer.
    ///
    /// # Safety
    /// `page` must be a live NSView on the main thread. `token` must identify that page.
    pub unsafe fn animate_on_page(
        page: NonNull<c_void>,
        token: u64,
        color: Rgba,
        window: &mut Window,
    ) -> bool {
        window.with_global_id(("loading-pill", token).into(), |id, window| {
            window.with_element_state(id, |state: Option<Option<Pill>>, window| {
                let scale = window.interface_scale();
                let pill = state
                    .flatten()
                    .filter(|pill| pill.color == color && pill.scale == scale)
                    .or_else(|| {
                        let widths = widths(scale);
                        // SAFETY: The caller supplies a live NSView. The layer copies the widths.
                        let layer = NonNull::new(unsafe {
                            bay_loading_pill_new(
                                page.as_ptr(),
                                color,
                                widths.as_ptr(),
                                widths.len(),
                                f64::from(HEIGHT * scale),
                                TURN.as_secs_f64(),
                            )
                        })?;
                        Some(Pill {
                            layer,
                            color,
                            scale,
                        })
                    });
                (pill.is_some(), pill)
            })
        })
    }

    #[test]
    fn keyframes_follow_the_drawn_pulse() {
        use super::{STEPS, width};
        let scaled = widths(1.25);
        let widths = widths(1.);
        assert_eq!(scaled[STEPS / 4], 80.);
        assert_eq!(widths[0], 47.);
        assert_eq!(widths[STEPS / 4], 64.);
        assert_eq!(widths[3 * STEPS / 4], 30.);
        for (i, pair) in scaled.windows(2).enumerate() {
            for step in 0..=100 {
                let fraction = step as f64 / 100.;
                let t = (i as f64 + fraction) / STEPS as f64;
                let actual = pair[0] + fraction * (pair[1] - pair[0]);
                assert!((actual - f64::from(width(t as f32) * 1.25)).abs() < 0.05);
            }
        }
    }
}
