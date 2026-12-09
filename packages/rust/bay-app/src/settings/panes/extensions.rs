//! Settings › Extensions (components/settings/panes/Extensions.tsx): a space's extensions, each turned on or off and
//! opening its details, and the ways to add more.

use bay_runtime::settings_panes::extensions::{self as model, Extension};
use bay_theme::Theme;
use bay_widgets::text_input::{TextInput, TextSubmitted};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::data::{self, ask};
use super::kit::{self, Kind};
use crate::app::Shell;
use crate::extensions::{SETTINGS_WINDOW, add_from_web_store, load_unpacked};
use crate::prompts::{ConfirmOptions, SETTINGS, when_confirmed_in};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, toggle};

/// The space's extensions are read when the pane first shows them, and followed from then on (crate::extensions).
fn load(view: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    if view.data.extensions.want(profile) {
        crate::extensions::refresh(profile, true, cx);
    }
}

/// A change to an extension, then the list read again.
fn change(
    view: &SettingsWindow,
    name: &str,
    profile: &str,
    args: Value,
    cx: &mut Context<SettingsWindow>,
) {
    let key = profile.to_owned();
    ask(view, name, profile, args, cx, move |_, _, cx| {
        crate::extensions::refresh(&key, true, cx);
    });
}

/// Opens an address in a new tab of the last window (tabCommands.newTab).
fn open_tab(shell: &Entity<Shell>, url: &str, cx: &mut App) {
    let url = url.to_owned();
    crate::app::update_store(shell, cx, |b| {
        bay_runtime::open::open_url(b, &url, None, bay_runtime::open::OpenMode::Foreground)
    });
}

fn icon(
    view: &mut SettingsWindow,
    ext: &Extension,
    size: f32,
    dim: bool,
    theme: &Theme,
) -> AnyElement {
    match kit::data_image(&mut view.data.images, &ext.icon) {
        Some(image) => gpui::img(image)
            .size(px(size))
            .when(dim && !ext.enabled, |i| i.opacity(0.5))
            .into_any_element(),
        None => Icon::new("puzzlepiece.extension")
            .size(size * 0.7)
            .color(color(&theme.text_secondary))
            .into_any_element(),
    }
}

fn enabled_switch(
    id: &str,
    on: bool,
    profile: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let (id, p) = (id.to_owned(), profile.to_owned());
    toggle(
        SharedString::from(format!("extension-on-{id}")),
        on,
        false,
        theme,
    )
    .aria_label("Enable extension")
    .on_click(cx.listener(move |this, _, _, cx| {
        cx.stop_propagation();
        change(
            this,
            "nn_extensions_set_enabled",
            &p,
            json!({ "id": id, "enabled": !on }),
            cx,
        );
    }))
    .into_any_element()
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "extensions", cx);
    let profile = data::profile_of(view, &space, cx);
    load(view, &profile, cx);
    let list = crate::extensions::list(cx, &profile).unwrap_or_default();
    if let Some(ext) = view
        .data
        .extension
        .clone()
        .and_then(|id| list.iter().find(|e| e.id == id).cloned())
    {
        return details(view, &ext, &profile, theme, cx);
    }
    let picker = kit::space_picker(view, "extensions", theme, cx);
    let mut out = vec![kit::header(
        theme,
        "Extensions",
        Some(
            "Add features to Bay with extensions from the Chrome Web Store. Each space has its own.",
        ),
        picker,
    )];
    let rows: Vec<AnyElement> = if list.is_empty() {
        vec![row(
            theme,
            "No extensions yet",
            Some("Extensions you add appear here and in the Extensions menu."),
            None,
        )]
    } else {
        list.iter()
            .map(|ext| {
                let picture = icon(view, ext, 24., true, theme);
                let switch = enabled_switch(&ext.id, ext.enabled, &profile, theme, cx);
                let id = ext.id.clone();
                let body = div()
                    .min_h(px(40.))
                    .px(px(12.))
                    .py(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(picture),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .child(SharedString::from(ext.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .ml(px(6.))
                                            .truncate()
                                            .text_color(color(&theme.text_tertiary))
                                            .child(SharedString::from(
                                                ext.version_note().trim_start().to_owned(),
                                            )),
                                    ),
                            )
                            .when(!ext.row_description().is_empty(), |d| {
                                d.child(
                                    kit::note(ext.row_description(), 11.5, &theme.text_secondary)
                                        .mt(px(2.)),
                                )
                            }),
                    )
                    .child(switch)
                    .into_any_element();
                kit::pressable_row(SharedString::from(format!("extension-{id}")), theme, body)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.data.extension = Some(id.clone());
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    };
    out.push(group(theme, rows));
    let store = {
        let shell = view.shell.clone();
        kit::button(
            "open-web-store",
            "Open Web Store",
            Kind::Default,
            true,
            theme,
        )
        .on_click(move |_, _, cx| open_tab(&shell, model::WEB_STORE, cx))
        .into_any_element()
    };
    let field = match &view.data.extension_link {
        Some(field) => field.clone(),
        None => {
            let field = kit::text_field("chromewebstore.google.com/detail/…", "", cx);
            cx.subscribe(&field, |view, field, _: &TextSubmitted, cx| {
                let space = kit::shown_space(view, "extensions", cx);
                let profile = data::profile_of(view, &space, cx);
                add_link(&field, &profile, cx);
            })
            .detach();
            view.data.extension_link = Some(field.clone());
            field
        }
    };
    let can_add = !field.read(cx).text().trim().is_empty();
    let to = profile.clone();
    let link = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .w(px(210.))
                .overflow_hidden()
                .child(crate::settings::controls::field_box(theme, &field, None)),
        )
        .child(
            kit::button("add-extension-link", "Add", Kind::Default, can_add, theme)
                .when(can_add, |b| {
                    b.on_click(cx.listener(move |_, _, _, cx| add_link(&field, &to, cx)))
                }),
        )
        .into_any_element();
    let to = profile.clone();
    let unpacked = kit::button(
        "load-unpacked",
        "Choose Folder…",
        Kind::Default,
        true,
        theme,
    )
    .on_click(move |_, _, cx| load_unpacked(SETTINGS_WINDOW, &to, None, cx))
    .into_any_element();
    out.push(section_header(theme, "Add extensions", None));
    out.push(group(
        theme,
        vec![
            row(
                theme,
                "Chrome Web Store",
                Some("Browse the store; its Add to Bay button installs here."),
                Some(store),
            ),
            row(
                theme,
                "Add from a link",
                Some("Paste a Chrome Web Store link or extension ID."),
                Some(link),
            ),
            row(
                theme,
                "Load unpacked extension",
                Some("For developers: load an extension folder with a manifest.json."),
                Some(unpacked),
            ),
        ],
    ));
    out
}

/// One extension's details (ExtensionDetails).
/// Add (Extensions addLink): the store link typed, once there is one.
fn add_link(field: &Entity<TextInput>, profile: &str, cx: &mut App) {
    let text = field.read(cx).text().trim().to_owned();
    if text.is_empty() {
        return;
    }
    field.update(cx, |f, cx| f.set_text("", cx));
    add_from_web_store(SETTINGS_WINDOW, &text, profile, cx);
}

fn details(
    view: &mut SettingsWindow,
    ext: &Extension,
    profile: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let back = div()
        .mt(px(18.))
        .flex()
        .child(
            crate::settings::controls::button(
                "extensions-back",
                "All Extensions",
                crate::settings::controls::ButtonKind::Link,
                Some("chevron.left"),
                true,
                theme,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.data.extension = None;
                cx.notify();
            })),
        )
        .into_any_element();
    let picture = icon(view, ext, 48., false, theme);
    let heading = div()
        .mt(px(14.))
        .flex()
        .items_center()
        .gap(px(14.))
        .child(
            div()
                .size(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .child(picture),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(SharedString::from(ext.name.clone())),
                )
                .child(kit::note(&ext.detail_line(), 12., &theme.text_secondary).mt(px(2.))),
        )
        .child(enabled_switch(&ext.id, ext.enabled, profile, theme, cx))
        .into_any_element();
    let mut out = vec![back, heading];
    if !ext.description.is_empty() {
        out.push(
            kit::note(&ext.description, 13., &theme.text_secondary)
                .mt(px(12.))
                .into_any_element(),
        );
    }
    let mut permissions: Vec<AnyElement> = if ext.permissions.is_empty() {
        vec![row(
            theme,
            "This extension requires no special permissions.",
            None,
            None,
        )]
    } else {
        ext.permissions
            .iter()
            .map(|p| row(theme, p, None, None))
            .collect()
    };
    if ext.site_access.is_some() {
        let (id, p) = (ext.id.clone(), profile.to_owned());
        let this = cx.entity().downgrade();
        let options = model::SITE_ACCESS
            .iter()
            .map(|(v, t, _)| kit::Choice::Option((*v).to_owned(), (*t).to_owned()))
            .collect();
        let control = kit::pop_up(
            "site-access",
            options,
            ext.site_access_choice(),
            150.,
            false,
            theme,
            move |choice, cx| {
                let args = json!({ "id": id, "siteAccess": model::site_access_value(choice) });
                let p = p.clone();
                let _ = this.update(cx, |this, cx| {
                    change(this, "nn_extensions_configure", &p, args, cx)
                });
            },
        );
        permissions.push(row(
            theme,
            "Site access",
            Some("Which sites the extension can read and change."),
            Some(control),
        ));
    }
    out.push(section_header(theme, "Permissions", None));
    out.push(group(theme, permissions));

    let configure =
        |key: &'static str, on: bool, enabled: bool, cx: &mut Context<SettingsWindow>| {
            let (id, p) = (ext.id.clone(), profile.to_owned());
            toggle(
                SharedString::from(format!("extension-{key}")),
                on,
                !enabled,
                theme,
            )
            .aria_label(if key == "pinned" {
                "Pin to toolbar"
            } else {
                "Allow in Private Windows"
            })
            .when(enabled, |t| {
                t.on_click(cx.listener(move |this, _, _, cx| {
                    let mut args = json!({ "id": id });
                    args[key] = json!(!on);
                    change(this, "nn_extensions_configure", &p, args, cx);
                }))
            })
            .into_any_element()
        };
    let mut settings = vec![
        row(
            theme,
            "Pin to toolbar",
            Some("Show its button next to the address."),
            Some(configure("pinned", ext.pinned, true, cx)),
        ),
        row(
            theme,
            "Allow in Private Windows",
            Some(ext.incognito_description()),
            Some(configure(
                "incognito",
                ext.incognito,
                ext.incognito_editable(),
                cx,
            )),
        ),
    ];
    for (title, url) in [
        ("Extension options", ext.options_url.clone()),
        ("View in Chrome Web Store", ext.web_store_url()),
    ] {
        if let Some(url) = url {
            let shell = view.shell.clone();
            settings.push(row(
                theme,
                title,
                None,
                Some(
                    kit::button(
                        SharedString::from(format!("open-{title}")),
                        "Open",
                        Kind::Default,
                        true,
                        theme,
                    )
                    .on_click(move |_, _, cx| open_tab(&shell, &url, cx))
                    .into_any_element(),
                ),
            ));
        }
    }
    if !ext.from_web_store {
        let (id, p) = (ext.id.clone(), profile.to_owned());
        settings.push(row(
            theme,
            "Reload",
            ext.path.as_deref(),
            Some(
                kit::button("extension-reload", "Reload", Kind::Default, true, theme)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        change(this, "nn_extensions_reload", &p, json!({ "id": id }), cx)
                    }))
                    .into_any_element(),
            ),
        ));
    }
    if let Some(errors) = ext.errors_text() {
        settings.push(row(theme, "Errors", Some(&errors), None));
    }
    settings.push(
        div()
            .px(px(12.))
            .py(px(11.))
            .child(kit::note(
                &format!("ID {}", ext.id),
                13.,
                &theme.text_tertiary,
            ))
            .into_any_element(),
    );
    out.push(section_header(theme, "Settings", None));
    out.push(group(theme, settings));
    let (id, name, p, may) = (
        ext.id.clone(),
        ext.name.clone(),
        profile.to_owned(),
        ext.may_modify,
    );
    let message = model::remove_message(ext.from_web_store);
    out.push(
        div()
            .mt(px(18.))
            .flex()
            .child(
                kit::button(
                    "extension-remove",
                    "Remove Extension…",
                    Kind::Destructive,
                    may,
                    theme,
                )
                .when(may, |b| {
                    b.on_click(cx.listener(move |_, _, _, cx| {
                        let options =
                            ConfirmOptions::new(&format!("Remove “{name}”?"), message, "Remove")
                                .destructive()
                                .within(SETTINGS);
                        let (id, p) = (id.clone(), p.clone());
                        when_confirmed_in(options, cx, move |this, cx| {
                            this.data.extension = None;
                            change(this, "nn_extensions_uninstall", &p, json!({ "id": id }), cx);
                        });
                    }))
                }),
            )
            .into_any_element(),
    );
    out
}
