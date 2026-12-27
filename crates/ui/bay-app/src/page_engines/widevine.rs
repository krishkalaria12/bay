//! Linux uses Chromium's component updater. Offer it once per session
//! across all windows. Settings remains available after dismissal.

use crate::app::Shell;
use crate::platform::{about, answer};
use crate::prompts::{self, ConfirmOptions};
use bay_runtime::page_engines::widevine::{Action, Status, can_offer};
use bay_runtime::settings_nav::Setting;
use bay_settings::{SettingsWindow, controls, kit};
use bay_theme::design::Roles;
use gpui::{AnyElement, App, Context, Global};

#[derive(Default)]
struct Widevine {
    status: Option<Status>,
    offered: bool,
    checking: bool,
}
impl Global for Widevine {}

fn set_status(status: Status, cx: &mut App) {
    let state = cx.default_global::<Widevine>();
    state.status = Some(status);
    if status.busy() {
        state.offered = true;
    }
    cx.refresh_windows();
}

pub(super) fn playback_failed(shell: &Shell, tab: &str, cx: &mut Context<Shell>) {
    let state = cx.default_global::<Widevine>();
    if state.offered || state.status.is_some_and(Status::busy) || !can_offer(&shell.store, tab) {
        return;
    }
    state.offered = true;
    let url = shell.store.shown_address(tab).to_owned();
    let shell = cx.weak_entity();
    let tab = tab.to_owned();
    answer(
        cx,
        |done| about::widevine("status", done),
        move |status, cx| {
            let Ok(Some(window)) = shell.read_with(cx, |s, _| {
                (can_offer(&s.store, &tab) && s.store.shown_address(&tab) == url)
                    .then(|| s.store.tabs[&tab].window_id.clone())
            }) else {
                cx.default_global::<Widevine>().offered = false;
                return;
            };
            if cx
                .default_global::<Widevine>()
                .status
                .is_some_and(Status::busy)
            {
                return;
            }
            if status == Status::Unavailable {
                cx.default_global::<Widevine>().offered = false;
                return;
            }
            set_status(status, cx);
            match status {
                Status::Missing => ask_install(&window, cx),
                Status::Restart => ask_restart(&window, cx),
                _ => {}
            }
        },
    );
}

fn ask_install(window: &str, cx: &mut App) {
    let question = ConfirmOptions::new(
        "Install Widevine?",
        "Some sites need Widevine to play protected audio and video. Bay will download this proprietary component from Google and keep it updated for all spaces. You’ll need to restart Bay once.",
        "Install",
    )
    .within(window);
    let window = window.to_owned();
    prompts::when_confirmed(question, cx, move |cx| {
        if !matches!(
            cx.default_global::<Widevine>().status,
            Some(Status::Missing | Status::Failed)
        ) {
            return;
        }
        crate::diagnostics::hit("widevine_install_attempts");
        set_status(Status::Installing, cx);
        answer(
            cx,
            |done| about::widevine("install", done),
            move |status, cx| {
                if status == Status::Restart {
                    set_status(status, cx);
                    ask_restart(&window, cx);
                } else {
                    crate::diagnostics::hit("widevine_install_failures");
                    set_status(Status::Failed, cx);
                    let notice = ConfirmOptions::notice(
                        "Couldn’t install Widevine",
                        "Check your connection and try again in Settings › Advanced › Components.",
                    );
                    prompts::confirm(notice.within(&window), cx, |_, _, _| {});
                }
            },
        );
    });
}

fn ask_remove(cx: &mut App) {
    let question = ConfirmOptions::new(
        "Remove Widevine?",
        "Bay will stop checking for Widevine updates. Protected audio and video may stop playing after you restart Bay.",
        "Remove",
    )
    .destructive()
    .within(prompts::SETTINGS);
    prompts::when_confirmed(question, cx, |cx| {
        if cx.default_global::<Widevine>().status != Some(Status::Active) {
            return;
        }
        set_status(Status::Removing, cx);
        answer(
            cx,
            |done| about::widevine("remove", done),
            |status, cx| {
                if status == Status::Removed {
                    set_status(status, cx);
                    ask_restart(prompts::SETTINGS, cx);
                } else {
                    set_status(Status::Unavailable, cx);
                    let notice = ConfirmOptions::notice(
                        "Couldn’t confirm removal",
                        "Quit and reopen Bay to check whether Widevine was removed.",
                    );
                    prompts::confirm(notice.within(prompts::SETTINGS), cx, |_, _, _| {});
                }
            },
        );
    });
}

fn ask_restart(window: &str, cx: &mut App) {
    let mut question = ConfirmOptions::new(
        if cx.default_global::<Widevine>().status == Some(Status::Removed) {
            "Restart Bay to finish removing Widevine?"
        } else {
            "Restart Bay to use Widevine?"
        },
        "Save any unfinished work first. You can also quit and reopen Bay later.",
        "Restart Bay",
    )
    .within(window);
    question.cancel_title = Some("Later".into());
    prompts::when_confirmed(question, cx, |_| about::widevine("restart", |_| {}));
}

pub(crate) fn row(view: &SettingsWindow, roles: &Roles, cx: &mut App) -> AnyElement {
    let state = cx.default_global::<Widevine>();
    let status = state.status;
    if status.is_none() && !state.checking {
        state.checking = true;
        answer(
            cx,
            |done| about::widevine("status", done),
            |status, cx| {
                let state = cx.default_global::<Widevine>();
                state.checking = false;
                if state.status.is_none() {
                    set_status(status, cx);
                }
            },
        );
    }
    let version = view.widevine.as_ref().and_then(Option::as_deref);
    let description = match status {
        None => "Checking…",
        Some(Status::Unavailable) => "Component updates are unavailable.",
        Some(Status::Missing) => "Play protected audio and video.",
        Some(Status::Failed) => "Installation failed.",
        Some(Status::Installing) => "Installing…",
        Some(Status::Restart) => "Restart Bay to finish installing.",
        Some(Status::Active) => version.unwrap_or("Installed"),
        Some(Status::External) => version.unwrap_or("Installed separately"),
        Some(Status::Removing) => "Removing…",
        Some(Status::Removed) => "Restart Bay to finish removing.",
    };
    let button = status.and_then(Status::action).map(|action| {
        let title = match action {
            Action::Restart => "Restart…",
            Action::Remove => "Remove…",
            Action::Check => "Check Again",
            Action::Install if status == Some(Status::Failed) => "Try Again…",
            Action::Install => "Install…",
        };
        kit::action(
            "widevine-action",
            title,
            kit::Kind::Normal,
            true,
            roles,
            move |_, _, cx| match action {
                Action::Restart => ask_restart(prompts::SETTINGS, cx),
                Action::Remove => ask_remove(cx),
                Action::Check => {
                    cx.default_global::<Widevine>().status = None;
                    cx.refresh_windows();
                }
                Action::Install => ask_install(prompts::SETTINGS, cx),
            },
        )
    });
    controls::row(roles, Setting::Widevine, Some(description), button)
}
