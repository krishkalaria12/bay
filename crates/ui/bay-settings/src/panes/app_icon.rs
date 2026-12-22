//! Settings › Appearance › App Icon (components/settings/panes/Appearance.tsx AppIconPicker): the icons people can
//! pick, kept in this app's defaults under NNAppIcon and shown in the Dock, also after the app quits (the Dock tile
//! plug-in, packages/desktop/docktile, reads the same key and the bundle's AppIcon<Id>.png artwork).

use super::choice_cards;
use crate::SettingsWindow;
use crate::controls::{centered, section_header};
use bay_platform::desktop;
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, space};
use bay_widgets::ui::RadioCard;
use gpui::{AnyElement, Context, Image, ImageFormat, SharedString, div, prelude::*, px};
use std::sync::Arc;

const DEFAULTS_KEY: &str = "NNAppIcon";
/// The picture's side in a choice (APP_ICON_CHOICE_SIZE).
const CHOICE_SIZE: f32 = 56.;
const PER_LINE: usize = 3;

/// The icons: id, name, artwork ("default" is the bundle's own, Paper).
const VARIANTS: [(&str, &str, &[u8]); 6] = [
    (
        "default",
        "Paper",
        include_bytes!(
            "../../../../../packaging/macos/Assets.xcassets/AppIcon.appiconset/icon_512x512_1x.png"
        ),
    ),
    (
        "navy",
        "Navy",
        include_bytes!(
            "../../../../../packaging/macos/Assets.xcassets/AppIconNavy.imageset/navy.png"
        ),
    ),
    (
        "coral",
        "Coral",
        include_bytes!(
            "../../../../../packaging/macos/Assets.xcassets/AppIconCoral.imageset/coral.png"
        ),
    ),
    (
        "noir",
        "Noir",
        include_bytes!(
            "../../../../../packaging/macos/Assets.xcassets/AppIconNoir.imageset/noir.png"
        ),
    ),
    (
        "cobalt",
        "Cobalt",
        include_bytes!(
            "../../../../../packaging/macos/Assets.xcassets/AppIconCobalt.imageset/cobalt.png"
        ),
    ),
    (
        "bridge",
        "Bridge",
        include_bytes!(
            "../../../../../packaging/macos/Assets.xcassets/AppIconBridge.imageset/bridge.png"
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
    if !bay_platform::capabilities::CURRENT.app_icon {
        return;
    }
    let id = current();
    if id != "default" {
        apply(&id);
    }
}

/// The App Icon section: each icon with its name, the chosen one ticked.
pub(super) fn section(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let chosen = current();
    let mut choices = VARIANTS.iter().enumerate().map(|(i, (id, name, _))| {
        let preview = PREVIEWS.with(|p| p[i].clone());
        let id = (*id).to_owned();
        RadioCard::new(
            SharedString::from(format!("app-icon-{id}")),
            *name,
            id == chosen,
            roles,
        )
        .picture(centered().child(gpui::img(preview).size(px(CHOICE_SIZE))))
        .on_click(cx.listener(move |_, _, _, cx| {
            desktop::set_default_string(DEFAULTS_KEY, &id);
            apply(&id);
            bay_platform::services::call(
                "integration.iconChanged",
                &serde_json::json!({ "icon": id }),
                |_| {},
            );
            cx.notify();
        }))
        .into_any_element()
    });
    let mut lines = Vec::new();
    while choices.len() > 0 {
        lines.push(choice_cards(choices.by_ref().take(PER_LINE).collect()));
    }
    vec![
        section_header(
            roles,
            Setting::AppIcon,
            Some("Shown in the Dock and the app switcher. The Dock keeps it after you quit."),
        ),
        div()
            .flex()
            .flex_col()
            .gap(px(space::ROW))
            .children(lines)
            .into_any_element(),
    ]
}
