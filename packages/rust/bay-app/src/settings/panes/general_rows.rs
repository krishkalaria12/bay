//! Settings › General's Updates and Spelling sections (components/settings/panes/General.tsx UpdatesSection,
//! Spelling.tsx SpellingSection). Updates use the same Swift AppUpdater as the React Native host.
//! Spelling is Chromium's checker in every space's engine profile.

use bay_theme::Theme;
use gpui::{AnyElement, Context, IntoElement, StatefulInteractiveElement, prelude::FluentBuilder};
use serde_json::{Value, json};

use super::parts::{self, Choice, push_button};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, toggle};

const SPELL_PREF: &str = "browser.enable_spellchecking";

/// UpdatesSection: the existing updater's state and actions, hidden when Sparkle is unavailable.
pub(super) fn updates(theme: &Theme, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    use crate::updates::{self, Action};
    let state = updates::state(cx);
    if !state.available {
        return Vec::new();
    }
    let ready = state.configured;
    let busy = state.session_in_progress || state.pending.as_ref().is_some_and(|p| p.ready);
    let channel = parts::pop_up(
        "update-channel",
        vec![
            Choice::Option("stable".into(), "Stable".into()),
            Choice::Option("nightly".into(), "Nightly".into()),
        ],
        &state.channel,
        190.,
        !state.channel_enabled(),
        theme,
        |channel, cx| updates::action(Action::Channel(channel.to_owned()), cx),
    );
    let checks = state.automatic_checks;
    let downloads = state.automatic_downloads;
    vec![
        section_header(
            theme,
            "Updates",
            (!ready).then_some("Updates aren't set up for this build."),
        ),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Check for updates automatically",
                    Some(
                        "baybrowser.in counts update checks by version and day, and whether it's this copy's first. Nothing else.",
                    ),
                    Some(
                        toggle(
                            "setting-automaticUpdateChecks",
                            ready && checks,
                            !ready,
                            theme,
                        )
                        .aria_label("Check for updates automatically")
                        .when(ready, |d| {
                            d.on_click(move |_, _, cx| {
                                updates::action(Action::AutomaticChecks(!checks), cx)
                            })
                        })
                        .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Automatically update Bay",
                    Some(
                        "Downloads updates in the background and installs them the next time it restarts.",
                    ),
                    Some(
                        toggle(
                            "setting-automaticUpdateDownloads",
                            ready && checks && downloads,
                            !state.downloads_enabled(),
                            theme,
                        )
                        .aria_label("Automatically update Bay")
                        .when(state.downloads_enabled(), |d| {
                            d.on_click(move |_, _, cx| {
                                updates::action(Action::AutomaticDownloads(!downloads), cx)
                            })
                        })
                        .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Update channel",
                    Some(if busy {
                        "Finish the current update before changing channels."
                    } else {
                        "Nightly gets each day's fixes first and is tested less. Switching back to Stable never downgrades: you stay on this version until the next stable release."
                    }),
                    Some(channel),
                ),
                row(
                    theme,
                    &format!("Bay {}", state.version),
                    ready
                        .then(|| updates::last_check_text(state.last_check))
                        .as_deref(),
                    Some(push_button(
                        "update-check",
                        "Check Now",
                        false,
                        !state.check_enabled(),
                        theme,
                        |_, cx| updates::action(Action::Check, cx),
                    )),
                ),
            ],
        ),
    ]
}

/// The spaces' engine profiles, each once (the first is the one asked).
fn profiles(view: &SettingsWindow, cx: &Context<SettingsWindow>) -> Vec<String> {
    let b = &view.shell.read(cx).store;
    let mut out: Vec<String> = Vec::new();
    for id in &b.space_order {
        let profile = b.engine_profile(id);
        if !out.contains(&profile) {
            out.push(profile);
        }
    }
    out
}

/// Spelling (SpellingSection): the switch, once the engine has said whether it's on.
pub(super) fn spelling(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if !view.pane_state.asked_spelling {
        view.pane_state.asked_spelling = true;
        let first = profiles(view, cx).into_iter().next().unwrap_or_default();
        let (tx, rx) = futures::channel::oneshot::channel::<Value>();
        view.shell.read(cx).engine.call(
            "nn_prefs_get",
            &first,
            json!({ "name": SPELL_PREF }),
            move |answer| {
                let _ = tx.send(answer);
            },
        );
        cx.spawn(async move |this, cx| {
            let Ok(answer) = rx.await else { return };
            if answer.get("error").is_some() {
                return;
            }
            let on = answer.get("value") != Some(&Value::Bool(false));
            let _ = this.update(cx, |view, cx| {
                view.pane_state.spell_check = Some(on);
                cx.notify();
            });
        })
        .detach();
    }
    let Some(on) = view.pane_state.spell_check else {
        return Vec::new();
    };
    let switch = toggle("setting-spellCheck", on, false, theme)
        .aria_label("Check spelling as you type")
        .on_click(cx.listener(move |view, _, _, cx| {
            view.pane_state.spell_check = Some(!on);
            for profile in profiles(view, cx) {
                view.shell.read(cx).engine.call(
                    "nn_prefs_set",
                    &profile,
                    json!({ "name": SPELL_PREF, "value": !on }),
                    |_| {},
                );
            }
            cx.notify();
        }))
        .into_any_element();
    vec![
        section_header(theme, "Spelling", None),
        group(
            theme,
            vec![row(
                theme,
                "Check spelling as you type",
                Some(if cfg!(target_os = "macos") {
                    "Uses the languages in System Settings › Keyboard › Text Input."
                } else {
                    "Uses the languages in your system settings."
                }),
                Some(switch),
            )],
        ),
    ]
}
