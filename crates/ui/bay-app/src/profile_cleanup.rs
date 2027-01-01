//! A deleted space's engine data (lib/profileCleanup.ts): once its pages have had time to close, both engines delete
//! the queued profile (swift/Profiles.swift); what they couldn't delete stays queued for the next launch. Which profile
//! goes next is bay_runtime::profile_cleanup's.

use std::collections::HashSet;
use std::time::Duration;

use crate::platform::services::{self, Verb};
use bay_runtime::profile_cleanup::{self as logic, Next};
use gpui::{Context, Global};

use crate::app::Shell;

/// This launch's cleanup: whether it's running, and the profiles the engines couldn't delete.
#[derive(Default)]
struct Cleanup {
    running: bool,
    failed: HashSet<String>,
}

impl Global for Cleanup {}

/// After a store change: a profile newly queued starts the cleanup, which runs until the queue is done.
pub fn follow(shell: &Shell, cx: &mut Context<Shell>) {
    let cleanup = cx.default_global::<Cleanup>();
    if cleanup.running || logic::next(&shell.store, &cleanup.failed).is_none() {
        return;
    }
    cleanup.running = true;
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(logic::CLOSE_DELAY_MS))
                .await;
            let next = cx.update(|cx| {
                let failed = &cx.global::<Cleanup>().failed;
                this.read_with(cx, |shell, _| logic::next(&shell.store, failed))
                    .ok()
                    .flatten()
            });
            let profile = match next {
                None => break,
                Some(Next::Restored(profile)) => profile,
                Some(Next::Delete(profile)) => {
                    let (to, answer) = futures::channel::oneshot::channel();
                    cx.update(|_| {
                        services::call(
                            Verb::ProfilesDeleteData,
                            &serde_json::json!({ "profile": profile }),
                            move |value| {
                                let _ = to.send(value);
                            },
                        )
                    });
                    let kept = logic::remaining(&answer.await.unwrap_or_default());
                    if !kept.is_empty() {
                        eprintln!(
                            "bay: the engines kept {} of profile {profile}",
                            kept.join(", ")
                        );
                        cx.update(|cx| cx.global_mut::<Cleanup>().failed.insert(profile));
                        continue;
                    }
                    let _ = this.read_with(cx, |shell, _| shell.sites.clear(Some(&profile)));
                    crate::plugins::purge_profile(&profile);
                    let base = crate::plugins::resource_root();
                    let key = profile.clone();
                    let removed = cx
                        .background_executor()
                        .spawn(async move {
                            base.and_then(|base| bay_plugins::disk::purge_profile(&base, &key))
                        })
                        .await;
                    if removed.is_err() {
                        eprintln!("bay: plugin data cleanup pending for profile {profile}");
                        cx.update(|cx| cx.global_mut::<Cleanup>().failed.insert(profile));
                        continue;
                    }
                    profile
                }
            };
            let _ = this.update(cx, |shell, cx| {
                shell.store.profile_data_deleted(&profile);
                shell.changed(cx);
            });
        }
        cx.update(|cx| cx.global_mut::<Cleanup>().running = false);
    })
    .detach();
}
