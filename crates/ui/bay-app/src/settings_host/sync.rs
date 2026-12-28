//! Settings › Spaces & Sync's sync, its pages and its sheets: turning sync on or joining
//! with the recovery phrase, the folder, the status, phones, which spaces and what sync, the devices; the recovery kit,
//! the phrase, connecting another device, adding a phone, stopping. Sync itself is crate::sync's thread.

#[cfg(feature = "harness")]
use crate::app::Shell;
use crate::settings::SettingsWindow;
use bay_runtime::extensions::middle_ellipsis;
use bay_runtime::settings_nav::{Page, Setting};
use bay_runtime::settings_panes::sync as model;
use bay_settings::controls::{
    centered, empty_row, group, icon_row, next_group, page_row, row_with, section_header,
    switch_row,
};
use bay_settings::kit::{self, Kind};
use bay_sync_engine::ui::{phone_problem, status_line, word_count};
use bay_sync_engine::{FolderInfo, PhraseOutcome, SyncStatus, SyncUi};
use bay_theme::design::{Roles, space};
use bay_widgets::Icon;
use bay_widgets::MenuItem;
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{Button, Notice, Switch, ink};
use gpui::{AnyElement, Context, Entity, Image, SharedString, Window, div, prelude::*, px};
#[cfg(feature = "harness")]
pub use sheets::{check_sheet, open_sheet};
use std::sync::Arc;

#[cfg(feature = "harness")]
mod probe;
#[cfg(not(feature = "harness"))]
mod probe {
    use gpui::{AnyElement, IntoElement};

    pub(super) fn clear() {}

    pub(super) fn track(_id: &'static str, element: impl IntoElement) -> AnyElement {
        element.into_any_element()
    }
}
mod sheets;

pub(super) use sheets::sync_sheet;

/// What the row that turns sync on, or says how it's doing, is called.
const TITLE: &str = "Sync between your devices";

const INTRO: &str = "Keeps your spaces, history, passwords and settings the same on your devices, end-to-end encrypted, through a folder you choose.";

/// The note under it while it's off.
const NO_SERVER: &str = "No account, no server. Only your recovery phrase opens the folder.";

/// The words of a recovery phrase.
const WORDS: usize = 24;

/// What Sync keeps while Settings is open: its sheet, the last failure, and whether a step is running.
#[derive(Default)]
pub struct SyncPane {
    pub sheet: Option<SyncSheet>,
    pub failure: Option<String>,
    pub busy: bool,
}

/// A sheet over the pane (SyncSheets.tsx).
pub enum SyncSheet {
    Kit {
        preview: Option<Arc<Image>>,
        saved: Option<String>,
        /// The last save didn't go through.
        failed: bool,
    },
    Phrase {
        input: Entity<TextInput>,
        busy: bool,
        error: Option<String>,
    },
    Connect {
        qr: Option<Arc<Image>>,
        words: Option<Vec<String>>,
    },
    AddPhone {
        input: Entity<TextInput>,
        busy: bool,
        error: Option<String>,
        digits: Option<String>,
        done: bool,
    },
    Stop,
    Delete {
        understood: bool,
        busy: bool,
    },
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

fn ago(at: i64) -> String {
    model::ago(at as f64, now_ms())
}

/// Runs `then` in the window with a request's answer.
fn answered<T: Send + 'static>(
    answer: futures::channel::oneshot::Receiver<T>,
    cx: &mut Context<SettingsWindow>,
    then: impl FnOnce(&mut SettingsWindow, T, &mut Context<SettingsWindow>) + 'static,
) {
    cx.spawn(async move |this, cx| {
        let Ok(value) = answer.await else { return };
        let _ = this.update(cx, |view, cx| {
            then(view, value, cx);
            cx.notify();
        });
    })
    .detach();
}

/// A step is running.
fn busy(view: &SettingsWindow) -> bool {
    view.slot_ref::<SyncPane>().is_some_and(|pane| pane.busy)
}

/// A queued menu choice still matches the pane it was offered on: Sync on or off as it was, and no sheet opened since.
fn still_offered(view: &SettingsWindow, enabled: bool) -> bool {
    view.slot_ref::<SyncPane>()
        .is_none_or(|pane| pane.sheet.is_none())
        && crate::sync::ui().enabled == enabled
}

/// Shows a sheet; the ones that draw the key ask for it.
pub fn show(view: &mut SettingsWindow, name: &str, cx: &mut Context<SettingsWindow>) {
    probe::clear();
    let sheet = match name {
        "kit" => SyncSheet::Kit {
            preview: None,
            saved: None,
            failed: false,
        },
        "phrase" => SyncSheet::Phrase {
            input: {
                let input = kit::text_field("Enter your 24-word recovery phrase", "", cx);
                input.update(cx, |field, cx| field.set_multiline(4, cx));
                input
            },
            busy: false,
            error: None,
        },
        "connect" => SyncSheet::Connect {
            qr: None,
            words: None,
        },
        "addPhone" => SyncSheet::AddPhone {
            input: kit::text_field("ABCD-EFGH", "", cx),
            busy: false,
            error: None,
            digits: None,
            done: false,
        },
        "stop" => SyncSheet::Stop,
        "delete" => SyncSheet::Delete {
            understood: false,
            busy: false,
        },
        _ => return,
    };
    let wants_key = matches!(sheet, SyncSheet::Kit { .. } | SyncSheet::Connect { .. });
    if let SyncSheet::Phrase { input, .. } | SyncSheet::AddPhone { input, .. } = &sheet {
        cx.subscribe(
            input,
            |view, changed, _: &bay_widgets::text_input::TextChanged, cx| {
                match view.slot::<SyncPane>().sheet.as_mut() {
                    Some(SyncSheet::Phrase { input, error, .. }) if *input == changed => {
                        *error = None
                    }
                    Some(SyncSheet::AddPhone { input, error, .. }) if *input == changed => {
                        *error = None;
                        input.update(cx, |field, cx| {
                            let code = bay_sync_engine::normalize_code(field.text());
                            if bay_sync_engine::is_code(&code) {
                                let formatted = bay_sync_engine::format_code(&code);
                                if field.text() != formatted {
                                    field.set_text(formatted, cx);
                                    field.move_to_end(cx);
                                }
                            }
                        });
                    }
                    _ => {}
                }
                cx.notify();
            },
        )
        .detach();
    }
    if let SyncSheet::AddPhone { input, .. } = &sheet {
        cx.subscribe(input, |view, submitted, _: &bay_widgets::text_input::TextSubmitted, cx| {
            if matches!(view.slot::<SyncPane>().sheet.as_ref(), Some(SyncSheet::AddPhone { input, .. }) if *input == submitted) {
                sheets::find_phone(view, cx);
            }
        }).detach();
    }
    // The phrase and phone code fields take focus as the sheet opens (autoFocus).
    let field = match &sheet {
        SyncSheet::Phrase { input, .. } | SyncSheet::AddPhone { input, .. } => {
            Some(gpui::Focusable::focus_handle(input.read(cx), cx))
        }
        _ => None,
    };
    if let (Some(field), Some(window)) = (field, crate::settings::window(cx)) {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| field.focus(window, cx));
        });
    }
    view.slot::<SyncPane>().sheet = Some(sheet);
    cx.notify();
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    if !wants_key {
        return;
    }
    let entropy = handle.entropy();
    answered(handle.recovery_words(), cx, move |_, words, cx| {
        answered(entropy, cx, move |view, entropy, _| {
            let (Some(words), Some(entropy)) = (words, entropy) else {
                return;
            };
            match view.slot::<SyncPane>().sheet.as_mut() {
                Some(SyncSheet::Kit { preview, .. }) => {
                    *preview = crate::sync::kit::preview(&words, &entropy, 168.);
                }
                Some(SyncSheet::Connect { qr, .. }) => {
                    *qr = crate::sync::kit::qr_image(&entropy, 6);
                }
                _ => {}
            }
        });
    });
}

/// Closes the sheet, if there's one.
pub(super) fn dismiss(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) -> bool {
    let open = view.slot::<SyncPane>().sheet.is_some();
    if open {
        close(view, cx);
    }
    open
}

fn close(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    if let Some(SyncSheet::Delete { busy, .. }) = view.slot::<SyncPane>().sheet.as_ref() {
        if !busy {
            sheets::finish_stop(view, false, cx);
        }
        return;
    }
    if matches!(
        view.slot::<SyncPane>().sheet,
        Some(SyncSheet::AddPhone { .. })
    ) && let Some(handle) = crate::sync::handle()
    {
        handle.forget_phone();
    }
    view.slot::<SyncPane>().sheet = None;
    cx.notify();
}

/// How wide a row's icon stands here, so every title starts on one edge.
const SYNC_ICON: f32 = 28.;

/// Sync's round icon, filled with the accent when on (SyncIcon).
fn sync_icon(on: bool, roles: &Roles) -> AnyElement {
    let d = centered().size(px(SYNC_ICON)).rounded_full();
    let d = if on {
        d.bg(ink(roles.accent))
    } else {
        d.bg(ink(roles.control))
            .border(px(1.))
            .border_color(ink(roles.control_edge))
    };
    d.child(
        Icon::new("arrow.triangle.2.circlepath")
            .size(13.)
            .weight(600)
            .color(ink(if on { roles.on_accent } else { roles.icon })),
    )
    .into_any_element()
}

fn symbol(name: &str, roles: &Roles) -> AnyElement {
    centered()
        .w(px(SYNC_ICON))
        .h(px(20.))
        .flex_none()
        .child(Icon::new(name).size(15.).color(ink(roles.icon)))
        .into_any_element()
}

/// Spaces & Sync › Sync: turning it on, or its state and the pages it opens. Nothing in a build without it.
pub(super) fn section(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let ui = crate::sync::ui();
    if ui.status == SyncStatus::Unavailable {
        return Vec::new();
    }
    let info = crate::sync::folder_info();
    let mut out = vec![section_header(roles, "Sync", Some(INTRO))];
    if ui.enabled {
        out.extend(on(&ui, &info, roles, cx));
    } else {
        out.extend(off(view, &ui, &info, roles, cx));
    }
    out
}

/// In place of a page of sync's while it's off.
fn needs_sync(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let up = Page::of("spaces");
    let go = Button::new("sync-go-on", format!("Go to {}", up.title), roles)
        .on_click(cx.listener(move |view, _, _, cx| view.go(up.id, cx)));
    vec![
        Notice::empty("arrow.triangle.2.circlepath", "Sync is off", roles)
            .detail("Turn it on to choose what syncs and see your devices.")
            .action(go)
            .into_any_element(),
    ]
}

/// The most of the sync folder's path its row shows, on one line; its tooltip has the rest.
const PATH_LENGTH: usize = 52;

fn folder_row(info: &FolderInfo, roles: &Roles, control: Option<AnyElement>) -> AnyElement {
    let shown = model::folder_label(&info.path);
    let path = div()
        .id("sync-folder-path")
        .truncate()
        .child(SharedString::from(middle_ellipsis(&shown, PATH_LENGTH)))
        .when(shown.chars().count() > PATH_LENGTH, |d| {
            d.tooltip(bay_widgets::tooltip(shown.clone()))
        });
    row_with(roles, Setting::SyncFolder, |row| {
        row.icon(symbol("folder", roles))
            .detail(path)
            .when_some(control, |row, control| row.control(control))
    })
}

fn choose_folder(cx: &mut Context<SettingsWindow>) {
    let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Choose".into()),
    });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        if let Some(handle) = crate::sync::handle() {
            handle.set_folder(&path.to_string_lossy());
        }
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

fn turn_on(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    if busy(view) {
        return;
    }
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    view.slot::<SyncPane>().busy = true;
    view.slot::<SyncPane>().failure = None;
    cx.notify();
    let folder = crate::sync::folder_info().path;
    let period = crate::telemetry::epoch();
    let answer = handle.turn_on(&folder);
    cx.spawn(async move |this, cx| {
        let result = answer
            .await
            .unwrap_or_else(|_| Err("Sync stopped.".to_owned()));
        let _ = this.update(cx, |view, cx| {
            view.slot::<SyncPane>().busy = false;
            match result {
                Ok(()) => {
                    crate::feature_metrics::sync_changed(period, true);
                    show(view, "kit", cx)
                }
                Err(error) => view.slot::<SyncPane>().failure = Some(error),
            }
            cx.notify();
        });
    })
    .detach();
}

// MARK: Off

fn off(
    view: &SettingsWindow,
    ui: &SyncUi,
    info: &FolderInfo,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let no_icloud = crate::platform::capabilities::CURRENT.mac_integration
        && info.is_default
        && !info.icloud_available;
    let has_data = info.has_sync_data;
    let description = match (&ui.error, ui.status) {
        (Some(error), SyncStatus::Reset) => error.clone(),
        _ if has_data => "This folder already has synced data. Enter the recovery phrase from one of your other devices.".into(),
        _ => "Off".into(),
    };
    let phrase = |kind, enabled| {
        kit::button(
            "sync-phrase",
            "Enter Recovery Phrase…",
            kind,
            enabled,
            roles,
        )
        .on_click(cx.listener(|view, _, _, cx| show(view, "phrase", cx)))
    };
    let buttons = if has_data {
        div()
            .flex()
            .gap(px(space::SMALL))
            .child(
                kit::button("sync-other", "Other Options", Kind::Normal, true, roles).on_click(
                    cx.listener(move |_, _, window, cx| {
                        let items = [
                            MenuItem::action("new", "Set Up Without Another Device")
                                .enabled(!no_icloud),
                            MenuItem::action("phrase", "Enter Recovery Phrase…"),
                        ];
                        let this = cx.weak_entity();
                        crate::platform::menus::show(
                            window,
                            items.into(),
                            cx,
                            move |answer, cx| {
                                let Ok(choice) = answer else { return };
                                let _ = this.update(cx, |view, cx| {
                                    // The menu waited; act only while Sync is still off with no sheet up.
                                    if !still_offered(view, false) {
                                        return;
                                    }
                                    match choice.as_deref() {
                                        Some("new") => turn_on(view, cx),
                                        Some("phrase") => show(view, "phrase", cx),
                                        _ => {}
                                    }
                                });
                            },
                        );
                    }),
                ),
            )
            .child(phrase(Kind::Main, true))
    } else {
        div()
            .flex()
            .gap(px(space::SMALL))
            .child(phrase(Kind::Normal, !no_icloud))
            .child(
                kit::button(
                    "sync-turn-on",
                    if busy(view) {
                        "Turning On…"
                    } else {
                        "Turn On Sync"
                    },
                    Kind::Main,
                    !no_icloud && !busy(view),
                    roles,
                )
                .on_click(cx.listener(|view, _, _, cx| turn_on(view, cx))),
            )
    };
    let mut rows = vec![
        icon_row(
            roles,
            sync_icon(false, roles),
            TITLE,
            Some(&description),
            Some(buttons.into_any_element()),
        ),
        folder_row(
            info,
            roles,
            Some(kit::action(
                "sync-folder",
                "Choose…",
                Kind::Normal,
                true,
                roles,
                cx.listener(|_, _, _, cx| choose_folder(cx)),
            )),
        ),
    ];
    if no_icloud {
        rows.push(icon_row(
            roles,
            centered().w(px(SYNC_ICON)).h(px(20.)).child(Icon::new("exclamationmark.icloud")
                .size(14.)
                .color(ink(roles.problem))).into_any_element(),
            "iCloud Drive is off on this Mac",
            Some("Turn it on in System Settings, or choose another folder your Macs share, like one in Dropbox."),
            Some(kit::action("sync-icloud-settings", "Open iCloud Settings", Kind::Normal, true, roles, |_, _, _| { crate::platform::desktop::open_url("x-apple.systempreferences:com.apple.preferences.AppleIDPrefPane", |_| ()); })),
        ));
    }
    let failure = view
        .slot_ref::<SyncPane>()
        .and_then(|pane| pane.failure.clone());
    let mut out = vec![group(roles, rows)];
    if let Some(failure) = failure {
        out.push(
            kit::note(&failure, roles.problem)
                .mt(px(space::SMALL))
                .px(px(space::ROW))
                .into_any_element(),
        );
    }
    out.push(
        kit::note(NO_SERVER, roles.text_second)
            .mt(px(space::ROW))
            .px(px(space::ROW))
            .into_any_element(),
    );
    out
}

// MARK: On

fn advanced(info_exists: bool, window: &Window, cx: &mut Context<SettingsWindow>) {
    let items = [
        MenuItem::action("kit", "Save Recovery Kit…").symbol("arrow.down.doc"),
        MenuItem::action("copy", "Copy Recovery Code").symbol("doc.on.doc"),
        MenuItem::separator(),
        MenuItem::action("now", "Sync Now").symbol("arrow.triangle.2.circlepath"),
        MenuItem::action(
            "reveal",
            if cfg!(target_os = "macos") {
                "Show Sync Folder in Finder"
            } else if cfg!(target_os = "windows") {
                "Show Sync Folder in File Explorer"
            } else {
                "Show Sync Folder in Files"
            },
        )
        .symbol("folder")
        .enabled(info_exists),
        MenuItem::separator(),
        MenuItem::action("stop", "Stop Syncing…").symbol("xmark.circle"),
    ];
    let this = cx.weak_entity();
    crate::platform::menus::show(window, items.into(), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let _ = this.update(cx, |view, cx| match choice.as_deref() {
            // The menu waited; act only while Sync is still on with no sheet up.
            _ if !still_offered(view, true) => {}
            Some("kit") => show(view, "kit", cx),
            Some("copy") => crate::sync::kit::copy_words(cx),
            Some("now") => {
                if let Some(handle) = crate::sync::handle() {
                    drop(handle.sync_now());
                }
            }
            Some("reveal") => {
                let path = crate::sync::folder_info().path;
                cx.reveal_path(std::path::Path::new(&path));
            }
            Some("stop") => show(view, "stop", cx),
            _ => {}
        });
    });
}

fn on(
    ui: &SyncUi,
    info: &FolderInfo,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let locked = ui.status == SyncStatus::Locked;
    let line = status_line(ui.status, ui.last_synced_at, ui.pending, ago);
    let exists = info.exists;
    let first = if locked {
        kit::button(
            "sync-phrase",
            "Enter Recovery Phrase…",
            Kind::Main,
            true,
            roles,
        )
        .on_click(cx.listener(|view, _, _, cx| show(view, "phrase", cx)))
    } else {
        kit::button(
            "sync-connect",
            "Connect Another Device…",
            Kind::Normal,
            true,
            roles,
        )
        .on_click(cx.listener(|view, _, _, cx| show(view, "connect", cx)))
    };
    let buttons = div().flex().gap(px(space::SMALL)).child(first).child(
        kit::button("sync-advanced", "Advanced…", Kind::Normal, true, roles)
            .on_click(cx.listener(move |_, _, window, cx| advanced(exists, window, cx))),
    );
    let state = group(
        roles,
        vec![
            icon_row(
                roles,
                sync_icon(!locked, roles),
                TITLE,
                Some(&line),
                Some(buttons.into_any_element()),
            ),
            folder_row(info, roles, None),
        ],
    );
    let pages = next_group(
        roles,
        vec![
            page_row(roles, "syncContents", None, page_value("syncContents"), cx),
            page_row(roles, "syncDevices", None, page_value("syncDevices"), cx),
        ],
    );
    let mut out = vec![state, pages];
    if let Some(error) = ui
        .error
        .as_ref()
        .filter(|_| ui.status != SyncStatus::Updated)
    {
        out.push(
            div()
                .mt(px(space::SMALL))
                .px(px(space::ROW))
                .flex()
                .gap(px(space::LABEL))
                .child(
                    centered().w(px(14.)).h(px(15.)).flex_none().child(
                        Icon::new("exclamationmark.circle.fill")
                            .size(11.)
                            .color(ink(roles.problem)),
                    ),
                )
                .child(kit::note(error, roles.problem).flex_1())
                .into_any_element(),
        );
    }
    out
}

/// What a page of sync's is set to, for the row that opens it.
pub(super) fn page_value(page: &str) -> Option<String> {
    let ui = crate::sync::ui();
    match page {
        "syncContents" => {
            let all = model::DATA_TYPES.len();
            let every_space = ui.profiles.values().all(|link| link.enabled);
            let on = model::DATA_TYPES
                .iter()
                .filter(|(id, ..)| ui.types.get(id))
                .count();
            Some(match on {
                0 => "Nothing".to_owned(),
                on if on == all && every_space => "Everything".to_owned(),
                on => format!("{on} of {all}"),
            })
        }
        "syncDevices" => (!ui.devices.is_empty()).then(|| ui.devices.len().to_string()),
        _ => None,
    }
}

/// Spaces & Sync › What syncs: which spaces, and what in them.
pub(super) fn contents(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let ui = crate::sync::ui();
    if !ui.enabled {
        return needs_sync(roles, cx);
    }
    let mut out = Vec::new();
    out.push(section_header(
        roles,
        "Spaces",
        Some(if cfg!(target_os = "macos") {
            "The ones that sync on this Mac."
        } else {
            "The ones that sync on this device."
        }),
    ));
    type SpaceSummary = (String, String, String, Option<String>, Option<String>);
    let spaces: Vec<SpaceSummary> = {
        let b = view.host.store(cx);
        b.space_order
            .iter()
            .filter(|id| !bay_state::store::is_incognito_space(id))
            .filter_map(|id| b.spaces.get(id))
            .map(|s| {
                (
                    s.id.clone(),
                    s.name.clone(),
                    s.color.clone(),
                    s.icon.clone(),
                    s.theme
                        .as_ref()
                        .and_then(Option::as_ref)
                        .and_then(|t| t.colors.first())
                        .cloned(),
                )
            })
            .collect()
    };
    let mut space_rows: Vec<AnyElement> = spaces
        .iter()
        .map(|(id, name, colour, icon, theme_colour)| {
            let link = ui.profiles.get(id);
            let synced = link.is_some_and(|l| l.enabled);
            let space = id.clone();
            row_with_icon(
                roles,
                kit::space_badge(name, colour, theme_colour.as_deref(), icon.as_deref(), 24.),
                name,
                None,
                Switch::new(
                    SharedString::from(format!("sync-space-{id}")),
                    name.clone(),
                    synced,
                    roles,
                )
                .disabled(link.is_none())
                .on_click(move |_, _, _| {
                    if let Some(handle) = crate::sync::handle() {
                        handle.set_profile(&space, !synced);
                    }
                })
                .into_any_element(),
            )
        })
        .collect();
    for p in &ui.remote_profiles {
        let sync_id = p.sync_id.clone();
        space_rows.push(row_with_icon(
            roles,
            kit::space_badge(&p.name, &p.color, None, p.icon.as_deref(), 24.),
            &p.name,
            Some("On your other devices"),
            kit::action(
                SharedString::from(format!("sync-add-{}", p.sync_id)),
                if cfg!(target_os = "macos") {
                    "Add to This Mac"
                } else {
                    "Add to This Device"
                },
                Kind::Normal,
                true,
                roles,
                move |_, _, _| {
                    if let Some(handle) = crate::sync::handle() {
                        drop(handle.add_remote_profile(&sync_id));
                    }
                },
            ),
        ));
    }
    out.push(group(roles, space_rows));
    out.push(section_header(roles, "In each space", None));
    out.push(group(
        roles,
        model::DATA_TYPES
            .iter()
            .map(|(id, title, description)| {
                let on = ui.types.get(id);
                let kind = *id;
                switch_row(
                    roles,
                    SharedString::from(format!("sync-type-{id}")),
                    *title,
                    Some(description),
                    on,
                    true,
                    move |_, _, _| {
                        if let Some(handle) = crate::sync::handle() {
                            handle.set_type(kind, !on);
                        }
                    },
                )
            })
            .collect(),
    ));
    out
}

/// Spaces & Sync › Devices: the ones that sync, and adding a phone.
pub(super) fn devices(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let ui = crate::sync::ui();
    if !ui.enabled {
        return needs_sync(roles, cx);
    }
    let device_rows: Vec<AnyElement> = if ui.devices.is_empty() {
        vec![empty_row(
            roles,
            if cfg!(target_os = "macos") {
                "Just this Mac so far"
            } else {
                "Just this device so far"
            },
            Some("Other devices are listed here once they sync."),
        )]
    } else {
        ui.devices
            .iter()
            .map(|d| {
                let title = if d.current {
                    if cfg!(target_os = "macos") {
                        format!("{} (This Mac)", d.name)
                    } else {
                        format!("{} (This Device)", d.name)
                    }
                } else {
                    d.name.clone()
                };
                let description = if d.current {
                    status_line(ui.status, ui.last_synced_at, 0, ago)
                } else {
                    d.last_seen.map_or_else(
                        || "Hasn’t synced yet".to_owned(),
                        |at| format!("Last synced {}", ago(at)),
                    )
                };
                icon_row(
                    roles,
                    symbol("laptopcomputer", roles),
                    &title,
                    Some(&description),
                    None,
                )
            })
            .collect()
    };
    let mut out = vec![
        section_header(roles, "Your devices", None),
        group(roles, device_rows),
    ];

    out.push(section_header(
        roles,
        "Phones",
        Some("Phones sync through Bay’s relay, which holds the same encrypted files and can’t read them."),
    ));
    let relay_off = ui.status == SyncStatus::Locked;
    let relay_on = ui.relay;
    out.push(group(
        roles,
        vec![
            icon_row(
                roles,
                symbol("iphone", roles),
                "Add a phone",
                Some("With the code your iPhone or Android phone shows."),
                Some(
                    kit::button(
                        "sync-add-phone",
                        "Add a Phone…",
                        Kind::Normal,
                        !relay_off,
                        roles,
                    )
                    .on_click(cx.listener(|view, _, _, cx| show(view, "addPhone", cx)))
                    .into_any_element(),
                ),
            ),
            switch_row(
                roles,
                "sync-relay",
                "Sync through Bay’s relay",
                Some(if relay_on {
                    if cfg!(target_os = "macos") {
                        "On: phones see what this Mac syncs."
                    } else {
                        "On: phones see what this device syncs."
                    }
                } else {
                    "Off: only devices on your sync folder sync."
                }),
                relay_on,
                !relay_off,
                move |_, _, _| {
                    if let Some(handle) = crate::sync::handle() {
                        handle.set_relay(!relay_on);
                    }
                },
            ),
        ],
    ));
    out
}

fn row_with_icon(
    roles: &Roles,
    icon: AnyElement,
    title: &str,
    description: Option<&str>,
    control: AnyElement,
) -> AnyElement {
    icon_row(roles, icon, title, description, Some(control))
}

// MARK: Sheets

fn body(text: &str, roles: &Roles) -> AnyElement {
    kit::note(text, roles.text_second)
        .mt(px(space::LABEL))
        .into_any_element()
}

fn sheet_button(
    id: &'static str,
    title: &str,
    kind: Kind,
    enabled: bool,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
    pressed: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
) -> AnyElement {
    let press = cx.listener(move |view, _, _, cx| pressed(view, cx));
    probe::track(
        id,
        kit::sheet_action(id, title, kind, enabled, roles, press),
    )
}
