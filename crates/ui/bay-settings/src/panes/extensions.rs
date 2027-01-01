//! Settings › Extensions & Apps › Extensions: a space's extensions, each turned on or off and opening its details, and
//! the ways to add more.

use super::data::{self, ask};
use super::kit::{self, Kind};
use crate::Host;
use crate::SettingsWindow;
use crate::controls::{
    centered, empty_row, field_box, first, group, loading_row, row, row_with, section_header,
    switch_row,
};
use bay_engine_api::Service;
use bay_engine_api::calls::{
    Done, ExtensionsConfigure, ExtensionsReload, ExtensionsSetEnabled, ExtensionsUninstall,
    SiteAccess,
};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::extensions::{self as model, Extension};
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::text_input::{TextInput, TextSubmitted};
use bay_widgets::ui::{self, ButtonSize, Switch, ink};
use gpui::{AnyElement, App, Context, Entity, SharedString, div, prelude::*, px};

/// The space's extensions are read when the pane first shows them, and followed from then on.
fn load(view: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    if view.data.extensions.want(profile) {
        view.host.refresh_extensions(profile, true, cx);
    }
}

/// A change to an extension, then the list read again.
fn change(
    view: &SettingsWindow,
    profile: &str,
    service: impl Service<Answer = Done>,
    cx: &mut Context<SettingsWindow>,
) {
    let key = profile.to_owned();
    ask(view, profile, service, cx, move |view, _, cx| {
        view.host.refresh_extensions(&key, true, cx);
    });
}

/// Opens an address in a new tab of the last window (tabCommands.newTab).
fn open_tab(host: &Host, url: &str, cx: &mut App) {
    let url = url.to_owned();
    host.edit(cx, |b| {
        bay_runtime::open::open_url(b, &url, None, bay_runtime::open::OpenMode::Foreground)
    });
}

fn icon(
    view: &mut SettingsWindow,
    ext: &Extension,
    size: f32,
    dim: bool,
    roles: &Roles,
) -> AnyElement {
    match kit::data_image(&mut view.data.images, &ext.icon) {
        Some(image) => gpui::img(image)
            .size(px(size))
            .when(dim && !ext.enabled, |i| i.opacity(0.5))
            .into_any_element(),
        None => Icon::new("puzzlepiece.extension")
            .size(size * 0.7)
            .color(ink(roles.text_second))
            .into_any_element(),
    }
}

fn enabled_switch(
    ext: &Extension,
    profile: &str,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let (id, p, on) = (ext.id.clone(), profile.to_owned(), ext.enabled);
    Switch::new(
        SharedString::from(format!("extension-on-{id}")),
        SharedString::from(format!("Turn on {}", ext.name)),
        on,
        roles,
    )
    .on_click(cx.listener(move |this, _, _, cx| {
        cx.stop_propagation();
        let set = ExtensionsSetEnabled {
            id: id.clone(),
            enabled: !on,
        };
        change(this, &p, set, cx);
    }))
    .into_any_element()
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "extensions", cx);
    let profile = data::profile_of(view, &space, cx);
    load(view, &profile, cx);
    let read = view.host.extensions(&profile, cx);
    let known = read.is_some();
    let list = read.unwrap_or_default();
    if let Some((id, _)) = &view.data.extension {
        match list.iter().find(|e| e.id == *id) {
            Some(ext) => return details(view, ext, &profile, roles, cx),
            // It's gone, once they've been read.
            None if known => view.data.extension = None,
            None => {}
        }
    }
    let picker = kit::space_picker(view, "extensions", roles, cx);
    let mut out = vec![kit::header(
        roles,
        "Added to this space",
        Some("Each space has its own."),
        picker,
    )];
    let rows: Vec<AnyElement> = if !known {
        vec![loading_row(roles)]
    } else if list.is_empty() {
        vec![empty_row(
            roles,
            "No extensions yet",
            Some("Add one below. You’ll find it here and in the Extensions menu."),
        )]
    } else {
        list.iter()
            .map(|ext| {
                let picture = icon(view, ext, 24., true, roles);
                let switch = enabled_switch(ext, &profile, roles, cx);
                let shown = (ext.id.clone(), ext.name.clone());
                let name = div()
                    .flex()
                    .min_w_0()
                    .gap(px(space::LABEL))
                    .child(
                        div()
                            .flex_none()
                            .child(SharedString::from(ext.name.clone())),
                    )
                    .child(div().truncate().text_color(ink(roles.text_faint)).child(
                        SharedString::from(ext.version_note().trim_start().to_owned()),
                    ));
                let about = ext.row_description().to_owned();
                row_with(roles, &ext.name, |row| {
                    row.icon(centered().flex_none().size(px(24.)).child(picture))
                        .content(name)
                        .when(!about.is_empty(), |row| {
                            row.detail(SharedString::from(about))
                        })
                        .control(switch)
                        .opens()
                        .on_click(
                            SharedString::from(format!("extension-{}", ext.id)),
                            cx.listener(move |this, _, _, cx| {
                                this.data.extension = Some(shown.clone());
                                cx.notify();
                            }),
                        )
                })
            })
            .collect()
    };
    out.push(group(roles, rows));
    let store = {
        let host = view.host.clone();
        kit::action(
            "open-web-store",
            "Open Web Store",
            Kind::Normal,
            true,
            roles,
            move |_, _, cx| open_tab(&host, model::WEB_STORE, cx),
        )
    };
    let field = match &view.data.extension_link {
        Some(field) => field.clone(),
        None => {
            let field = kit::text_field("Link or ID", "", cx);
            cx.subscribe(&field, |view, field, _: &TextSubmitted, cx| {
                let space = kit::shown_space(view, "extensions", cx);
                let profile = data::profile_of(view, &space, cx);
                add_link(&view.host, &field, &profile, cx);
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
        .gap(px(space::SMALL))
        .child(field_box(roles, &field, Some(210.)))
        .child(
            kit::button("add-extension-link", "Add", Kind::Normal, can_add, roles)
                .size(ButtonSize::Regular)
                .on_click(cx.listener(move |view, _, _, cx| add_link(&view.host, &field, &to, cx))),
        )
        .into_any_element();
    let (to, host) = (profile.clone(), view.host.clone());
    let unpacked = kit::action(
        "load-unpacked",
        "Choose Folder…",
        Kind::Normal,
        true,
        roles,
        move |_, _, cx| host.load_unpacked_extension(&to, None, cx),
    );
    out.push(section_header(roles, "Add extensions", None));
    out.push(group(
        roles,
        vec![
            row(
                roles,
                Setting::ChromeWebStore,
                Some("Its Add to Bay button adds to this space."),
                Some(store),
            ),
            row(
                roles,
                Setting::AddExtensionLink,
                Some("Paste a Chrome Web Store link or extension ID."),
                Some(link),
            ),
            row(
                roles,
                Setting::LoadUnpackedExtension,
                Some("For developers: a folder with a manifest.json."),
                Some(unpacked),
            ),
        ],
    ));
    out
}

/// Add (Extensions addLink): the store link typed, once there is one.
fn add_link(host: &Host, field: &Entity<TextInput>, profile: &str, cx: &mut App) {
    let text = field.read(cx).text().trim().to_owned();
    if text.is_empty() {
        return;
    }
    field.update(cx, |f, cx| f.set_text("", cx));
    host.add_extension_from_store(&text, profile, cx);
}

/// One extension's details (ExtensionDetails).
fn details(
    view: &mut SettingsWindow,
    ext: &Extension,
    profile: &str,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let picture = icon(view, ext, 48., false, roles);
    let heading = first(div())
        .px(px(space::ROW))
        .flex()
        .items_center()
        .gap(px(space::ROW))
        .child(centered().size(px(48.)).child(picture))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .child(ui::text(TextRole::Title, roles.text, &ext.name))
                .child(kit::note(&ext.detail_line(), roles.text_second)),
        )
        .child(enabled_switch(ext, profile, roles, cx))
        .into_any_element();
    let mut out = vec![heading];
    if !ext.description.is_empty() {
        out.push(
            ui::text(TextRole::Body, roles.text_second, &ext.description)
                .mt(px(space::ROW))
                .px(px(space::ROW))
                .into_any_element(),
        );
    }
    let mut permissions: Vec<AnyElement> = if ext.permissions.is_empty() {
        vec![empty_row(roles, "Needs no special permissions", None)]
    } else {
        ext.permissions
            .iter()
            .map(|p| row(roles, p, None, None))
            .collect()
    };
    if ext.site_access.is_some() {
        let (id, p) = (ext.id.clone(), profile.to_owned());
        let this = cx.entity().downgrade();
        let options = model::SITE_ACCESS
            .iter()
            .map(|(v, t)| kit::Choice::Option(v.as_str().to_owned(), (*t).to_owned()))
            .collect();
        let control = kit::pop_up_control(
            "site-access",
            "Site access",
            options,
            ext.site_access_choice().as_str(),
            roles,
            move |choice, cx| {
                let configure = ExtensionsConfigure {
                    id: id.clone(),
                    site_access: SiteAccess::named(choice),
                    ..Default::default()
                };
                let _ = this.update(cx, |this, cx| change(this, &p, configure, cx));
            },
        )
        .into_any_element();
        permissions.push(row(
            roles,
            "Site access",
            Some("Which sites the extension can read and change."),
            Some(control),
        ));
    }
    out.push(section_header(roles, "Permissions", None));
    out.push(group(roles, permissions));

    let configure = |key: &'static str,
                     title: &str,
                     about: &str,
                     on: bool,
                     enabled: bool,
                     set: fn(bool) -> ExtensionsConfigure,
                     cx: &mut Context<SettingsWindow>| {
        let (id, p) = (ext.id.clone(), profile.to_owned());
        switch_row(
            roles,
            SharedString::from(format!("extension-{key}")),
            title,
            Some(about),
            on,
            enabled,
            cx.listener(move |this, _, _, cx| {
                let configure = ExtensionsConfigure {
                    id: id.clone(),
                    ..set(!on)
                };
                change(this, &p, configure, cx);
            }),
        )
    };
    let mut settings = vec![
        configure(
            "pinned",
            "Pin to toolbar",
            "Shows its button next to the address.",
            ext.pinned,
            true,
            |on| ExtensionsConfigure {
                pinned: Some(on),
                ..Default::default()
            },
            cx,
        ),
        configure(
            "incognito",
            "Allow in Incognito windows",
            ext.incognito_description(),
            ext.incognito,
            ext.incognito_editable(),
            |on| ExtensionsConfigure {
                incognito: Some(on),
                ..Default::default()
            },
            cx,
        ),
    ];
    for (title, url) in [
        ("Extension options", ext.options_url.clone()),
        ("View in Chrome Web Store", ext.web_store_url()),
    ] {
        if let Some(url) = url {
            let host = view.host.clone();
            settings.push(row(
                roles,
                title,
                None,
                Some(kit::action(
                    SharedString::from(format!("open-{title}")),
                    "Open",
                    Kind::Normal,
                    true,
                    roles,
                    move |_, _, cx| open_tab(&host, &url, cx),
                )),
            ));
        }
    }
    if !ext.from_web_store {
        let (id, p) = (ext.id.clone(), profile.to_owned());
        settings.push(row(
            roles,
            "Reload",
            ext.path.as_deref(),
            Some(kit::action(
                "extension-reload",
                "Reload",
                Kind::Normal,
                true,
                roles,
                cx.listener(move |this, _, _, cx| {
                    change(this, &p, ExtensionsReload { id: id.clone() }, cx)
                }),
            )),
        ));
    }
    if let Some(errors) = ext.errors_text() {
        settings.push(row_with(roles, "Errors", |row| {
            row.detail(kit::description(roles, errors, Some(roles.problem)))
        }));
    }
    settings.push(row_with(roles, "ID", |row| {
        row.control(ui::text(TextRole::Support, roles.text_second, &ext.id))
    }));
    out.push(section_header(roles, "Settings", None));
    out.push(group(roles, settings));
    let (id, name, p, may) = (
        ext.id.clone(),
        ext.name.clone(),
        profile.to_owned(),
        ext.may_modify,
    );
    let message = model::remove_message(ext.from_web_store);
    out.push(
        div()
            .mt(px(space::GROUP))
            .flex()
            .child(
                kit::button(
                    "extension-remove",
                    "Remove Extension…",
                    Kind::Destructive,
                    may,
                    roles,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let options =
                        ConfirmOptions::new(&format!("Remove “{name}”?"), message, "Remove")
                            .destructive();
                    let (id, p) = (id.clone(), p.clone());
                    this.host.confirm_in(options, cx, move |this, cx| {
                        this.data.extension = None;
                        change(this, &p, ExtensionsUninstall { id }, cx);
                    });
                })),
            )
            .into_any_element(),
    );
    out
}
