//! Sync's recovery, connection and stop sheets.

use super::*;
use bay_settings::controls::{centered, text_in};
use bay_settings::kit;
use bay_theme::design::{Roles, TextRole, corner};
use bay_widgets::Icon;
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
        SyncSheet::Kit {
            preview,
            saved,
            failed,
        } => (
            "sync-kit",
            460.,
            kit_sheet(preview.clone(), saved.clone(), *failed, roles, cx),
        ),
        SyncSheet::Phrase { input, busy, error } => {
            let (input, busy, error) = (input.clone(), *busy, error.clone());
            (
                "sync-phrase",
                440.,
                phrase_sheet(&input, busy, error, roles, cx),
            )
        }
        SyncSheet::Connect { qr, words } => (
            "sync-connect",
            480.,
            connect_sheet(qr.clone(), words.clone(), roles, cx),
        ),
        SyncSheet::AddPhone {
            input,
            busy,
            error,
            digits,
            done,
        } => {
            let (input, busy, error, digits, done) =
                (input.clone(), *busy, error.clone(), digits.clone(), *done);
            (
                "sync-add-phone",
                420.,
                phone_sheet(&input, busy, error, digits, done, roles, cx),
            )
        }
        SyncSheet::Stop => ("sync-stop", 420., stop_sheet(roles, cx)),
        SyncSheet::Delete { understood, busy } => {
            let (understood, busy) = (*understood, *busy);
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
        .child(
            centered().size(px(16.)).flex_none().child(
                Icon::new("exclamationmark.triangle.fill")
                    .size(12.)
                    .color(ink(roles.problem)),
            ),
        )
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
            d.child(
                kit::note(
                    &format!("Saved to {}.", model::folder_label(&path)),
                    roles.text_second,
                )
                .mt(px(space::ITEM)),
            )
        })
        .when(failed, |d| {
            d.child(
                kit::note(
                    "Couldn’t save the Recovery Kit. Try again, or choose another folder.",
                    roles.problem,
                )
                .mt(px(space::ITEM)),
            )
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
                let items = [
                    MenuItem::action("copy", "Copy").symbol("doc.on.doc"),
                    MenuItem::action("share", "Share…")
                        .symbol("square.and.arrow.up")
                        .enabled(
                            crate::platform::capabilities::CURRENT.share_sheet
                                && crate::platform::capabilities::CURRENT.recovery_kit_pdf,
                        ),
                    MenuItem::separator(),
                    MenuItem::action("text", "Save as Text…").symbol("doc.plaintext"),
                ];
                let this = cx.weak_entity();
                crate::platform::menus::show(window, items.into(), cx, move |answer, cx| {
                    let Ok(choice) = answer else { return };
                    let _ = this.update(cx, |view, cx| {
                        if !matches!(view.slot::<SyncPane>().sheet, Some(SyncSheet::Kit { .. })) {
                            return;
                        };
                        match choice.as_deref() {
                            Some("copy") => crate::sync::kit::copy_kit(cx),
                            Some("share") => crate::sync::kit::share_kit(cx),
                            Some("text") => save_kit(view, true, cx),
                            _ => {}
                        }
                    });
                });
            }),
        ),
    );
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
                sheet_button(
                    "sync-kit-close",
                    "Close",
                    Kind::Normal,
                    true,
                    roles,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-kit-save",
                    "Save…",
                    Kind::Main,
                    true,
                    roles,
                    cx,
                    |view, cx| {
                        save_kit(
                            view,
                            !crate::platform::capabilities::CURRENT.recovery_kit_pdf,
                            cx,
                        )
                    },
                ),
            ],
        ),
    ]
}

fn save_kit(_view: &mut SettingsWindow, text: bool, cx: &mut Context<SettingsWindow>) {
    let window = cx.entity().downgrade();
    crate::sync::kit::save(text, cx, move |path, cx| {
        let _ = window.update(cx, |view, cx| {
            if let Some(SyncSheet::Kit { saved, failed, .. }) =
                view.slot::<SyncPane>().sheet.as_mut()
            {
                *failed = path.is_none();
                *saved = path;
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
    let text = input.read(cx).text().to_string();
    let count = word_count(&text);
    let info = crate::sync::folder_info();
    let counter = if count > WORDS {
        kit::note("too many words", roles.problem)
    } else {
        kit::note(&format!("{count}/{WORDS} words"), roles.text_second)
    };
    let submit = {
        let input = input.clone();
        let folder = info.path.clone();
        move |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            let Some(handle) = crate::sync::handle() else {
                return;
            };
            let text = input.read(cx).text().to_string();
            if let Some(SyncSheet::Phrase { busy, error, .. }) =
                view.slot::<SyncPane>().sheet.as_mut()
            {
                *busy = true;
                *error = None;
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
                    let sheet = &mut view.slot::<SyncPane>().sheet;
                    let Some(SyncSheet::Phrase {
                        input: current,
                        busy,
                        error,
                        ..
                    }) = sheet
                    else {
                        return;
                    };
                    if *current != input {
                        return;
                    }
                    match bay_sync_engine::ui::phrase_error(&outcome) {
                        None if outcome == PhraseOutcome::Ok => *sheet = None,
                        message => {
                            *busy = false;
                            *error = message;
                        }
                    }
                },
            );
        }
    };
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
            .child(
                centered()
                    .size(px(14.))
                    .flex_none()
                    .child(Icon::new("folder").size(11.).color(ink(roles.text_second))),
            )
            .child(
                kit::note(&model::folder_label(&info.path), roles.text_second)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when(!crate::sync::ui().enabled, |d| {
                d.child(
                    kit::button("sync-phrase-folder", "Change…", Kind::Plain, true, roles)
                        .on_click(cx.listener(|_, _, _, cx| choose_folder(cx))),
                )
            })
            .into_any_element(),
        kit::buttons(
            vec![],
            vec![
                sheet_button(
                    "sync-phrase-cancel",
                    "Cancel",
                    Kind::Normal,
                    true,
                    roles,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-phrase-connect",
                    if busy { "Connecting…" } else { "Connect" },
                    Kind::Main,
                    !busy && count == WORDS,
                    roles,
                    cx,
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
        body("On your other device, open Bay › Settings › Spaces & Sync and choose the same sync folder. Then click Enter Recovery Phrase and enter the 24 words of your recovery phrase.", roles),
        div()
            .mt(px(space::BLOCK))
            .flex()
            .items_center()
            .gap(px(space::BLOCK))
            .child(
                div()
                    .flex_none()
                    .size(px(132.))
                    .rounded(px(corner::CONTROL))
                    .bg(gpui::white())
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(qr, |d, image| d.child(gpui::img(image).size(px(120.)))),
            )
            .child(
                kit::note("Or scan this code with your iPhone’s camera to copy the words, then paste them on your other Mac with Universal Clipboard.", roles.text_second)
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
    out.push(kit::buttons(
        vec![
            sheet_button(
                "sync-connect-words",
                if shown { "Hide Words" } else { "Show Words" },
                Kind::Normal,
                true,
                roles,
                cx,
                move |view, cx| {
                    if shown {
                        if let Some(SyncSheet::Connect { words, .. }) =
                            view.slot::<SyncPane>().sheet.as_mut()
                        {
                            *words = None;
                        }
                        return;
                    }
                    let Some(handle) = crate::sync::handle() else {
                        return;
                    };
                    answered(handle.recovery_words(), cx, |view, list, _| {
                        if let Some(SyncSheet::Connect { words, .. }) =
                            view.slot::<SyncPane>().sheet.as_mut()
                        {
                            *words = list;
                        }
                    });
                },
            ),
            sheet_button(
                "sync-connect-copy",
                "Copy Words",
                Kind::Normal,
                true,
                roles,
                cx,
                |_, cx| crate::sync::kit::copy_words(cx),
            ),
        ],
        vec![sheet_button(
            "sync-connect-done",
            "Done",
            Kind::Main,
            true,
            roles,
            cx,
            close,
        )],
    ));
    out
}

#[allow(clippy::too_many_arguments)]
fn phone_sheet(
    input: &Entity<TextInput>,
    busy: bool,
    error: Option<String>,
    digits: Option<String>,
    done: bool,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let error_line = |error: Option<String>| {
        error.map(|e| {
            kit::note(&e, roles.problem)
                .mt(px(space::SMALL))
                .into_any_element()
        })
    };
    if done {
        return vec![
            kit::sheet_title("Your phone is in"),
            body(
                if cfg!(target_os = "macos") {
                    "It syncs in a moment. This Mac now syncs through Bay’s relay as well as its folder, so the phone sees the same tabs, bookmarks and history."
                } else {
                    "It syncs in a moment. This device now syncs through Bay’s relay as well as its folder, so the phone sees the same tabs, bookmarks and history."
                },
                roles,
            ),
            kit::buttons(
                vec![],
                vec![sheet_button(
                    "sync-phone-done",
                    "Done",
                    Kind::Main,
                    true,
                    roles,
                    cx,
                    close,
                )],
            ),
        ];
    }
    if let Some(digits) = digits {
        let mut out = vec![
            kit::sheet_title("Does your phone show these digits?"),
            body(
                "Let the phone in only if it shows the same four digits. If it doesn’t, someone else answered the code: cancel.",
                roles,
            ),
            typed(div(), TextRole::Welcome)
                .mt(px(space::BLOCK))
                .flex()
                .justify_center()
                .font_features(bay_widgets::ui::even_digits())
                .gap(px(6.))
                .pr(px(6.))
                .children(
                    digits
                        .chars()
                        .map(|digit| div().child(SharedString::from(digit.to_string()))),
                )
                .into_any_element(),
        ];
        out.extend(error_line(error));
        out.push(kit::buttons(
            vec![],
            vec![
                sheet_button(
                    "sync-phone-cancel",
                    "Cancel",
                    Kind::Normal,
                    true,
                    roles,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-phone-let-in",
                    if busy { "Letting In…" } else { "Let In" },
                    Kind::Main,
                    !busy,
                    roles,
                    cx,
                    |view, cx| {
                        let Some(handle) = crate::sync::handle() else {
                            return;
                        };
                        let Some(SyncSheet::AddPhone {
                            busy, input, error, ..
                        }) = view.slot::<SyncPane>().sheet.as_mut()
                        else {
                            return;
                        };
                        if *busy {
                            return;
                        }
                        *busy = true;
                        *error = None;
                        let requested = input.clone();
                        answered(handle.let_phone_in(), cx, move |view, ok, _| {
                            if let Some(SyncSheet::AddPhone {
                                busy,
                                error,
                                done,
                                input,
                                ..
                            }) = view.slot::<SyncPane>().sheet.as_mut()
                                && *input == requested
                            {
                                *busy = false;
                                *done = ok;
                                if !ok {
                                    *error =
                                        Some(phone_problem(bay_sync_engine::Found::Offline).into());
                                }
                            }
                        });
                    },
                ),
            ],
        ));
        return out;
    }
    input.update(cx, |field, cx| {
        field.set_text_size(20., cx);
        field.set_metrics(26., 0., cx);
        field.set_tracking(2., cx);
        // NSTextField paints this 20 pt Menlo placeholder above the field editor's text.
        field.set_placeholder_offset(-5., cx);
    });
    let code = bay_sync_engine::normalize_code(input.read(cx).text());
    let ready = bay_sync_engine::is_code(&code);
    let mut out = vec![
        kit::sheet_title("Add a phone"),
        body(
            "On your iPhone or Android phone, open Bay › Settings › Sync › Join with a Code, and type the code it shows.",
            roles,
        ),
        div()
            .mt(px(space::ROW))
            .h(px(40.))
            .px(px(space::ITEM))
            .flex()
            .items_center()
            .rounded(px(corner::CONTROL))
            .bg(ink(roles.field))
            .border(px(1.))
            .border_color(ink(if error.is_some() {
                roles.problem
            } else {
                roles.field_edge
            }))
            .font_family(bay_widgets::tokens::mono_font())
            .child(input.clone())
            .into_any_element(),
    ];
    out.extend(error_line(error));
    out.push(kit::buttons(
        vec![],
        vec![
            sheet_button(
                "sync-phone-cancel",
                "Cancel",
                Kind::Normal,
                true,
                roles,
                cx,
                close,
            ),
            sheet_button(
                "sync-phone-continue",
                if busy { "Finding…" } else { "Continue" },
                Kind::Main,
                !busy && ready,
                roles,
                cx,
                find_phone,
            ),
        ],
    ));
    out
}

pub(super) fn find_phone(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(SyncSheet::AddPhone {
        input,
        busy: false,
        digits: None,
        done: false,
        ..
    }) = view.slot::<SyncPane>().sheet.as_ref()
    else {
        return;
    };
    let code = bay_sync_engine::normalize_code(input.read(cx).text());
    if !bay_sync_engine::is_code(&code) {
        return;
    }
    let Some(handle) = crate::sync::handle() else {
        return;
    };
    let requested = input.clone();
    if let Some(SyncSheet::AddPhone { busy, error, .. }) = view.slot::<SyncPane>().sheet.as_mut() {
        *busy = true;
        *error = None;
    }
    answered(handle.find_phone(&code), cx, move |view, found, _| {
        if let Some(SyncSheet::AddPhone {
            input,
            busy,
            error,
            digits,
            ..
        }) = view.slot::<SyncPane>().sheet.as_mut()
            && *input == requested
        {
            *busy = false;
            match found {
                Ok(found) => *digits = Some(found),
                Err(problem) => *error = Some(phone_problem(problem).into()),
            }
        }
    });
    cx.notify();
}

fn stop_sheet(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    vec![
        kit::sheet_title("Stop syncing this device?"),
        body(
            if cfg!(target_os = "macos") {
                "Syncing will stop on this device. To re-enable sync, you’ll need another device that is currently syncing, or the recovery phrase from your Recovery Kit. Everything on this Mac stays as it is."
            } else {
                "Syncing will stop on this device. To re-enable sync, you’ll need another device that is currently syncing, or the recovery phrase from your Recovery Kit. Everything on this device stays as it is."
            },
            roles,
        ),
        kit::buttons(
            vec![sheet_button(
                "sync-stop-kit",
                "Save Recovery Kit",
                Kind::Normal,
                true,
                roles,
                cx,
                |view, cx| show(view, "kit", cx),
            )],
            vec![
                sheet_button(
                    "sync-stop-cancel",
                    "Cancel",
                    Kind::Normal,
                    true,
                    roles,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-stop-stop",
                    "Stop Syncing",
                    Kind::Destructive,
                    true,
                    roles,
                    cx,
                    |view, cx| show(view, "delete", cx),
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
    if let Some(SyncSheet::Delete { busy, .. }) = view.slot::<SyncPane>().sheet.as_mut() {
        *busy = true;
    }
    let period = crate::telemetry::epoch();
    answered(handle.stop(delete), cx, move |view, (), _| {
        crate::feature_metrics::sync_changed(period, false);
        view.slot::<SyncPane>().sheet = None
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
        if let Some(SyncSheet::Delete { understood, .. }) = view.slot::<SyncPane>().sheet.as_mut() {
            *understood = !*understood;
        }
        cx.notify();
    }));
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
                sheet_button(
                    "sync-delete-keep",
                    "Keep Sync Data",
                    Kind::Normal,
                    !busy,
                    roles,
                    cx,
                    |view, cx| finish_stop(view, false, cx),
                ),
                sheet_button(
                    "sync-delete-delete",
                    "Delete My Sync Data",
                    Kind::Destructive,
                    understood && !busy,
                    roles,
                    cx,
                    |view, cx| finish_stop(view, true, cx),
                ),
            ],
        ),
    ]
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
        if let Some(fixture) = name
            .strip_prefix("fixture:")
            .filter(|_| std::env::var_os("BAY_BACKGROUND").is_some())
        {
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
                Some(SyncSheet::AddPhone {
                    input,
                    busy,
                    error,
                    digits,
                    done,
                }) => {
                    if matches!(fixture, "phoneCode" | "phoneBusy" | "phoneError") {
                        input.update(cx, |f, cx| {
                            f.set_text("ABCD-EFGH", cx);
                            f.move_to_end(cx);
                        });
                    }
                    *busy = fixture == "phoneBusy";
                    if fixture == "phoneError" {
                        *error = Some(phone_problem(bay_sync_engine::Found::NotFound).into());
                    }
                    if fixture.starts_with("phoneDigits") {
                        *digits = Some("1234".into());
                    }
                    if fixture == "phoneDigitsBusy" {
                        *busy = true;
                    }
                    if fixture == "phoneDigitsError" {
                        *error = Some(
                            "Couldn’t reach Bay’s sync. Check your connection and try again."
                                .into(),
                        );
                    }
                    *done = fixture == "phoneDone";
                }
                Some(SyncSheet::Phrase { input, busy, error }) => {
                    if matches!(fixture, "phraseCount" | "phraseBusy" | "phraseError") {
                        input.update(cx, |f, cx| {
                            f.set_text("abandon ".repeat(24), cx);
                            f.move_to_end(cx);
                        });
                    }
                    if fixture == "phraseMany" {
                        input.update(cx, |f, cx| {
                            f.set_text("abandon ".repeat(25), cx);
                            f.move_to_end(cx);
                        });
                    }
                    *busy = fixture == "phraseBusy";
                    if fixture == "phraseError" {
                        *error = Some("Recovery phrase must be exactly 24 words.".into());
                    }
                }
                Some(SyncSheet::Connect { words, .. }) if fixture == "connectWords" => {
                    *words = Some(vec!["abandon".into(); 24]);
                }
                Some(SyncSheet::Kit { saved, .. }) if fixture == "kitSaved" => {
                    *saved = Some("/fixture/Bay Recovery Kit.pdf".into());
                }
                Some(SyncSheet::Delete { understood, busy }) => {
                    *understood = fixture != "deleteUnchecked";
                    *busy = fixture == "deleteBusy";
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        if name == "close" {
            close(view, cx);
        } else {
            show(view, &name, cx);
        }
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
    handle.update(cx, |view, window, cx| {
        let input = match view.slot::<SyncPane>().sheet.as_ref() {
            Some(SyncSheet::Phrase { input, .. } | SyncSheet::AddPhone { input, .. }) => Some(input.clone()),
            _ => None,
        };
        if let (Some(input), Some(text)) = (&input, text) {
            input.update(cx, |field, cx| {
                let length = field.text().encode_utf16().count();
                field.replace_text_in_range(Some(0..length), text, window, cx);
            });
        }
        let mut state = match view.slot::<SyncPane>().sheet.as_ref() {
            Some(SyncSheet::Phrase { input, busy, error }) => json!({"sheet":"phrase", "text":input.read(cx).text(), "busy":busy,"error":error,"focused":gpui::Focusable::focus_handle(input.read(cx),cx).is_focused(window)}),
            Some(SyncSheet::AddPhone { input, busy, error, digits, done }) => json!({"sheet":"phone", "text":input.read(cx).text(), "busy":busy,"error":error,"digits":digits,"done":done,"focused":gpui::Focusable::focus_handle(input.read(cx),cx).is_focused(window)}),
            Some(SyncSheet::Delete { understood, busy }) => json!({"sheet":"delete","understood":understood,"busy":busy}),
            None => serde_json::Value::Null,
            _ => json!({"sheet":"other"}),
        };
        if state.is_object() { state["controls"] = probe::frames(); }
        state
    }).unwrap_or(serde_json::Value::Null)
}
