//! Settings › General › Transfer preferences. File I/O and engine calls only run
//! on request. Dismissing the sheet drops the validated plan without any writes.
use super::data::{self, Sheet};
use super::kit::{self, Kind};
use crate::SettingsWindow;
use crate::controls::{group, row, switch_row};
use bay_core::settings::transfer::{MAX_BYTES, PreferencePlan, PreferenceRow};
use bay_host::FeatureOutcome;
use bay_runtime::preference_transfer::{self as transfer, Patch};
use bay_theme::Theme;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Read;

pub struct Review {
    plan: PreferencePlan,
    rows: Vec<PreferenceRow>,
    selected: BTreeSet<String>,
}

const INVALID: &str = "Choose a valid Bay preferences file up to 64 KB.";
const STALE: &str = "Settings changed. Open the file again to review.";

pub(super) fn section(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let enabled = !view.data.transferring;
    let actions = div()
        .flex()
        .gap(px(8.))
        .child(kit::action(
            "preferences-import",
            "Import…",
            Kind::Default,
            enabled,
            theme,
            cx.listener(|view, _, _, cx| start(view, true, cx)),
        ))
        .child(kit::action(
            "preferences-export",
            "Export…",
            Kind::Default,
            enabled,
            theme,
            cx.listener(|view, _, _, cx| start(view, false, cx)),
        ))
        .into_any_element();
    group(
        theme,
        vec![row(
            theme,
            "Transfer preferences",
            Some(
                view.data.preference_status.unwrap_or(
                    "Choose shortcuts, appearance, search, privacy and blocking settings.",
                ),
            ),
            Some(actions),
        )],
    )
}

fn status(
    view: &mut SettingsWindow,
    message: Option<&'static str>,
    cx: &mut Context<SettingsWindow>,
) {
    view.data.transferring = false;
    view.data.preference_status = message;
    cx.notify();
}

fn start(view: &mut SettingsWindow, importing: bool, cx: &mut Context<SettingsWindow>) {
    view.data.transferring = true;
    view.data.preference_status = None;
    cx.notify();
    if !importing {
        return review(None, cx);
    }
    let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |this, cx| {
        let result = match chosen.await {
            Ok(Ok(None)) => None,
            Ok(Ok(Some(paths))) => Some(
                cx.background_executor()
                    .spawn(async move {
                        let file = std::fs::File::open(paths.first()?).ok()?;
                        if !file.metadata().ok()?.is_file() {
                            return None;
                        }
                        let mut bytes = Vec::new();
                        file.take(MAX_BYTES as u64 + 1)
                            .read_to_end(&mut bytes)
                            .ok()?;
                        Some(bytes)
                    })
                    .await,
            ),
            _ => Some(None),
        };
        let _ = this.update(cx, |view, cx| match result {
            None => status(view, None, cx),
            Some(None) => status(view, Some(INVALID), cx),
            Some(Some(bytes)) => review(Some(bytes), cx),
        });
    })
    .detach();
}

fn blocker_enabled(answer: &Value) -> Option<bool> {
    if answer.get("error").is_some() {
        return None;
    }
    answer.get("enabled")?.as_bool()
}

fn review(bytes: Option<Vec<u8>>, cx: &mut Context<SettingsWindow>) {
    data::blocker("state", json!({}), cx, move |view, answer, cx| {
        status(view, None, cx);
        if view.nav.pane != "general" || view.data.sheet.is_some() {
            return;
        }
        let store = view.host.store(cx);
        let menu = view.host.menu_shortcuts(store);
        let current = transfer::snapshot(&store.settings, &menu, blocker_enabled(&answer));
        let plan = if let Some(bytes) = bytes {
            let Some(plan) = current.preview(&bytes) else {
                return status(view, Some(INVALID), cx);
            };
            plan
        } else {
            current.export()
        };
        let rows = transfer::rows(&plan, &store.settings, &menu);
        let selected = rows.iter().map(|row| row.key.clone()).collect();
        view.data.sheet = Some(Sheet::Preferences(Review {
            plan,
            rows,
            selected,
        }));
    });
}

pub(super) fn sheet(
    review: &Review,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let importing = review.plan.is_import();
    let mut body = vec![kit::sheet_title(if importing {
        "Review preference changes"
    } else {
        "Export preferences"
    })];
    if review.rows.is_empty() {
        body.push(
            kit::note("No changes to apply.", 13., &theme.text_secondary)
                .mt(px(8.))
                .into_any_element(),
        );
    } else {
        let rows = review
            .rows
            .iter()
            .map(|entry| {
                let key = entry.key.clone();
                let detail = entry.before.as_ref().map_or_else(
                    || entry.value.clone(),
                    |old| format!("{old} → {}", entry.value),
                );
                let on = review.selected.contains(&key);
                switch_row(
                    theme,
                    SharedString::from(format!("preferences-choice-{key}")),
                    &entry.label,
                    Some(&detail),
                    on,
                    true,
                    cx.listener(move |view, _, _, cx| {
                        if let Some(Sheet::Preferences(review)) = &mut view.data.sheet {
                            if !review.selected.remove(&key) {
                                review.selected.insert(key.clone());
                            }
                            cx.notify();
                        }
                    }),
                )
            })
            .collect();
        body.push(
            div()
                .id("preferences-rows")
                .mt(px(10.))
                .max_h(px(380.))
                .overflow_y_scroll()
                .child(group(theme, rows))
                .into_any_element(),
        );
    }
    if review.plan.skipped() > 0 {
        body.push(
            kit::note(
                &format!("Skipped {} unavailable preferences.", review.plan.skipped()),
                12.,
                &theme.text_secondary,
            )
            .mt(px(8.))
            .into_any_element(),
        );
    }
    let mut buttons = vec![kit::close_button(
        "preferences-cancel",
        "Cancel",
        Kind::Default,
        theme,
        cx,
    )];
    if !review.rows.is_empty() {
        buttons.push(kit::action(
            "preferences-confirm",
            if importing {
                "Apply Changes"
            } else {
                "Save…"
            },
            Kind::Primary,
            !review.selected.is_empty(),
            theme,
            cx.listener(|view, _, _, cx| confirm(view, cx)),
        ));
    }
    body.push(kit::buttons(vec![], buttons));
    kit::sheet_frame("preferences", 460., theme, body, cx)
}

fn confirm(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Preferences(review)) = view.data.sheet.take() else {
        return;
    };
    let keys: Vec<_> = review.selected.into_iter().collect();
    view.data.transferring = true;
    cx.notify();
    if review.plan.is_import() {
        if keys.iter().any(|key| key == "blockContent") {
            data::blocker("state", json!({}), cx, move |view, answer, cx| {
                apply(view, review.plan, keys, blocker_enabled(&answer), cx);
            });
        } else {
            apply(view, review.plan, keys, None, cx);
        }
    } else if let Some(bytes) = review.plan.export_file(keys) {
        save(view, bytes, cx);
    } else {
        status(view, Some("Couldn’t export preferences."), cx);
    }
}

fn apply(
    view: &mut SettingsWindow,
    plan: PreferencePlan,
    keys: Vec<String>,
    original_blocker: Option<bool>,
    cx: &mut Context<SettingsWindow>,
) {
    let host = view.host.clone();
    let store = host.store(cx);
    let menu = host.menu_shortcuts(store);
    let Some(Patch { blocker, .. }) =
        transfer::patch(&plan, &keys, &store.settings, &menu, original_blocker)
    else {
        return status(view, Some(STALE), cx);
    };
    let period = host.sharing_period();
    // Stage the complete patch before touching the engine. Once the blocker
    // accepts its one switch, finish the store edit even if Settings has closed.
    cx.spawn(async move |this, cx| {
        if let Some(enabled) = blocker {
            let (tx, rx) = futures::channel::oneshot::channel();
            bay_platform::privacy::content_blocker(
                "setEnabled",
                json!({ "enabled": enabled }),
                move |answer| {
                    let _ = tx.send(answer);
                },
            );
            if !matches!(rx.await, Ok(answer) if answer.is_object() && answer.get("error").is_none()) {
                let _ = this.update(cx, |view, cx| {
                    status(view, Some("Couldn’t update the blocker. No changes were applied."), cx);
                });
                return;
            }
        }
        // Engine replies can arrive after another window edits settings. Rebuild the
        // shortcut map from the current store and reject changes to reviewed fields.
        let applied = cx.update(|cx| {
            let store = host.store(cx);
            let menu = host.menu_shortcuts(store);
            let Some(Patch {settings, ..}) = transfer::patch(&plan, &keys, &store.settings, &menu, original_blocker) else {
                return false;
            };
            if !settings.is_empty() {
                host.edit(cx, |b| b.update_settings(settings));
            }
            host.finished(period, FeatureOutcome::PreferencesImported);
            true
        });
        if !applied {
            if let Some(previous) = original_blocker.filter(|_| blocker.is_some()) {
                let (tx, rx) = futures::channel::oneshot::channel();
                bay_platform::privacy::content_blocker("setEnabled", json!({"enabled":previous}), move |answer| { let _ = tx.send(answer); });
                if !matches!(rx.await, Ok(answer) if answer.is_object() && answer.get("error").is_none()) {
                    let _ = this.update(cx, |view, cx| {
                        view.data.blocker.reset();
                        status(view, Some("Settings changed. Check the blocker before importing again."), cx);
                    });
                    return;
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.data.blocker.reset();
                status(view, Some(STALE), cx);
            });
            return;
        }
        let _ = this.update(cx, |view, cx| {
            view.data.blocker.reset();
            status(view, Some("Preferences applied."), cx);
        });
    })
    .detach();
}

fn save(view: &SettingsWindow, bytes: Vec<u8>, cx: &mut Context<SettingsWindow>) {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&home, Some("Bay preferences.json"));
    let period = view.host.sharing_period();
    cx.spawn(async move |this, cx| {
        let saved = match chosen.await {
            Ok(Ok(None)) => None,
            Ok(Ok(Some(path))) => Some(
                cx.background_executor()
                    .spawn(async move { std::fs::write(path, bytes).is_ok() })
                    .await,
            ),
            _ => Some(false),
        };
        let _ = this.update(cx, |view, cx| {
            let message = saved.map(|ok| {
                if ok {
                    view.host
                        .finished(period, FeatureOutcome::PreferencesExported);
                    "Preferences exported."
                } else {
                    "Couldn’t save the preferences file."
                }
            });
            status(view, message, cx);
        });
    })
    .detach();
}
