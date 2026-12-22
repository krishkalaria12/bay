//! Settings › General's Updates and Spelling sections. Updates use the Swift AppUpdater.
//! Spelling is Chromium's checker in every space's engine profile.

use super::kit;
use crate::controls::{Choice, group, row, section_header, switch_row};
use crate::{Host, SettingsWindow};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::Roles;
use gpui::{AnyElement, Context, prelude::*};
use serde_json::{Value, json};

const SPELL_PREF: &str = "browser.enable_spellchecking";

/// UpdatesSection: the existing updater's state and actions, hidden when Sparkle is unavailable.
pub(super) fn updates(
    host: &Host,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    use bay_runtime::updates::Action;
    let state = host.updates(cx);
    if !state.available {
        return Vec::new();
    }
    let ready = state.configured;
    let busy = state.session_in_progress || state.pending.as_ref().is_some_and(|p| p.ready);
    let channel = kit::pop_up_control(
        "update-channel",
        "Update channel",
        vec![
            Choice::Option("stable".into(), "Stable".into()),
            Choice::Option("nightly".into(), "Nightly".into()),
        ],
        &state.channel,
        roles,
        {
            let host = host.clone();
            move |channel, cx| host.update_action(Action::Channel(channel.to_owned()), cx)
        },
    )
    .disabled(!state.channel_enabled())
    .into_any_element();
    let checks = state.automatic_checks;
    let downloads = state.automatic_downloads;
    vec![
        section_header(
            roles,
            "Updates",
            (!ready).then_some("Updates aren't set up for this build."),
        ),
        group(
            roles,
            vec![
                switch_row(
                    roles,
                    "setting-automaticUpdateChecks",
                    Setting::AutomaticUpdateChecks,
                    Some(
                        "baybrowser.in counts update checks by version and day, and whether it's this copy's first. Nothing else.",
                    ),
                    ready && checks,
                    ready,
                    {
                        let host = host.clone();
                        move |_, _, cx| host.update_action(Action::AutomaticChecks(!checks), cx)
                    },
                ),
                switch_row(
                    roles,
                    "setting-automaticUpdateDownloads",
                    Setting::AutomaticUpdateDownloads,
                    Some(
                        "Downloads updates in the background and installs them the next time it restarts.",
                    ),
                    ready && checks && downloads,
                    state.downloads_enabled(),
                    {
                        let host = host.clone();
                        move |_, _, cx| {
                            host.update_action(Action::AutomaticDownloads(!downloads), cx)
                        }
                    },
                ),
                row(
                    roles,
                    Setting::UpdateChannel,
                    Some(if busy {
                        "Finish the current update before changing channels."
                    } else {
                        "Nightly gets each day's fixes first and is tested less. Switching back to Stable never downgrades: you stay on this version until the next stable release."
                    }),
                    Some(channel),
                ),
                row(
                    roles,
                    format!("Bay {}", state.version),
                    ready
                        .then(|| host.last_update_check(state.last_check))
                        .as_deref(),
                    Some(kit::action(
                        "update-check",
                        "Check Now",
                        kit::Kind::Normal,
                        state.check_enabled(),
                        roles,
                        {
                            let host = host.clone();
                            move |_, _, cx| host.update_action(Action::Check, cx)
                        },
                    )),
                ),
            ],
        ),
    ]
}

/// The spaces' engine profiles, each once (the first is the one asked).
fn profiles(view: &SettingsWindow, cx: &Context<SettingsWindow>) -> Vec<String> {
    let b = view.host.store(cx);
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
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if !view.pane_state.asked_spelling {
        view.pane_state.asked_spelling = true;
        let first = profiles(view, cx).into_iter().next().unwrap_or_default();
        let (tx, rx) = futures::channel::oneshot::channel::<Value>();
        view.host.engine_call(
            "nn_prefs_get",
            &first,
            json!({ "name": SPELL_PREF }),
            cx,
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
    let click = cx.listener(move |view: &mut SettingsWindow, _, _, cx| {
        view.pane_state.spell_check = Some(!on);
        for profile in profiles(view, cx) {
            view.host.engine_call(
                "nn_prefs_set",
                &profile,
                json!({ "name": SPELL_PREF, "value": !on }),
                cx,
                |_| {},
            );
        }
        cx.notify();
    });
    vec![
        section_header(roles, "Spelling", None),
        group(
            roles,
            vec![switch_row(
                roles,
                "setting-spellCheck",
                Setting::SpellCheck,
                Some(if cfg!(target_os = "macos") {
                    "Uses the languages in System Settings › Keyboard › Text Input."
                } else {
                    "Uses the languages in your system settings."
                }),
                on,
                true,
                click,
            )],
        ),
    ]
}
