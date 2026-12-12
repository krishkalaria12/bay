//! Watch only enabled, explicitly registered development packages. One cancellable
//! loop per app keeps filesystem inspection and staging off the UI thread.
use std::{cell::RefCell, collections::BTreeMap, path::Path, time::Instant};

use bay_plugins::files;
use bay_runtime::{
    plugin_development::{INTERVAL, Watch},
    plugin_install::{self, Prepared, ReviewDecision},
};
use gpui::App;

use super::{MODEL, Status, approvals, halted, recovery, removing, root, start_one, stop_one};

const WATCHING: &str = "Watching development folder";

#[derive(Default)]
struct State {
    epoch: u64,
    status: BTreeMap<String, String>,
}

thread_local! { static STATE: RefCell<State> = RefCell::default(); }

pub(super) fn status(id: &str) -> Option<String> {
    STATE.with_borrow(|state| state.status.get(id).cloned())
}

pub(super) fn stop() {
    STATE.with_borrow_mut(|state| {
        state.epoch += 1;
        state.status.clear();
    });
}

fn live(epoch: u64) -> bool {
    STATE.with_borrow(|state| state.epoch == epoch) && !halted() && !recovery::safe_mode()
}

fn enabled(id: &str) -> bool {
    !removing(id) && MODEL.with_borrow(|m| m.saved.enabled.get(id) == Some(&true))
}

fn generation(id: &str) -> Option<u64> {
    MODEL.with_borrow(|m| m.running.get(id).map(|p| p.generation))
}

/// Called after discovery, consent, enable/disable and Safe Mode transitions.
pub(super) fn start(cx: &mut App) {
    stop();
    let epoch = STATE.with_borrow(|state| state.epoch);
    if !live(epoch) {
        return;
    }
    let Some((root, approvals)) = root().zip(approvals()) else {
        return;
    };
    let ids = MODEL.with_borrow(|m| {
        m.entries
            .iter()
            .filter(|entry| entry.enabled && !m.saved.removing.contains(&entry.manifest.id))
            .map(|entry| entry.manifest.id.clone())
            .collect::<Vec<_>>()
    });
    if ids.is_empty() {
        return;
    }
    cx.spawn(async move |cx| {
        let store = approvals.clone();
        let mut watches = cx
            .background_executor()
            .spawn(async move {
                ids.into_iter()
                    .filter_map(|id| Watch::registered(&store, &id).ok().flatten())
                    .collect::<Vec<_>>()
            })
            .await;
        if !live(epoch) || watches.is_empty() {
            return;
        }
        STATE.with_borrow_mut(|state| {
            for watch in &watches {
                state.status.insert(watch.id().into(), WATCHING.into());
            }
        });
        cx.update(|cx| cx.refresh_windows());
        loop {
            cx.background_executor().timer(INTERVAL).await;
            if !live(epoch) {
                return;
            }
            watches.retain(|watch| enabled(watch.id()));
            if watches.is_empty() {
                return;
            }
            for watch in &mut watches {
                let id = watch.id().to_owned();
                let before = generation(&id);
                let paths = (root.clone(), approvals.clone());
                let mut current = watch.clone();
                let (updated, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = current.poll(&paths.0, &paths.1, Instant::now());
                        (current, result)
                    })
                    .await;
                *watch = updated;
                if !live(epoch) {
                    return;
                }
                if !enabled(&id) || generation(&id) != before {
                    continue;
                }
                cx.update(|cx| {
                    let message = match result {
                        Ok(Some(prepared)) => activate(&root, &approvals, prepared, cx),
                        Ok(None) => Ok(()),
                        Err(err) => Err(err.0),
                    }
                    .err()
                    .unwrap_or_else(|| WATCHING.into());
                    STATE.with_borrow_mut(|state| {
                        if state.status.get(&id) != Some(&message) {
                            state.status.insert(id, message);
                            cx.refresh_windows();
                        }
                    });
                });
            }
        }
    })
    .detach();
}

fn activate(root: &Path, approvals: &Path, prepared: Prepared, cx: &mut App) -> Result<(), String> {
    let id = prepared.manifest().id.clone();
    stop_one(&id, Status::Off, None);
    let result = prepared.activate(root, approvals, ReviewDecision::RetainExisting);
    // A failed rename or journal flush may have occurred either side of the swap.
    // Resolve the durable transaction before deciding which generation can start.
    let manifest = match &result {
        Ok(manifest) => Ok(manifest.clone()),
        Err(_) => plugin_install::recover(root, approvals, &id)
            .and_then(|()| files::manifest_in(&root.join(&id)))
            .and_then(|m| {
                if m.id == id {
                    Ok(m)
                } else {
                    Err(bay_plugins::manifest::Refusal(
                        "Installed plugin identity changed".into(),
                    ))
                }
            }),
    };
    match manifest {
        Ok(manifest) => {
            MODEL.with_borrow_mut(|m| {
                if let Some(entry) = m.entries.iter_mut().find(|e| e.manifest.id == id) {
                    entry.manifest = manifest.clone();
                }
            });
            start_one(manifest, cx);
        }
        Err(err) => stop_one(&id, Status::Failed, Some(&err.0)),
    }
    cx.refresh_windows();
    result.map(|_| ()).map_err(|err| err.0)
}
