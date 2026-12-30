//! Site recovery. Keep a confirmation and any asynchronous reload tied to the
//! document that opened it, even if its tab moves to another profile.
use bay_runtime::site::TabSite;
use bay_runtime::site::controls::{self as model, boost_site};
use bay_theme::design::Roles;
use bay_widgets::ui::{MenuRow, panel_heading, separator};
use gpui::{AnyElement, App, Entity, div, prelude::*};
use serde_json::json;

use super::{ask, close, site_of, state, when_answered};
use crate::app::Shell;
use crate::toast::{Toast, show};

#[derive(Clone, PartialEq)]
pub(super) struct Target {
    id: String,
    profile: String,
    origin: String,
    url: String,
    document: (u64, u64),
    private: bool,
    webkit: bool,
}

impl Target {
    pub(super) fn capture(shell: &Shell, id: &str) -> Option<Self> {
        let tab = shell.store.tabs.get(id)?;
        let (profile, origin) = site_of(shell, id)?;
        Some(Self {
            id: id.to_owned(),
            profile,
            origin,
            url: tab.url.clone(),
            document: shell.live(id)?.document_stamp(),
            private: shell.store.windows.get(&tab.window_id)?.incognito,
            webkit: shell.store.tab_engine_str(id) == bay_state::store::WEBKIT,
        })
    }

    pub(super) fn current(&self, shell: &Shell) -> bool {
        Self::capture(shell, &self.id).as_ref() == Some(self)
    }

    pub(super) fn record(&self, action: &'static str) {
        if !self.private {
            crate::telemetry::record("browser_action", json!({"action": action}));
        }
    }

    pub(super) fn blocking(&self, shell: &Entity<Shell>, pause: Option<bool>, cx: &mut App) {
        let Some(live) = shell.read(cx).live(&self.id) else {
            return;
        };
        if self.webkit {
            return;
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        bay_platform::site::blocking_repair(live.page(), &self.origin, pause, move |answer| {
            let _ = tx.send(answer);
        });
        let (target, shell) = (self.clone(), shell.clone());
        when_answered(rx, cx, move |answer, cx| {
            if !target.current(shell.read(cx)) {
                return;
            }
            let paused = answer.flatten();
            state(cx).tabs.tab(&target.id).blocking_repair = paused;
            cx.refresh_windows();
            let Some(requested) = pause else { return };
            let window = shell.read(cx).store.tabs[&target.id].window_id.clone();
            if paused != Some(requested) {
                show(
                    cx,
                    &window,
                    Toast::new(
                        "exclamationmark.triangle",
                        "Couldn’t change blocking in this tab",
                    ),
                );
                return;
            }
            target.record("repair_blocker");
            shell
                .read(cx)
                .tab_command(&target.id, "reloadIgnoringCache");
            if requested {
                let toast = Toast::new("shield.lefthalf.filled", "Ad blocking paused in this tab")
                    .message("Until you leave this site")
                    .action("Resume", move |cx| {
                        // A reload changes the document stamp, but the engine
                        // tab and its committed origin must still be the same.
                        if let Some(now) = Target::capture(shell.read(cx), &target.id)
                            && now.document.0 == target.document.0
                            && now.origin == target.origin
                            && now.profile == target.profile
                            && now.private == target.private
                        {
                            now.blocking(&shell, Some(false), cx);
                        }
                    });
                show(cx, &window, toast);
            }
        });
    }

    fn permissions(&self, shell: &Entity<Shell>, cx: &mut App) {
        if self.webkit {
            for kind in ["camera", "microphone"] {
                super::set_permission(shell, &self.id, kind, "ask", cx);
            }
            shell.read(cx).tab_command(&self.id, "reload");
            return;
        }
        let target = self.clone();
        let handle = shell.clone();
        ask(
            shell,
            "nn_site_settings_reset",
            &self.profile,
            json!({"origin": self.origin}),
            cx,
            move |reply, cx| {
                if !target.current(handle.read(cx)) {
                    return;
                }
                if reply.get("error").is_some() {
                    if let Some(tab) = handle.read(cx).store.tabs.get(&target.id) {
                        let window = tab.window_id.clone();
                        crate::toast::show(
                            cx,
                            &window,
                            crate::toast::Toast::new(
                                "exclamationmark.triangle",
                                "Couldn’t reset permissions",
                            ),
                        );
                    }
                    return;
                }
                crate::app::update_store(&handle, cx, |store| {
                    store.set_muted(std::slice::from_ref(&target.id), false)
                });
                handle.read(cx).tab_command(&target.id, "reload");
            },
        );
    }
}

pub(super) fn resume_row(shell: &Entity<Shell>, id: &str, r: &Roles, cx: &App) -> Option<MenuRow> {
    let target = Target::capture(shell.read(cx), id)?;
    if target.webkit {
        return None;
    }
    let shell = shell.clone();
    Some(
        MenuRow::new("repair-resume", "Resume Ad Blocking", r)
            .icon("shield.lefthalf.filled")
            .under("Paused in this tab until you leave this site")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                Action::Temporary(false).run(&target, &shell, cx);
            }),
    )
}

#[derive(Clone, Copy)]
enum Action {
    Back,
    Reload,
    Blocking(bool),
    Temporary(bool),
    Boosts(bool),
    Display,
    Permissions,
    Clear,
}

impl Action {
    fn run(self, target: &Target, shell: &Entity<Shell>, cx: &mut App) {
        let id = &target.id;
        if !target.current(shell.read(cx)) {
            return;
        }
        match self {
            Self::Back => {
                state(cx).tabs.tab(id).repair_open = false;
                cx.refresh_windows();
                return;
            }
            Self::Clear => return super::clear_data(shell, id, false, cx),
            Self::Reload => {
                target.record("repair_reload");
                shell.read(cx).tab_command(id, "reloadIgnoringCache");
            }
            Self::Temporary(pause) => target.blocking(shell, Some(pause), cx),
            Self::Blocking(on) => {
                target.record("repair_blocker");
                super::set_blocking(shell, id, on, cx);
            }
            Self::Boosts(pause) => {
                target.record("repair_boost");
                if let Some(live) = shell.read(cx).live(id) {
                    // A per-WebContents override. The saved Boosts and other tabs stay untouched.
                    let command = json!({"pauseForRepair": pause});
                    bay_platform::boosts::set_boost_style(live.page(), &command.to_string());
                    state(cx).tabs.tab(id).paused_boost_host =
                        if pause { boost_site(&target.url) } else { None };
                    shell.read(cx).tab_command(id, "reload");
                }
            }
            Self::Display => {
                target.record("repair_display");
                super::zoom::step(shell, id, 0, cx);
            }
            Self::Permissions => {
                target.record("repair_permissions");
                target.permissions(shell, cx);
            }
        }
        close(id, cx);
    }
}

pub(super) fn panel(
    shell: &Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    site: &TabSite,
    cx: &App,
) -> Option<AnyElement> {
    let target = Target::capture(shell.read(cx), tab_id)?;
    let entry = |id: &'static str,
                 label: &'static str,
                 icon: &'static str,
                 detail: Option<&'static str>,
                 action: Action| {
        let (shell, target) = (shell.clone(), target.clone());
        MenuRow::new(id, label, r)
            .icon(icon)
            .when_some(detail, MenuRow::under)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                action.run(&target, &shell, cx);
            })
    };
    let host = model::host_of(Some(&target.origin));
    let site_name = bay_core::input::idn::display_host(&host);
    let mut panel = div()
        .flex()
        .flex_col()
        .child(entry(
            "repair-back",
            "Site Controls",
            "chevron.left",
            None,
            Action::Back,
        ))
        .child(panel_heading(r, site_name, None))
        .child(entry(
            "repair-reload",
            "Reload Without Cache",
            "arrow.clockwise",
            None,
            Action::Reload,
        ));
    let temporary = site.blocking_repair_action().filter(|_| !target.webkit);
    if temporary == Some(true) {
        panel = panel.children(resume_row(shell, tab_id, r, cx));
    } else if let Some(blocker) = site.blocker.filter(|b| b.enabled) {
        if temporary == Some(false) {
            panel = panel.child(entry(
                "repair-blocker-tab",
                "Reload Without Ad Blocking in This Tab",
                "shield.lefthalf.filled",
                Some("Until you leave this site"),
                Action::Temporary(true),
            ));
        }
        panel = panel.child(entry(
            "repair-blocker",
            if blocker.allowed {
                "Resume Ad Blocking"
            } else {
                "Turn Off Ad Blocking for This Site"
            },
            "shield.lefthalf.filled",
            Some("In every space, until you change it back"),
            Action::Blocking(blocker.allowed),
        ));
    }
    if !target.webkit
        && let Some(host) = boost_site(&target.url)
    {
        let paused = site.paused_boost_host.as_deref() == Some(&host);
        let library = cx.try_global::<crate::library::LibraryState>();
        let boosted = library.is_some_and(|library| {
            let boosts = &library.boosts;
            boosts.on() && boosts.rows().iter().any(|b| b.host == host && b.enabled)
        });
        if paused || boosted {
            panel = panel.child(entry(
                "repair-boosts",
                if paused {
                    "Resume Boosts"
                } else {
                    "Reload Without Boosts"
                },
                "paintbrush.pointed",
                Some("Only this tab, until you leave this site"),
                Action::Boosts(!paused),
            ));
        }
    }
    panel = panel.child(separator(r)).child(entry(
        "repair-display",
        "Reset Zoom to 100%",
        "textformat.size",
        None,
        Action::Display,
    ));
    if target.webkit || !target.private {
        panel = panel.child(entry(
            "repair-permissions",
            "Reset Permissions",
            "hand.raised",
            Some("Back to what you chose for all sites"),
            Action::Permissions,
        ));
    }
    Some(
        panel
            .child(separator(r))
            .child(entry(
                "repair-clear",
                "Clear Cookies and Site Data…",
                "trash",
                Some("You may be signed out"),
                Action::Clear,
            ))
            .into_any_element(),
    )
}
