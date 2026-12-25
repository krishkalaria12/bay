//! Settings › Sync: joining a computer, then the state, the devices, what syncs and leaving.

use super::rows::{act, opens, says, section, toggle};
use super::{
    RowStatus, SettingsAction, SettingsConfirm, SettingsContext, SettingsPage, SettingsSection,
    Words,
};
use crate::sync::service::{SyncStatus, SyncType};

pub(super) fn status_text(status: SyncStatus, words: &Words) -> String {
    words.t(match status {
        SyncStatus::Off => "sync.notYet",
        SyncStatus::Syncing => "sync.status.syncing",
        SyncStatus::Synced => "sync.status.synced",
        SyncStatus::Waiting => "sync.status.waiting",
        SyncStatus::Offline => "sync.status.offline",
        SyncStatus::Failed => "sync.status.failed",
    })
}

/// "Synced 5 min ago", and the like.
pub(super) fn synced_ago(at: i64, now: i64, words: &Words) -> String {
    let minutes = (now - at).div_euclid(60_000);
    if minutes < 1 {
        words.t("sync.justNow")
    } else if minutes < 60 {
        words.with("sync.minutesAgo", &[("count", minutes.to_string())])
    } else if minutes < 60 * 24 {
        words.with("sync.hoursAgo", &[("count", (minutes / 60).to_string())])
    } else {
        words.with(
            "sync.daysAgo",
            &[("count", (minutes / (60 * 24)).to_string())],
        )
    }
}

fn join(words: &Words) -> Vec<SettingsSection> {
    vec![
        section(
            "join",
            vec![
                opens(
                    "joinCode",
                    "sync-join-code",
                    "laptop",
                    words.t("sync.join.code"),
                    SettingsPage::SyncJoin,
                ),
                opens(
                    "joinPhrase",
                    "sync-join-phrase",
                    "key",
                    words.t("sync.join.phrase"),
                    SettingsPage::SyncPhrase,
                ),
            ],
        )
        .footer(words.t("sync.join.note")),
    ]
}

pub(super) fn sections(ctx: &SettingsContext, words: &Words) -> Vec<SettingsSection> {
    let t = |key: &str| words.t(key);
    let view = &ctx.sync;
    let now = ctx.now;
    if view.status == SyncStatus::Off {
        return join(words);
    }

    let working = match view.status {
        SyncStatus::Syncing => Some(RowStatus::Busy),
        SyncStatus::Offline | SyncStatus::Failed => Some(RowStatus::Failed),
        _ => None,
    };
    let mut result = vec![section(
        "status",
        vec![
            says("status", "sync-status", "sync", t("sync.status"))
                .value(Some(status_text(view.status, words)))
                .detail(
                    view.last_synced_at
                        .filter(|at| *at != 0)
                        .map(|at| synced_ago(at, now, words)),
                ),
            act(
                "now",
                "sync-now",
                "reload",
                t("sync.now"),
                SettingsAction::SyncNow,
            )
            .status(working)
            .disabled(working == Some(RowStatus::Busy)),
        ],
    )];

    if !view.devices.is_empty() {
        let devices = view
            .devices
            .iter()
            .map(|device| {
                says(
                    &format!("device.{}", device.id),
                    &format!("sync-device-{}", device.id),
                    if device.current { "home" } else { "laptop" },
                    device.name.clone(),
                )
                .value(Some(if device.current {
                    t("sync.thisPhone")
                } else {
                    match device.last_seen.filter(|at| *at != 0) {
                        Some(at) => synced_ago(at, now, words),
                        None => t("sync.notYet"),
                    }
                }))
            })
            .collect();
        result.push(section("devices", devices).title(t("sync.devices")));
    }

    let types = [
        (SyncType::Tabs, "tabs", "tabs", view.types.tabs),
        (
            SyncType::Bookmarks,
            "bookmarks",
            "bookmark",
            view.types.bookmarks,
        ),
        (SyncType::History, "history", "history", view.types.history),
    ];
    let what = types
        .into_iter()
        .map(|(kind, name, icon, on)| {
            toggle(
                &format!("type.{name}"),
                &format!("sync-type-{name}"),
                icon,
                t(&format!("sync.type.{name}")),
                on,
                |on| SettingsAction::SetSyncType { kind, on },
            )
        })
        .collect();
    let leave = act(
        "leave",
        "sync-leave",
        "offline",
        t("sync.leave"),
        SettingsAction::LeaveSync,
    )
    .danger()
    .confirm(Some(SettingsConfirm {
        id: "sync-leave".into(),
        title: t("sync.leave.confirm"),
        detail: t("sync.leave.note"),
        action: t("sync.leave.action"),
        cancel: t("settings.confirm.cancel"),
    }));
    result.extend([
        section("what", what)
            .title(t("sync.what"))
            .footer(t("sync.what.note")),
        section("leave", vec![leave]).footer(t("sync.leave.note")),
    ]);
    result
}
