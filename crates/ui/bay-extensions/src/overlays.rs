//! What extensions show over the window (components/extensions/ExtensionOverlays.tsx): the action popup under its
//! button, the install dialog and Pin Extensions.

use bay_runtime::extensions::{self as model, POPUP_MIN_SIZE};
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, Roles, TextRole, corner, motion, space};
use bay_widgets::Icon;
use bay_widgets::ui::{
    Button, ButtonKind, Checkbox, MenuRow, Modal, Question, SurfaceRole, ink, shadow, solid_look,
    text,
};
use gpui::{AnimationExt, AnyElement, App, SharedString, Window, div, prelude::*, px};

use super::{InstallStatus, state};

const POPUP_RADIUS: f32 = corner::CARD;
const DIALOG_WIDTH: f32 = 400.;

/// The window's popup and dialogs, over everything else in it.
pub fn render(
    window_id: &str,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let Some(s) = state(cx) else {
        return out;
    };
    let popup = s.popup.clone().filter(|p| p.window_id == window_id);
    let install = s.install.clone().filter(|r| r.window_id == window_id);
    let pin = s.pin_dialog.as_deref() == Some(window_id);
    let key = format!("popup:{}", window_id);
    match popup {
        Some(popup) => {
            if let Some(native) =
                super::page_view(&key, &popup.url, &popup.page_profile, "popup", window, cx)
            {
                window.set_native_view_corner_radius(&native, px(POPUP_RADIUS - 0.5));
                out.push(action_popup(theme, &popup, native, window, cx));
            }
        }
        None => super::drop_page(&key, cx),
    }
    if let Some(request) = install {
        out.push(install_dialog(theme, &request));
    }
    if pin {
        out.push(pin_dialog(window_id, theme, cx));
    }
    out
}

// MARK: Action popup

fn action_popup(
    theme: &Theme,
    popup: &super::Popup,
    native: gpui::NativeView,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let viewport = window.viewport_size();
    let size = popup.size.unwrap_or(POPUP_MIN_SIZE);
    let frame = model::popup_geometry(
        popup.anchor,
        size,
        (f32::from(viewport.width), f32::from(viewport.height)),
    );
    let shown = popup.size.is_some();
    let r = theme.roles(Ground::Panel);
    let card = div()
        .id("extension-popup")
        .absolute()
        .left(px(frame.left))
        .top(px(frame.top))
        .w(px(frame.width))
        .h(px(frame.height))
        .rounded(px(POPUP_RADIUS))
        .bg(ink(r.panel))
        .shadow(shadow(Depth::Floating, r.dark))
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
                .border_color(ink(r.panel_edge)),
        );
    let card = if shown && !bay_widgets::motion::reduced(cx) {
        card.with_animation(
            SharedString::from(format!("extension-popup-in:{}", popup.url)),
            gpui::Animation::new(std::time::Duration::from_secs_f64(motion::SWITCH))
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

/// The install dialog in Settings (InstallDialogHost).
pub fn settings_dialog(theme: &Theme, cx: &App) -> Option<AnyElement> {
    state(cx)?
        .install
        .as_ref()
        .filter(|r| r.window_id == super::SETTINGS_WINDOW)
        .map(|r| install_dialog(theme, r))
}

/// The install dialog: the extension, what it can do, and Add or Cancel.
fn install_dialog(theme: &Theme, request: &super::InstallRequest) -> AnyElement {
    let look = &solid_look(SurfaceRole::Dialog, theme);
    let r = &look.roles;
    let kind = request.prompt.as_ref().map(|(_, kind)| kind.as_str());
    let (heading, action) = model::install_words(kind, &request.name);
    let busy = request.status == InstallStatus::Installing;
    let failed = request.status == InstallStatus::Error;
    let cancel = |title: &'static str| {
        Button::new("extension-install-cancel", title, r)
            .on_click(|_, _, cx| super::cancel_install(cx))
    };
    let heading = if failed {
        "Couldn’t add the extension".into()
    } else {
        heading
    };
    let mut question = Question::new(heading.clone(), look);
    if failed {
        question = question
            .message(request.error.clone().unwrap_or_default())
            .answer(cancel("Close"));
    } else {
        if let Some(icon) = request.icon.as_deref().and_then(super::icon) {
            question = question.icon(gpui::img(icon).size(px(space::WIDE)));
        }
        question = if request.warnings.is_empty() {
            question.message("This extension requires no special permissions.")
        } else {
            question.detail(warnings(r, &request.warnings))
        };
        if request.unpacked {
            let from = model::middle_ellipsis(&format!("Loaded from {}", request.path), 100);
            question = question.detail(text(TextRole::Support, r.text_second, from).line_clamp(2));
        }
        question = question.answer(cancel("Cancel").disabled(busy)).answer(
            Button::new("extension-install-add", action, r)
                .kind(ButtonKind::Main)
                .busy(busy)
                .on_click(|_, _, cx| super::confirm_install(cx)),
        );
    }
    Modal::new("extension-install", heading, look, DIALOG_WIDTH)
        .on_dismiss(move |_, cx| {
            if !busy {
                super::cancel_install(cx);
            }
        })
        .child(question)
        .into_any_element()
}

/// What an extension will be able to do.
fn warnings(r: &Roles, warnings: &[String]) -> AnyElement {
    let line = |mark: &'static str, words: String| {
        div()
            .flex()
            .gap(px(space::LABEL))
            .child(text(TextRole::Body, r.text_second, mark))
            .child(
                text(TextRole::Body, r.text_second, words)
                    .flex_1()
                    .min_w_0(),
            )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(space::LABEL))
        .child(text(TextRole::Body, r.text, "It can:"))
        .child(
            div()
                .id("extension-warnings")
                .max_h(px(180.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(space::TIGHT))
                .children(warnings.iter().map(|w| line("•", w.clone()))),
        )
        .into_any_element()
}

/// Pin Extensions: each extension the window shows, pinned or not.
fn pin_dialog(window_id: &str, theme: &Theme, cx: &mut App) -> AnyElement {
    let look = &solid_look(SurfaceRole::Dialog, theme);
    let r = &look.roles;
    let b = bay_host::host(cx).store(cx);
    let profile = model::extension_profile(b, Some(window_id));
    let list = super::window_extensions(cx, b, window_id);
    let detail = if list.is_empty() {
        text(
            TextRole::Body,
            r.text_second,
            "No extensions are turned on.",
        )
        .into_any_element()
    } else {
        div()
            .id("pin-extensions")
            .max_h(px(300.))
            .overflow_y_scroll()
            .children(list.iter().map(|ext| {
                let (p, id, pinned) = (profile.clone(), ext.id.clone(), ext.pinned);
                let icon = ext
                    .action_icon
                    .as_ref()
                    .filter(|i| !i.is_empty())
                    .unwrap_or(&ext.icon);
                div()
                    .h(px(MenuRow::HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(match super::icon(icon) {
                        Some(image) => gpui::img(image)
                            .size(px(space::BLOCK))
                            .flex_none()
                            .into_any_element(),
                        None => Icon::new("puzzlepiece.extension")
                            .size(TextRole::Body.size())
                            .color(ink(r.icon))
                            .into_any_element(),
                    })
                    .child(
                        Checkbox::new(
                            SharedString::from(format!("pin-row:{}", ext.id)),
                            ext.name.clone(),
                            pinned,
                            r,
                        )
                        .on_click(move |_, _, cx| super::set_pinned(&p, &id, !pinned, cx)),
                    )
            }))
            .into_any_element()
    };
    let title = "Pin extensions";
    Modal::new("pin-extensions-dialog", title, look, DIALOG_WIDTH)
        .on_dismiss(|_, cx| super::close_pin_dialog(cx))
        .child(
            Question::new(title, look)
                .message("Pinned extensions appear in the toolbar, next to the address.")
                .detail(detail)
                .answer(
                    Button::new("pin-extensions-done", "Done", r)
                        .kind(ButtonKind::Main)
                        .on_click(|_, _, cx| super::close_pin_dialog(cx)),
                ),
        )
        .into_any_element()
}
