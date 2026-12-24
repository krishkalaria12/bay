//! A calendar favorite's card on hover (components/activity/CalendarPreview.tsx): today's agenda, a Join on a meeting
//! about to start, and a way to connect the calendar; and the favorite's countdown badge (NextMeetingBadge.tsx).

use bay_runtime::meetings::{self, CalendarEvent, Participant};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, motion, over, space};
use bay_widgets::color;
use bay_widgets::tokens::sidebar_tokens;
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, ListRow, Spinner, color_dot, ink,
    text, typed,
};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::FluentBuilder, px,
};

use super::Access;
use crate::CalendarWindow;
use bay_host::HostExt;

/// The card's width (CalendarPreview's HoverSurface).
pub const WIDTH: f32 = 300.;
/// Its padding (HoverSurface).
pub const PAD: f32 = space::ROW;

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

/// A round avatar with the person's initials (Avatar). It's opaque, since others lie under it.
fn avatar(name: &str, size: f32, r: &Roles) -> gpui::Div {
    div()
        .size(px(size))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(ink(over(r.control_pressed, r.panel)))
        .text_size(px(size * 0.42))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(ink(r.text))
        .child(SharedString::from(meetings::initials(name)))
}

/// Up to three avatars over each other, and how many more (OverlappingAvatars).
pub(super) fn overlapping_avatars(people: &[&Participant], size: f32, r: &Roles) -> AnyElement {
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
                .border_color(ink(r.panel))
                .child(avatar(name, size, r))
        }))
        .when(more > 0, |d| {
            d.child(text(TextRole::Badge, r.text_second, format!("+{more}")).ml(px(space::TIGHT)))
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
    let r = &theme.roles(Ground::Panel);
    let refresh = connected.then(|| {
        div()
            .size(px(IconButtonSize::Small.side()))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| {
                if loading {
                    return d.child(Spinner::new(r.icon));
                }
                d.child(
                    IconButton::new("calendar-refresh", "arrow.clockwise", "Refresh", r)
                        .size(IconButtonSize::Small)
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                            super::refresh(super::wall_now(), cx);
                        }),
                )
            })
    });
    let header = div()
        .mb(px(space::LABEL))
        .min_h(px(IconButtonSize::Small.side()))
        .flex()
        .items_center()
        .gap(px(space::LABEL))
        .child(text(TextRole::Section, r.text, "Today"))
        .child(
            text(TextRole::Support, r.text_second, super::short_date(now))
                .flex_1()
                .min_w_0(),
        )
        .children(refresh);
    let empty = |words: &'static str| {
        text(TextRole::Support, r.text_second, words)
            .py(px(space::LABEL))
            .into_any_element()
    };
    let body = if !connected {
        sign_in(access, r)
    } else if loading && last_fetch.is_none() {
        empty("Loading events…")
    } else if agenda.today == 0 {
        empty("No events today")
    } else if agenda.all_day.is_empty() && agenda.timed.is_empty() {
        empty("No more events today")
    } else {
        // The rows' fill stands out of the text by their own padding.
        div()
            .mx(px(-space::SMALL))
            .flex()
            .flex_col()
            .gap(px(space::HAIR))
            .children(agenda.all_day.iter().map(|e| all_day_row(e, r)))
            .children(
                agenda
                    .timed
                    .iter()
                    .enumerate()
                    .map(|(i, e)| event_row(view, r, tab_id, e, i, now, cx)),
            )
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

/// Not connected (SignIn): the button that asks for access, or where to allow it.
fn sign_in(access: Access, r: &Roles) -> AnyElement {
    if access.denied() {
        return text(
            TextRole::Support,
            r.text_second,
            "Allow Bay in System Settings › Privacy & Security › Calendars to see your meetings here.",
        )
        .into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(space::ITEM))
        .child(text(
            TextRole::Support,
            r.text_second,
            "Connect your calendar to see your meetings here and get alerts before they start.",
        ))
        .child(
            Button::new("calendar-connect", "Connect Calendar…", r)
                .kind(ButtonKind::Main)
                .size(ButtonSize::Small)
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                    super::connect(cx);
                }),
        )
        .into_any_element()
}

fn all_day_row(event: &CalendarEvent, r: &Roles) -> AnyElement {
    div()
        .h(px(24.))
        .px(px(space::SMALL))
        .flex()
        .items_center()
        .gap(px(space::ITEM))
        .child(color_dot(vec![color(&event.color)], space::SMALL, r))
        .child(
            text(TextRole::Support, r.text_second, title_of(event))
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(text(TextRole::Badge, r.text_faint, "All day").flex_none())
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

/// A timed event (EventRow): its color, title, times and when; the others invited, or Join when it can be joined.
/// A click shows the calendar's tab.
fn event_row<W: CalendarWindow>(
    view: &W,
    r: &Roles,
    tab_id: &str,
    event: &CalendarEvent,
    index: usize,
    now: f64,
    cx: &mut Context<W>,
) -> AnyElement {
    let link = meetings::join_link(event);
    let joinable = meetings::joinable_now(event, now);
    let others: Vec<&Participant> = event.attendees.iter().filter(|a| !a.me).collect();
    let when = if event.start <= now {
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
        let (host, window, event) = (host.clone(), window.clone(), event.clone());
        let name = meetings::join_title(link.as_ref().map(|(_, p)| *p));
        Button::new(("calendar-join", index), "Join", r)
            .kind(ButtonKind::Main)
            .size(ButtonSize::Small)
            .icon("video.fill")
            .name(name)
            .tip(name)
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                this.dismiss_hover(cx);
                super::join(host.as_ref(), Some(window.clone()), &event, false, cx);
            }))
    });
    let title = title_of(event);
    let times = format!("{} · {when}", meetings::time_range(event));
    ListRow::new(("calendar-event", index), title.clone(), r)
        .name(format!("{title}, {times}"))
        .lead(
            div()
                .flex_none()
                .w(px(3.))
                .h(px(space::WIDE))
                .rounded_full()
                .bg(color(&event.color)),
        )
        .under(times)
        .when(!others.is_empty() && !joinable, |row| {
            row.control(overlapping_avatars(&others, 18., r))
        })
        .when_some(join, ListRow::control)
        .keep_controls(true)
        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            cx.stop_propagation();
            this.dismiss_hover(cx);
            let (tab, window) = (tab.clone(), window.clone());
            host.edit(cx, move |b| b.activate(&tab, Some(&window)));
        }))
        .into_any_element()
}

/// The countdown badge under a calendar favorite (NextMeetingBadge): red with "Now" while a meeting is on.
pub fn badge(text: String, theme: &Theme) -> AnyElement {
    const HEIGHT: f32 = 14.;
    let animation = SharedString::from(format!("calendar-badge-{text}"));
    let r = theme.roles(Ground::Window);
    let (fill, glyph) = if text == "Now" {
        (ink(r.destructive), ink(r.on_destructive))
    } else {
        let tokens = sidebar_tokens(theme.dark);
        (tokens.badge, tokens.badge_glyph)
    };
    div()
        .absolute()
        .bottom(px(-5.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            typed(div(), TextRole::Badge)
                .id("next-meeting")
                .h(px(HEIGHT))
                .min_w(px(22.))
                .px(px(space::TIGHT))
                .rounded(px(corner::CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .bg(fill)
                .border(px(1.))
                // The sidebar's own color cuts it out of the tile.
                .border_color(ink(r.ground[0]))
                .text_color(glyph)
                .child(SharedString::from(text)),
        )
        .with_animation(
            animation,
            Animation::new(std::time::Duration::from_secs_f64(motion::PANEL))
                .with_easing(gpui::ease_out_quint()),
            |badge, t| badge.opacity(t).scale(0.5 + t * 0.5),
        )
        .into_any_element()
}
