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
    SheetActions, action_row, centered, group, icon_box, icon_row, list_group, menu_in_view,
    next_group, page_row, row_with, section_header, sheet_note, switch_row,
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

const TITLE: &str = "Sync between your devices";
const INTRO: &str = "Keeps your spaces, history, passwords and settings the same on your devices, end-to-end encrypted, through a folder you choose.";
const NO_SERVER: &str = "No account, no server. Only your recovery phrase opens the folder.";
const WORDS: usize = 24;
const SYNC_ICON: f32 = 28.;
const PATH_LENGTH: usize = 52;
const DEVICE: &str = if cfg!(target_os = "macos") {
    "Mac"
} else {
    "device"
};
const DEVICE_TITLE: &str = if cfg!(target_os = "macos") {
    "Mac"
} else {
    "Device"
};

/// What Sync keeps while Settings is open: its sheet, the last failure, and whether a step is running.
#[derive(Default)]
pub struct SyncPane {
    pub sheet: Option<SyncSheet>,
    pub failure: Option<String>,
    pub busy: bool,
    pub folder_refreshed: bool,
}

#[derive(Default)]
pub struct KitSheet {
    pub preview: Option<Arc<Image>>,
    pub saved: Option<String>,
    /// The last save didn't go through.
    pub failed: bool,
}

pub struct PhraseSheet {
    pub input: Entity<TextInput>,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct ConnectSheet {
    pub qr: Option<Arc<Image>>,
    pub words: Option<Vec<String>>,
}

pub struct PhoneSheet {
    pub input: Entity<TextInput>,
    pub busy: bool,
    pub error: Option<String>,
    pub digits: Option<String>,
    pub done: bool,
}

#[derive(Default)]
pub struct DeleteSheet {
    pub understood: bool,
    pub busy: bool,
}

/// A sheet over the pane (SyncSheets.tsx).
pub enum SyncSheet {
    Kit(KitSheet),
    Phrase(PhraseSheet),
    Connect(ConnectSheet),
    AddPhone(PhoneSheet),
    Stop,
    Delete(DeleteSheet),
}

impl SyncPane {
    fn kit_mut(&mut self) -> Option<&mut KitSheet> {
        match &mut self.sheet {
            Some(SyncSheet::Kit(s)) => Some(s),
            _ => None,
        }
    }
    fn phrase_mut(&mut self) -> Option<&mut PhraseSheet> {
        match &mut self.sheet {
            Some(SyncSheet::Phrase(s)) => Some(s),
            _ => None,
        }
    }
    fn connect_mut(&mut self) -> Option<&mut ConnectSheet> {
        match &mut self.sheet {
            Some(SyncSheet::Connect(s)) => Some(s),
            _ => None,
        }
    }
    fn phone_mut(&mut self) -> Option<&mut PhoneSheet> {
        match &mut self.sheet {
            Some(SyncSheet::AddPhone(s)) => Some(s),
            _ => None,
        }
    }
    fn delete_mut(&mut self) -> Option<&mut DeleteSheet> {
        match &mut self.sheet {
            Some(SyncSheet::Delete(s)) => Some(s),
            _ => None,
        }
    }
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
        "kit" => SyncSheet::Kit(KitSheet::default()),
        "phrase" => {
            let input = kit::text_field("Enter your 24-word recovery phrase", "", cx);
            input.update(cx, |field, cx| field.set_multiline(4, cx));
            SyncSheet::Phrase(PhraseSheet {
                input,
                busy: false,
                error: None,
            })
        }
        "connect" => SyncSheet::Connect(ConnectSheet::default()),
        "addPhone" => SyncSheet::AddPhone(PhoneSheet {
            input: kit::text_field("ABCD-EFGH", "", cx),
            busy: false,
            error: None,
            digits: None,
            done: false,
        }),
        "stop" => SyncSheet::Stop,
        "delete" => SyncSheet::Delete(DeleteSheet::default()),
        _ => return,
    };
    let wants_key = matches!(sheet, SyncSheet::Kit(_) | SyncSheet::Connect(_));
    let input = match &sheet {
        SyncSheet::Phrase(s) => Some((&s.input, false)),
        SyncSheet::AddPhone(s) => Some((&s.input, true)),
        _ => None,
    };
    if let Some((input, is_phone)) = input {
        cx.subscribe(
            input,
            |view, changed, _: &bay_widgets::text_input::TextChanged, cx| {
                match view.slot::<SyncPane>().sheet.as_mut() {
                    Some(SyncSheet::Phrase(s)) if s.input == changed => s.error = None,
                    Some(SyncSheet::AddPhone(s)) if s.input == changed => {
                        s.error = None;
                        s.input.update(cx, |field, cx| {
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
        if is_phone {
            cx.subscribe(
                input,
                |view, submitted, _: &bay_widgets::text_input::TextSubmitted, cx| {
                    if view
                        .slot::<SyncPane>()
                        .phone_mut()
                        .is_some_and(|s| s.input == submitted)
                    {
                        sheets::find_phone(view, cx);
                    }
                },
            )
            .detach();
        }
        // The phrase and phone code fields take focus as the sheet opens (autoFocus).
        let field = gpui::Focusable::focus_handle(input.read(cx), cx);
        if let Some(window) = crate::settings::window(cx) {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| field.focus(window, cx));
            });
        }
    }
    view.slot::<SyncPane>().sheet = Some(sheet);
    cx.notify();
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    if name == "phrase" {
        handle.refresh_folder_info();
    }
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
                Some(SyncSheet::Kit(s)) => {
                    s.preview = crate::sync::kit::preview(&words, &entropy, 168.)
                }
                Some(SyncSheet::Connect(s)) => s.qr = crate::sync::kit::qr_image(&entropy, 6),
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
    match view.slot::<SyncPane>().sheet.as_ref() {
        Some(SyncSheet::Delete(s)) => {
            if !s.busy {
                sheets::finish_stop(view, false, cx);
            }
            return;
        }
        Some(SyncSheet::AddPhone(_)) => {
            if let Some(handle) = crate::sync::handle() {
                handle.forget_phone();
            }
        }
        _ => {}
    }
    view.slot::<SyncPane>().sheet = None;
    cx.notify();
}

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
    icon_box(SYNC_ICON, 20., name, 15., roles.icon)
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
    if !view.slot::<SyncPane>().folder_refreshed {
        view.slot::<SyncPane>().folder_refreshed = true;
        if let Some(handle) = crate::sync::handle() {
            handle.refresh_folder_info();
        }
    }
    let mut out = vec![section_header(roles, "Sync", Some(INTRO))];
    out.extend(if ui.enabled {
        on(&ui, &ui.folder_info, roles, cx)
    } else {
        off(view, &ui, &ui.folder_info, roles, cx)
    });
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
            .when_some(control, |r, c| r.control(c))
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
    let pane = view.slot::<SyncPane>();
    pane.busy = true;
    pane.failure = None;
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
                    show(view, "kit", cx);
                }
                Err(error) => view.slot::<SyncPane>().failure = Some(error),
            }
            cx.notify();
        });
    })
    .detach();
}

fn show_button(
    id: &'static str,
    title: &str,
    kind: Kind,
    enabled: bool,
    sheet: &'static str,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    kit::action(
        id,
        title,
        kind,
        enabled,
        roles,
        cx.listener(move |v, _, _, cx| show(v, sheet, cx)),
    )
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
    let buttons = if has_data {
        action_row(vec![
            kit::action(
                "sync-other",
                "Other Options",
                Kind::Normal,
                true,
                roles,
                cx.listener(move |_, _, window, cx| {
                    let items = vec![
                        MenuItem::action("new", "Set Up Without Another Device")
                            .enabled(!no_icloud),
                        MenuItem::action("phrase", "Enter Recovery Phrase…"),
                    ];
                    menu_in_view(window, items, cx, move |view, choice, cx| {
                        // The menu waited; act only while Sync is still off with no sheet up.
                        if !still_offered(view, false) {
                            return;
                        }
                        match choice {
                            "new" => turn_on(view, cx),
                            "phrase" => show(view, "phrase", cx),
                            _ => {}
                        }
                    });
                }),
            ),
            show_button(
                "sync-phrase",
                "Enter Recovery Phrase…",
                Kind::Main,
                true,
                "phrase",
                roles,
                cx,
            ),
        ])
    } else {
        action_row(vec![
            show_button(
                "sync-phrase",
                "Enter Recovery Phrase…",
                Kind::Normal,
                !no_icloud,
                "phrase",
                roles,
                cx,
            ),
            kit::action(
                "sync-turn-on",
                if busy(view) {
                    "Turning On…"
                } else {
                    "Turn On Sync"
                },
                Kind::Main,
                !no_icloud && !busy(view),
                roles,
                cx.listener(|view, _, _, cx| turn_on(view, cx)),
            ),
        ])
    };
    let mut rows = vec![
        icon_row(
            roles,
            sync_icon(false, roles),
            TITLE,
            Some(&description),
            Some(buttons),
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
            icon_box(SYNC_ICON, 20., "exclamationmark.icloud", 14., roles.problem),
            "iCloud Drive is off on this Mac",
            Some("Turn it on in System Settings, or choose another folder your Macs share, like one in Dropbox."),
            Some(kit::action("sync-icloud-settings", "Open iCloud Settings", Kind::Normal, true, roles, |_, _, _| {
                crate::platform::desktop::open_url("x-apple.systempreferences:com.apple.preferences.AppleIDPrefPane", |_| ());
            })),
        ));
    }
    let mut out = vec![group(roles, rows)];
    if let Some(failure) = view
        .slot_ref::<SyncPane>()
        .and_then(|pane| pane.failure.clone())
    {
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
    let reveal_label = if cfg!(target_os = "macos") {
        "Show Sync Folder in Finder"
    } else if cfg!(target_os = "windows") {
        "Show Sync Folder in File Explorer"
    } else {
        "Show Sync Folder in Files"
    };
    let items = vec![
        MenuItem::action("kit", "Save Recovery Kit…").symbol("arrow.down.doc"),
        MenuItem::action("copy", "Copy Recovery Code").symbol("doc.on.doc"),
        MenuItem::separator(),
        MenuItem::action("now", "Sync Now").symbol("arrow.triangle.2.circlepath"),
        MenuItem::action("reveal", reveal_label)
            .symbol("folder")
            .enabled(info_exists),
        MenuItem::separator(),
        MenuItem::action("stop", "Stop Syncing…").symbol("xmark.circle"),
    ];
    menu_in_view(window, items, cx, |view, choice, cx| {
        // The menu waited; act only while Sync is still on with no sheet up.
        if !still_offered(view, true) {
            return;
        }
        match choice {
            "kit" => show(view, "kit", cx),
            "copy" => crate::sync::kit::copy_words(cx),
            "now" => {
                if let Some(handle) = crate::sync::handle() {
                    drop(handle.sync_now());
                }
            }
            "reveal" => cx.reveal_path(std::path::Path::new(&crate::sync::folder_info().path)),
            "stop" => show(view, "stop", cx),
            _ => {}
        }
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
        show_button(
            "sync-phrase",
            "Enter Recovery Phrase…",
            Kind::Main,
            true,
            "phrase",
            roles,
            cx,
        )
    } else {
        show_button(
            "sync-connect",
            "Connect Another Device…",
            Kind::Normal,
            true,
            "connect",
            roles,
            cx,
        )
    };
    let buttons = action_row(vec![
        first,
        kit::action(
            "sync-advanced",
            "Advanced…",
            Kind::Normal,
            true,
            roles,
            cx.listener(move |_, _, window, cx| advanced(exists, window, cx)),
        ),
    ]);
    let mut out = vec![
        group(
            roles,
            vec![
                icon_row(
                    roles,
                    sync_icon(!locked, roles),
                    TITLE,
                    Some(&line),
                    Some(buttons),
                ),
                folder_row(info, roles, None),
            ],
        ),
        next_group(
            roles,
            vec![
                page_row(roles, "syncContents", None, page_value("syncContents"), cx),
                page_row(roles, "syncDevices", None, page_value("syncDevices"), cx),
            ],
        ),
    ];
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
                .child(icon_box(
                    14.,
                    15.,
                    "exclamationmark.circle.fill",
                    11.,
                    roles.problem,
                ))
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
    let b = view.host.store(cx);
    let mut space_rows: Vec<AnyElement> = b
        .space_order
        .iter()
        .filter(|id| !bay_state::store::is_incognito_space(id))
        .filter_map(|id| b.spaces.get(id))
        .map(|s| {
            let (id, name) = (&s.id, &s.name);
            let theme_colour = s
                .theme
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|t| t.colors.first());
            let link = ui.profiles.get(id);
            let (synced, space) = (link.is_some_and(|l| l.enabled), id.clone());
            let switch = Switch::new(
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
            .into_any_element();
            icon_row(
                roles,
                kit::space_badge(
                    name,
                    &s.color,
                    theme_colour.map(String::as_str),
                    s.icon.as_deref(),
                    24.,
                ),
                name,
                None,
                Some(switch),
            )
        })
        .collect();
    let add_label = format!("Add to This {DEVICE_TITLE}");
    for p in &ui.remote_profiles {
        let sync_id = p.sync_id.clone();
        space_rows.push(icon_row(
            roles,
            kit::space_badge(&p.name, &p.color, None, p.icon.as_deref(), 24.),
            &p.name,
            Some("On your other devices"),
            Some(kit::action(
                SharedString::from(format!("sync-add-{}", p.sync_id)),
                &add_label,
                Kind::Normal,
                true,
                roles,
                move |_, _, _| {
                    if let Some(handle) = crate::sync::handle() {
                        drop(handle.add_remote_profile(&sync_id));
                    }
                },
            )),
        ));
    }
    let type_rows = model::DATA_TYPES
        .iter()
        .map(|(id, title, description)| {
            let (on, kind) = (ui.types.get(id), *id);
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
        .collect();
    vec![
        section_header(
            roles,
            "Spaces",
            Some(&format!("The ones that sync on this {DEVICE}.")),
        ),
        group(roles, space_rows),
        section_header(roles, "In each space", None),
        group(roles, type_rows),
    ]
}

/// Spaces & Sync › Devices: the ones that sync, and adding a phone.
pub(super) fn devices(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let ui = crate::sync::ui();
    if !ui.enabled {
        return needs_sync(roles, cx);
    }
    let empty_title = format!("Just this {DEVICE} so far");
    let devices_group = list_group(
        roles,
        ui.devices.clone(),
        (
            &empty_title,
            Some("Other devices are listed here once they sync."),
        ),
        |d| {
            let title = if d.current {
                format!("{} (This {DEVICE_TITLE})", d.name)
            } else {
                d.name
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
        },
    );
    let (relay_off, relay_on) = (ui.status == SyncStatus::Locked, ui.relay);
    let relay_desc = if relay_on {
        format!("On: phones see what this {DEVICE} syncs.")
    } else {
        "Off: only devices on your sync folder sync.".to_owned()
    };
    vec![
        section_header(roles, "Your devices", None),
        devices_group,
        section_header(
            roles,
            "Phones",
            Some(
                "Phones sync through Bay’s relay, which holds the same encrypted files and can’t read them.",
            ),
        ),
        group(
            roles,
            vec![
                icon_row(
                    roles,
                    symbol("iphone", roles),
                    "Add a phone",
                    Some("With the code your iPhone or Android phone shows."),
                    Some(show_button(
                        "sync-add-phone",
                        "Add a Phone…",
                        Kind::Normal,
                        !relay_off,
                        "addPhone",
                        roles,
                        cx,
                    )),
                ),
                switch_row(
                    roles,
                    "sync-relay",
                    "Sync through Bay’s relay",
                    Some(&relay_desc),
                    relay_on,
                    !relay_off,
                    move |_, _, _| {
                        if let Some(handle) = crate::sync::handle() {
                            handle.set_relay(!relay_on);
                        }
                    },
                ),
            ],
        ),
    ]
}

// MARK: Sheets

fn body(text: &str, roles: &Roles) -> AnyElement {
    sheet_note(roles, text, false, space::LABEL)
}

struct TrackedButtons<'a, 'b, 'c>(SheetActions<'a, 'b, 'c>);

impl<'a, 'b, 'c> TrackedButtons<'a, 'b, 'c> {
    fn new(roles: &'a Roles, cx: &'b mut Context<'c, SettingsWindow>) -> Self {
        Self(SheetActions::new(roles, cx))
    }

    fn btn(
        &mut self,
        id: &'static str,
        title: &str,
        kind: Kind,
        enabled: bool,
        press: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    ) -> AnyElement {
        probe::track(id, self.0.btn(id, title, kind, enabled, press))
    }

    fn cancel(&mut self, id: &'static str) -> AnyElement {
        self.btn(id, "Cancel", Kind::Normal, true, close)
    }

    fn close(&mut self, id: &'static str, title: &str, kind: Kind) -> AnyElement {
        self.btn(id, title, kind, true, close)
    }
}
