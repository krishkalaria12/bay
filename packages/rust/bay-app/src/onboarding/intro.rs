//! The intro's timed icon, wordmark and tagline over the shared PowerUp shader (Intro.tsx).

use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::Duration;

use bay_widgets::Icon;
use gpui::{
    AnimationExt, AnyElement, Context, InteractiveElement, IntoElement, NativeView, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, px,
};
use serde_json::json;

use super::{Colors, OnboardingView, ui};

pub(super) const END: Duration = Duration::from_millis(4280);

pub(super) struct Intro {
    id: String,
    native: Option<NativeView>,
    started: bool,
    muted: bool,
}

impl Intro {
    pub fn new(session: u64) -> Self {
        let muted = super::read_saved()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .is_some_and(|s| s["introMusicMuted"] == true);
        Self {
            id: format!("onboarding-intro-{session}"),
            native: None,
            started: false,
            muted,
        }
    }
}

impl Drop for Intro {
    fn drop(&mut self) {
        bay_engine::macos::swift::call("onboarding.introStop", &json!({"id": self.id}), |_| {});
    }
}

fn cue(time: f32, start: f32, duration: f32) -> f32 {
    let t = ((time - start) / duration).clamp(0., 1.);
    1. - (1. - t).powi(3)
}

pub(super) fn render(
    view: &mut OnboardingView,
    colors: &Colors,
    window: &mut Window,
    cx: &mut Context<OnboardingView>,
) -> AnyElement {
    let Some(intro) = view.intro.as_mut() else {
        return div().into_any_element();
    };
    if !intro.started {
        intro.started = true;
        let result = bay_engine::macos::swift::ask(
            "onboarding.intro",
            &json!({"id": intro.id, "muted": intro.muted}),
        );
        if let Some(pointer) = result["pointer"]
            .as_u64()
            .and_then(|n| NonNull::new(n as *mut c_void))
        {
            // SAFETY: the service owns this unattached NSView until introStop; GPUI retains it while attached.
            intro.native = unsafe { NativeView::new(pointer, window, cx) }.ok();
        }
    }
    let native = intro.native.clone();
    let muted = intro.muted;
    let title = colors.title;
    div()
        .id("onboarding-intro")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .bg(colors.card)
        .children(native.map(|native| div().absolute().top_0().left_0().size_full().child(native)))
        .child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(18.))
                .child(
                    div()
                        .child(img(crate::import::app_icon()).size(px(96.)))
                        .with_animation("intro-icon", gpui::Animation::new(END), |d, t| {
                            let a = cue(t * 4.28, 0.25, 0.6);
                            d.opacity(a).scale(0.6 + a * 0.4)
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .children("Bay".chars().enumerate().map(move |(i, letter)| {
                            div()
                                .text_size(px(54.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(title)
                                .child(letter.to_string())
                                .with_animation(
                                    ("intro-letter", i),
                                    gpui::Animation::new(END),
                                    move |d, t| {
                                        let a = cue(t * 4.28, 1.15 + i as f32 * 0.055, 0.52);
                                        d.opacity(a).mt(px((1. - a) * 14.))
                                    },
                                )
                        })),
                )
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(gpui::FontWeight::LIGHT)
                        .text_color(colors.subtitle)
                        .child("Your new home on the internet")
                        .with_animation("intro-tagline", gpui::Animation::new(END), |d, t| {
                            d.opacity(cue(t * 4.28, 1.93, 0.6))
                        }),
                ),
        )
        .child(
            div().absolute().left(px(28.)).bottom(px(28.)).child(
                ui::secondary_button(
                    colors,
                    "intro-mute",
                    if muted {
                        "Unmute intro music"
                    } else {
                        "Mute intro music"
                    },
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(intro) = &mut this.intro {
                        intro.muted = !intro.muted;
                        super::save(json!({"introMusicMuted": intro.muted}));
                        bay_engine::macos::swift::ask(
                            "onboarding.mute",
                            &json!({"muted": intro.muted}),
                        );
                        cx.notify();
                    }
                }))
                .child(
                    Icon::new(if muted {
                        "speaker.slash.fill"
                    } else {
                        "speaker.wave.3.fill"
                    })
                    .size(13.)
                    .color(colors.title),
                ),
            ),
        )
        .child(
            div().absolute().right(px(28.)).bottom(px(28.)).child(
                ui::secondary_button(colors, "intro-skip", "Skip", false)
                    .on_click(cx.listener(|this, _, _, cx| this.finish_intro(cx))),
            ),
        )
        .with_animation("intro-exit", gpui::Animation::new(END), |d, t| {
            d.opacity(1. - cue(t * 4.28, 3.63, 0.65))
        })
        .into_any_element()
}
