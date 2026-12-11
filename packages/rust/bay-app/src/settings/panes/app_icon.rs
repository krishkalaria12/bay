//! Settings › Appearance › App Icon (components/settings/panes/Appearance.tsx AppIconPicker): the icons people can
//! pick, kept in this app's defaults under NNAppIcon and shown in the Dock, also after the app quits (the Dock tile
//! plug-in, packages/desktop/docktile, reads the same key and the bundle's AppIcon<Id>.png artwork).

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
use crate::settings::controls::centered;
use crate::settings::controls::section_header;
use crate::settings::controls::text_in;
use crate::settings::focus_ring::{Focus, toggled};

const DEFAULTS_KEY: &str = "NNAppIcon";
/// The picture's side in a choice (APP_ICON_CHOICE_SIZE).
const CHOICE_SIZE: f32 = 56.;

/// The icons: id, name, artwork ("default" is the bundle's own, Paper).
const VARIANTS: [(&str, &str, &[u8]); 6] = [
    (
        "default",
        "Paper",
        include_bytes!(
            "../../../../../../packaging/macos/Assets.xcassets/AppIcon.appiconset/icon_512x512_1x.png"
        ),
    ),
    (
        "navy",
        "Navy",
        include_bytes!(
            "../../../../../../packaging/macos/Assets.xcassets/AppIconNavy.imageset/navy.png"
        ),
    ),
    (
        "coral",
        "Coral",
        include_bytes!(
            "../../../../../../packaging/macos/Assets.xcassets/AppIconCoral.imageset/coral.png"
        ),
    ),
    (
        "noir",
        "Noir",
        include_bytes!(
            "../../../../../../packaging/macos/Assets.xcassets/AppIconNoir.imageset/noir.png"
        ),
    ),
    (
        "cobalt",
        "Cobalt",
        include_bytes!(
            "../../../../../../packaging/macos/Assets.xcassets/AppIconCobalt.imageset/cobalt.png"
        ),
    ),
    (
        "bridge",
        "Bridge",
        include_bytes!(
            "../../../../../../packaging/macos/Assets.xcassets/AppIconBridge.imageset/bridge.png"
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

/// Shows the chosen icon at launch.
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
            .aria_toggled(toggled(selected))
            .focus_ring(theme.dark)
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
                centered()
                    .size(px(70.))
                    .rounded(px(16.))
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
                            centered().size(px(13.)).flex_none().child(
                                Icon::new("checkmark.circle.fill")
                                    .size(11.)
                                    .color(color(form.accent)),
                            ),
                        )
                    })
                    .child(
                        text_in(
                            12.,
                            if selected {
                                &theme.text_primary
                            } else {
                                &theme.text_secondary
                            },
                        )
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
