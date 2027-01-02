//! Settings › Privacy & Passwords › Passwords: the password manager, CSV import and export, and a space's saved logins
//! behind Touch ID, each opening its sheet.

use super::data::{self, Sheet, ask, now_ms};
use super::kit::{self, Kind};
use super::site_icon;
use crate::controls::{
    centered, empty_row, field_box, group, loading_row, long_group, pop_up_row, row, search_field,
    section_header, status_row, text_in,
};
use crate::{Host, SettingsWindow};
use bay_engine_api::calls::{
    Done, PasswordsAdd, PasswordsAllow, PasswordsExceptions, PasswordsList, PasswordsRemove,
    PasswordsReveal, PasswordsUnlock, PasswordsUpdate, PrefsGet, PrefsSet,
};
use bay_engine_api::{Refused, Service};
use bay_host::{FeatureOutcome, HostExt};
use bay_runtime::history_page::host_label;
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::passwords::{self as model, Import, Login, Next, Purpose, Secret};
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::text_input::{self, TextInput};
use bay_widgets::ui::{Button, LongRows, Notice, Row};
use gpui::{AnyElement, App, AsyncApp, Context, Entity, SharedString, div, prelude::*, px};
use serde_json::Value;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use zeroize::Zeroizing;

/// Height of a single-line [`Row`] inside [`bay_widgets::ui::long_group`], matching `Row::HEIGHT`.
const ONE_LINE_ROW: f32 = 40.;

/// Chrome's preference for saving and filling logins.
const MANAGER_PREF: &str = "credentials_enable_service";

/// A profile's logins and never-saved sites, with what the last search found in them.
pub struct Saved {
    logins: Vec<Login>,
    never: Vec<String>,
    never_rows: Rc<LongRows>,
    found: RefCell<Option<Rc<Found>>>,
}

/// What a search finds, kept until the next one: the list may be thousands long, and is drawn many times.
struct Found {
    query: String,
    /// Their places in `Saved::logins`.
    logins: Vec<usize>,
    rows: Rc<LongRows>,
}

impl Saved {
    fn matching(&self, query: &str) -> Rc<Found> {
        let mut found = self.found.borrow_mut();
        if let Some(found) = found.as_ref().filter(|found| found.query == query) {
            return found.clone();
        }
        let (logins, keys) = model::matching(&self.logins, query);
        let query = query.to_owned();
        let rows = Rc::new(LongRows::new(keys));
        found
            .insert(Rc::new(Found {
                query,
                logins,
                rows,
            }))
            .clone()
    }
}

/// A saved login's sheet (PasswordSheet): its password while it's unlocked, and its fields while it's edited.
pub struct PasswordSheet {
    identity: Rc<()>,
    profile: String,
    login: Login,
    secret: Secret,
    pub(super) editing: Option<(Entity<TextInput>, Entity<TextInput>)>,
    /// A save or a delete the engine hasn't answered.
    changing: bool,
    /// Why the last save or delete didn't happen.
    problem: Option<&'static str>,
}

impl PasswordSheet {
    /// The unlock ended: the password goes, and the edit, whose field holds it.
    fn lock(&mut self) {
        let editing = self.editing.take().is_some();
        // A save already with the engine still says how it went.
        self.secret.lock(editing && !self.changing);
        self.problem = None;
    }
}

fn unlocked(view: &SettingsWindow, profile: &str) -> bool {
    model::unlocked(view.data.unlocked_until.get(profile).copied(), now_ms())
}

/// Locks each profile whose unlock has ended, dropping its logins and its sheet's password; whether one had. Every draw
/// and click looks first, since the timer may be late after the computer slept.
fn lock_ended(view: &mut SettingsWindow) -> bool {
    let now = now_ms();
    let mut ended = Vec::new();
    view.data.unlocked_until.retain(|profile, until| {
        let still = model::unlocked(Some(*until), now);
        if !still {
            ended.push(profile.clone());
        }
        still
    });
    if ended.is_empty() {
        return false;
    }
    view.data.logins = data::Slot::default();
    if let Some(Sheet::Password(sheet)) = view.data.sheet.as_mut()
        && ended.contains(&sheet.profile)
    {
        sheet.lock();
    }
    true
}

/// Unlocks a profile's passwords until then, and locks them on time.
fn unlock_until(
    view: &mut SettingsWindow,
    profile: &str,
    until: f64,
    cx: &mut Context<SettingsWindow>,
) {
    view.data.unlocked_until.insert(profile.to_owned(), until);
    view.data.logins.reset();
    view.data.lock_timer = Some(cx.spawn(async move |this, cx| {
        loop {
            let next = this.update(cx, |this, cx| {
                if lock_ended(this) {
                    cx.notify();
                }
                model::next_lock_check(this.data.unlocked_until.values().copied(), now_ms())
            });
            let Ok(Some(wait)) = next else {
                return;
            };
            cx.background_executor().timer(wait).await;
        }
    }));
}

/// A click on something that needs `profile` unlocked: false once it isn't, and the window redraws locked.
fn click_unlocked(
    view: &mut SettingsWindow,
    profile: &str,
    cx: &mut Context<SettingsWindow>,
) -> bool {
    if lock_ended(view) {
        cx.notify();
    }
    unlocked(view, profile)
}

fn load(view: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    super::data::fetch(
        view,
        |d| &mut d.password_autofill,
        profile,
        PrefsGet {
            name: MANAGER_PREF.to_owned(),
        },
        model::Manager::read,
        cx,
    );
    // The list is behind Touch ID: a profile that isn't unlocked shows nothing.
    if unlocked(view, profile) && view.data.logins.want(profile) {
        view.data.never_saved_problem = None;
        let key = profile.to_owned();
        ask(
            view,
            profile,
            PasswordsList {},
            cx,
            move |this, list, cx| {
                let Ok(list) = list else {
                    return this.data.logins.answer(&key, None);
                };
                let exceptions = PasswordsExceptions {};
                ask(this, &key.clone(), exceptions, cx, move |this, never, _| {
                    let never = never.map(|never| never.origins).unwrap_or_default();
                    let never_keys: Vec<u64> = never
                        .iter()
                        .map(|origin| {
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            ("never", origin).hash(&mut h);
                            h.finish()
                        })
                        .collect();
                    let saved = Saved {
                        logins: list.passwords,
                        never,
                        never_rows: Rc::new(LongRows::new(never_keys)),
                        found: RefCell::default(),
                    };
                    this.data.logins.answer(&key, Some(Rc::new(saved)));
                });
            },
        );
    }
}

fn unlock(this: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    let key = profile.to_owned();
    ask(this, profile, PasswordsUnlock {}, cx, move |this, a, cx| {
        if a.is_ok_and(|a| a.unlocked) {
            unlock_until(this, &key, now_ms() + model::UNLOCK_MS, cx);
        }
    });
}

fn in_applications() -> bool {
    std::env::current_exe()
        .map(|p| p.starts_with("/Applications"))
        .unwrap_or(false)
}

/// Import CSV…: a file the person picks, each of its logins saved in turn.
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
    if this.data.importing {
        return;
    }
    this.data.importing = true;
    this.data.import_status = model::IMPORTING.to_owned();
    cx.notify();
    let path = path.to_owned();
    let read = cx
        .background_executor()
        .spawn(async move { read_csv(&path) });
    let (host, profile) = (this.host.clone(), profile.to_owned());
    let period = host.sharing_period();
    cx.spawn(async move |this, cx| {
        let status = match read.await {
            Ok(rows) => {
                let import = save_rows(&host, &profile, rows, cx).await;
                if import.not_saved > 0 {
                    host.finished(
                        period,
                        FeatureOutcome::PasswordsNotImported(import.not_saved),
                    );
                }
                import.text()
            }
            Err(problem) => problem,
        };
        let _ = this.update(cx, |this, cx| {
            this.data.importing = false;
            this.data.import_status = status;
            this.data.logins.reset();
            cx.notify();
        });
    })
    .detach();
}

/// The logins in a CSV file, or the line that says why it has none.
fn read_csv(path: &str) -> Result<Vec<(String, String, String)>, String> {
    let text = std::fs::read_to_string(path)
        .map(Zeroizing::new)
        .map_err(|_| model::IMPORT_UNREADABLE.to_owned())?;
    let mut rows = bay_import::parse_passwords_csv(&text)
        .map_err(|e| format!("Couldn’t import that file: {}.", e.message))?;
    let logins = model::importable(&rows);
    bay_import::wipe(&mut rows);
    Ok(logins)
}

/// Saves each login, going on past the ones the engine refuses.
async fn save_rows(
    host: &Host,
    profile: &str,
    rows: Vec<(String, String, String)>,
    cx: &mut AsyncApp,
) -> Import {
    let existing = answer_of(host, profile, PasswordsList {}, cx).await;
    let mut import = Import::new(existing.map(|list| list.passwords).unwrap_or_default());
    for (origin, username, password) in rows {
        let add = PasswordsAdd {
            origin: origin.clone(),
            username: username.clone(),
            password: password.into(),
        };
        let answer = answer_of(host, profile, add, cx).await;
        import.count(Login { origin, username }, answer);
    }
    import
}

/// An engine call's answer, which comes whether or not Settings is still open.
async fn answer_of<S: Service>(
    host: &Host,
    profile: &str,
    service: S,
    cx: &mut AsyncApp,
) -> Result<S::Answer, Refused> {
    let (tx, rx) = futures::channel::oneshot::channel();
    cx.update(|cx| {
        host.ask_engine(profile, service, cx, move |answer| {
            let _ = tx.send(answer);
        })
    });
    rx.await.unwrap_or_else(|_| Err(Refused::unanswered()))
}

fn export_csv(
    profile: &str,
    to_passwords: bool,
    window: &gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    let parent = bay_platform::services::ServiceParent::from_window(window);
    bay_platform::privacy::export_passwords(parent, profile, move |a| {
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
            "Couldn’t write the file. Try another folder.".to_owned()
        } else {
            String::new()
        };
    });
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "passwords", cx);
    let profile = data::profile_of(view, &space, cx);
    lock_ended(view);
    load(view, &profile, cx);
    let preference = view.data.password_autofill.value.as_ref();
    let sharing: Vec<String> = kit::spaces(view, cx)
        .into_iter()
        .filter(|(id, _)| *id != space && data::profile_of(view, id, cx) == profile)
        .map(|(_, name)| name)
        .collect();
    let picker = kit::space_picker(view, "passwords", roles, cx);
    let manager = if let Some(Some(pref)) = preference {
        let autofill = pref.autofill;
        let description =
            model::manager_description(autofill, model::shared_note(&sharing).as_deref());
        if let Some(control) = &pref.control {
            status_row(
                roles,
                Setting::PasswordManager,
                &format!("{description} {control}"),
                None,
            )
        } else {
            let p = profile.clone();
            let this = cx.entity().downgrade();
            pop_up_row(
                roles,
                Setting::PasswordManager,
                Some(&description),
                &model::MANAGERS,
                if autofill { "bay" } else { "none" },
                move |choice, cx| {
                    let set = PrefsSet {
                        name: MANAGER_PREF.to_owned(),
                        value: (choice == "bay").into(),
                    };
                    let key = p.clone();
                    let _ = this.update(cx, |this, cx| {
                        ask(this, &key.clone(), set, cx, move |this, _, _| {
                            // Read the effective preference even if the engine rejected the write.
                            if this.data.password_autofill.is_for(&key) {
                                this.data.password_autofill.reset();
                            }
                        });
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
        status_row(roles, Setting::PasswordManager, note, None)
    };
    let import = {
        let p = profile.clone();
        kit::action(
            "import-passwords",
            "Import CSV…",
            Kind::Normal,
            !view.data.importing,
            roles,
            cx.listener(move |_, _, window, cx| import_csv(&p, window, cx)),
        )
    };
    let export = {
        let p = profile.clone();
        kit::action(
            "export-passwords",
            "Export CSV…",
            Kind::Normal,
            true,
            roles,
            cx.listener(move |_, _, window, cx| export_csv(&p, false, window, cx)),
        )
    };
    let export_to_passwords = {
        let profile = profile.clone();
        kit::action(
            "export-to-passwords",
            "Export to Passwords…",
            Kind::Normal,
            true,
            roles,
            cx.listener(move |_, _, window, cx| export_csv(&profile, true, window, cx)),
        )
    };
    let import_line = if view.data.import_status.is_empty() {
        "From a CSV file another browser or password manager made.".to_owned()
    } else {
        view.data.import_status.clone()
    };
    let export_line = if view.data.export_status.is_empty() {
        "To a CSV file, which anyone who opens it can read.".to_owned()
    } else {
        view.data.export_status.clone()
    };
    let mut out = vec![
        kit::header(roles, "Saving and filling", Some(&model::storage()), picker),
        group(roles, {
            let mut rows = vec![
                manager,
                row(
                    roles,
                    Setting::ImportPasswords,
                    Some(&import_line),
                    Some(import),
                ),
                row(
                    roles,
                    Setting::ExportPasswords,
                    Some(&export_line),
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::SMALL))
                            .child(export)
                            .when(bay_platform::capabilities::CURRENT.mac_integration, |d| {
                                d.child(export_to_passwords)
                            })
                            .into_any_element(),
                    ),
                ),
            ];
            if bay_platform::capabilities::CURRENT.mac_integration {
                super::engines::read_passkeys(view);
                if let Some(access) = view.pane_state.passkey_access {
                    let note = if access.status == model::PasskeyStatus::Unavailable {
                        "This build can’t connect Apple’s extension to the Passwords app."
                    } else if !access.apple_passwords {
                        "Apple’s browser helper is unavailable. Check for macOS and Safari updates."
                    } else {
                        "Apple’s extension fills passwords and verification codes in Chromium. Open it once to pair it."
                    };
                    let store = access.apple_passwords.then(|| {
                        let p = profile.clone();
                        kit::action(
                            "icloud-passwords-store",
                            "View in Web Store",
                            Kind::Normal,
                            true,
                            roles,
                            cx.listener(move |this, _, _, cx| {
                                this.host.add_extension_from_store(
                                    model::ICLOUD_PASSWORDS_STORE,
                                    &p,
                                    cx,
                                )
                            }),
                        )
                    });
                    rows.push(status_row(roles, Setting::IcloudPasswords, note, store));
                }
                rows.push(row(
                    roles,
                    Setting::PasswordManagerApps,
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
            Notice::empty("lock.fill", "Passwords are locked", roles)
                .detail("Unlock with Touch ID or your login password to see them.")
                .action(
                    Button::new("unlock-passwords", "Unlock", roles)
                        .kind(Kind::Main)
                        .on_click(cx.listener(move |this, _, _, cx| unlock(this, &p, cx))),
                )
                .into_any_element(),
        );
        return out;
    }
    let search = view
        .data
        .password_search
        .get_or_insert_with(|| kit::text_field("Search passwords", "", cx))
        .clone();
    let query = search.read(cx).text().to_owned();
    let loaded = view.data.logins.value.as_ref();
    let list = match loaded {
        None => group(roles, vec![loading_row(roles)]),
        Some(None) => group(roles, vec![empty_row(roles, model::LIST_FAILED, None)]),
        Some(Some(saved)) => {
            let found = saved.matching(&query);
            if found.logins.is_empty() {
                let how = query
                    .trim()
                    .is_empty()
                    .then_some("Bay offers to save one after you sign in to a site.");
                group(
                    roles,
                    vec![empty_row(roles, model::empty_title(&query), how)],
                )
            } else {
                logins(view, roles, &profile, saved.clone(), found, cx)
            }
        }
    };
    let loaded = loaded.and_then(Option::as_deref);
    out.push(kit::header(
        roles,
        model::list_title(loaded.map(|saved| saved.logins.len())),
        None,
        None,
    ));
    if loaded.is_some_and(|saved| !saved.logins.is_empty()) {
        out.push(
            div()
                .mb(px(space::SMALL))
                .child(search_field(roles, &search, cx))
                .into_any_element(),
        );
    }
    out.push(list);
    if loaded.is_some_and(|saved| !saved.never.is_empty()) {
        out.push(section_header(
            roles,
            "Never saved",
            Some(
                view.data
                    .never_saved_problem
                    .unwrap_or("Sites where you chose “Never on This Site”."),
            ),
        ));
        let saved = view
            .data
            .logins
            .value
            .as_ref()
            .and_then(|s| s.as_ref())
            .expect("loaded is Some")
            .clone();
        out.push(never_saved(view, roles, &profile, saved, cx));
    }
    out
}

/// The sites where the person chose "Never on This Site", virtualized for large lists.
fn never_saved(
    view: &SettingsWindow,
    roles: &Roles,
    profile: &str,
    saved: Rc<Saved>,
    cx: &Context<SettingsWindow>,
) -> AnyElement {
    let (this, host, r, profile) = (
        cx.entity().downgrade(),
        view.host.clone(),
        *roles,
        Rc::<str>::from(profile),
    );
    let rows = saved.never_rows.clone();
    bay_widgets::ui::long_group(roles, rows, ONE_LINE_ROW, move |at, _, cx: &mut App| {
        let Some(origin) = saved.never.get(at) else {
            return div().into_any_element();
        };
        let (this, p, o) = (this.clone(), profile.clone(), origin.clone());
        let remove = kit::remove_button(
            format!("never-{origin}"),
            &format!("Remove {}", host_label(origin)),
            &r,
            move |_, _, cx| {
                let _ = this.update(cx, |this, cx| allow(this, &p, &o, cx));
            },
        );
        let icon = centered()
            .flex_none()
            .min_w(px(16.))
            .child(site_icon(&host, origin, &r, cx));
        Row::new(host_label(origin), &r)
            .icon(icon)
            .control(remove)
            .truncate()
            .into_any_element()
    })
    .into_any_element()
}

/// The logins a search found, each a row that opens its sheet.
fn logins(
    view: &SettingsWindow,
    roles: &Roles,
    profile: &str,
    saved: Rc<Saved>,
    found: Rc<Found>,
    cx: &Context<SettingsWindow>,
) -> AnyElement {
    let (this, host) = (cx.entity().downgrade(), view.host.clone());
    let (r, profile) = (*roles, Rc::<str>::from(profile));
    let rows = found.rows.clone();
    long_group(roles, rows, Row::TWO_LINES, move |at, _, cx: &mut App| {
        let login = &saved.logins[found.logins[at]];
        let id = SharedString::from(format!("login-{}|{}", login.origin, login.username));
        let name = model::username_label(&login.username).to_owned();
        let (this, p, login) = (this.clone(), profile.clone(), login.clone());
        Row::new(host_label(&login.origin), &r)
            .icon(site_icon(&host, &login.origin, &r, cx))
            .detail(name)
            .truncate()
            .opens()
            .on_click(id, move |_, _, cx| {
                let _ = this.update(cx, |this, cx| open_login(this, &p, &login, cx));
            })
            .into_any_element()
    })
}

/// Takes a site off “Never saved”.
fn allow(this: &mut SettingsWindow, profile: &str, origin: &str, cx: &mut Context<SettingsWindow>) {
    if !click_unlocked(this, profile, cx) {
        return;
    }
    let origin = origin.to_owned();
    ask(
        this,
        profile,
        PasswordsAllow { origin },
        cx,
        |this, answer, _| match answer {
            Ok(_) => this.data.logins.reset(),
            Err(_) => this.data.never_saved_problem = Some(model::ALLOW_FAILED),
        },
    );
}

fn open_login(
    this: &mut SettingsWindow,
    profile: &str,
    login: &Login,
    cx: &mut Context<SettingsWindow>,
) {
    if !click_unlocked(this, profile, cx) {
        return;
    }
    this.data.sheet = Some(Sheet::Password(PasswordSheet {
        identity: Rc::new(()),
        profile: profile.to_owned(),
        login: login.clone(),
        secret: Secret::Loading(Purpose::Hold),
        editing: None,
        changing: false,
        problem: None,
    }));
    reveal(this, cx);
    cx.notify();
}

/// The open password sheet.
fn open_sheet(this: &mut SettingsWindow) -> Option<&mut PasswordSheet> {
    match this.data.sheet.as_mut() {
        Some(Sheet::Password(sheet)) => Some(sheet),
        _ => None,
    }
}

/// The sheet an engine call was made from, while it's still the one open: its answer is dropped otherwise.
fn sheet_of<'a>(this: &'a mut SettingsWindow, identity: &Rc<()>) -> Option<&'a mut PasswordSheet> {
    open_sheet(this).filter(|sheet| Rc::ptr_eq(&sheet.identity, identity))
}

/// Asks the engine for the sheet's password, which may ask the person to unlock it.
fn reveal(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(sheet) = open_sheet(this) else {
        return;
    };
    let Login { origin, username } = sheet.login.clone();
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    let asked = PasswordsReveal { origin, username };
    ask(
        this,
        &profile.clone(),
        asked,
        cx,
        move |this, answer, cx| {
            let Some(sheet) = sheet_of(this, &identity) else {
                return;
            };
            let next = sheet.secret.answered(answer);
            if sheet.secret.password().is_some() {
                let until = this.data.unlocked_until.get(&profile).copied();
                let renewed = model::unlocked_by_reveal(until, now_ms());
                if until != Some(renewed) {
                    unlock_until(this, &profile, renewed, cx);
                }
            }
            follow(this, next, cx);
        },
    );
}

/// Does what a press in the sheet, or the engine's answer, leads to.
fn follow(this: &mut SettingsWindow, next: Next, cx: &mut Context<SettingsWindow>) {
    match next {
        Next::Nothing => {}
        Next::Ask => reveal(this, cx),
        Next::Edit => {
            let Some(sheet) = open_sheet(this) else {
                return;
            };
            let Some(password) = sheet.secret.password().cloned() else {
                return;
            };
            let username = sheet.login.username.clone();
            let fields = (
                kit::text_field("", &username, cx),
                kit::text_field("", &password, cx),
            );
            if let Some(sheet) = open_sheet(this) {
                sheet.editing = Some(fields);
            }
        }
    }
}

/// A press of the eye or of Edit. One that finds the unlock ended only shows that it has.
fn press(
    this: &mut SettingsWindow,
    pressed: fn(&mut Secret) -> Next,
    cx: &mut Context<SettingsWindow>,
) {
    cx.notify();
    if lock_ended(this) {
        return;
    }
    let Some(sheet) = open_sheet(this) else {
        return;
    };
    sheet.problem = None;
    let next = pressed(&mut sheet.secret);
    follow(this, next, cx);
}

/// Copies what `part` takes from the sheet, while its profile is unlocked.
fn copy(
    this: &mut SettingsWindow,
    part: fn(&PasswordSheet) -> Option<&str>,
    cx: &mut Context<SettingsWindow>,
) {
    let Some(profile) = open_sheet(this).map(|sheet| sheet.profile.clone()) else {
        return;
    };
    if click_unlocked(this, &profile, cx)
        && let Some(sheet) = open_sheet(this)
        && let Some(text) = part(sheet).filter(|text| !text.is_empty())
    {
        bay_widgets::copy_text(text, cx);
    }
}

/// Copy or Cut in the sheet's fields: once the unlock has ended they're locked instead.
fn keep_locked<A>(
    this: &mut SettingsWindow,
    _: &A,
    _: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    if lock_ended(this) {
        cx.stop_propagation();
        cx.notify();
    }
}

fn save(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    cx.notify();
    if lock_ended(this) {
        return;
    }
    let Some(sheet) = open_sheet(this) else {
        return;
    };
    if sheet.changing || sheet.secret.password().is_none() {
        return;
    }
    let Some((username, password)) = sheet.editing.as_ref() else {
        return;
    };
    let new_user = username.read(cx).text().to_owned();
    let new_password = password.read(cx).text().to_owned();
    let Login { origin, username } = sheet.login.clone();
    let update = PasswordsUpdate {
        new_username: (new_user != username).then_some(new_user),
        new_password: (!new_password.is_empty()).then(|| new_password.into()),
        origin,
        username,
    };
    change(this, update, model::Refusal::save_line, cx);
}

/// Has the engine change the sheet's login. The sheet closes once it's done; until then, and with `problem`'s line when
/// it wasn't, it stays as it is.
fn change(
    this: &mut SettingsWindow,
    service: impl Service<Answer = Done>,
    problem: fn(model::Refusal) -> &'static str,
    cx: &mut Context<SettingsWindow>,
) {
    let Some(sheet) = open_sheet(this) else {
        return;
    };
    sheet.changing = true;
    sheet.problem = None;
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    let period = this.host.sharing_period();
    ask(this, &profile, service, cx, move |this, answer, _| {
        this.data.logins.reset();
        let changed = answer.map_err(model::Refusal::from);
        if matches!(changed, Err(refusal) if refusal != model::Refusal::Cancelled) {
            this.host
                .finished(period, FeatureOutcome::PasswordChangeFailed);
        }
        let Some(sheet) = sheet_of(this, &identity) else {
            return;
        };
        match changed {
            Ok(_) => this.data.sheet = None,
            Err(refusal) => {
                sheet.changing = false;
                sheet.problem = Some(problem(refusal));
            }
        }
    });
}

fn remove(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    cx.notify();
    if lock_ended(this) {
        return;
    }
    let Some(sheet) = open_sheet(this) else {
        return;
    };
    let options = ConfirmOptions::new(
        &format!(
            "Delete the password for {}?",
            host_label(&sheet.login.origin)
        ),
        "You won’t be able to sign in with it automatically anymore.",
        "Delete",
    )
    .destructive();
    let Login { origin, username } = sheet.login.clone();
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    this.host.confirm_in(options, cx, move |this, cx| {
        let still = click_unlocked(this, &profile, cx);
        let Some(sheet) = sheet_of(this, &identity) else {
            return;
        };
        if still {
            let remove = PasswordsRemove { origin, username };
            change(this, remove, |_| model::DELETE_FAILED, cx);
        } else {
            sheet.problem = Some(model::DELETE_LOCKED);
        }
        cx.notify();
    });
}

pub(super) fn sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    lock_ended(view);
    let Some(Sheet::Password(sheet)) = view.data.sheet.as_ref() else {
        return None;
    };
    let open = unlocked(view, &sheet.profile);
    let login = sheet.login.clone();
    let (label, revealed) = (sheet.secret.label(), sheet.secret.is_shown());
    let can_copy = open && sheet.secret.password().is_some_and(|p| !p.is_empty());
    let changing = sheet.changing;
    let line = match (sheet.problem, sheet.secret.note()) {
        (Some(problem), _) => Some((problem, roles.problem)),
        (None, note) => note.map(|note| (note, roles.text_second)),
    }
    .map(|(line, color)| {
        kit::note(line, color)
            .mt(px(space::ITEM))
            .into_any_element()
    });
    let editing = sheet.editing.clone();
    let text = |s: &str, mono: bool| {
        text_in(TextRole::Body, roles.text)
            .when(mono, |d| d.font_family(bay_widgets::tokens::mono_font()))
            .child(SharedString::from(s.to_owned()))
    };
    let eye = kit::icon_button(
        "password-eye",
        if revealed { "eye.slash" } else { "eye" },
        if revealed { "Hide" } else { "Show" },
        false,
        roles,
    )
    .on_click(cx.listener(|this, _, _, cx| press(this, Secret::press_eye, cx)));
    let username_control = match &editing {
        Some((field, _)) => field_box(roles, field, Some(220.)),
        None => div()
            .flex()
            .items_center()
            .gap(px(space::TIGHT))
            .child(text(&login.username, false))
            .child(
                kit::icon_button("copy-username", "doc.on.doc", "Copy Username", !open, roles)
                    .when(open, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            copy(this, |sheet| Some(&sheet.login.username), cx)
                        }))
                    }),
            )
            .into_any_element(),
    };
    let password_control = match &editing {
        Some((_, field)) => {
            field.update(cx, |field, cx| field.set_masked(!revealed, cx));
            field_box(roles, field, Some(220.))
        }
        None => div()
            .flex()
            .items_center()
            .gap(px(space::TIGHT))
            .child(text(&label, revealed))
            .child(eye)
            .child(
                kit::icon_button(
                    "copy-password",
                    "doc.on.doc",
                    "Copy Password",
                    !can_copy,
                    roles,
                )
                .when(can_copy, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        copy(
                            this,
                            |sheet| sheet.secret.password().map(|p| p.as_str()),
                            cx,
                        )
                    }))
                }),
            )
            .into_any_element(),
    };
    let right = if editing.is_some() {
        vec![
            kit::sheet_action(
                "password-cancel",
                "Cancel",
                Kind::Normal,
                true,
                roles,
                cx.listener(|this, _, _, cx| {
                    if let Some(sheet) = open_sheet(this) {
                        sheet.editing = None;
                        sheet.problem = None;
                    }
                    cx.notify();
                }),
            ),
            kit::sheet_action(
                "password-save",
                "Save",
                Kind::Main,
                !changing,
                roles,
                cx.listener(|this, _, _, cx| save(this, cx)),
            ),
        ]
    } else {
        vec![
            kit::sheet_action(
                "password-edit",
                "Edit",
                Kind::Normal,
                true,
                roles,
                cx.listener(|this, _, _, cx| press(this, Secret::press_edit, cx)),
            ),
            kit::close_button("password-done", "Done", Kind::Main, roles, cx),
        ]
    };
    let mut body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .child(site_icon(&view.host, &login.origin, roles, cx))
            .child(
                div()
                    .flex_1()
                    .child(kit::sheet_title(host_label(&login.origin))),
            )
            .into_any_element(),
        div()
            .mt(px(space::ROW))
            .capture_action(cx.listener(keep_locked::<text_input::Copy>))
            .capture_action(cx.listener(keep_locked::<text_input::Cut>))
            .child(group(
                roles,
                vec![
                    row(roles, "Website", Some(&login.origin), None),
                    row(roles, "Username", None, Some(username_control)),
                    row(roles, "Password", None, Some(password_control)),
                ],
            ))
            .into_any_element(),
    ];
    body.extend(line);
    body.push(kit::buttons(
        vec![kit::sheet_action(
            "password-delete",
            "Delete",
            Kind::Destructive,
            open && !changing,
            roles,
            cx.listener(|this, _, _, cx| remove(this, cx)),
        )],
        right,
    ));
    Some(kit::sheet_frame("password", 440., roles, body, cx))
}
