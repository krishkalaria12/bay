//! Settings › Sync (components/settings/panes/Sync.tsx): what sync does and its folder, as the pane shows sync turned
//! off. The GPUI app has no sync engine yet, so turning it on, the recovery phrase and choosing a folder wait for it.

use bay_runtime::settings_panes::sync as model;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

use super::kit::{self, Kind};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, icon_row, row};

/// Sync's round icon, filled with the accent when on (SyncIcon).
fn sync_icon(on: bool, theme: &Theme) -> AnyElement {
    let form = form_colors(theme.dark);
    let d = div()
        .size(px(28.))
        .rounded(px(14.))
        .flex()
        .items_center()
        .justify_center();
    let d = if on {
        d.bg(color(form.accent))
    } else {
        d.bg(color(form.control))
            .border(px(1.))
            .border_color(color(form.control_border))
    };
    d.child(
        Icon::new("arrow.triangle.2.circlepath")
            .size(13.)
            .weight(600)
            .color(if on {
                gpui::white().into()
            } else {
                color(&theme.icon)
            }),
    )
    .into_any_element()
}

pub(super) fn pane(
    _view: &mut SettingsWindow,
    theme: &Theme,
    _cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data_dir = std::env::var("BAY_DATA_DIR").ok();
    let folder = model::default_folder(&home, data_dir.as_deref());
    // The default folder in iCloud Drive, with iCloud Drive off on this Mac.
    let no_icloud =
        data_dir.is_none() && !std::path::Path::new(&model::icloud_drive(&home)).is_dir();
    let buttons = div()
        .flex()
        .gap(px(8.))
        .child(kit::button(
            "sync-phrase",
            "Enter Recovery Phrase…",
            Kind::Plain,
            false,
            theme,
        ))
        .child(kit::button(
            "sync-turn-on",
            "Turn On Sync",
            Kind::Primary,
            false,
            theme,
        ))
        .into_any_element();
    let mut rows = vec![
        // The icon's 28 points sit beside the title, as the React row's.
        div()
            .pl(px(12.))
            .flex()
            .items_center()
            .child(sync_icon(false, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(row(theme, "Sync", Some("Off"), Some(buttons))),
            )
            .into_any_element(),
        row(
            theme,
            "Sync folder",
            Some(&model::folder_label(&folder)),
            Some(
                kit::button("sync-folder", "Choose…", Kind::Plain, false, theme).into_any_element(),
            ),
        ),
    ];
    if no_icloud {
        rows.push(icon_row(
            theme,
            Icon::new("exclamationmark.icloud")
                .size(14.)
                .color(color("#FF9500"))
                .into_any_element(),
            "iCloud Drive is off on this Mac",
            Some("Turn on iCloud Drive in System Settings, or choose another folder that syncs between your Macs, like one in Dropbox, on a NAS or on a USB drive."),
            None,
        ));
    }
    vec![
        kit::note(model::INTRO, 12.5, &theme.text_secondary)
            .mt(px(20.))
            .into_any_element(),
        div()
            .mt(px(18.))
            .child(group(theme, rows))
            .into_any_element(),
        kit::note(model::NO_SERVER, 11.5, &theme.text_tertiary)
            .mt(px(12.))
            .into_any_element(),
    ]
}
