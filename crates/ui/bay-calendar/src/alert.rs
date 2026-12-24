//! The meeting alert (components/activity/MeetingAlert.tsx): a card in the front window as a meeting is about to
//! start, beside the calendar favorite (or the page's top right corner), with Join, Open All and Join, or View Event.
//! A system notification while the app is in the background is not shown.

use bay_runtime::meetings::{self, Participant};
use bay_theme::Theme;
use bay_theme::design::{TextRole, space};
use bay_widgets::color;
use bay_widgets::ui::{
    Button, ButtonKind, IconButton, IconButtonSize, Popover, Side, SurfaceRole, color_dot,
    solid_look, text,
};
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement, SharedString, Styled, Window, deferred,
    div, prelude::FluentBuilder, px,
};

use super::preview::{overlapping_avatars, title_of};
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
    let look = solid_look(SurfaceRole::Popover, theme);
    let r = &look.roles;
    let dismiss = {
        let event = event.clone();
        move |cx: &mut App| super::dismiss(&event, cx)
    };
    let join = |open_all: bool| {
        let (host, window, event) = (
            bay_host::host(cx),
            view.window_id().to_owned(),
            event.clone(),
        );
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            super::join(host.as_ref(), Some(window.clone()), &event, open_all, cx);
        }
    };
    let main_button = match (&link, &calendar_tab) {
        (Some((_, provider)), _) => Some(
            Button::new("alert-join", meetings::join_title(Some(*provider)), r)
                .kind(ButtonKind::Main)
                .icon("video.fill")
                .on_click(join(false)),
        ),
        (None, Some(tab)) => {
            let (host, window, tab, event) = (
                bay_host::host(cx),
                view.window_id().to_owned(),
                tab.clone(),
                event.clone(),
            );
            Some(
                Button::new("alert-view", "View Event", r)
                    .icon("calendar")
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let (tab, window) = (tab.clone(), window.clone());
                        host.edit(cx, move |b| b.activate(&tab, Some(&window)));
                        super::dismiss(&event, cx);
                    }),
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
        Button::new("alert-open-all", "Open All and Join", r)
            .icon("square.stack")
            .tip(format!("Opens {count} from the invitation, then joins"))
            .on_click(join(true))
    });
    let title = title_of(&event);
    let ignore = IconButton::new("alert-ignore", "xmark", "Ignore", r)
        .size(IconButtonSize::Small)
        .on_click({
            let dismiss = dismiss.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                dismiss(cx);
            }
        });
    let heading =
        div()
            .flex()
            .items_center()
            .gap(px(space::LABEL))
            .child(color_dot(vec![color(&event.color)], space::SMALL, r))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(text(
                        TextRole::Support,
                        if running { r.problem } else { r.text_second },
                        when,
                    ))
                    .children(calendar_name.map(|name| {
                        text(TextRole::Support, r.text_second, format!("\u{a0}· {name}"))
                    })),
            )
            .child(ignore);
    let words = div()
        .flex()
        .flex_col()
        .gap(px(space::HAIR))
        .child(text(TextRole::PanelTitle, r.text, title.clone()).line_clamp(2))
        .child(text(
            TextRole::Support,
            r.text_second,
            meetings::time_range(&event),
        ));
    let body = div()
        .p(px(space::ROW))
        .flex()
        .flex_col()
        .gap(px(space::SMALL))
        .child(heading)
        .child(words)
        .when(!people.is_empty(), |d| {
            let who = if who.is_empty() {
                meetings::guests_label(&event)
            } else {
                who
            };
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(overlapping_avatars(&people, 20., r))
                    .child(
                        text(TextRole::Support, r.text_second, who)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    ),
            )
        })
        .children(main_button)
        .children(open_all);
    // Named for its meeting, so the next one's alert opens as its own.
    let id = SharedString::from(format!("meeting-alert-{}", event.occurrence));
    let card = Popover::new(
        id,
        format!("Meeting alert: {title}"),
        &look,
        Side::Left(left),
        top,
    )
    .width(WIDTH)
    .on_escape(move |_, cx| dismiss(cx))
    .child(body);
    Some(deferred(card).with_priority(2).into_any_element())
}
