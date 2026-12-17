//! Intro.tsx's icon spring, staggered wordmark and interrupted exit over the PowerUp sweep. The sweep is drawn in
//! Rust on every desktop; the music is a Mac service, so elsewhere the intro plays silently without its mute button.

use std::rc::Rc;

use bay_runtime::onboarding::intro as timing;
use bay_widgets::power_up::{self, PowerUp, PowerUpImage};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::{Colors, OnboardingView, tracked, ui};

/// The intro's palette and pace.
const PALETTE: [&str; 6] = [
    "#0358F7", "#5092C7", "#E1E1FE", "#FFD400", "#FA3D1D", "#FD02F5",
];
const SPEED: f32 = 0.8;

/// Whether this desktop has the intro's music.
fn music() -> bool {
    bay_platform::capabilities::CURRENT.mac_integration
}

pub(super) struct Intro {
    id: String,
    sweep: Rc<PowerUp>,
    image: PowerUpImage,
    started: bool,
    at: f64,
    skip: Option<(f64, f64)>,
    muted: bool,
}

impl Intro {
    pub fn new(session: u64, muted: bool) -> Self {
        Self {
            id: format!("onboarding-intro-{session}"),
            sweep: Rc::new(PowerUp::new(&PALETTE, SPEED)),
            image: PowerUpImage::default(),
            started: false,
            at: bay_widgets::clock::now(),
            skip: None,
            muted,
        }
    }

    pub fn describe(&self) -> Value {
        json!({"muted":self.muted,"skipping":self.skip.is_some(),"frame":timing::frame(bay_widgets::clock::now() - self.at, self.skip)})
    }

    /// Frees the sweep's last frame; the intro is going.
    pub fn release(&self, cx: &mut App) {
        self.image.release(cx);
    }
}

impl Drop for Intro {
    fn drop(&mut self) {
        if music() {
            bay_platform::services::call("onboarding.introStop", &json!({"id": self.id}), |_| {});
        }
    }
}

pub(super) fn skip(view: &mut OnboardingView, cx: &mut Context<OnboardingView>) {
    let Some(intro) = &mut view.intro else {
        return;
    };
    if intro.skip.is_some() {
        return;
    }
    let elapsed = bay_widgets::clock::now() - intro.at;
    intro.skip = Some((elapsed, timing::frame(elapsed, None).exit));
    if music() {
        bay_platform::services::call("onboarding.introSkip", &json!({}), |_| {});
    }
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
    let elapsed = bay_widgets::clock::now() - intro.at;
    let frame = timing::frame(elapsed, intro.skip);
    if frame.done || cx.reduce_motion() {
        view.finish_intro(cx);
        return div().into_any_element();
    }
    window.request_animation_frame();
    if !intro.started {
        intro.started = true;
        if music() {
            bay_platform::services::call(
                "onboarding.intro",
                &json!({"id": intro.id, "muted": intro.muted}),
                |_| {},
            );
        }
    }
    let (background, strength) = if colors.dark {
        ("#000000", 0.9)
    } else {
        ("#FEFFFF", 0.6)
    };
    let sweep = power_up::power_up(
        intro.sweep.clone(),
        intro.image.clone(),
        elapsed as f32,
        background,
        strength,
    );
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
        .bg(color(background))
        .child(sweep)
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
                                .child(img(bay_import_ui::app_icon()).size(px(96.))),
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
        .when(music(), |d| {
            d.child(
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
                                super::save(
                                    this.host.data_dir(),
                                    json!({"introMusicMuted":intro.muted}),
                                );
                                bay_platform::services::ask(
                                    "onboarding.mute",
                                    &json!({"muted":intro.muted}),
                                );
                                cx.notify();
                            }
                        })),
                ),
            )
        })
        .child(
            div().absolute().right(px(28.)).bottom(px(28.)).child(
                ui::secondary_button(colors, "intro-skip", "Skip", false)
                    .on_click(cx.listener(|this, _, _, cx| skip(this, cx))),
            ),
        )
        .opacity(frame.opacity as f32)
        .into_any_element()
}
