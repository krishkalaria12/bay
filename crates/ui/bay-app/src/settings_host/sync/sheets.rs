//! Sync's recovery, connection and stop sheets.

use super::*;
use bay_settings::controls::{icon_box, menu_in_view, sheet_error, sheet_note, text_in};
use bay_settings::kit;
use bay_theme::design::{Roles, TextRole, corner};
use bay_widgets::ui::{Checkbox, ink, typed};
#[cfg(feature = "harness")]
use gpui::App;

/// The sheet the pane has open, if any.
pub(in crate::settings_host) fn sync_sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let (id, width, body) = match view.slot::<SyncPane>().sheet.as_ref()? {
        SyncSheet::Kit(s) => {
            let (preview, saved, failed) = (s.preview.clone(), s.saved.clone(), s.failed);
            (
                "sync-kit",
                460.,
                kit_sheet(preview, saved, failed, roles, cx),
            )
        }
        SyncSheet::Phrase(s) => {
            let (input, busy, error) = (s.input.clone(), s.busy, s.error.clone());
            (
                "sync-phrase",
                440.,
                phrase_sheet(&input, busy, error, roles, cx),
            )
        }
        SyncSheet::Connect(s) => {
            let (qr, words) = (s.qr.clone(), s.words.clone());
            ("sync-connect", 480., connect_sheet(qr, words, roles, cx))
        }
        SyncSheet::AddPhone(s) => {
            let state = PhoneSheet {
                input: s.input.clone(),
                busy: s.busy,
                error: s.error.clone(),
                digits: s.digits.clone(),
                done: s.done,
            };
            ("sync-add-phone", 420., phone_sheet(&state, roles, cx))
        }
        SyncSheet::Stop => ("sync-stop", 420., stop_sheet(roles, cx)),
        SyncSheet::Delete(s) => {
            let (understood, busy) = (s.understood, s.busy);
            (
                "sync-delete",
                420.,
                delete_sheet(understood, busy, roles, cx),
            )
        }
    };
    let panel = kit::sheet_panel(id, id, width, roles, body);
    Some(kit::sheet_over(
        id,
        roles,
        probe::track(id, panel),
        close,
        cx,
    ))
}

fn kit_sheet(
    preview: Option<Arc<Image>>,
    saved: Option<String>,
    failed: bool,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let warning_text =
        "Keep a copy on another device or in the cloud. You’ll need it if you lose this one.";
    let warning = div()
        .mt(px(space::ROW))
        .p(px(space::ITEM))
        .rounded(px(corner::CONTROL))
        .flex()
        .gap(px(space::SMALL))
        .bg(ink(roles.group))
        .child(icon_box(
            16.,
            16.,
            "exclamationmark.triangle.fill",
            12.,
            roles.problem,
        ))
        .child(
            text_in(TextRole::Support, roles.text)
                .flex_1()
                .min_w_0()
                .child(gpui::StyledText::new(warning_text).with_highlights(
                    warning_text.match_indices("another").map(|(at, word)| {
                        (
                            at..at + word.len(),
                            gpui::HighlightStyle {
                                underline: Some(gpui::UnderlineStyle {
                                    thickness: px(1.),
                                    color: None,
                                    wavy: false,
                                }),
                                ..Default::default()
                            },
                        )
                    }),
                )),
        );
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(kit::sheet_title("Save your Recovery Kit"))
        .child(body(
            "It has all you need to get your data back if you lose this device.",
            roles,
        ))
        .child(warning)
        .when_some(saved, |d, path| {
            d.child(sheet_note(
                roles,
                &format!("Saved to {}.", model::folder_label(&path)),
                false,
                space::ITEM,
            ))
        })
        .when(failed, |d| {
            d.child(sheet_note(
                roles,
                "Couldn’t save the Recovery Kit. Try again, or choose another folder.",
                true,
                space::ITEM,
            ))
        });
    let page = div()
        .flex_none()
        .w(px(168.))
        .h(px(217.))
        .rounded(px(corner::MARK))
        .overflow_hidden()
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .bg(gpui::white())
        .when_some(preview, |d, image| {
            d.child(gpui::img(image).w(px(168.)).h(px(217.)))
        });
    let more = probe::track(
        "sync-kit-more",
        kit::sheet_action(
            "sync-kit-more",
            "Other Options",
            Kind::Normal,
            true,
            roles,
            cx.listener(|_, _, window, cx| {
                let caps = &crate::platform::capabilities::CURRENT;
                let items = vec![
                    MenuItem::action("copy", "Copy").symbol("doc.on.doc"),
                    MenuItem::action("share", "Share…")
                        .symbol("square.and.arrow.up")
                        .enabled(caps.share_sheet && caps.recovery_kit_pdf),
                    MenuItem::separator(),
                    MenuItem::action("text", "Save as Text…").symbol("doc.plaintext"),
                ];
                menu_in_view(window, items, cx, |view, choice, cx| {
                    if view.slot::<SyncPane>().kit_mut().is_none() {
                        return;
                    }
                    match choice {
                        "copy" => crate::sync::kit::copy_kit(cx),
                        "share" => crate::sync::kit::share_kit(cx),
                        "text" => save_kit(view, true, cx),
                        _ => {}
                    }
                });
            }),
        ),
    );
    let mut b = TrackedButtons::new(roles, cx);
    vec![
        div()
            .flex()
            .gap(px(space::BLOCK))
            .child(text)
            .when(
                crate::platform::capabilities::CURRENT.recovery_kit_pdf,
                |d| d.child(page),
            )
            .into_any_element(),
        kit::buttons(
            vec![more],
            vec![
                b.close("sync-kit-close", "Close", Kind::Normal),
                b.btn("sync-kit-save", "Save…", Kind::Main, true, |view, cx| {
                    save_kit(
                        view,
                        !crate::platform::capabilities::CURRENT.recovery_kit_pdf,
                        cx,
                    );
                }),
            ],
        ),
    ]
}

fn save_kit(_view: &mut SettingsWindow, text: bool, cx: &mut Context<SettingsWindow>) {
    let window = cx.entity().downgrade();
    crate::sync::kit::save(text, cx, move |path, cx| {
        let _ = window.update(cx, |view, cx| {
            if let Some(s) = view.slot::<SyncPane>().kit_mut() {
                s.failed = path.is_none();
                s.saved = path;
            }
            cx.notify();
        });
    });
}

fn phrase_sheet(
    input: &Entity<TextInput>,
    busy: bool,
    error: Option<String>,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let count = word_count(input.read(cx).text());
    let info = crate::sync::folder_info();
    let counter = if count > WORDS {
        kit::note("too many words", roles.problem)
    } else {
        kit::note(&format!("{count}/{WORDS} words"), roles.text_second)
    };
    let submit = {
        let (input, folder) = (input.clone(), info.path.clone());
        move |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            let Some(handle) = crate::sync::handle() else {
                return;
            };
            let text = input.read(cx).text().to_string();
            if let Some(s) = view.slot::<SyncPane>().phrase_mut() {
                s.busy = true;
                s.error = None;
            }
            let period = crate::telemetry::epoch().filter(|_| !crate::sync::ui().enabled);
            let input = input.clone();
            answered(
                handle.enter_phrase(&folder, &text),
                cx,
                move |view, outcome, _| {
                    if outcome == PhraseOutcome::Ok {
                        crate::feature_metrics::sync_changed(period, true);
                    }
                    let pane = view.slot::<SyncPane>();
                    if !pane.phrase_mut().is_some_and(|s| s.input == input) {
                        return;
                    }
                    match bay_sync_engine::ui::phrase_error(&outcome) {
                        None if outcome == PhraseOutcome::Ok => pane.sheet = None,
                        message => {
                            if let Some(s) = pane.phrase_mut() {
                                s.busy = false;
                                s.error = message;
                            }
                        }
                    }
                },
            );
        }
    };
    let change_btn = (!crate::sync::ui().enabled).then(|| {
        kit::action(
            "sync-phrase-folder",
            "Change…",
            Kind::Plain,
            true,
            roles,
            cx.listener(|_, _, _, cx| choose_folder(cx)),
        )
    });
    let mut b = TrackedButtons::new(roles, cx);
    vec![
        kit::sheet_title("Connect with a recovery phrase"),
        body(
            "Enter your 24-word recovery phrase to sync with another device.",
            roles,
        ),
        kit::text_area(input, 96., error.is_some(), roles)
            .mt(px(space::ROW))
            .font_family(bay_widgets::tokens::mono_font())
            .into_any_element(),
        div()
            .mt(px(space::LABEL))
            .flex()
            .child(kit::note(error.as_deref().unwrap_or(""), roles.problem).flex_1())
            .child(counter)
            .into_any_element(),
        div()
            .mt(px(space::ITEM))
            .flex()
            .items_center()
            .gap(px(space::LABEL))
            .child(icon_box(14., 14., "folder", 11., roles.text_second))
            .child(
                kit::note(&model::folder_label(&info.path), roles.text_second)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .children(change_btn)
            .into_any_element(),
        kit::buttons(
            vec![],
            vec![
                b.cancel("sync-phrase-cancel"),
                b.btn(
                    "sync-phrase-connect",
                    if busy { "Connecting…" } else { "Connect" },
                    Kind::Main,
                    !busy && count == WORDS,
                    submit,
                ),
            ],
        ),
    ]
}

fn connect_sheet(
    qr: Option<Arc<Image>>,
    words: Option<Vec<String>>,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shown = words.is_some();
    let mut out = vec![
        kit::sheet_title("Connect another device"),
        body(
            "On your other device, open Bay › Settings › Spaces & Sync and choose the same sync folder. Then click Enter Recovery Phrase and enter the 24 words of your recovery phrase.",
            roles,
        ),
        div()
            .mt(px(space::BLOCK))
            .flex()
            .items_center()
            .gap(px(space::BLOCK))
            .child(
                centered()
                    .flex_none()
                    .size(px(132.))
                    .rounded(px(corner::CONTROL))
                    .bg(gpui::white())
                    .when_some(qr, |d, image| d.child(gpui::img(image).size(px(120.)))),
            )
            .child(
                kit::note(
                    "Or scan this code with your iPhone’s camera to copy the words, then paste them on your other Mac with Universal Clipboard.",
                    roles.text_second,
                )
                .flex_1(),
            )
            .into_any_element(),
    ];
    if let Some(words) = words {
        out.push(
            div()
                .mt(px(space::ROW))
                .p(px(space::ITEM))
                .rounded(px(corner::CONTROL))
                .bg(ink(roles.group))
                .flex()
                .flex_wrap()
                .children(words.iter().enumerate().map(|(i, w)| {
                    text_in(TextRole::Support, roles.text)
                        .w(gpui::relative(0.25))
                        .py(px(space::HAIR))
                        .flex()
                        .gap(px(space::SMALL))
                        .font_family(bay_widgets::tokens::mono_font())
                        .child(
                            div()
                                .text_color(ink(roles.text_second))
                                .child(SharedString::from(format!("{:>2}", i + 1))),
                        )
                        .child(SharedString::from(w.clone()))
                }))
                .into_any_element(),
        );
    }
    let mut b = TrackedButtons::new(roles, cx);
    let toggle_words = b.btn(
        "sync-connect-words",
        if shown { "Hide Words" } else { "Show Words" },
        Kind::Normal,
        true,
        move |view, cx| {
            if shown {
                if let Some(s) = view.slot::<SyncPane>().connect_mut() {
                    s.words = None;
                }
                return;
            }
            let Some(handle) = crate::sync::handle() else {
                return;
            };
            answered(handle.recovery_words(), cx, |view, list, _| {
                if let Some(s) = view.slot::<SyncPane>().connect_mut() {
                    s.words = list;
                }
            });
        },
    );
    let copy_words = b.btn(
        "sync-connect-copy",
        "Copy Words",
        Kind::Normal,
        true,
        |_, cx| {
            crate::sync::kit::copy_words(cx);
        },
    );
    out.push(kit::buttons(
        vec![toggle_words, copy_words],
        vec![b.close("sync-connect-done", "Done", Kind::Main)],
    ));
    out
}

fn let_phone_in(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    let Some(s) = view.slot::<SyncPane>().phone_mut() else {
        return;
    };
    if s.busy {
        return;
    }
    s.busy = true;
    s.error = None;
    let requested = s.input.clone();
    answered(handle.let_phone_in(), cx, move |view, ok, _| {
        if let Some(s) = view.slot::<SyncPane>().phone_mut()
            && s.input == requested
        {
            s.busy = false;
            s.done = ok;
            if !ok {
                s.error = Some(phone_problem(bay_sync_engine::Found::Offline).into());
            }
        }
    });
}

fn phone_sheet(s: &PhoneSheet, roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    if s.done {
        let mut b = TrackedButtons::new(roles, cx);
        return vec![
            kit::sheet_title("Your phone is in"),
            body(
                &format!(
                    "It syncs in a moment. This {DEVICE} now syncs through Bay’s relay as well as its folder, so the phone sees the same tabs, bookmarks and history."
                ),
                roles,
            ),
            kit::buttons(vec![], vec![b.close("sync-phone-done", "Done", Kind::Main)]),
        ];
    }
    struct PhoneStep {
        title: &'static str,
        description: &'static str,
        center: AnyElement,
        submit_id: &'static str,
        submit_label: &'static str,
        submit_enabled: bool,
        on_submit: fn(&mut SettingsWindow, &mut Context<SettingsWindow>),
    }
    let step = if let Some(digits) = &s.digits {
        PhoneStep {
            title: "Does your phone show these digits?",
            description: "Let the phone in only if it shows the same four digits. If it doesn’t, someone else answered the code: cancel.",
            center: typed(div(), TextRole::Welcome)
                .mt(px(space::BLOCK))
                .flex()
                .justify_center()
                .font_features(bay_widgets::ui::even_digits())
                .gap(px(6.))
                .pr(px(6.))
                .children(
                    digits
                        .chars()
                        .map(|d| div().child(SharedString::from(d.to_string()))),
                )
                .into_any_element(),
            submit_id: "sync-phone-let-in",
            submit_label: if s.busy { "Letting In…" } else { "Let In" },
            submit_enabled: !s.busy,
            on_submit: let_phone_in,
        }
    } else {
        s.input.update(cx, |field, cx| {
            field.set_text_size(20., cx);
            field.set_metrics(26., 0., cx);
            field.set_tracking(2., cx);
            // NSTextField paints this 20 pt Menlo placeholder above the field editor's text.
            field.set_placeholder_offset(-5., cx);
        });
        let ready =
            bay_sync_engine::is_code(&bay_sync_engine::normalize_code(s.input.read(cx).text()));
        let edge = if s.error.is_some() {
            roles.problem
        } else {
            roles.field_edge
        };
        PhoneStep {
            title: "Add a phone",
            description: "On your iPhone or Android phone, open Bay › Settings › Sync › Join with a Code, and type the code it shows.",
            center: div()
                .mt(px(space::ROW))
                .h(px(40.))
                .px(px(space::ITEM))
                .flex()
                .items_center()
                .rounded(px(corner::CONTROL))
                .bg(ink(roles.field))
                .border(px(1.))
                .border_color(ink(edge))
                .font_family(bay_widgets::tokens::mono_font())
                .child(s.input.clone())
                .into_any_element(),
            submit_id: "sync-phone-continue",
            submit_label: if s.busy { "Finding…" } else { "Continue" },
            submit_enabled: !s.busy && ready,
            on_submit: find_phone,
        }
    };
    let mut b = TrackedButtons::new(roles, cx);
    let mut out = vec![
        kit::sheet_title(step.title),
        body(step.description, roles),
        step.center,
    ];
    out.extend(sheet_error(roles, s.error.as_deref(), space::SMALL));
    out.push(kit::buttons(
        vec![],
        vec![
            b.cancel("sync-phone-cancel"),
            b.btn(
                step.submit_id,
                step.submit_label,
                Kind::Main,
                step.submit_enabled,
                step.on_submit,
            ),
        ],
    ));
    out
}

pub(super) fn find_phone(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(s) = view.slot::<SyncPane>().phone_mut() else {
        return;
    };
    if s.busy || s.digits.is_some() || s.done {
        return;
    }
    let code = bay_sync_engine::normalize_code(s.input.read(cx).text());
    if !bay_sync_engine::is_code(&code) {
        return;
    }
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    let requested = s.input.clone();
    s.busy = true;
    s.error = None;
    answered(handle.find_phone(&code), cx, move |view, found, _| {
        if let Some(s) = view.slot::<SyncPane>().phone_mut()
            && s.input == requested
        {
            s.busy = false;
            match found {
                Ok(found) => s.digits = Some(found),
                Err(problem) => s.error = Some(phone_problem(problem).into()),
            }
        }
    });
    cx.notify();
}

fn stop_sheet(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let mut b = TrackedButtons::new(roles, cx);
    vec![
        kit::sheet_title("Stop syncing this device?"),
        body(
            &format!(
                "Syncing will stop on this device. To re-enable sync, you’ll need another device that is currently syncing, or the recovery phrase from your Recovery Kit. Everything on this {DEVICE} stays as it is."
            ),
            roles,
        ),
        kit::buttons(
            vec![b.btn(
                "sync-stop-kit",
                "Save Recovery Kit",
                Kind::Normal,
                true,
                |v, cx| show(v, "kit", cx),
            )],
            vec![
                b.cancel("sync-stop-cancel"),
                b.btn(
                    "sync-stop-stop",
                    "Stop Syncing",
                    Kind::Destructive,
                    true,
                    |v, cx| show(v, "delete", cx),
                ),
            ],
        ),
    ]
}

pub(super) fn finish_stop(
    view: &mut SettingsWindow,
    delete: bool,
    cx: &mut Context<SettingsWindow>,
) {
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    if let Some(s) = view.slot::<SyncPane>().delete_mut() {
        s.busy = true;
    }
    let period = crate::telemetry::epoch();
    answered(handle.stop(delete), cx, move |view, (), _| {
        crate::feature_metrics::sync_changed(period, false);
        view.slot::<SyncPane>().sheet = None;
    });
}

fn delete_sheet(
    understood: bool,
    busy: bool,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let check = Checkbox::new(
        "sync-delete-understood",
        "I understand this can’t be undone",
        understood,
        roles,
    )
    .on_click(cx.listener(|view, _, _, cx| {
        if let Some(s) = view.slot::<SyncPane>().delete_mut() {
            s.understood = !s.understood;
        }
        cx.notify();
    }));
    let mut b = TrackedButtons::new(roles, cx);
    vec![
        kit::sheet_title("Delete sync data?"),
        body(
            "Would you also like to permanently delete your synced data from the sync folder? This will stop syncing on all your other devices too. To sync again, you’ll need to set up each device from scratch. Your data on each device stays.",
            roles,
        ),
        div()
            .mt(px(space::ROW))
            .flex()
            .child(probe::track("sync-delete-understood", check))
            .into_any_element(),
        kit::buttons(
            vec![],
            vec![
                b.btn(
                    "sync-delete-keep",
                    "Keep Sync Data",
                    Kind::Normal,
                    !busy,
                    |v, cx| finish_stop(v, false, cx),
                ),
                b.btn(
                    "sync-delete-delete",
                    "Delete My Sync Data",
                    Kind::Destructive,
                    understood && !busy,
                    |v, cx| finish_stop(v, true, cx),
                ),
            ],
        ),
    ]
}

#[cfg(feature = "harness")]
fn set_fixture_text(
    input: &Entity<TextInput>,
    text: impl Into<String>,
    cx: &mut Context<SettingsWindow>,
) {
    let text = text.into();
    input.update(cx, |f, cx| {
        f.set_text(text, cx);
        f.move_to_end(cx);
    });
}

/// Opens Settings › Sync with a sheet (the harness's `{"app": "sync", "do": "sheet", "sheet": …}`).
#[cfg(feature = "harness")]
pub fn open_sheet(shell: &Entity<Shell>, name: &str, cx: &mut App) {
    crate::settings_host::open(shell, Some("sync"), None, cx);
    let Some(handle) = crate::settings::window(cx) else {
        return;
    };
    let name = name.to_owned();
    let _ = handle.update(cx, |view, _, cx| {
        let Some(fixture) = name
            .strip_prefix("fixture:")
            .filter(|_| std::env::var_os("BAY_BACKGROUND").is_some())
        else {
            if name == "close" {
                close(view, cx);
            } else {
                show(view, &name, cx);
            }
            return;
        };
        let base = if fixture.starts_with("phone") {
            "addPhone"
        } else if fixture.starts_with("phrase") {
            "phrase"
        } else if fixture.starts_with("connect") {
            "connect"
        } else if fixture.starts_with("delete") {
            "delete"
        } else {
            "kit"
        };
        show(view, base, cx);
        match view.slot::<SyncPane>().sheet.as_mut() {
            Some(SyncSheet::AddPhone(s)) => {
                if matches!(fixture, "phoneCode" | "phoneBusy" | "phoneError") {
                    let input = s.input.clone();
                    set_fixture_text(&input, "ABCD-EFGH", cx);
                }
                s.busy = matches!(fixture, "phoneBusy" | "phoneDigitsBusy");
                s.error = match fixture {
                    "phoneError" => Some(phone_problem(bay_sync_engine::Found::NotFound).into()),
                    "phoneDigitsError" => Some(
                        "Couldn’t reach Bay’s sync. Check your connection and try again.".into(),
                    ),
                    _ => None,
                };
                if fixture.starts_with("phoneDigits") {
                    s.digits = Some("1234".into());
                }
                s.done = fixture == "phoneDone";
            }
            Some(SyncSheet::Phrase(s)) => {
                let words = match fixture {
                    "phraseCount" | "phraseBusy" | "phraseError" => Some(24),
                    "phraseMany" => Some(25),
                    _ => None,
                };
                if let Some(n) = words {
                    let input = s.input.clone();
                    set_fixture_text(&input, "abandon ".repeat(n), cx);
                }
                s.busy = fixture == "phraseBusy";
                if fixture == "phraseError" {
                    s.error = Some("Recovery phrase must be exactly 24 words.".into());
                }
            }
            Some(SyncSheet::Connect(s)) if fixture == "connectWords" => {
                s.words = Some(vec!["abandon".into(); 24])
            }
            Some(SyncSheet::Kit(s)) if fixture == "kitSaved" => {
                s.saved = Some("/fixture/Bay Recovery Kit.pdf".into())
            }
            Some(SyncSheet::Delete(s)) => {
                s.understood = fixture != "deleteUnchecked";
                s.busy = fixture == "deleteBusy";
            }
            _ => {}
        }
        cx.notify();
    });
}

/// The fixture sheet's input path and state, without touching a relay or the clipboard.
#[cfg(feature = "harness")]
pub fn check_sheet(text: Option<&str>, cx: &mut App) -> serde_json::Value {
    use gpui::EntityInputHandler;
    use serde_json::json;
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return serde_json::Value::Null;
    }
    let Some(handle) = crate::settings::window(cx) else {
        return serde_json::Value::Null;
    };
    handle
        .update(cx, |view, window, cx| {
            let input = match view.slot::<SyncPane>().sheet.as_ref() {
                Some(SyncSheet::Phrase(s)) => Some(s.input.clone()),
                Some(SyncSheet::AddPhone(s)) => Some(s.input.clone()),
                _ => None,
            };
            if let (Some(input), Some(text)) = (&input, text) {
                input.update(cx, |field, cx| {
                    let length = field.text().encode_utf16().count();
                    field.replace_text_in_range(Some(0..length), text, window, cx);
                });
            }
            let focused = |input: &Entity<TextInput>| {
                gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window)
            };
            let mut state = match view.slot::<SyncPane>().sheet.as_ref() {
                Some(SyncSheet::Phrase(s)) => json!({"sheet":"phrase", "text":s.input.read(cx).text(), "busy":s.busy, "error":s.error, "focused":focused(&s.input)}),
                Some(SyncSheet::AddPhone(s)) => json!({"sheet":"phone", "text":s.input.read(cx).text(), "busy":s.busy, "error":s.error, "digits":s.digits, "done":s.done, "focused":focused(&s.input)}),
                Some(SyncSheet::Delete(s)) => json!({"sheet":"delete", "understood":s.understood, "busy":s.busy}),
                None => serde_json::Value::Null,
                _ => json!({"sheet":"other"}),
            };
            if state.is_object() {
                state["controls"] = probe::frames();
            }
            state
        })
        .unwrap_or(serde_json::Value::Null)
}
