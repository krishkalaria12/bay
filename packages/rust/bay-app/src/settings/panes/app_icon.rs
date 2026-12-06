//! Settings › Appearance › App Icon (components/settings/panes/Appearance.tsx AppIconPicker): the icons people can
//! pick (packages/desktop/ios/AppIcon.swift), kept in this app's defaults under NNAppIcon and shown in the Dock.

use std::sync::Arc;

use crate::platform::desktop;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, Image, ImageFormat, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::settings::SettingsWindow;
use crate::settings::controls::section_header;

const DEFAULTS_KEY: &str = "NNAppIcon";
/// The picture's side in a choice (APP_ICON_CHOICE_SIZE).
const CHOICE_SIZE: f32 = 56.;

/// The icons: id, name, artwork ("default" is the bundle's own, Paper).
const VARIANTS: [(&str, &str, &[u8]); 6] = [
    (
        "default",
        "Paper",
        include_bytes!(
            "../../../../../../apps/browser/macos/Bay-macOS/Assets.xcassets/AppIcon.appiconset/icon_512x512_1x.png"
        ),
    ),
    (
        "navy",
        "Navy",
        include_bytes!(
            "../../../../../../apps/browser/macos/Bay-macOS/Assets.xcassets/AppIconNavy.imageset/navy.png"
        ),
    ),
    (
        "coral",
        "Coral",
        include_bytes!(
            "../../../../../../apps/browser/macos/Bay-macOS/Assets.xcassets/AppIconCoral.imageset/coral.png"
        ),
    ),
    (
        "noir",
        "Noir",
        include_bytes!(
            "../../../../../../apps/browser/macos/Bay-macOS/Assets.xcassets/AppIconNoir.imageset/noir.png"
        ),
    ),
    (
        "cobalt",
        "Cobalt",
        include_bytes!(
            "../../../../../../apps/browser/macos/Bay-macOS/Assets.xcassets/AppIconCobalt.imageset/cobalt.png"
        ),
    ),
    (
        "bridge",
        "Bridge",
        include_bytes!(
            "../../../../../../apps/browser/macos/Bay-macOS/Assets.xcassets/AppIconBridge.imageset/bridge.png"
        ),
    ),
];

thread_local! {
    static PREVIEWS: Vec<Arc<Image>> =
        VARIANTS.iter().map(|(_, _, png)| Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec()))).collect();
}

/// The chosen icon's id ("default" when none or an unknown one is saved).
fn current() -> String {
    desktop::default_string(DEFAULTS_KEY)
        .filter(|id| VARIANTS.iter().any(|(v, ..)| v == id))
        .unwrap_or_else(|| "default".to_owned())
}

fn apply(id: &str) {
    let png = VARIANTS
        .iter()
        .find(|(v, ..)| *v == id && *v != "default")
        .map(|(_, _, png)| *png);
    desktop::set_app_icon(png);
}

/// Shows the chosen icon at launch (AppIcons.restore).
pub fn restore() {
    if !crate::platform::capabilities::CURRENT.app_icon {
        return;
    }
    let id = current();
    if id != "default" {
        apply(&id);
    }
}

/// The App Icon section: each icon with its name, the chosen one ringed.
pub(super) fn section(theme: &Theme, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let chosen = current();
    let choices = VARIANTS.iter().enumerate().map(|(i, (id, name, _))| {
        let selected = *id == chosen;
        let preview = PREVIEWS.with(|p| p[i].clone());
        let id = (*id).to_owned();
        let group = SharedString::from(format!("app-icon-{id}"));
        div()
            .id(group.clone())
            .group(group.clone())
            .w(px(72.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .role(gpui::Role::RadioButton)
            .aria_label(*name)
            .aria_toggled(if selected {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
            .tooltip(bay_widgets::tooltip(*name))
            .on_click(cx.listener(move |_, _, _, cx| {
                desktop::set_default_string(DEFAULTS_KEY, &id);
                apply(&id);
                crate::platform::services::call(
                    "integration.iconChanged",
                    &serde_json::json!({ "icon": id }),
                    |_| {},
                );
                cx.notify();
            }))
            .child(
                div()
                    .size(px(70.))
                    .rounded(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border(px(2.5))
                    .border_color(if selected {
                        color(form.accent)
                    } else {
                        gpui::transparent_black().into()
                    })
                    .when(!selected, |d| {
                        d.group_hover(group, move |d| d.bg(color(form.selected)))
                    })
                    .child(gpui::img(preview).size(px(CHOICE_SIZE))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(selected, |d| {
                        d.child(
                            div()
                                .size(px(13.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new("checkmark.circle.fill")
                                        .size(11.)
                                        .color(color(form.accent)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(if selected {
                                &theme.text_primary
                            } else {
                                &theme.text_secondary
                            }))
                            .child(SharedString::from(*name)),
                    ),
            )
            .into_any_element()
    });
    vec![
        section_header(
            theme,
            "App Icon",
            Some("Shown in the Dock and the app switcher. The Dock keeps it after you quit."),
        ),
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(6.))
            .gap_y(px(10.))
            .children(choices)
            .into_any_element(),
    ]
}
