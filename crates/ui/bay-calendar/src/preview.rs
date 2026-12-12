//! A calendar favorite's card on hover (components/activity/CalendarPreview.tsx): today's agenda, a Join on a meeting
//! about to start, and a way to connect the calendar; and the favorite's countdown badge (NextMeetingBadge.tsx).

use bay_runtime::meetings::{self, CalendarEvent, Participant};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, HighlightStyle, InteractiveElement,
    InteractiveText, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, StyledText, div, prelude::FluentBuilder, px, relative,
};

use super::Access;
use crate::CalendarWindow;
use bay_host::HostExt;

/// The card's width (CalendarPreview's HoverSurface).
pub const WIDTH: f32 = 300.;
/// Its padding (HoverSurface).
pub const PAD: f32 = 12.;

/// The red of a meeting on now (useLiveColors' now).
pub(super) fn now_color(theme: &Theme) -> &'static str {
    if theme.dark { "#E5534B" } else { "#D1242F" }
}

/// Whether the hovered tab shows the calendar's card: a calendar favorite, with the preview on (useIsCalendarTab).
pub fn shows(tab_id: &str, cx: &gpui::App) -> bool {
    if !bay_platform::capabilities::CURRENT.system_calendar {
        return false;
    }
    bay_host::host(cx)
        .store(cx)
        .tabs
        .get(tab_id)
        .is_some_and(super::is_calendar_favorite)
        && super::settings().show_preview
}

/// A small button (LiveItemCard's SmallButton): the primary one filled with the text's colour.
pub(super) fn small_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    icon: Option<&'static str>,
    primary: bool,
    height: f32,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let fg = color(if primary {
        if theme.dark { "#000000" } else { "#FFFFFF" }
    } else {
        &theme.text_primary
    });
    div()
        .id(id.into())
        .h(px(height))
        .px(px(9.))
        .rounded(px(if height > 26. { 9. } else { 7. }))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .when(primary, |d| {
            d.bg(color(&theme.text_primary))
                .hover(|d| d.opacity(0.85))
                .active(|d| d.opacity(0.85))
        })
        .when(!primary, |d| {
            d.bg(color(&theme.url_pill))
                .hover(|d| d.bg(color(&theme.toolbar_hover)))
                .active(|d| d.bg(color(&theme.toolbar_pressed)))
        })
        .when_some(icon, |d, icon| {
            d.child(Icon::new(icon).size(10.5).weight(600).color(fg))
        })
        .child(
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(fg)
                .child(SharedString::from(title.to_owned())),
        )
}

/// A round avatar with the person's initials (Avatar).
fn avatar(name: &str, size: f32, theme: &Theme) -> gpui::Div {
    div()
        .size(px(size))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(color(if theme.dark { "#4A4A4F" } else { "#D5D5DA" }))
        .text_size(px(size * 0.42))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_primary))
        .child(SharedString::from(meetings::initials(name)))
}

/// Up to three avatars over each other, and how many more (OverlappingAvatars).
pub(super) fn overlapping_avatars(people: &[&Participant], size: f32, theme: &Theme) -> AnyElement {
    let more = people.len().saturating_sub(3);
    div()
        .flex()
        .flex_none()
        .items_center()
        .children(people.iter().take(3).enumerate().map(|(i, p)| {
            let name = if p.name.is_empty() { &p.email } else { &p.name };
            div()
                .when(i > 0, |d| d.ml(px(-size * 0.35)))
                .rounded_full()
                .border(px(1.5))
                .border_color(color(&theme.panel))
                .child(avatar(name, size, theme))
        }))
        .when(more > 0, |d| {
            d.child(
                div()
                    .ml(px(3.))
                    .text_size(px(10.5))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(format!("+{more}"))),
            )
        })
        .into_any_element()
}

/// The card's body.
pub fn card<W: CalendarWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<W>,
) -> AnyElement {
    let now = bay_host::host(cx).store(cx).now();
    let (access, last_fetch, loading, events) =
        super::with(|cal| (cal.access, cal.last_fetch, cal.loading, cal.events.clone()));
    let connected = access.connected();
    let agenda = meetings::agenda(&events, now);
    let refresh = connected.then(|| {
        div()
            .id("calendar-refresh")
            .mr(px(-6.))
            .my(px(-4.))
            .size(px(22.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .hover(|d| d.bg(color(&theme.toolbar_hover)))
            .active(|d| d.bg(color(&theme.toolbar_pressed)))
            .tooltip(bay_widgets::tooltip("Refresh"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0., |d| d.as_millis() as f64);
                super::refresh(now, cx);
            })
            .child(
                Icon::new("arrow.clockwise")
                    .map(|icon| {
                        if loading {
                            icon.spinning_for(std::time::Duration::from_millis(900))
                        } else {
                            icon
                        }
                    })
                    .size(10.)
                    .weight(600)
                    .color(color(&theme.icon)),
            )
    });
    let header = div()
        .mt(px(-2.))
        .mb(px(8.))
        .flex()
        .items_center()
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_primary))
                .child("Today"),
        )
        .child(
            div()
                .ml(px(6.))
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(super::short_date(now))),
        )
        .child(div().flex_1())
        .children(refresh);
    let empty = |text: &'static str| {
        div()
            .py(px(6.))
            .text_size(px(12.5))
            .text_color(color(&theme.text_secondary))
            .child(text)
            .into_any_element()
    };
    let body = if !connected {
        sign_in(access, theme)
    } else if loading && last_fetch.is_none() {
        empty("Loading events")
    } else if agenda.today == 0 {
        empty("No events today")
    } else if agenda.all_day.is_empty() && agenda.timed.is_empty() {
        empty("No more events today")
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(agenda.all_day.iter().map(|e| all_day_row(e, theme)))
            .children(
                agenda
                    .timed
                    .iter()
                    .enumerate()
                    .map(|(i, e)| event_row(view, theme, tab_id, e, i, now, cx)),
            )
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .line_height(relative(1.2))
        .child(header)
        .child(body)
        .into_any_element()
}

/// Not connected (SignIn): the link that asks for access, or where to allow it.
fn sign_in(access: Access, theme: &Theme) -> AnyElement {
    let text = div()
        .py(px(4.))
        .text_size(px(12.5))
        .line_height(px(17.))
        .text_color(color(&theme.text_secondary));
    if access.denied() {
        return text
            .child("Allow Bay in System Settings › Privacy & Security › Calendars to see your meetings here.")
            .into_any_element();
    }
    let link = "Connect your calendar";
    let full = format!("{link} to see your meetings here and get alerts before they start.");
    let styled = StyledText::new(full).with_highlights([(
        0..link.len(),
        HighlightStyle {
            color: Some(color(&theme.accent).into()),
            ..Default::default()
        },
    )]);
    text.child(
        InteractiveText::new("calendar-connect", styled)
            .on_click(std::iter::once(0..link.len()).collect(), |_, _, cx| {
                super::connect(cx)
            }),
    )
    .into_any_element()
}

fn all_day_row(event: &CalendarEvent, theme: &Theme) -> AnyElement {
    div()
        .h(px(22.))
        .px(px(4.))
        .flex()
        .items_center()
        .gap(px(7.))
        .child(
            div()
                .size(px(7.))
                .flex_none()
                .rounded(px(2.))
                .bg(color(&event.color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(16.))
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(bay_widgets::fade_text(title_of(event))),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(11.))
                .text_color(color(&theme.text_tertiary))
                .child("All day"),
        )
        .into_any_element()
}

/// An event's title, or "Untitled event".
pub fn title_of(event: &CalendarEvent) -> String {
    if event.title.is_empty() {
        "Untitled event".into()
    } else {
        event.title.clone()
    }
}

/// A timed event (EventRow): its colour, title, times and when; the others invited, or Join when it can be joined.
/// A click shows the calendar's tab.
fn event_row<W: CalendarWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    event: &CalendarEvent,
    index: usize,
    now: f64,
    cx: &mut Context<W>,
) -> AnyElement {
    let running = event.start <= now;
    let link = meetings::join_link(event);
    let joinable = meetings::joinable_now(event, now);
    let others: Vec<&Participant> = event.attendees.iter().filter(|a| !a.me).collect();
    let when = if running {
        "Now".to_owned()
    } else {
        meetings::relative_time(event.start, now)
    };
    let (host, window, tab) = (
        bay_host::host(cx),
        view.window_id().to_owned(),
        tab_id.to_owned(),
    );
    let join = joinable.then(|| {
        let (host, window, event) = (
            bay_host::host(cx),
            view.window_id().to_owned(),
            event.clone(),
        );
        div()
            .id(("calendar-join-tip", index))
            .tooltip(bay_widgets::tooltip(meetings::join_title(
                link.as_ref().map(|(_, p)| *p),
            )))
            .child(
                small_button(
                    ("calendar-join", index),
                    "Join",
                    Some("video.fill"),
                    true,
                    24.,
                    theme,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_hover(cx);
                        super::join(host.as_ref(), Some(window.clone()), &event, false, cx);
                    }),
                ),
            )
    });
    div()
        .id(("calendar-event", index))
        .py(px(6.))
        .px(px(4.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .hover(|d| d.bg(color(&theme.row_hover)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.dismiss_hover(cx);
                let (tab, window) = (tab.clone(), window.clone());
                host.edit(cx, move |b| b.activate(&tab, Some(&window)));
            }),
        )
        .child(
            div()
                .w(px(3.))
                .flex_none()
                .self_stretch()
                .rounded(px(1.5))
                .bg(color(&event.color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .h(px(17.))
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(&theme.text_primary))
                        .child(bay_widgets::fade_text(title_of(event))),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(meetings::time_range(event)))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .when(running, |d| d.text_color(color(now_color(theme))))
                                .child(SharedString::from(format!("\u{a0}· {when}"))),
                        ),
                ),
        )
        .when(!others.is_empty() && !joinable, |d| {
            d.child(overlapping_avatars(&others, 18., theme))
        })
        .children(join)
        .into_any_element()
}

/// The countdown badge under a calendar favorite (NextMeetingBadge): red with "Now" while a meeting is on.
pub fn badge(text: String, theme: &Theme) -> AnyElement {
    let animation = SharedString::from(format!("calendar-badge-{text}"));
    let live = text == "Now";
    let (fill, glyph) = match (live, theme.dark) {
        (true, _) => (now_color(theme), "#FFFFFF"),
        (false, true) => ("rgba(255,255,255,0.9)", "#1B1618"),
        (false, false) => ("rgba(0,0,0,0.75)", "#FFFFFF"),
    };
    div()
        .absolute()
        .bottom(px(-5.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .id("next-meeting")
                .h(px(14.))
                .min_w(px(22.))
                .px(px(4.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .bg(color(fill))
                .border(px(1.))
                .border_color(color(if theme.dark {
                    "rgba(0,0,0,0.35)"
                } else {
                    "rgba(255,255,255,0.8)"
                }))
                .text_size(px(9.))
                .line_height(px(11.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(color(glyph))
                .child(SharedString::from(text)),
        )
        .with_animation(
            animation,
            Animation::new(std::time::Duration::from_millis(650)),
            |badge, t| {
                let spring = bay_runtime::motion::SpringRun::new(
                    bay_runtime::motion::Spring::bouncy(16., 10.),
                    0.,
                    1.,
                    0.,
                );
                let shown = spring.value(f64::from(t) * 0.65) as f32;
                badge.opacity(shown.clamp(0., 1.)).scale(0.5 + shown * 0.5)
            },
        )
        .into_any_element()
}
