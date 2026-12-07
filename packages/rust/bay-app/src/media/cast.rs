//! Casting: Chrome's cast dialog for a tab as the app's picker over its page (CastPicker.tsx), and what the toolbar shows
//! of a page's captures and its profile's casts (Toolbar.tsx CaptureIndicator, ToolbarExtensions.tsx CastButton).

use bay_runtime::media::cast::CastSink;
use bay_runtime::media::{CAPTURE_RED, CAST_PICKER_WIDTH};
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, MouseButton, SharedString, div, prelude::*, px,
    rgba,
};

use super::kit;
use super::popover::{Kind, MediaPopover, Panel};
use crate::app::Shell;
use crate::window::BrowserWindow;

const LOCAL_NETWORK_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork";

/// The cast picker over a tab's page, while its dialog is open.
pub fn cast_picker(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    area: (f32, f32),
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    view.shell.read(cx).media.state.casts.dialogs.get(tab_id)?;
    let kind = Kind::Cast {
        tab_id: tab_id.to_owned(),
    };
    Some(super::popover::show(view, kind, theme, area, false, cx))
}

pub fn panel(view: &MediaPopover, tab_id: &str, cx: &mut Context<MediaPopover>) -> Option<Panel> {
    let shell = view.shell.clone();
    let theme = view.theme.clone();
    let (dialog, screen) = {
        let casts = &shell.read(cx).media.state.casts;
        (
            casts.dialogs.get(tab_id)?.clone(),
            casts.casts_screen(tab_id),
        )
    };
    let width = (CAST_PICKER_WIDTH as f32).min(view.area.0 - 24.);
    let secondary = color(&theme.text_secondary);
    let available = dialog.available();
    let list = if dialog.permission_rejected {
        let accent = color(&theme.accent);
        div()
            .px(px(14.))
            .pt(px(12.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(15.))
                    .text_color(secondary)
                    .child("Bay needs Local Network access to find Cast devices."),
            )
            .child(
                div()
                    .id("cast-network")
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(accent)
                    .hover(|d| d.underline())
                    .role(gpui::Role::Link)
                    .child("Open Local Network Settings")
                    .on_click(|_, _, cx| cx.open_url(LOCAL_NETWORK_SETTINGS)),
            )
            .into_any_element()
    } else if available.is_empty() {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(4.))
            .child(crate::site::popover::activity_indicator(&theme, 14.))
            .child(div().flex_1().min_w_0().text_size(px(12.)).line_height(px(15.)).text_color(secondary).child(
                "Looking for devices… Cast devices need to be on the same Wi‑Fi network as this computer.",
            ))
            .into_any_element()
    } else {
        div()
            .id("cast-sinks")
            .max_h(px(280.))
            .mt(px(8.))
            .px(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .overflow_y_scroll()
            .children(
                available
                    .iter()
                    .map(|sink| sink_row(&shell, tab_id, sink, &theme)),
            )
            .into_any_element()
    };
    let (done_shell, done_tab) = (shell.clone(), tab_id.to_owned());
    let body = div()
        .pt(px(14.))
        .pb(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .px(px(14.))
                .child(
                    div()
                        .size(px(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new("tv.and.mediabox")
                                .size(14.)
                                .color(color(&theme.icon)),
                        ),
                )
                .child(
                    kit::line(dialog.title(screen).to_owned(), 13.)
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .when(dialog.can_cast_screen(), |d| {
                    d.child(sources_button(&shell, tab_id, screen, &theme))
                }),
        )
        .child(list)
        .child(div().flex().justify_end().px(px(14.)).mt(px(10.)).child(
            kit::prompt_button("cast-done", "Done", false, &theme).on_click(move |_, _, cx| {
                done_shell.update(cx, |shell, cx| {
                    super::close_cast(shell, &done_tab);
                    shell.changed(cx);
                });
            }),
        ));
    Some(Panel {
        left: view.area.0 - 8. - width,
        top: 4.,
        width,
        opening: format!("cast:{}", dialog.id),
        body: body.into_any_element(),
    })
}

/// Cast Tab or Cast Screen, for a device that can show either.
fn sources_button(
    shell: &Entity<Shell>,
    tab_id: &str,
    screen: bool,
    theme: &Theme,
) -> impl IntoElement + use<> {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    let secondary = color(&theme.text_secondary);
    let hover = color(&theme.toolbar_hover);
    div()
        .id("cast-sources")
        .h(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .rounded(px(6.))
        .text_size(px(12.))
        .line_height(px(15.))
        .text_color(secondary)
        .hover(move |d| d.bg(hover))
        .role(gpui::Role::Button)
        .tooltip(bay_widgets::tooltip("Source"))
        .child("Sources")
        .child(
            div()
                .size(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("chevron.down")
                        .size(8.)
                        .weight(600)
                        .color(secondary),
                ),
        )
        .on_click(move |_, window, cx| {
            let items = vec![
                MenuItem::action("tab", "Cast Tab").checked(!screen),
                MenuItem::action("screen", "Cast Screen").checked(screen),
            ];
            let Some(original_window) = shell
                .read(cx)
                .store
                .tabs
                .get(&tab)
                .map(|t| t.window_id.clone())
            else {
                return;
            };
            let dialog = shell
                .read(cx)
                .media
                .state
                .casts
                .dialogs
                .get(&tab)
                .map(|d| d.id);
            let (weak, tab) = (shell.downgrade(), tab.clone());
            crate::platform::menus::show(window, items, cx, move |answer, cx| {
                let Ok(Some(choice)) = answer else { return };
                let Some(shell) = weak.upgrade() else { return };
                if !shell
                    .read(cx)
                    .store
                    .tabs
                    .get(&tab)
                    .is_some_and(|t| t.window_id == original_window)
                {
                    return;
                };
                shell.update(cx, |shell, cx| {
                    if shell.media.state.casts.dialogs.get(&tab).map(|d| d.id) != dialog {
                        return;
                    };
                    shell.media.state.casts.set_screen(&tab, choice == "screen");
                    shell.changed(cx);
                });
            });
        })
}

fn sink_row(shell: &Entity<Shell>, tab_id: &str, sink: &CastSink, theme: &Theme) -> AnyElement {
    let (active, busy) = (sink.active(), sink.busy());
    let press = |stop: bool| {
        let (shell, tab, sink) = (shell.clone(), tab_id.to_owned(), sink.id.clone());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            cx.stop_propagation();
            shell.update(cx, |shell, cx| {
                super::cast_to(shell, &tab, &sink, stop);
                shell.changed(cx);
            });
        }
    };
    let issue = !sink.issue.is_empty();
    let note = if issue { &sink.issue } else { &sink.status };
    div()
        .id(SharedString::from(format!("cast-sink:{}", sink.id)))
        .min_h(px(42.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(5.))
        .rounded(px(8.))
        .when(!active, |d| d.hover(|d| d.bg(color(&theme.row_hover))))
        .when(!active && !busy, |d| d.on_click(press(false)))
        .child(
            div()
                .size(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .bg(if active {
                    color(&theme.accent)
                } else {
                    kit::quiet(theme.dark)
                })
                .child(Icon::new(sink.symbol()).size(13.).color(if active {
                    rgba(0xFFFFFFFF)
                } else {
                    color(&theme.icon)
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(kit::line(sink.name.clone(), 13.))
                .when(!note.is_empty(), |d| {
                    d.child(kit::line(note.clone(), 11.5).text_color(color(if issue {
                        CAPTURE_RED
                    } else {
                        &theme.text_secondary
                    })))
                }),
        )
        .when(busy, |d| {
            d.child(crate::site::popover::activity_indicator(theme, 16.))
        })
        .when(active, |d| {
            d.child(
                kit::prompt_button(format!("cast-stop:{}", sink.id), "Stop", false, theme)
                    .on_click(press(true)),
            )
        })
        .into_any_element()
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
pub fn toolbar_marks(
    shell: &Entity<Shell>,
    _window_id: &str,
    tab_id: &str,
    _theme: &Theme,
    cx: &App,
) -> Option<AnyElement> {
    let s = shell.read(cx);
    let a = s.media.state.access.get(tab_id).copied()?;
    let capture = {
        let tip = format!("This page is using your {}", a.names());
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        mark("toolbar-capture", a.symbol(), 12., color(CAPTURE_RED), tip)
            .role(gpui::Role::Button)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let controls = bay_runtime::site::Popover::SiteControls;
                crate::site::toggle(&shell, &tab, controls, cx);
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
pub fn has_cast(shell: &Entity<Shell>, window: &str, cx: &App) -> bool {
    !shell
        .read(cx)
        .media
        .state
        .casts
        .routes_for(&shell.read(cx).store, window)
        .is_empty()
}

/// Active casts sit before plugin and extension buttons, as ToolbarExtensions does.
pub fn cast_button(
    shell: &Entity<Shell>,
    window_id: &str,
    theme: &Theme,
    cx: &App,
) -> Option<AnyElement> {
    let routes = shell
        .read(cx)
        .media
        .state
        .casts
        .routes_for(&shell.read(cx).store, window_id)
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
        let (toggle, window) = (shell.clone(), window_id.to_owned());
        let (menu, menu_window) = (shell.clone(), window_id.to_owned());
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
            toggle.update(cx, |shell, cx| {
                super::toggle_cast(shell, Some(&window));
                shell.changed(cx);
            });
        })
        .on_mouse_down(MouseButton::Right, move |_, origin, cx| {
            cx.stop_propagation();
            let profile =
                bay_runtime::media::cast::cast_profile(&menu.read(cx).store, &menu_window);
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
            crate::platform::menus::show(origin, items, cx, move |answer, cx| {
                let Ok(Some(choice)) = answer else { return };
                let Some(shell) = weak.upgrade() else { return };
                if !shell.read(cx).store.windows.contains_key(&window)
                    || bay_runtime::media::cast::cast_profile(&shell.read(cx).store, &window)
                        != profile
                {
                    return;
                };
                shell.update(cx, |shell, cx| {
                    match choice.strip_prefix("stop:") {
                        Some(route) => {
                            if shell
                                .media
                                .state
                                .casts
                                .routes_for(&shell.store, &window)
                                .iter()
                                .any(|r| r.id == route)
                            {
                                super::stop_route(shell, route);
                            }
                        }
                        None => super::toggle_cast(shell, Some(&window)),
                    }
                    shell.changed(cx);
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
