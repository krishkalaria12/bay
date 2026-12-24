//! Settings › Sync (components/settings/panes/Sync.tsx) and its sheets (SyncSheets.tsx): turning sync on or joining
//! with the recovery phrase, the folder, the status, phones, which spaces and what sync, the devices; the recovery kit,
//! the phrase, connecting another device, adding a phone, stopping. Sync itself is crate::sync's thread.

#[cfg(feature = "harness")]
mod probe;
#[cfg(not(feature = "harness"))]
mod probe {
    use gpui::{Div, Stateful};

    pub(super) fn clear() {}

    pub(super) fn track(_id: &'static str, element: Stateful<Div>) -> Stateful<Div> {
        element
    }
}
mod sheets;

pub(super) use sheets::sync_sheet;
#[cfg(feature = "harness")]
pub use sheets::{check_sheet, open_sheet};

use std::sync::Arc;

use bay_runtime::settings_panes::sync as model;
use bay_sync_engine::ui::{phone_problem, status_line, word_count};
use bay_sync_engine::{FolderInfo, PhraseOutcome, SyncStatus, SyncUi};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, Context, Entity, Image, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

#[cfg(feature = "harness")]
use crate::app::Shell;
use crate::settings::SettingsWindow;
use crate::settings::controls::centered;
use crate::settings::controls::{group, icon_row, row, section_header, toggle};
use crate::settings::kit::{self, Kind};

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

/// Shows a sheet; the ones that draw the key ask for it.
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

pub fn show(view: &mut SettingsWindow, name: &str, cx: &mut Context<SettingsWindow>) {
    probe::clear();
    let sheet = match name {
        "kit" => SyncSheet::Kit {
            preview: None,
            saved: None,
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

/// Sync's round icon, filled with the accent when on (SyncIcon).
fn sync_icon(on: bool, theme: &Theme) -> AnyElement {
    let form = form_colors(theme.dark);
    let d = centered().size(px(28.)).rounded(px(14.));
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

fn symbol(name: &str, theme: &Theme) -> AnyElement {
    centered()
        .w(px(24.))
        .h(px(20.))
        .flex_none()
        .child(Icon::new(name).size(15.).color(color(&theme.icon)))
        .into_any_element()
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let ui = crate::sync::ui();
    let info = crate::sync::folder_info();
    if ui.status == SyncStatus::Unavailable {
        return vec![
            kit::note(
                "Sync isn’t available in this build.",
                12.5,
                &theme.text_secondary,
            )
            .mt(px(20.))
            .into_any_element(),
        ];
    }
    let mut out = vec![
        kit::note(model::INTRO, 12.5, &theme.text_secondary)
            .line_height(px(17.))
            .mt(px(20.))
            .into_any_element(),
    ];
    if ui.enabled {
        out.extend(on(view, &ui, &info, theme, cx));
    } else {
        out.extend(off(view, &ui, &info, theme, cx));
    }
    out
}

fn folder_row(info: &FolderInfo, theme: &Theme, control: Option<AnyElement>) -> AnyElement {
    row(
        theme,
        "Sync folder",
        Some(&model::folder_label(&info.path)),
        control,
    )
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
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let no_icloud = crate::platform::capabilities::CURRENT.mac_integration
        && info.is_default
        && !info.icloud_available;
    let has_data = info.has_sync_data;
    let description = match (&ui.error, ui.status) {
        (Some(error), SyncStatus::Reset) => error.clone(),
        _ if has_data => "This folder has synced data already. To sync with your other devices, enter the recovery phrase from one of them.".into(),
        _ => "Off".into(),
    };
    let phrase = |kind, enabled| {
        kit::button(
            "sync-phrase",
            "Enter Recovery Phrase…",
            kind,
            enabled,
            theme,
        )
        .when(enabled, |b| {
            b.on_click(cx.listener(|view, _, _, cx| show(view, "phrase", cx)))
        })
    };
    let buttons = if has_data {
        div()
            .flex()
            .gap(px(12.))
            .child(
                kit::button("sync-other", "Other Options", Kind::Default, true, theme).on_click(
                    cx.listener(move |_, _, window, cx| {
                        let items = [
                            MenuItem::action("new", "Set Up Without Another Device")
                                .enabled(!no_icloud),
                            MenuItem::action("phrase", "Enter Recovery Phrase"),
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
            .child(phrase(Kind::Primary, true))
    } else {
        div()
            .flex()
            .gap(px(12.))
            .child(phrase(Kind::Default, !no_icloud))
            .child(
                kit::button(
                    "sync-turn-on",
                    if busy(view) {
                        "Turning On…"
                    } else {
                        "Turn On Sync"
                    },
                    Kind::Primary,
                    !no_icloud && !busy(view),
                    theme,
                )
                .when(!no_icloud && !busy(view), |b| {
                    b.on_click(cx.listener(|view, _, _, cx| turn_on(view, cx)))
                }),
            )
    };
    let mut rows = vec![
        kit::wide_icon_row(
            theme,
            sync_icon(false, theme),
            "Sync",
            Some(&description),
            Some(buttons.into_any_element()),
        ),
        folder_row(
            info,
            theme,
            Some(kit::action(
                "sync-folder",
                "Choose…",
                Kind::Default,
                true,
                theme,
                cx.listener(|_, _, _, cx| choose_folder(cx)),
            )),
        ),
    ];
    if no_icloud {
        rows.push(icon_row(
            theme,
            centered().w(px(28.)).h(px(20.)).child(Icon::new("exclamationmark.icloud")
                .size(14.)
                .color(color("#FF9500"))).into_any_element(),
            "iCloud Drive is off on this Mac",
            Some("Turn on iCloud Drive in System Settings, or choose another folder that syncs between your Macs, like one in Dropbox, on a NAS or on a USB drive."),
            Some(kit::action("sync-icloud-settings", "Open iCloud Settings", Kind::Default, true, theme, |_, _, _| { crate::platform::desktop::open_url("x-apple.systempreferences:com.apple.preferences.AppleIDPrefPane", |_| ()); })),
        ));
    }
    let failure = view
        .slot_ref::<SyncPane>()
        .and_then(|pane| pane.failure.clone());
    let mut out = vec![
        div()
            .mt(px(18.))
            .child(group(theme, rows))
            .into_any_element(),
    ];
    if let Some(failure) = failure {
        out.push(
            kit::note(&failure, 12., form.destructive)
                .mt(px(8.))
                .into_any_element(),
        );
    }
    out.push(
        kit::note(model::NO_SERVER, 11.5, &theme.text_tertiary)
            .line_height(px(15.))
            .mt(px(12.))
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
    view: &mut SettingsWindow,
    ui: &SyncUi,
    info: &FolderInfo,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let locked = ui.status == SyncStatus::Locked;
    let line = status_line(ui.status, ui.last_synced_at, ui.pending, ago);
    let exists = info.exists;
    let first = if locked {
        kit::button(
            "sync-phrase",
            "Enter Recovery Phrase…",
            Kind::Primary,
            true,
            theme,
        )
        .on_click(cx.listener(|view, _, _, cx| show(view, "phrase", cx)))
    } else {
        kit::button(
            "sync-connect",
            "Connect Another Device…",
            Kind::Default,
            true,
            theme,
        )
        .on_click(cx.listener(|view, _, _, cx| show(view, "connect", cx)))
    };
    let buttons = div().flex().gap(px(12.)).child(first).child(
        kit::button("sync-advanced", "Advanced…", Kind::Default, true, theme)
            .on_click(cx.listener(move |_, _, window, cx| advanced(exists, window, cx))),
    );
    let mut out = vec![
        div()
            .mt(px(18.))
            .child(group(
                theme,
                vec![
                    kit::wide_icon_row(
                        theme,
                        sync_icon(!locked, theme),
                        "Sync",
                        Some(&line),
                        Some(buttons.into_any_element()),
                    ),
                    folder_row(info, theme, None),
                ],
            ))
            .into_any_element(),
    ];
    if let Some(error) = ui
        .error
        .as_ref()
        .filter(|_| ui.status != SyncStatus::Updated)
    {
        out.push(
            div()
                .mt(px(8.))
                .px(px(2.))
                .flex()
                .gap(px(6.))
                .child(
                    centered().w(px(14.)).h(px(15.)).flex_none().child(
                        Icon::new("exclamationmark.circle.fill")
                            .size(11.)
                            .color(color(form.destructive)),
                    ),
                )
                .child(kit::note(error, 11.5, &theme.text_secondary).flex_1())
                .into_any_element(),
        );
    }
    // Phones.
    out.push(section_header(
        theme,
        "Phones",
        Some("Your iPhone or Android phone syncs through Bay’s relay, which keeps the same encrypted files as your sync folder and can’t read them."),
    ));
    let relay_off = locked;
    let relay_on = ui.relay;
    out.push(group(
        theme,
        vec![
            icon_row(
                theme,
                symbol("iphone", theme),
                "Add a Phone",
                Some("Type the code your phone shows, check the digits match, and let it in."),
                Some(
                    kit::button(
                        "sync-add-phone",
                        "Add a Phone…",
                        Kind::Default,
                        !relay_off,
                        theme,
                    )
                    .when(!relay_off, |b| {
                        b.on_click(cx.listener(|view, _, _, cx| show(view, "addPhone", cx)))
                    })
                    .into_any_element(),
                ),
            ),
            row(
                theme,
                "Sync Through Bay’s Relay",
                Some(if relay_on {
                    if cfg!(target_os = "macos") {
                        "On: phones see what this Mac syncs."
                    } else {
                        "On: phones see what this device syncs."
                    }
                } else {
                    "Off: only devices on your sync folder sync."
                }),
                Some(
                    toggle("sync-relay", relay_on, relay_off, theme)
                        .aria_label("Sync Through Bay’s Relay")
                        .when(!relay_off, |t| {
                            t.on_click(move |_, _, _| {
                                if let Some(handle) = crate::sync::handle() {
                                    handle.set_relay(!relay_on);
                                }
                            })
                        })
                        .into_any_element(),
                ),
            ),
        ],
    ));
    // Spaces.
    out.push(section_header(
        theme,
        "Spaces",
        Some(if cfg!(target_os = "macos") {
            "Choose which spaces sync on this Mac. Each syncs on its own."
        } else {
            "Choose which spaces sync on this device. Each syncs on its own."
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
                theme,
                kit::space_badge(name, colour, theme_colour.as_deref(), icon.as_deref(), 24.),
                name,
                None,
                toggle(
                    SharedString::from(format!("sync-space-{id}")),
                    synced,
                    link.is_none(),
                    theme,
                )
                .aria_label(SharedString::from(name.to_owned()))
                .when(link.is_some(), |t| {
                    t.on_click(move |_, _, _| {
                        if let Some(handle) = crate::sync::handle() {
                            handle.set_profile(&space, !synced);
                        }
                    })
                })
                .into_any_element(),
            )
        })
        .collect();
    for p in &ui.remote_profiles {
        let sync_id = p.sync_id.clone();
        space_rows.push(row_with_icon(
            theme,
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
                Kind::Default,
                true,
                theme,
                move |_, _, _| {
                    if let Some(handle) = crate::sync::handle() {
                        drop(handle.add_remote_profile(&sync_id));
                    }
                },
            ),
        ));
    }
    out.push(group(theme, space_rows));
    // What syncs.
    out.push(section_header(theme, "What Syncs", None));
    out.push(group(
        theme,
        model::DATA_TYPES
            .iter()
            .map(|(id, title, description)| {
                let on = ui.types.get(id);
                let kind = *id;
                row(
                    theme,
                    title,
                    Some(description),
                    Some(
                        toggle(
                            SharedString::from(format!("sync-type-{id}")),
                            on,
                            false,
                            theme,
                        )
                        .aria_label(*title)
                        .aria_description(*description)
                        .on_click(move |_, _, _| {
                            if let Some(handle) = crate::sync::handle() {
                                handle.set_type(kind, !on);
                            }
                        })
                        .into_any_element(),
                    ),
                )
            })
            .collect(),
    ));
    // Devices.
    out.push(section_header(theme, "Devices", None));
    let device_rows: Vec<AnyElement> = if ui.devices.is_empty() {
        vec![row(
            theme,
            if cfg!(target_os = "macos") {
                "Just this Mac so far"
            } else {
                "Just this device so far"
            },
            Some("Other devices show here once they sync."),
            None,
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
                        || "hasn’t synced yet".to_owned(),
                        |at| format!("last synced {}", ago(at)),
                    )
                };
                icon_row(
                    theme,
                    symbol("laptopcomputer", theme),
                    &title,
                    Some(&description),
                    None,
                )
            })
            .collect()
    };
    out.push(group(theme, device_rows));
    out
}

fn row_with_icon(
    theme: &Theme,
    icon: AnyElement,
    title: &str,
    description: Option<&str>,
    control: AnyElement,
) -> AnyElement {
    kit::wide_icon_row(theme, icon, title, description, Some(control))
}

// MARK: Sheets

fn body(text: &str, theme: &Theme) -> AnyElement {
    kit::note(text, 12.5, &theme.text_secondary)
        .mt(px(6.))
        .into_any_element()
}

fn sheet_button(
    id: &'static str,
    title: &str,
    kind: Kind,
    enabled: bool,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
    pressed: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
) -> AnyElement {
    probe::track(id, kit::button(id, title, kind, enabled, theme))
        .when(enabled, |b| {
            b.on_click(cx.listener(move |view, _, _, cx| pressed(view, cx)))
        })
        .into_any_element()
}
