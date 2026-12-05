//! What extensions show over the window (components/extensions/ExtensionOverlays.tsx): the action popup under its
//! button, the install dialog and Pin Extensions.

use bay_runtime::extensions::{self as model, POPUP_MIN_SIZE};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnimationExt, AnyElement, App, Context, Div, Role, SharedString, Stateful, Window, div,
    prelude::*, px, rgba,
};

use super::{InstallStatus, state};
use crate::window::BrowserWindow;

const POPUP_RADIUS: f32 = 10.;

/// The window's popup and dialogs, over everything else in it.
pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let Some(s) = state(cx) else {
        return out;
    };
    let popup = s.popup.clone().filter(|p| p.window_id == view.id);
    let install = s.install.clone().filter(|r| r.window_id == view.id);
    let pin = s.pin_dialog.as_deref() == Some(view.id.as_str());
    let key = format!("popup:{}", view.id);
    match popup {
        Some(popup) => {
            if let Some(native) =
                super::page_view(&key, &popup.url, &popup.page_profile, "popup", window, cx)
            {
                window.set_native_view_corner_radius(&native, px(POPUP_RADIUS - 0.5));
                out.push(action_popup(theme, &popup, native, window));
            }
        }
        None => super::drop_page(&key, cx),
    }
    if let Some(request) = install {
        out.push(install_dialog(theme, &request));
    }
    if pin {
        out.push(pin_dialog(view, theme, cx));
    }
    out
}

// MARK: Action popup

fn action_popup(
    theme: &Theme,
    popup: &super::Popup,
    native: gpui::NativeView,
    window: &Window,
) -> AnyElement {
    let viewport = window.viewport_size();
    let size = popup.size.unwrap_or(POPUP_MIN_SIZE);
    let frame = model::popup_geometry(
        popup.anchor,
        size,
        (f32::from(viewport.width), f32::from(viewport.height)),
    );
    let shown = popup.size.is_some();
    let border = if theme.dark {
        rgba(0xffffff29)
    } else {
        rgba(0x00000024)
    };
    let card = div()
        .id("extension-popup")
        .absolute()
        .left(px(frame.left))
        .top(px(frame.top))
        .w(px(frame.width))
        .h(px(frame.height))
        .rounded(px(POPUP_RADIUS))
        .bg(color(&theme.panel))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.45 } else { 0.18 }),
            offset: gpui::point(px(0.), px(6.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        // Not shown until the page says its size, then it fades in from just above.
        .opacity(if shown { 1. } else { 0. })
        // The page is inside the half-point edge, so its viewport is the size it measured: a point more, and each
        // measure would grow it again.
        .p(px(0.5))
        .child(native)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(POPUP_RADIUS))
                .border(px(0.5))
                .border_color(border),
        );
    let card = if shown {
        card.with_animation(
            SharedString::from(format!("extension-popup-in:{}", popup.url)),
            gpui::Animation::new(std::time::Duration::from_millis(150))
                .with_easing(|t| 1. - (1. - t).powi(3)),
            |d, t| d.opacity(t).mt(px((1. - t) * -4.)),
        )
        .into_any_element()
    } else {
        card.into_any_element()
    };
    div()
        .absolute()
        .inset_0()
        .child(
            // A click outside closes it.
            div()
                .id("extension-popup-away")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| super::close_popup(cx)),
        )
        .child(card)
        .into_any_element()
}

// MARK: Dialogs

fn dialog_button(id: &'static str, title: &str, primary: bool, theme: &Theme) -> Stateful<Div> {
    let fill = match (primary, theme.dark) {
        (true, _) => color(&theme.go_button),
        (false, true) => rgba(0xffffff1a),
        (false, false) => rgba(0x0000000f),
    };
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(fill)
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if primary {
            color(&theme.go_button_text)
        } else {
            color(&theme.text_primary)
        })
        .role(Role::Button)
        .hover(|b| b.opacity(0.9))
        .active(|b| b.opacity(0.8))
        .child(SharedString::from(title.to_owned()))
}

/// A centred card over a dimmed window; a click on the dim dismisses it (when it may).
fn dialog(
    id: &'static str,
    theme: &Theme,
    on_dismiss: Option<fn(&mut App)>,
    body: Vec<AnyElement>,
) -> AnyElement {
    let dim = if theme.dark {
        rgba(0x00000059)
    } else {
        rgba(0x00000026)
    };
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .child(
            div()
                .id("extension-dialog-dim")
                .absolute()
                .inset_0()
                .bg(dim)
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    if let Some(dismiss) = on_dismiss {
                        dismiss(cx)
                    }
                }),
        )
        .child(
            div()
                .id("extension-dialog-card")
                .relative()
                .w(px(380.))
                .p(px(20.))
                .rounded(px(14.))
                .bg(color(&theme.panel))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
                    offset: gpui::point(px(0.), px(12.)),
                    blur_radius: px(30.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .line_height(gpui::relative(1.2))
                .flex()
                .flex_col()
                .children(body)
                .with_animation(
                    SharedString::from(format!("{id}-card")),
                    gpui::Animation::new(std::time::Duration::from_millis(170))
                        .with_easing(|t| 1. - (1. - t).powi(3)),
                    |d, t| d.scale(0.96 + 0.04 * t),
                ),
        )
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_millis(170))
                .with_easing(|t| 1. - (1. - t).powi(3)),
            |d, t| d.opacity(t),
        )
        .into_any_element()
}

fn title(theme: &Theme, text: String) -> Div {
    div()
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_primary))
        .child(SharedString::from(text))
}

fn line(theme: &Theme, text: String, size: f32, ink: &str) -> Div {
    let _ = theme;
    div()
        .text_size(px(size))
        .text_color(color(ink))
        .child(SharedString::from(text))
}

/// The install dialog in Settings (InstallDialogHost).
pub fn settings_dialog(theme: &Theme, cx: &App) -> Option<AnyElement> {
    state(cx)?
        .install
        .as_ref()
        .filter(|r| r.window_id == super::SETTINGS_WINDOW)
        .map(|r| install_dialog(theme, r))
}

/// The install dialog (InstallDialog): the extension, what it can do, and Add or Cancel.
fn install_dialog(theme: &Theme, request: &super::InstallRequest) -> AnyElement {
    let kind = request.prompt.as_ref().map(|(_, kind)| kind.as_str());
    let (heading, action) = model::install_words(kind, &request.name);
    let busy = request.status == InstallStatus::Installing;
    let mut body: Vec<AnyElement> = Vec::new();
    if request.status == InstallStatus::Error {
        body.push(title(theme, "Couldn't add the extension".into()).into_any_element());
        body.push(
            line(
                theme,
                request.error.clone().unwrap_or_default(),
                13.,
                &theme.text_secondary,
            )
            .mt(px(6.))
            .into_any_element(),
        );
    } else {
        let icon = request.icon.as_deref().and_then(super::icon);
        body.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .children(icon.map(|i| gpui::img(i).size(px(36.)).into_any_element()))
                .child(title(theme, heading).flex_1())
                .into_any_element(),
        );
        if request.warnings.is_empty() {
            body.push(
                line(
                    theme,
                    "This extension requires no special permissions.".into(),
                    13.,
                    &theme.text_secondary,
                )
                .mt(px(14.))
                .into_any_element(),
            );
        } else {
            body.push(
                line(theme, "It can:".into(), 13., &theme.text_primary)
                    .mt(px(14.))
                    .mb(px(6.))
                    .into_any_element(),
            );
            body.push(
                div()
                    .id("extension-warnings")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(request.warnings.iter().map(|w| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(7.))
                            .mb(px(4.))
                            .text_size(px(13.))
                            .text_color(color(&theme.text_secondary))
                            .child("•")
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(SharedString::from(w.clone())),
                            )
                    }))
                    .into_any_element(),
            );
        }
        if request.unpacked {
            body.push(
                line(
                    theme,
                    model::middle_ellipsis(&format!("Loaded from {}", request.path), 100),
                    11.,
                    &theme.text_tertiary,
                )
                .mt(px(10.))
                .line_clamp(2)
                .into_any_element(),
            );
        }
    }
    let buttons = if request.status == InstallStatus::Error {
        vec![
            dialog_button("extension-install-ok", "OK", true, theme)
                .on_click(|_, _, cx| super::cancel_install(cx))
                .into_any_element(),
        ]
    } else {
        vec![
            dialog_button("extension-install-cancel", "Cancel", false, theme)
                .on_click(|_, _, cx| super::cancel_install(cx))
                .into_any_element(),
            dialog_button(
                "extension-install-add",
                if busy { "Adding…" } else { action },
                true,
                theme,
            )
            .on_click(|_, _, cx| super::confirm_install(cx))
            .into_any_element(),
        ]
    };
    body.push(
        div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.))
            .mt(px(18.))
            .children(buttons)
            .into_any_element(),
    );
    dialog(
        "extension-install",
        theme,
        (!busy).then_some(super::cancel_install as fn(&mut App)),
        body,
    )
}

/// Pin Extensions (PinDialog): each extension the window shows, pinned or not.
fn pin_dialog(view: &BrowserWindow, theme: &Theme, cx: &mut Context<BrowserWindow>) -> AnyElement {
    let b = &view.shell.read(cx).store;
    let profile = model::extension_profile(b, Some(&view.id));
    let list = super::window_extensions(cx, b, &view.id);
    let mut body: Vec<AnyElement> = vec![
        title(theme, "Pin Extensions".into()).into_any_element(),
        line(
            theme,
            "Pinned extensions appear in the toolbar, next to the address.".into(),
            13.,
            &theme.text_secondary,
        )
        .mt(px(4.))
        .mb(px(12.))
        .into_any_element(),
    ];
    if list.is_empty() {
        body.push(
            line(
                theme,
                "No extensions are turned on.".into(),
                13.,
                &theme.text_tertiary,
            )
            .into_any_element(),
        );
    } else {
        body.push(
            div()
                .id("pin-extensions")
                .max_h(px(300.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(list.iter().map(|ext| {
                    let (p, id, pinned) = (profile.clone(), ext.id.clone(), ext.pinned);
                    let icon_url = ext
                        .action_icon
                        .clone()
                        .filter(|i| !i.is_empty())
                        .unwrap_or_else(|| ext.icon.clone());
                    div()
                        .id(SharedString::from(format!("pin-row:{}", ext.id)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.))
                        .py(px(6.))
                        .role(Role::CheckBox)
                        .aria_label(SharedString::from(ext.name.clone()))
                        .child(crate::pages::checkbox(
                            SharedString::from(format!("pin-check:{}", ext.id)),
                            pinned,
                            theme,
                        ))
                        .child(match super::icon(&icon_url) {
                            Some(image) => gpui::img(image).size(px(16.)).into_any_element(),
                            None => Icon::new("puzzlepiece.extension")
                                .size(14.)
                                .color(color(&theme.icon))
                                .into_any_element(),
                        })
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(13.))
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(ext.name.clone())),
                        )
                        .on_click(move |_, _, cx| super::set_pinned(&p, &id, !pinned, cx))
                }))
                .into_any_element(),
        );
    }
    body.push(
        div()
            .flex()
            .flex_row()
            .justify_end()
            .mt(px(16.))
            .child(
                dialog_button("pin-extensions-done", "Done", true, theme)
                    .on_click(|_, _, cx| super::close_pin_dialog(cx)),
            )
            .into_any_element(),
    );
    dialog(
        "pin-extensions-dialog",
        theme,
        Some(super::close_pin_dialog as fn(&mut App)),
        body,
    )
}
