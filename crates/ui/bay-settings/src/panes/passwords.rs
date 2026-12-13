//! Settings › Passwords (components/settings/panes/Passwords.tsx): the password manager, CSV import and export, and a
//! space's saved logins behind Touch ID, each opening its sheet.

use std::rc::Rc;

use bay_runtime::history_page::host_label;
use bay_runtime::settings_panes::passwords::{self as model, Login};
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::data::{self, Sheet, ask, now_ms};
use super::kit::{self, Kind};
use super::site_icon;
use crate::SettingsWindow;
use crate::controls::centered;
use crate::controls::text_in;
use crate::controls::{group, icon_row, pop_up_row, row, status_row};
use bay_runtime::prompts::dialog::ConfirmOptions;

/// A saved login's sheet (PasswordSheet): its password once revealed, and its fields while it's edited.
pub struct PasswordSheet {
    identity: Rc<()>,
    profile: String,
    login: Login,
    password: Option<String>,
    revealed: bool,
    editing: Option<(Entity<TextInput>, Entity<TextInput>)>,
}

fn unlocked(view: &SettingsWindow, profile: &str) -> bool {
    view.data
        .unlocked_until
        .get(profile)
        .is_some_and(|until| now_ms() < *until)
}

fn load(view: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    super::data::fetch(
        view,
        |d| &mut d.password_autofill,
        "nn_prefs_get",
        profile,
        json!({ "name": "credentials_enable_service" }),
        model::Manager::parse,
        cx,
    );
    // The list is behind Touch ID: a profile that isn't unlocked shows nothing.
    if unlocked(view, profile) && view.data.logins.want(profile) {
        let key = profile.to_owned();
        ask(
            view,
            "nn_passwords_list",
            profile,
            json!({}),
            cx,
            move |this, list, cx| {
                let logins = model::logins(&list).unwrap_or_default();
                let profile = key.clone();
                ask(
                    this,
                    "nn_passwords_exceptions",
                    &profile,
                    json!({}),
                    cx,
                    move |this, never, _| {
                        this.data
                            .logins
                            .answer(&key, (logins, model::never_saved(&never)));
                    },
                );
            },
        );
    }
}

fn unlock(this: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    let key = profile.to_owned();
    ask(
        this,
        "nn_passwords_unlock",
        profile,
        json!({}),
        cx,
        move |this, a, _| {
            if a.get("unlocked").and_then(Value::as_bool) == Some(true) {
                this.data
                    .unlocked_until
                    .insert(key, now_ms() + model::UNLOCK_MS);
                this.data.logins.reset();
            }
        },
    );
}

fn in_applications() -> bool {
    std::env::current_exe()
        .map(|p| p.starts_with("/Applications"))
        .unwrap_or(false)
}

/// Import CSV…: a file the person picks, each of its logins saved in turn; a failure ends it there.
fn import_csv(profile: &str, window: &gpui::Window, cx: &mut Context<SettingsWindow>) {
    let parent = bay_platform::services::ServiceParent::from_window(window);
    let (sender, picked) = futures::channel::oneshot::channel();
    bay_platform::files::choose_file(parent, move |path| {
        let _ = sender.send(path);
    });
    let profile = profile.to_owned();
    cx.spawn(async move |this, cx| {
        let Some(path) = picked.await.ok().flatten() else {
            return;
        };
        let _ = this.update(cx, |this, cx| import_csv_file(this, &profile, &path, cx));
    })
    .detach();
}

/// The CSV the person picked, imported.
fn import_csv_file(
    this: &mut SettingsWindow,
    profile: &str,
    path: &str,
    cx: &mut Context<SettingsWindow>,
) {
    let rows = match std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|text| bay_import::parse_passwords_csv(&text).map_err(|e| e.to_string()))
    {
        Ok(rows) => model::importable(&rows),
        Err(reason) => {
            this.data.import_status = format!("Couldn't import that file: {reason}");
            return cx.notify();
        }
    };
    let (host, profile) = (this.host.clone(), profile.to_owned());
    cx.spawn(async move |this, cx| {
        let mut saved = 0;
        let mut failure = None;
        for (origin, username, password) in rows {
            let (tx, rx) = futures::channel::oneshot::channel::<Value>();
            let args = json!({ "origin": origin, "username": username, "password": password });
            cx.update(|cx| {
                host.engine_call("nn_passwords_add", &profile, args, cx, move |a| {
                    let _ = tx.send(a);
                })
            });
            match rx.await {
                Ok(a) if a.get("error").is_none() => saved += 1,
                _ => {
                    failure = Some("a password couldn't be saved");
                    break;
                }
            }
        }
        let _ = this.update(cx, |this, cx| {
            this.data.import_status = match failure {
                Some(reason) => format!("Couldn't import that file: {reason}"),
                None => model::imported_text(saved),
            };
            this.data.logins.reset();
            cx.notify();
        });
    })
    .detach();
}

fn export_csv(profile: &str, to_passwords: bool, cx: &mut Context<SettingsWindow>) {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    bay_platform::privacy::export_passwords(profile, move |a| {
        let _ = tx.send(a);
    });
    data::answer_with(rx, cx, move |this, a, _| {
        let path = a.get("path").and_then(Value::as_str);
        let status = a.get("status").and_then(Value::as_str);
        this.data.export_status = if !to_passwords {
            model::export_status(&a, path)
        } else if status == Some("succeeded") && path.is_some() {
            use bay_platform::files::FileAction;
            use bay_platform::files::file_action;
            if file_action(FileAction::Open, "/System/Applications/Passwords.app") {
                "In Passwords, choose File › Import Passwords and pick the file Bay saved, then delete the file.".to_owned()
            } else {
                "Saved. Import it in Safari › Settings › Passwords › ⋯ › Import Passwords, then delete the file.".to_owned()
            }
        } else if status == Some("writeFailed") {
            "Couldn't write the file. Try another folder.".to_owned()
        } else {
            String::new()
        };
    });
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "passwords", cx);
    let profile = data::profile_of(view, &space, cx);
    load(view, &profile, cx);
    let preference = view.data.password_autofill.value.as_ref();
    let sharing: Vec<String> = kit::spaces(view, cx)
        .into_iter()
        .filter(|(id, _)| *id != space && data::profile_of(view, id, cx) == profile)
        .map(|(_, name)| name)
        .collect();
    let picker = kit::space_picker(view, "passwords", theme, cx);
    let manager = if let Some(Some(pref)) = preference {
        let autofill = pref.autofill;
        let description =
            model::manager_description(autofill, model::shared_note(&sharing).as_deref());
        if let Some(control) = &pref.control {
            status_row(
                theme,
                "Password manager",
                &format!("{description} {control}"),
                None,
            )
        } else {
            let p = profile.clone();
            let this = cx.entity().downgrade();
            pop_up_row(
                theme,
                "Password manager",
                Some(&description),
                &model::MANAGERS,
                if autofill { "bay" } else { "none" },
                230.,
                move |choice, cx| {
                    let on = choice == "bay";
                    let args = json!({ "name": "credentials_enable_service", "value": on });
                    let key = p.clone();
                    let _ = this.update(cx, |this, cx| {
                        ask(
                            this,
                            "nn_prefs_set",
                            &key.clone(),
                            args,
                            cx,
                            move |this, _, _| {
                                // Read the effective preference even if the engine rejected the write.
                                if this.data.password_autofill.is_for(&key) {
                                    this.data.password_autofill.reset();
                                }
                            },
                        );
                    });
                },
            )
        }
    } else {
        let note = if preference.is_none() {
            "Loading…"
        } else {
            "Couldn’t read the password manager setting."
        };
        status_row(theme, "Password manager", note, None)
    };
    let import = {
        let p = profile.clone();
        kit::action(
            "import-passwords",
            "Import CSV…",
            Kind::Default,
            true,
            theme,
            cx.listener(move |_, _, window, cx| import_csv(&p, window, cx)),
        )
    };
    let export = {
        let p = profile.clone();
        kit::action(
            "export-passwords",
            "Export CSV…",
            Kind::Default,
            true,
            theme,
            cx.listener(move |_, _, _, cx| export_csv(&p, false, cx)),
        )
    };
    let export_to_passwords = {
        let profile = profile.clone();
        kit::action(
            "export-to-passwords",
            "Export to Passwords…",
            Kind::Default,
            true,
            theme,
            cx.listener(move |_, _, _, cx| export_csv(&profile, true, cx)),
        )
    };
    let import_line = if view.data.import_status.is_empty() {
        "From a CSV exported by Chrome, Safari, Firefox, 1Password, Bitwarden…".to_owned()
    } else {
        view.data.import_status.clone()
    };
    let export_line = if view.data.export_status.is_empty() {
        "To a CSV file. Anyone who can open the file can read your passwords.".to_owned()
    } else {
        view.data.export_status.clone()
    };
    let mut out = vec![
        kit::header(theme, "Passwords", Some(model::STORAGE), picker),
        group(theme, {
            let mut rows = vec![
                manager,
                row(theme, "Import passwords", Some(&import_line), Some(import)),
                row(
                    theme,
                    "Export passwords",
                    Some(&export_line),
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(export)
                            .when(bay_platform::capabilities::CURRENT.mac_integration, |d| {
                                d.child(export_to_passwords)
                            })
                            .into_any_element(),
                    ),
                ),
            ];
            // Engines' Passkeys row (PasskeysRow.tsx), as React's pane has it.
            rows.extend(super::engines::passkeys(view, theme, cx));
            if bay_platform::capabilities::CURRENT.mac_integration {
                if let Some(access) = view.pane_state.passkey_access {
                    let note = if access.status == model::PasskeyStatus::Unavailable {
                        "This build can’t connect Apple’s iCloud Passwords extension to the Passwords app."
                    } else if !access.apple_passwords {
                        "Apple’s browser helper is unavailable. Check for macOS and Safari updates."
                    } else {
                        "Use Apple’s extension in Chromium to fill passwords and verification codes. Open the extension to pair it with this Mac."
                    };
                    let store = access.apple_passwords.then(|| {
                        let p = profile.clone();
                        kit::action(
                            "icloud-passwords-store",
                            "View in Web Store",
                            Kind::Default,
                            true,
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.host.add_extension_from_store(
                                    model::ICLOUD_PASSWORDS_STORE,
                                    &p,
                                    cx,
                                )
                            }),
                        )
                    });
                    rows.push(status_row(theme, "iCloud Passwords", note, store));
                }
                rows.push(row(
                    theme,
                    "Password manager apps",
                    Some(&model::apps_note(in_applications())),
                    None,
                ));
            }
            rows
        }),
    ];
    if !unlocked(view, &profile) {
        let p = profile.clone();
        out.push(
            div()
                .mt(px(40.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(
                    centered().size(px(36.)).flex_none().child(
                        Icon::new("lock.fill")
                            .size(26.)
                            .color(color(&theme.text_tertiary)),
                    ),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Passwords are locked"),
                )
                .child(
                    text_in(12., &theme.text_secondary)
                        .child("Unlock with Touch ID or your login password to see them."),
                )
                .child(
                    kit::button("unlock-passwords", "Unlock", Kind::Primary, true, theme)
                        .mt(px(6.))
                        .on_click(cx.listener(move |this, _, _, cx| unlock(this, &p, cx))),
                )
                .into_any_element(),
        );
        return out;
    }
    let search = view
        .data
        .password_search
        .get_or_insert_with(|| kit::text_field("Search", "", cx))
        .clone();
    let query = search.read(cx).text().to_owned();
    let loaded = view.data.logins.value.clone();
    let list = loaded
        .as_ref()
        .map(|(l, _)| l.as_slice())
        .unwrap_or_default();
    let shown = model::matching(list, &query);
    let rows: Vec<AnyElement> = if loaded.is_some() && shown.is_empty() {
        vec![row(theme, model::empty_title(&query), None, None)]
    } else {
        shown
            .iter()
            .map(|login| {
                let (login, p) = ((*login).clone(), profile.clone());
                kit::pressable_row(
                    SharedString::from(format!("login-{}|{}", login.origin, login.username)),
                    theme,
                    icon_row(
                        theme,
                        site_icon(&view.host, &login.origin, theme, cx),
                        &host_label(&login.origin),
                        Some(model::username_label(&login.username)),
                        None,
                    ),
                )
                .on_click(cx.listener(move |this, _, _, cx| open_login(this, &p, &login, cx)))
                .into_any_element()
            })
            .collect()
    };
    out.push(kit::header(
        theme,
        &model::list_title(loaded.as_ref().map(|(l, _)| l.len())),
        None,
        Some(
            div()
                .w(px(200.))
                .child(crate::controls::search_field(theme, &search, cx))
                .into_any_element(),
        ),
    ));
    out.push(group(theme, rows));
    let never = loaded.map(|(_, n)| n).unwrap_or_default();
    if !never.is_empty() {
        out.push(crate::controls::section_header(
            theme,
            "Never saved",
            Some("Sites where you chose “Never on This Site”."),
        ));
        out.push(group(
            theme,
            never
                .iter()
                .map(|origin| {
                    let (o, p) = (origin.clone(), profile.clone());
                    let remove = kit::action(
                        SharedString::from(format!("never-{origin}")),
                        "Remove",
                        Kind::Default,
                        true,
                        theme,
                        cx.listener(move |this, _, _, cx| {
                            ask(
                                this,
                                "nn_passwords_allow",
                                &p,
                                json!({ "origin": o }),
                                cx,
                                |this, _, _| this.data.logins.reset(),
                            );
                        }),
                    );
                    icon_row(
                        theme,
                        site_icon(&view.host, origin, theme, cx),
                        &host_label(origin),
                        None,
                        Some(remove),
                    )
                })
                .collect(),
        ));
    }
    out
}

fn open_login(
    this: &mut SettingsWindow,
    profile: &str,
    login: &Login,
    cx: &mut Context<SettingsWindow>,
) {
    let identity = Rc::new(());
    this.data.sheet = Some(Sheet::Password(PasswordSheet {
        identity: identity.clone(),
        profile: profile.to_owned(),
        login: login.clone(),
        password: None,
        revealed: false,
        editing: None,
    }));
    let args = json!({ "origin": login.origin, "username": login.username });
    ask(
        this,
        "nn_passwords_reveal",
        profile,
        args,
        cx,
        move |this, a, _| {
            if let Some(Sheet::Password(sheet)) = this.data.sheet.as_mut()
                && Rc::ptr_eq(&sheet.identity, &identity)
            {
                sheet.password = Some(
                    a.get("password")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                );
            }
        },
    );
    cx.notify();
}

fn with_sheet(this: &mut SettingsWindow, change: impl FnOnce(&mut PasswordSheet)) {
    if let Some(Sheet::Password(sheet)) = this.data.sheet.as_mut() {
        change(sheet);
    }
}

fn save(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Password(sheet)) = this.data.sheet.as_ref() else {
        return;
    };
    if sheet.password.is_none() {
        return;
    }
    let Some((username, password)) = sheet.editing.as_ref() else {
        return;
    };
    let (new_user, new_password) = (
        username.read(cx).text().to_owned(),
        password.read(cx).text().to_owned(),
    );
    let mut args = json!({ "origin": sheet.login.origin, "username": sheet.login.username });
    if new_user != sheet.login.username {
        args["newUsername"] = json!(new_user);
    }
    if !new_password.is_empty() {
        args["newPassword"] = json!(new_password);
    }
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    ask(
        this,
        "nn_passwords_update",
        &profile,
        args,
        cx,
        move |this, _, _| {
            this.data.logins.reset();
            if matches!(this.data.sheet.as_ref(), Some(Sheet::Password(sheet)) if Rc::ptr_eq(&sheet.identity, &identity))
            {
                this.data.sheet = None;
            }
        },
    );
}

fn remove(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Password(sheet)) = this.data.sheet.as_ref() else {
        return;
    };
    let options = ConfirmOptions::new(
        &format!(
            "Delete the password for {}?",
            host_label(&sheet.login.origin)
        ),
        "You won't be able to sign in with it automatically any more.",
        "Delete",
    )
    .destructive();
    let args = json!({ "origin": sheet.login.origin, "username": sheet.login.username });
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    this.host.confirm_in(options, cx, move |this, cx| {
        ask(
            this,
            "nn_passwords_remove",
            &profile,
            args,
            cx,
            move |this, _, _| {
                this.data.logins.reset();
                if matches!(this.data.sheet.as_ref(), Some(Sheet::Password(sheet)) if Rc::ptr_eq(&sheet.identity, &identity))
                {
                    this.data.sheet = None;
                }
            },
        );
    });
}

pub(super) fn sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let Some(Sheet::Password(sheet)) = view.data.sheet.as_ref() else {
        return None;
    };
    let (login, password, revealed) = (sheet.login.clone(), sheet.password.clone(), sheet.revealed);
    let editing = sheet.editing.clone();
    let text = |s: &str, mono: bool| {
        div()
            .text_size(px(13.))
            .when(mono, |d| d.font_family(bay_widgets::tokens::mono_font()))
            .child(SharedString::from(s.to_owned()))
    };
    let eye = kit::icon_button(
        "password-eye",
        if revealed { "eye.slash" } else { "eye" },
        if revealed { "Hide" } else { "Show" },
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        with_sheet(this, |s| s.revealed = !s.revealed);
        cx.notify();
    }));
    let username_control = match &editing {
        Some((field, _)) => crate::controls::field_box(theme, field, Some(220.)),
        None => {
            let u = login.username.clone();
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(text(&login.username, false))
                .child(
                    kit::icon_button("copy-username", "doc.on.doc", "Copy Username", false, theme)
                        .on_click(move |_, _, cx| bay_widgets::copy_text(&u, cx)),
                )
                .into_any_element()
        }
    };
    let password_control = match &editing {
        Some((_, field)) => {
            field.update(cx, |field, cx| field.set_masked(!revealed, cx));
            crate::controls::field_box(theme, field, Some(220.))
        }
        None => {
            let shown = match &password {
                None => "…".to_owned(),
                Some(p) if revealed => p.clone(),
                Some(p) => model::masked(p),
            };
            let copy = password.clone().unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(text(&shown, revealed))
                .child(eye)
                .when(editing.is_none(), |d| {
                    d.child(
                        kit::icon_button(
                            "copy-password",
                            "doc.on.doc",
                            "Copy Password",
                            false,
                            theme,
                        )
                        .on_click(move |_, _, cx| {
                            if !copy.is_empty() {
                                bay_widgets::copy_text(&copy, cx)
                            }
                        }),
                    )
                })
                .into_any_element()
        }
    };
    let right = if editing.is_some() {
        vec![
            kit::action(
                "password-cancel",
                "Cancel",
                Kind::Default,
                true,
                theme,
                cx.listener(|this, _, _, cx| {
                    with_sheet(this, |s| s.editing = None);
                    cx.notify();
                }),
            ),
            kit::button(
                "password-save",
                "Save",
                Kind::Primary,
                password.is_some(),
                theme,
            )
            .when(password.is_some(), |b| {
                b.on_click(cx.listener(|this, _, _, cx| save(this, cx)))
            })
            .into_any_element(),
        ]
    } else {
        vec![
            kit::action(
                "password-edit",
                "Edit",
                Kind::Default,
                true,
                theme,
                cx.listener(|this, _, _, cx| {
                    let Some(Sheet::Password(s)) = this.data.sheet.as_ref() else {
                        return;
                    };
                    let (user, pass) = (
                        s.login.username.clone(),
                        s.password.clone().unwrap_or_default(),
                    );
                    let fields = (
                        kit::text_field("", &user, cx),
                        kit::text_field("", &pass, cx),
                    );
                    with_sheet(this, |s| s.editing = Some(fields));
                    cx.notify();
                }),
            ),
            kit::close_button("password-done", "Done", Kind::Primary, theme, cx),
        ]
    };
    let body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(site_icon(&view.host, &login.origin, theme, cx))
            .child(
                div()
                    .flex_1()
                    .child(kit::sheet_title(host_label(&login.origin))),
            )
            .into_any_element(),
        div()
            .mt(px(14.))
            .child(group(
                theme,
                vec![
                    row(theme, "Website", Some(&login.origin), None),
                    row(theme, "Username", None, Some(username_control)),
                    row(theme, "Password", None, Some(password_control)),
                ],
            ))
            .into_any_element(),
        kit::buttons(
            vec![kit::action(
                "password-delete",
                "Delete",
                Kind::Destructive,
                true,
                theme,
                cx.listener(|this, _, _, cx| remove(this, cx)),
            )],
            right,
        ),
    ];
    Some(kit::sheet_frame("password", 440., theme, body, cx))
}
