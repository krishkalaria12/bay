//! Intro.tsx's icon spring, staggered wordmark and interrupted exit over the shared PowerUp shader.

use std::ffi::c_void;
use std::ptr::NonNull;

use bay_runtime::onboarding::intro as timing;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, NativeView, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, px,
};
use serde_json::{Value, json};

use super::{Colors, OnboardingView, tracked, ui};

pub(super) struct Intro {
    id: String,
    native: Option<NativeView>,
    started: bool,
    at: f64,
    skip: Option<(f64, f64)>,
    muted: bool,
}

impl Intro {
    pub fn new(session: u64) -> Self {
        let muted = super::read_saved()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .is_some_and(|s| s["introMusicMuted"] == true);
        Self {
            id: format!("onboarding-intro-{session}"),
            native: None,
            started: false,
            at: crate::motion::now(),
            skip: None,
            muted,
        }
    }

    pub fn describe(&self) -> Value {
        json!({"muted":self.muted,"skipping":self.skip.is_some(),"frame":timing::frame(crate::motion::now() - self.at, self.skip)})
    }
}

impl Drop for Intro {
    fn drop(&mut self) {
        crate::platform::services::call("onboarding.introStop", &json!({"id": self.id}), |_| {});
    }
}

pub(super) fn skip(view: &mut OnboardingView, cx: &mut Context<OnboardingView>) {
    let Some(intro) = &mut view.intro else {
        return;
    };
    if intro.skip.is_some() {
        return;
    }
    let elapsed = crate::motion::now() - intro.at;
    intro.skip = Some((elapsed, timing::frame(elapsed, None).exit));
    crate::platform::services::call("onboarding.introSkip", &json!({}), |_| {});
    cx.notify();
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
    let frame = timing::frame(crate::motion::now() - intro.at, intro.skip);
    if frame.done || cx.reduce_motion() {
        view.finish_intro(cx);
        return div().into_any_element();
    }
    window.request_animation_frame();
    if !intro.started {
        intro.started = true;
        let result = crate::platform::services::ask(
            "onboarding.intro",
            &json!({"id": intro.id, "muted": intro.muted, "dark":colors.dark}),
        );
        if let Some(pointer) = result["pointer"]
            .as_u64()
            .and_then(|n| NonNull::new(n as *mut c_void))
        {
            // SAFETY: the service owns this unattached NSView until introStop; GPUI retains it while attached.
            intro.native = unsafe { NativeView::new(pointer, window, cx) }.ok();
        }
    }
    // NativeView is opaque to GPUI's opacity; fade its native surface through the same frame value.
    crate::platform::services::call(
        "onboarding.introFrame",
        &json!({"id":intro.id,"opacity":frame.opacity,"dark":colors.dark}),
        |_| {},
    );
    let native = intro.native.clone();
    let muted = intro.muted;
    let label = if muted {
        "Unmute intro music"
    } else {
        "Mute intro music"
    };
    let title = colors.title;
    let hover = colors.outlined_hover;
    div()
        .id("onboarding-intro")
        .absolute()
        .inset_0()
        .occlude()
        .line_height(gpui::relative(1.2))
        .bg(color(if colors.dark { "#000000" } else { "#FEFFFF" }))
        .children(native.map(|native| div().absolute().inset_0().child(native)))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(18.))
                        .scale(frame.zoom as f32)
                        .child(
                            div()
                                .opacity((frame.icon / 0.4).clamp(0., 1.) as f32)
                                .scale((0.6 + frame.icon * 0.4) as f32)
                                .child(img(crate::import::app_icon()).size(px(96.))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .children("Bay".chars().enumerate().map(move |(i, letter)| {
                                    let p = frame.letters[i] as f32;
                                    div()
                                        .relative()
                                        .top(px((1. - p) * 14.))
                                        .opacity(p)
                                        .text_size(px(64.))
                                        .font_weight(gpui::FontWeight::EXTRA_LIGHT)
                                        .text_color(title)
                                        .child(tracked::label(&letter.to_string(), -1.5))
                                })),
                        )
                        .child(
                            div()
                                .relative()
                                .top(px((1. - frame.tagline as f32) * 6.))
                                .opacity(frame.tagline as f32)
                                .text_size(px(17.))
                                .font_weight(gpui::FontWeight::LIGHT)
                                .text_color(colors.subtitle)
                                .child("Your new home on the internet"),
                        ),
                ),
        )
        .child(
            div().absolute().left(px(28.)).bottom(px(28.)).child(
                div()
                    .id("intro-mute")
                    .size(px(36.))
                    .rounded_full()
                    .border(px(1.))
                    .border_color(colors.no_thanks_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |d| d.bg(hover))
                    .active(|d| d.scale(0.96))
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .tooltip(bay_widgets::tooltip(label))
                    .child(
                        Icon::new(if muted {
                            "speaker.slash.fill"
                        } else {
                            "speaker.wave.3.fill"
                        })
                        .size(13.)
                        .weight(500)
                        .color(colors.no_thanks_text),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(intro) = &mut this.intro {
                            intro.muted = !intro.muted;
                            super::save(json!({"introMusicMuted":intro.muted}));
                            crate::platform::services::ask(
                                "onboarding.mute",
                                &json!({"muted":intro.muted}),
                            );
                            cx.notify();
                        }
                    })),
            ),
        )
        .child(
            div().absolute().right(px(28.)).bottom(px(28.)).child(
                ui::secondary_button(colors, "intro-skip", "Skip", false)
                    .on_click(cx.listener(|this, _, _, cx| skip(this, cx))),
            ),
        )
        .opacity(frame.opacity as f32)
        .into_any_element()
}
