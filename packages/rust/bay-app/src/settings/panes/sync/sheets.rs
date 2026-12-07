//! Sync's recovery, connection and stop sheets.

use super::*;
use gpui::App;

/// The sheet the pane has open, if any.
pub(in crate::settings::panes) fn sync_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let (id, width, body) = match view.pane_state.sync_sheet.as_ref()? {
        SyncSheet::Kit { preview, saved } => (
            "sync-kit",
            460.,
            kit_sheet(preview.clone(), saved.clone(), theme, cx),
        ),
        SyncSheet::Phrase { input, busy, error } => {
            let (input, busy, error) = (input.clone(), *busy, error.clone());
            (
                "sync-phrase",
                440.,
                phrase_sheet(&input, busy, error, theme, cx),
            )
        }
        SyncSheet::Connect { qr, words } => (
            "sync-connect",
            480.,
            connect_sheet(qr.clone(), words.clone(), theme, cx),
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
                phone_sheet(&input, busy, error, digits, done, theme, cx),
            )
        }
        SyncSheet::Stop => ("sync-stop", 420., stop_sheet(theme, cx)),
        SyncSheet::Delete { understood, busy } => {
            let (understood, busy) = (*understood, *busy);
            (
                "sync-delete",
                420.,
                delete_sheet(understood, busy, theme, cx),
            )
        }
    };
    Some(sheet_frame(id, width, theme, body, cx))
}

/// The sheet's frame: the dimmed window behind (a click on which closes it) and the panel.
fn sheet_frame(
    id: &'static str,
    width: f32,
    theme: &Theme,
    body: Vec<AnyElement>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let panel = probe::track(
        id,
        div()
            .id(SharedString::from(format!("{id}-panel")))
            .w(px(width))
            .max_h(gpui::relative(0.9))
            .p(px(20.))
            .flex()
            .flex_col()
            .rounded(px(14.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
                offset: gpui::point(px(0.), px(12.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .line_height(gpui::relative(1.2))
            .text_color(color(&theme.text_primary))
            .whitespace_normal()
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(body),
    );
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .id(SharedString::from(format!("{id}-backdrop")))
                .absolute()
                .inset_0()
                .bg(color(if theme.dark {
                    "rgba(0,0,0,0.35)"
                } else {
                    "rgba(0,0,0,0.15)"
                }))
                .on_click(cx.listener(|view, _, _, cx| close(view, cx))),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(panel),
        )
        .into_any_element()
}

fn kit_sheet(
    preview: Option<Arc<Image>>,
    saved: Option<String>,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let warning_text = "Save a copy of your Recovery Kit to another device or to the cloud. You’ll need it if you lose access to this device.";
    let warning = div()
        .mt(px(14.))
        .p(px(10.))
        .rounded(px(8.))
        .flex()
        .gap(px(8.))
        .bg(color(if theme.dark {
            "rgba(255,159,10,0.12)"
        } else {
            "rgba(255,149,0,0.1)"
        }))
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("exclamationmark.triangle.fill")
                        .size(12.)
                        .color(color("#FF9500")),
                ),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(color(&theme.text_primary))
                .line_height(px(16.))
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
        .child(kit::sheet_title("Save Your Recovery Kit"))
        .child(body(
            "Your Recovery Kit contains all you need to recover your data should you lose access to this device.",
            theme,
        ))
        .child(warning)
        .when_some(saved, |d, path| {
            d.child(
                kit::note(&format!("Saved to {}.", model::folder_label(&path)), 12.5, &theme.text_secondary)
                    .mt(px(10.)),
            )
        });
    let page = div()
        .flex_none()
        .w(px(168.))
        .h(px(217.))
        .rounded(px(4.))
        .overflow_hidden()
        .border(px(1.))
        .border_color(color(form.group_border))
        .bg(gpui::white())
        .when_some(preview, |d, image| {
            d.child(gpui::img(image).w(px(168.)).h(px(217.)))
        });
    let more = probe::track(
        "sync-kit-more",
        kit::button("sync-kit-more", "Other Options", Kind::Plain, true, theme),
    )
    .on_click(cx.listener(|_, _, window, cx| {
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
                if !matches!(view.pane_state.sync_sheet, Some(SyncSheet::Kit { .. })) {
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
    }))
    .into_any_element();
    vec![
        div()
            .flex()
            .gap(px(18.))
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
                    Kind::Plain,
                    true,
                    theme,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-kit-save",
                    "Save…",
                    Kind::Primary,
                    true,
                    theme,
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
            if let Some(SyncSheet::Kit { saved, .. }) = view.pane_state.sync_sheet.as_mut() {
                *saved = Some(path);
            }
            cx.notify();
        });
    });
}

fn phrase_sheet(
    input: &Entity<TextInput>,
    busy: bool,
    error: Option<String>,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let placeholder = bay_widgets::color(&theme.text_tertiary).into();
    input.update(cx, |field, cx| {
        field.style(placeholder, 13., cx);
        field.set_metrics(18., 0., cx);
        field.set_selection_color(color(&theme.selection).into(), cx);
    });
    let text = input.read(cx).text().to_string();
    let count = word_count(&text);
    let info = crate::sync::folder_info();
    let counter = if count > WORDS {
        kit::note("too many words", 11.5, form.destructive)
    } else {
        kit::note(
            &format!("{count}/{WORDS} words"),
            11.5,
            &theme.text_tertiary,
        )
    };
    let submit = {
        let input = input.clone();
        let folder = info.path.clone();
        move |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            let Some(handle) = crate::sync::handle() else {
                return;
            };
            let text = input.read(cx).text().to_string();
            if let Some(SyncSheet::Phrase { busy, error, .. }) = view.pane_state.sync_sheet.as_mut()
            {
                *busy = true;
                *error = None;
            }
            answered(
                handle.enter_phrase(&folder, &text),
                cx,
                |view, outcome, _| match crate::sync::phrase_message(&outcome) {
                    None if outcome == PhraseOutcome::Ok => view.pane_state.sync_sheet = None,
                    message => {
                        if let Some(SyncSheet::Phrase { busy, error, .. }) =
                            view.pane_state.sync_sheet.as_mut()
                        {
                            *busy = false;
                            *error = message;
                        }
                    }
                },
            );
        }
    };
    vec![
        kit::sheet_title("Connect with Recovery Phrase"),
        body(
            "Enter your 24-word recovery phrase to sync with another device.",
            theme,
        ),
        div()
            .mt(px(12.))
            .h(px(96.))
            .p(px(8.))
            .rounded(px(7.))
            .bg(bay_widgets::color(form.field))
            .border(px(1.))
            .border_color(bay_widgets::color(if error.is_some() {
                form.destructive
            } else {
                form.field_border
            }))
            .font_family(crate::tokens::mono_font())
            .child(input.clone())
            .into_any_element(),
        div()
            .mt(px(6.))
            .flex()
            .child(
                kit::note(error.as_deref().unwrap_or(""), 11.5, form.destructive)
                    .line_height(px(15.))
                    .flex_1(),
            )
            .child(counter.line_height(gpui::relative(1.2)))
            .into_any_element(),
        div()
            .mt(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new("folder")
                            .size(11.)
                            .color(color(&theme.text_secondary)),
                    ),
            )
            .child(
                kit::note(
                    &model::folder_label(&info.path),
                    11.5,
                    &theme.text_secondary,
                )
                .line_height(gpui::relative(1.2))
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .when(!crate::sync::ui().enabled, |d| {
                d.child(
                    kit::button("sync-phrase-folder", "Change…", Kind::Link, true, theme)
                        .line_height(px(16.))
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
                    Kind::Plain,
                    true,
                    theme,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-phrase-connect",
                    if busy { "Connecting…" } else { "Connect" },
                    Kind::Primary,
                    !busy && count == WORDS,
                    theme,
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
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let shown = words.is_some();
    let mut out = vec![
        kit::sheet_title("Connect Another Device"),
        body("On your other Mac, open Bay › Settings › Sync and choose the same sync folder. Then click Enter Recovery Phrase and enter the 24 words of your recovery phrase.", theme),
        div()
            .mt(px(16.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_none()
                    .size(px(132.))
                    .rounded(px(8.))
                    .bg(gpui::white())
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(qr, |d, image| d.child(gpui::img(image).size(px(120.)))),
            )
            .child(
                kit::note(
                    "Or scan this code with your iPhone’s camera to copy the words, then paste them on your other Mac with Universal Clipboard.",
                    12.,
                    &theme.text_secondary,
                )
                .line_height(px(16.))
                .flex_1(),
            )
            .into_any_element(),
    ];
    if let Some(words) = words {
        out.push(
            div()
                .mt(px(14.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(color(form.group))
                .flex()
                .flex_wrap()
                .children(words.iter().enumerate().map(|(i, w)| {
                    div()
                        .w(gpui::relative(0.25))
                        .py(px(3.))
                        .flex()
                        .gap(px(7.5))
                        .text_size(px(12.5))
                        .font_family(crate::tokens::mono_font())
                        .child(
                            div()
                                .text_color(color(&theme.text_tertiary))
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
                Kind::Plain,
                true,
                theme,
                cx,
                move |view, cx| {
                    if shown {
                        if let Some(SyncSheet::Connect { words, .. }) =
                            view.pane_state.sync_sheet.as_mut()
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
                            view.pane_state.sync_sheet.as_mut()
                        {
                            *words = list;
                        }
                    });
                },
            ),
            sheet_button(
                "sync-connect-copy",
                "Copy Words",
                Kind::Plain,
                true,
                theme,
                cx,
                |_, cx| crate::sync::kit::copy_words(cx),
            ),
        ],
        vec![sheet_button(
            "sync-connect-done",
            "Done",
            Kind::Primary,
            true,
            theme,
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
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let has_digits = digits.is_some();
    let error_line = |error: Option<String>| {
        error.map(|e| {
            kit::note(&e, 11.5, form.destructive)
                .line_height(px(15.))
                .mt(px(if has_digits { 10. } else { 6. }))
                .into_any_element()
        })
    };
    if done {
        return vec![
            kit::sheet_title("Your Phone Is In"),
            body(
                if cfg!(target_os = "macos") {
                    "It syncs in a moment. This Mac now syncs through Bay’s relay as well as its folder, so the phone sees the same tabs, bookmarks and history."
                } else {
                    "It syncs in a moment. This device now syncs through Bay’s relay as well as its folder, so the phone sees the same tabs, bookmarks and history."
                },
                theme,
            ),
            kit::buttons(
                vec![],
                vec![sheet_button(
                    "sync-phone-done",
                    "Done",
                    Kind::Primary,
                    true,
                    theme,
                    cx,
                    close,
                )],
            ),
        ];
    }
    if let Some(digits) = digits {
        let mut out = vec![
            kit::sheet_title("Does Your Phone Show These Digits?"),
            body(
                "Let the phone in only if it shows the same four digits. If it doesn’t, someone else answered the code: cancel.",
                theme,
            ),
            div()
                .mt(px(16.))
                .flex()
                .justify_center()
                .text_size(px(34.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".into(),
                    1,
                )])))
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
                    Kind::Plain,
                    true,
                    theme,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-phone-let-in",
                    if busy { "Letting In…" } else { "Let In" },
                    Kind::Primary,
                    !busy,
                    theme,
                    cx,
                    |view, cx| {
                        let Some(handle) = crate::sync::handle() else {
                            return;
                        };
                        if let Some(SyncSheet::AddPhone { busy, .. }) =
                            view.pane_state.sync_sheet.as_mut()
                        {
                            *busy = true;
                        }
                        answered(handle.let_phone_in(), cx, |view, ok, _| {
                            if let Some(SyncSheet::AddPhone {
                                busy, error, done, ..
                            }) = view.pane_state.sync_sheet.as_mut()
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
        field.style(color(&theme.text_tertiary).into(), 20., cx);
        field.set_metrics(26., 0., cx);
        field.set_tracking(2., cx);
        // NSTextField paints this 20 pt Menlo placeholder above the field editor's text.
        field.set_placeholder_offset(-5., cx);
        field.set_selection_color(color(&theme.selection).into(), cx);
        field.set_caret_color(color(&theme.text_primary).into(), cx);
    });
    let code = bay_sync_engine::normalize_code(input.read(cx).text());
    let ready = bay_sync_engine::is_code(&code);
    let mut out = vec![
        kit::sheet_title("Add a Phone"),
        body(
            "On your iPhone or Android phone, open Bay › Settings › Sync › Join with a Code, and type the code it shows.",
            theme,
        ),
        div()
            .mt(px(14.))
            .child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .bg(color(form.field))
                    .border(px(1.))
                    .border_color(color(if error.is_some() {
                        form.destructive
                    } else {
                        form.field_border
                    }))
                    .font_family(crate::tokens::mono_font())
                    .child(input.clone()),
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
                Kind::Plain,
                true,
                theme,
                cx,
                close,
            ),
            sheet_button(
                "sync-phone-continue",
                if busy { "Finding…" } else { "Continue" },
                Kind::Primary,
                !busy && ready,
                theme,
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
    }) = view.pane_state.sync_sheet.as_ref()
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
    if let Some(SyncSheet::AddPhone { busy, error, .. }) = view.pane_state.sync_sheet.as_mut() {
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
        }) = view.pane_state.sync_sheet.as_mut()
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

fn stop_sheet(theme: &Theme, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    vec![
        kit::sheet_title("Stop Syncing This Device?"),
        body(
            if cfg!(target_os = "macos") {
                "Syncing will stop on this device. To re-enable sync, you’ll need another device that is currently syncing, or the recovery phrase from your Recovery Kit. Everything on this Mac stays as it is."
            } else {
                "Syncing will stop on this device. To re-enable sync, you’ll need another device that is currently syncing, or the recovery phrase from your Recovery Kit. Everything on this device stays as it is."
            },
            theme,
        ),
        kit::buttons(
            vec![sheet_button(
                "sync-stop-kit",
                "Save Recovery Kit",
                Kind::Plain,
                true,
                theme,
                cx,
                |view, cx| show(view, "kit", cx),
            )],
            vec![
                sheet_button(
                    "sync-stop-cancel",
                    "Cancel",
                    Kind::Plain,
                    true,
                    theme,
                    cx,
                    close,
                ),
                sheet_button(
                    "sync-stop-stop",
                    "Stop Syncing",
                    Kind::Destructive,
                    true,
                    theme,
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
    if let Some(SyncSheet::Delete { busy, .. }) = view.pane_state.sync_sheet.as_mut() {
        *busy = true;
    }
    answered(handle.stop(delete), cx, |view, (), _| {
        view.pane_state.sync_sheet = None
    });
}

fn delete_sheet(
    understood: bool,
    busy: bool,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let form = form_colors(theme.dark);
    let check = div()
        .id("sync-delete-understood")
        .mt(px(12.))
        .flex()
        .items_center()
        .gap(px(7.))
        .role(gpui::Role::CheckBox)
        .aria_toggled(if understood {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .on_click(cx.listener(|view, _, _, cx| {
            if let Some(SyncSheet::Delete { understood, .. }) = view.pane_state.sync_sheet.as_mut()
            {
                *understood = !*understood;
            }
            cx.notify();
        }))
        .child(
            div()
                .size(px(14.))
                .rounded(px(3.5))
                .flex()
                .items_center()
                .justify_center()
                .when(!understood, |d| {
                    d.bg(color(form.control))
                        .border(px(1.))
                        .border_color(color(form.control_border))
                })
                .when(understood, |d| {
                    d.bg(color(form.accent)).child(
                        Icon::new("checkmark")
                            .size(9.)
                            .weight(700)
                            .color(gpui::white().into()),
                    )
                }),
        )
        .child(kit::note(
            "I understand this cannot be undone",
            13.,
            &theme.text_primary,
        ));
    vec![
        kit::sheet_title("Delete Sync Data?"),
        body(
            "Would you also like to permanently delete your synced data from the sync folder? This will stop syncing on all your other devices too. To sync again, you’ll need to set up each device from scratch. Your data on each Mac stays.",
            theme,
        ),
        probe::track("sync-delete-understood", check).into_any_element(),
        kit::buttons(
            vec![],
            vec![
                sheet_button(
                    "sync-delete-keep",
                    "Keep Sync Data",
                    Kind::Plain,
                    !busy,
                    theme,
                    cx,
                    |view, cx| finish_stop(view, false, cx),
                ),
                sheet_button(
                    "sync-delete-delete",
                    "Delete My Sync Data",
                    Kind::Destructive,
                    understood && !busy,
                    theme,
                    cx,
                    |view, cx| finish_stop(view, true, cx),
                ),
            ],
        ),
    ]
}

/// Opens Settings › Sync with a sheet (the harness's `{"app": "sync", "do": "sheet", "sheet": …}`).
pub fn open_sheet(shell: &Entity<Shell>, name: &str, cx: &mut App) {
    crate::settings::open(shell, Some("sync"), None, cx);
    let Some(handle) = shell.read(cx).settings_window else {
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
            match view.pane_state.sync_sheet.as_mut() {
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
pub fn check_sheet(shell: &Entity<Shell>, text: Option<&str>, cx: &mut App) -> serde_json::Value {
    use gpui::EntityInputHandler;
    use serde_json::json;
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return serde_json::Value::Null;
    }
    let Some(handle) = shell.read(cx).settings_window else {
        return serde_json::Value::Null;
    };
    handle.update(cx, |view, window, cx| {
        let input = match view.pane_state.sync_sheet.as_ref() {
            Some(SyncSheet::Phrase { input, .. } | SyncSheet::AddPhone { input, .. }) => Some(input.clone()),
            _ => None,
        };
        if let (Some(input), Some(text)) = (&input, text) {
            input.update(cx, |field, cx| {
                let length = field.text().encode_utf16().count();
                field.replace_text_in_range(Some(0..length), text, window, cx);
            });
        }
        let mut state = match view.pane_state.sync_sheet.as_ref() {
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
