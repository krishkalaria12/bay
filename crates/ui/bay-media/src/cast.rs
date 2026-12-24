//! Casting: Chrome's cast dialog for a tab as the app's picker over its page (CastPicker.tsx), and what the toolbar shows
//! of a page's captures and its profile's casts (Toolbar.tsx CaptureIndicator, ToolbarExtensions.tsx CastButton).

use bay_runtime::media::cast::CastSink;
use bay_runtime::media::{CAPTURE_RED, CAST_PICKER_WIDTH};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::ui::{
    Button, ButtonSize, MenuRow, Select, Side, Spinner, SurfaceLook, panel_heading, text,
};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{AnyElement, App, Context, MouseButton, SharedString, div, prelude::*, px};

use super::popover::{Kind, MediaPopover, Panel};
use crate::{Host, MediaWindow};

const LOCAL_NETWORK_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork";

/// The cast picker over a tab's page, while its dialog is open.
pub fn cast_picker<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    area: (f32, f32),
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    view.media_host()
        .media(cx)
        .state
        .casts
        .dialogs
        .get(tab_id)?;
    let kind = Kind::Cast {
        tab_id: tab_id.to_owned(),
    };
    Some(super::popover::show(view, kind, theme, area, false, cx))
}

pub fn panel(
    view: &MediaPopover,
    tab_id: &str,
    look: SurfaceLook,
    cx: &mut Context<MediaPopover>,
) -> Option<Panel> {
    let host = view.host.clone();
    let r = &look.roles;
    let (dialog, screen) = {
        let casts = &host.media(cx).state.casts;
        (
            casts.dialogs.get(tab_id)?.clone(),
            casts.casts_screen(tab_id),
        )
    };
    let words = |words: &'static str| {
        text(TextRole::Support, r.text_second, words)
            .flex_1()
            .min_w_0()
    };
    let available = dialog.available();
    let list = if dialog.permission_rejected {
        div()
            .p(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .child(words(
                "Bay needs Local Network access to find Cast devices.",
            ))
            .child(
                Button::new("cast-network", "Open Settings", r)
                    .name("Open Local Network Settings")
                    .size(ButtonSize::Small)
                    .on_click(|_, _, cx| cx.open_url(LOCAL_NETWORK_SETTINGS)),
            )
            .into_any_element()
    } else if available.is_empty() {
        div()
            .p(px(space::SMALL))
            .flex()
            .gap(px(space::SMALL))
            .child(Spinner::new(r.icon))
            .child(words(
                "Looking for devices… They need to be on the same Wi\u{2011}Fi network as this computer.",
            ))
            .into_any_element()
    } else {
        div()
            .id("cast-sinks")
            .max_h(px(280.))
            .overflow_y_scroll()
            .children(
                available
                    .iter()
                    .map(|sink| sink_row(&host, tab_id, sink, r)),
            )
            .into_any_element()
    };
    let title = SharedString::from(dialog.title(screen).to_owned());
    let sources = dialog
        .can_cast_screen()
        .then(|| sources_button(&host, tab_id, screen, r).into_any_element());
    let body = div()
        .p(px(space::LABEL))
        .child(panel_heading(r, title.clone(), sources))
        .child(list);
    Some(Panel {
        name: title,
        look,
        side: Side::Right(space::SMALL),
        top: space::HAIR,
        width: (CAST_PICKER_WIDTH as f32).min(view.area.0 - 2. * space::ROW),
        opening: format!("cast:{}", dialog.id),
        body: body.into_any_element(),
    })
}

/// Cast Tab or Cast Screen, for a device that can show either.
fn sources_button(host: &Host, tab_id: &str, screen: bool, r: &Roles) -> Select {
    let (host, tab) = (host.clone(), tab_id.to_owned());
    let titles = ["Cast Tab", "Cast Screen"];
    Select::new("cast-sources", "Source", titles[usize::from(screen)], r)
        .choices(titles.map(SharedString::from))
        .size(ButtonSize::Small)
        .on_click(move |_, window, cx| {
            let items = vec![
                MenuItem::action("tab", "Cast Tab").checked(!screen),
                MenuItem::action("screen", "Cast Screen").checked(screen),
            ];
            let Some(original_window) = host.store(cx).tabs.get(&tab).map(|t| t.window_id.clone())
            else {
                return;
            };
            let dialog = host.media(cx).state.casts.dialogs.get(&tab).map(|d| d.id);
            let (weak, tab) = (host.downgrade(), tab.clone());
            bay_platform::menus::show(window, items, cx, move |answer, cx| {
                let Ok(Some(choice)) = answer else { return };
                let Some(host) = weak() else { return };
                if !host
                    .store(cx)
                    .tabs
                    .get(&tab)
                    .is_some_and(|t| t.window_id == original_window)
                {
                    return;
                };
                if host.media(cx).state.casts.dialogs.get(&tab).map(|d| d.id) != dialog {
                    return;
                }
                host.change(cx, |host| {
                    host.media.state.casts.set_screen(&tab, choice == "screen");
                });
            });
        })
}

fn sink_row(host: &Host, tab_id: &str, sink: &CastSink, r: &Roles) -> AnyElement {
    let (active, busy) = (sink.active(), sink.busy());
    let press = |stop: bool| {
        let (host, tab, sink) = (host.clone(), tab_id.to_owned(), sink.id.clone());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            cx.stop_propagation();
            host.change(cx, |host| {
                super::cast_to(host, &tab, &sink, stop);
            });
        }
    };
    let failed = !sink.issue.is_empty();
    let note = if failed { &sink.issue } else { &sink.status };
    let id = SharedString::from(format!("cast-sink:{}", sink.id));
    let row = MenuRow::new(id, sink.name.clone(), r)
        .symbol(
            sink.symbol(),
            match (failed, active) {
                (true, _) => r.problem,
                (false, true) => r.accent,
                (false, false) => r.icon,
            },
        )
        .when(!note.is_empty(), |row| row.under(note.clone()));
    if busy {
        row.control(Spinner::new(r.icon)).into_any_element()
    } else if active {
        let stop = SharedString::from(format!("cast-stop:{}", sink.id));
        row.control(
            Button::new(stop, "Stop", r)
                .size(ButtonSize::Small)
                .on_click(press(true)),
        )
        .into_any_element()
    } else {
        row.on_click(press(false)).into_any_element()
    }
}

// MARK: The toolbar

fn mark(
    id: &'static str,
    symbol: &str,
    size: f32,
    tint: gpui::Rgba,
    tip: String,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .aria_label(SharedString::from(tip.clone()))
        .tooltip(bay_widgets::tooltip(tip))
        .child(Icon::new(symbol).size(size).color(tint))
}

/// The end of the address field: what the page captures, and the casts of the window's profile.
pub fn toolbar_marks(host: &Host, tab_id: &str, cx: &App) -> Option<AnyElement> {
    let a = host.media(cx).state.access.get(tab_id).copied()?;
    let capture = {
        let tip = format!("This page is using your {}", a.names());
        let (host, tab) = (host.clone(), tab_id.to_owned());
        mark("toolbar-capture", a.symbol(), 12., color(CAPTURE_RED), tip)
            .role(gpui::Role::Button)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                host.toggle_site_controls(&tab, cx);
            })
    };
    Some(
        div()
            .ml_auto()
            .pl(px(6.))
            .flex()
            .flex_none()
            .items_center()
            .child(capture)
            .into_any_element(),
    )
}

/// Whether the extensions row needs its Cast button (never scans for devices).
pub fn has_cast(host: &Host, window: &str, cx: &App) -> bool {
    !host
        .media(cx)
        .state
        .casts
        .routes_for(host.store(cx), window)
        .is_empty()
}

/// Active casts sit before plugin and extension buttons, as ToolbarExtensions does.
pub fn cast_button(host: &Host, window_id: &str, theme: &Theme, cx: &App) -> Option<AnyElement> {
    let routes = host
        .media(cx)
        .state
        .casts
        .routes_for(host.store(cx), window_id)
        .to_vec();
    if routes.is_empty() {
        return None;
    }
    let cast = {
        let tip = routes
            .iter()
            .map(|r| r.label())
            .collect::<Vec<_>>()
            .join("\n");
        let (toggle, window) = (host.clone(), window_id.to_owned());
        let (menu, menu_window) = (host.clone(), window_id.to_owned());
        let hover = color(&theme.toolbar_hover);
        mark(
            "toolbar-cast",
            "tv.and.mediabox.fill",
            14.,
            color(&theme.accent),
            tip,
        )
        .hover(move |d| d.bg(hover))
        .role(gpui::Role::Button)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle.change(cx, |host| {
                super::toggle_cast(host, Some(&window));
            });
        })
        .on_mouse_down(MouseButton::Right, move |_, origin, cx| {
            cx.stop_propagation();
            let profile = bay_runtime::media::cast::cast_profile(menu.store(cx), &menu_window);
            let (weak, window) = (menu.downgrade(), menu_window.clone());
            let mut items: Vec<MenuItem> = routes
                .iter()
                .map(|r| {
                    let title = format!("Stop Casting to {}", r.sink);
                    MenuItem::action(format!("stop:{}", r.id), title).symbol("stop.circle")
                })
                .collect();
            items.push(MenuItem::separator());
            items.push(MenuItem::action("open", "Cast…").symbol("tv.and.mediabox"));
            bay_platform::menus::show(origin, items, cx, move |answer, cx| {
                let Ok(Some(choice)) = answer else { return };
                let Some(host) = weak() else { return };
                if !host.store(cx).windows.contains_key(&window)
                    || bay_runtime::media::cast::cast_profile(host.store(cx), &window) != profile
                {
                    return;
                };
                host.change(cx, |host| match choice.strip_prefix("stop:") {
                    Some(route) => {
                        if host
                            .media
                            .state
                            .casts
                            .routes_for(host.store, &window)
                            .iter()
                            .any(|r| r.id == route)
                        {
                            super::stop_route(host, &window, route);
                        }
                    }
                    None => super::toggle_cast(host, Some(&window)),
                });
            });
        })
    };
    Some(
        div()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .child(cast)
            .into_any_element(),
    )
}
