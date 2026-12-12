//! The meeting alert (components/activity/MeetingAlert.tsx): a card in the front window as a meeting is about to
//! start, beside the calendar favorite (or the page's top right corner), with Join, Open All and Join, or View Event.
//! A system notification while the app is in the background is not shown.

use bay_runtime::meetings::{self, Participant};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, deferred, div,
    prelude::FluentBuilder, px,
};

use super::preview::{now_color, overlapping_avatars, small_button, title_of};
use crate::CalendarWindow;
use bay_host::HostExt;

/// The alert's width (MEETING_ALERT_WIDTH).
const WIDTH: f32 = 300.;

/// The alert, when one is due and this is the front window. `sidebar_left`: the shown sidebar's left edge, if shown.
pub fn render<W: CalendarWindow>(
    view: &W,
    theme: &Theme,
    sidebar_left: Option<f32>,
    sidebar_width: f32,
    right: bool,
    viewport_width: f32,
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    let event = super::with(|cal| cal.alert.clone())?;
    let (now, calendar_tab, calendar_name) = {
        let b = bay_host::host(cx).store(cx);
        if b.ui.focused_window_id.as_deref() != Some(view.window_id()) {
            return None;
        }
        let tab = b
            .view_tab_ids(view.window_id(), None)
            .into_iter()
            .find(|id| b.tabs.get(id).is_some_and(super::is_calendar_favorite));
        let name = super::with(|cal| {
            cal.calendars
                .iter()
                .find(|c| c.id == event.calendar_id)
                .map(|c| c.title.clone())
        });
        (b.now(), tab, name)
    };
    let inset = bay_widgets::layout::SIDEBAR_INSET;
    let anchor = sidebar_left
        .zip(calendar_tab.as_ref())
        .and_then(|(left, tab)| Some((left, view.row_top(&format!("t:{tab}"), cx)?)));
    let (left, top) = match anchor {
        Some((left, row)) => (
            if right {
                (left + inset - 8. - WIDTH).max(8.)
            } else {
                left + sidebar_width - inset + 8.
            },
            (row - 4.).max(8.),
        ),
        None => {
            let page_right = viewport_width
                - if right && sidebar_left.is_some() {
                    sidebar_width
                } else {
                    0.
                };
            ((page_right - WIDTH - 14.).max(8.), 52.)
        }
    };
    let link = meetings::join_link(&event);
    let related = meetings::related_links(&event);
    let running = event.start <= now;
    let people: Vec<&Participant> = event.attendees.iter().filter(|a| !a.me).collect();
    let who = meetings::attendees_label(&event);
    let when = if running {
        "Now".to_owned()
    } else {
        meetings::relative_time(event.start, now)
    };
    let dismiss = {
        let event = event.clone();
        move |_: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
            cx.stop_propagation();
            super::dismiss(&event, cx);
        }
    };
    let join = |open_all: bool| {
        let (host, window, event) = (
            bay_host::host(cx),
            view.window_id().to_owned(),
            event.clone(),
        );
        move |_: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
            cx.stop_propagation();
            super::join(host.as_ref(), Some(window.clone()), &event, open_all, cx);
        }
    };
    let main_button = match (&link, &calendar_tab) {
        (Some((_, provider)), _) => Some(
            small_button(
                "alert-join",
                meetings::join_title(Some(*provider)),
                Some("video.fill"),
                true,
                30.,
                theme,
            )
            .on_mouse_down(MouseButton::Left, join(false))
            .into_any_element(),
        ),
        (None, Some(tab)) => {
            let (host, window, tab, event) = (
                bay_host::host(cx),
                view.window_id().to_owned(),
                tab.clone(),
                event.clone(),
            );
            Some(
                small_button(
                    "alert-view",
                    "View Event",
                    Some("calendar"),
                    false,
                    30.,
                    theme,
                )
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let (tab, window) = (tab.clone(), window.clone());
                    host.edit(cx, move |b| b.activate(&tab, Some(&window)));
                    super::dismiss(&event, cx);
                })
                .into_any_element(),
            )
        }
        (None, None) => None,
    };
    let open_all = (link.is_some() && !related.is_empty()).then(|| {
        let count = if related.len() == 1 {
            "1 link".to_owned()
        } else {
            format!("{} links", related.len())
        };
        div()
            .id("alert-open-all-tip")
            .tooltip(bay_widgets::tooltip(format!(
                "Opens {count} from the invitation, then joins"
            )))
            .child(
                small_button(
                    "alert-open-all",
                    "Open All and Join",
                    Some("square.stack"),
                    false,
                    30.,
                    theme,
                )
                .on_mouse_down(MouseButton::Left, join(true)),
            )
    });
    let card = div()
        .id("meeting-alert")
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(WIDTH))
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .rounded(px(14.))
        .bg(color(&theme.panel))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
            offset: gpui::point(px(0.), px(8.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        }])
        .line_height(gpui::relative(1.2))
        .occlude()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .size(px(8.))
                        .flex_none()
                        .rounded(px(2.5))
                        .bg(color(&event.color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(color(if running {
                                    now_color(theme)
                                } else {
                                    &theme.text_secondary
                                }))
                                .child(SharedString::from(when)),
                        )
                        .when_some(calendar_name, |d, name| {
                            d.child(
                                div()
                                    .text_color(color(&theme.text_secondary))
                                    .child(SharedString::from(format!("\u{a0}· {name}"))),
                            )
                        }),
                )
                .child(
                    div()
                        .id("alert-ignore")
                        .mr(px(-4.))
                        .mt(px(-2.))
                        .size(px(20.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|d| d.bg(color(&theme.toolbar_hover)))
                        .active(|d| d.bg(color(&theme.toolbar_pressed)))
                        .tooltip(bay_widgets::tooltip("Ignore"))
                        .on_mouse_down(MouseButton::Left, dismiss)
                        .child(
                            Icon::new("xmark")
                                .size(9.)
                                .weight(600)
                                .color(color(&theme.icon)),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(18.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .line_clamp(2)
                        .child(SharedString::from(title_of(&event))),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(meetings::time_range(&event))),
                ),
        )
        .when(!people.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(overlapping_avatars(&people, 20., theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(if who.is_empty() {
                                meetings::guests_label(&event)
                            } else {
                                who
                            })),
                    ),
            )
        })
        .child(
            div()
                .mt(px(2.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(main_button)
                .children(open_all),
        );
    let reduced = bay_new_tab::motion::reduced(cx);
    let card = card.with_animation(
        SharedString::from(format!("meeting-alert-{}", event.occurrence)),
        Animation::new(std::time::Duration::from_millis(if reduced {
            1
        } else {
            650
        })),
        move |card, t| {
            let spring = bay_runtime::motion::SpringRun::new(
                bay_runtime::motion::Spring::bouncy(14., 6.),
                0.,
                1.,
                0.,
            );
            let shown = if reduced || t == 1. {
                1.
            } else {
                spring.value(f64::from(t) * 0.65) as f32
            };
            card.opacity(shown.clamp(0., 1.))
                .scale(0.97 + shown * 0.03)
                .mt(px(-10. * (1. - shown)))
        },
    );
    Some(deferred(card).with_priority(2).into_any_element())
}
