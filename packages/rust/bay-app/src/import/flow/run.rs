//! Sequential import reads and writes. Cancellation is checked before every destination and native write.

use super::*;
use gpui::{AsyncApp, WeakEntity};
use serde_json::json;

pub(super) async fn service(name: &str, args: Value) -> Value {
    let (tx, rx) = futures::channel::oneshot::channel();
    bay_engine::macos::swift::call(name, &args, move |v| {
        let _ = tx.send(v);
    });
    rx.await.unwrap_or(Value::Null)
}

fn begin(flow: &mut ImportFlow, kinds: &BTreeSet<String>, cx: &mut Context<ImportFlow>) {
    flow.cancel();
    flow.cancel = Arc::new(AtomicBool::new(false));
    flow.status = logic::KINDS
        .iter()
        .filter(|(k, ..)| kinds.contains(*k))
        .map(|(k, ..)| ((*k).into(), Status::Active))
        .collect();
    flow.failures.clear();
    flow.locked.clear();
    flow.notes.clear();
    flow.counts = Counts::default();
    flow.error = None;
    flow.step = Step::Progress;
    cx.notify();
}

pub(super) fn start(flow: &mut ImportFlow, kinds: BTreeSet<String>, cx: &mut Context<ImportFlow>) {
    let Some(source) = flow.source.clone() else {
        return;
    };
    if source.is_dia_tabs() {
        return import_dia(flow, cx);
    }
    let profiles: Vec<_> = logic::selected_profiles(&source, &flow.source_profiles, &flow.spaces)
        .into_iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect();
    begin(flow, &kinds, cx);
    flow.preparing = profiles.len();
    let (cancel, job, choice, spaces) = (
        flow.cancel.clone(),
        flow.job.clone(),
        flow.choice,
        flow.spaces.clone(),
    );
    cx.spawn(async move |this, cx| {
        if source.family == "firefox" && kinds.contains("passwords") {
            service("import.unlock", json!({"browser": source.id, "job": job})).await;
        }
        let mut index = 0;
        let mut used = Vec::new();
        for (id, name) in profiles {
            if cancel.load(Ordering::Relaxed) { break }
            let result = service("import.read", json!({"job": job, "browser": source.id, "profile": id, "kinds": kinds, "spaces": source.is_arc().then_some(&spaces)})).await;
            if cancel.load(Ordering::Relaxed) || result["code"] == "cancelled" { break }
            if result.get("error").is_some() || result.is_null() {
                let _ = this.update(cx, |f, _| { for kind in &kinds { failure(f, kind, &name); } });
                continue;
            }
            let destinations = destinations(&this, cx, &result, &name, &mut index, &mut used).await;
            let mut token = result["vaultToken"].as_str().map(str::to_owned);
            let mut landed = Vec::new();
            for (space, data) in destinations {
                if cancel.load(Ordering::Relaxed) { break }
                let profile = this.update(cx, |f, cx| f.shell.read(cx).store.engine_profile(&space)).unwrap_or_default();
                let counts = this.update(cx, |f, cx| f.shell.update(cx, |s, cx| {
                    let counts = import_apply::apply_records(&mut s.store, &space, &result, &source.name);
                    s.changed(cx);
                    counts
                })).unwrap_or_default();
                let _ = this.update(cx, |f, _| f.counts.add(&counts));
                if let Some(t) = token.take() {
                    let write = service("import.write", json!({"job": job, "token": t, "profile": profile, "kinds": kinds})).await;
                    token = write["token"].as_str().map(str::to_owned);
                    let _ = this.update(cx, |f, _| {
                        f.counts.cookies += number(&write, "cookies");
                        f.counts.addresses += number(&write, "addresses");
                        f.counts.cards += number(&write, "cards");
                        for (field, kind) in [("cookiesFailed", "cookies"), ("autofillFailed", "autofill")] {
                            if kinds.contains(kind) && (write[field] == 1 || write.get("error").is_some()) { failure(f, kind, &name); }
                        }
                    });
                }
                let saved = passwords(&this, cx, &profile, &result["credentials"], &cancel).await;
                let _ = this.update(cx, |f, _| {
                    f.counts.passwords += saved;
                    if saved < import_apply::password_rows(&result["credentials"]).len() { failure(f, "passwords", &name); }
                });
                for ext in result["extensions"].as_array().into_iter().flatten() {
                    if cancel.load(Ordering::Relaxed) { break }
                    let reply = service("import.extension", json!({"job": job, "browser": source.id, "source": id, "id": ext["id"], "profile": profile})).await;
                    let _ = this.update(cx, |f, _| {
                        if reply.get("error").is_some() || reply.is_null() { failure(f, "extensions", &name); }
                        else {
                            f.counts.extensions += usize::from(reply["installed"] == true);
                            f.counts.extension_settings += number(&reply, "storageImported");
                        }
                    });
                }
                if cancel.load(Ordering::Relaxed) { break }
                let _ = this.update(cx, |f, cx| f.shell.update(cx, |s, cx| {
                    f.counts.tabs += import_apply::apply_tabs(&mut s.store, &space, &result);
                    if let Some(data) = data { f.counts.tabs += import_apply::apply_space(&mut s.store, &space, &data); }
                    s.changed(cx);
                }));
                landed.push(space);
            }
            let _ = this.update(cx, |f, cx| {
                if f.choice != choice { return }
                for kind in result["failed"].as_array().into_iter().flatten().filter_map(Value::as_str) { failure(f, kind, &name); }
                if logic::kept_locked(&source, &result) { f.locked.push(Locked { id: id.clone(), name: name.clone(), spaces: landed }); }
                f.notes.extend(logic::warning_notes(&result));
                cx.notify();
            });
        }
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            if cancel.load(Ordering::Relaxed) || f.choice != choice { return }
            for (kind, status) in &mut f.status { *status = if f.failures.iter().any(|e| e.kind == *kind) { Status::Failed } else { Status::Done }; }
            if f.locked.is_empty() { f.finish(cx); } else { f.step = Step::PrimaryPassword; }
            cx.notify();
        });
    }).detach();
}

fn number(v: &Value, key: &str) -> usize {
    v[key].as_u64().unwrap_or(0) as usize
}

fn failure(flow: &mut ImportFlow, kind: &str, name: &str) {
    if let Some(f) = flow.failures.iter_mut().find(|f| f.kind == kind) {
        if !f.profiles.iter().any(|n| n == name) {
            f.profiles.push(name.into());
        }
    } else {
        flow.failures.push(Failure {
            kind: kind.into(),
            profiles: vec![name.into()],
        });
    }
}

async fn passwords(
    this: &WeakEntity<ImportFlow>,
    cx: &mut AsyncApp,
    profile: &str,
    rows: &Value,
    cancel: &AtomicBool,
) -> usize {
    let mut saved = 0;
    for (origin, username, password) in import_apply::password_rows(rows) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        if this
            .update(cx, |f, cx| {
                f.shell.read(cx).engine.call(
                    "nn_passwords_add",
                    profile,
                    json!({"origin": origin, "username": username, "password": password}),
                    move |a| {
                        let _ = tx.send(a);
                    },
                )
            })
            .is_err()
        {
            break;
        }
        if rx
            .await
            .is_ok_and(|a| a.get("error").is_none() && !a.is_null())
        {
            saved += 1;
        }
    }
    saved
}

async fn destinations(
    this: &WeakEntity<ImportFlow>,
    cx: &mut AsyncApp,
    result: &Value,
    name: &str,
    index: &mut usize,
    used: &mut Vec<String>,
) -> Vec<(String, Option<Value>)> {
    let spaces: Vec<Option<Value>> = match result["spaces"].as_array().filter(|s| !s.is_empty()) {
        Some(spaces) => spaces.iter().cloned().map(Some).collect(),
        None => vec![None],
    };
    let mut out = Vec::new();
    for data in spaces {
        if this
            .update(cx, |f, _| f.cancel.load(Ordering::Relaxed))
            .unwrap_or(true)
        {
            break;
        }
        let info = data.as_ref().unwrap_or(&result["profile"]);
        let name = info["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(name);
        let target = this.update(cx, |f, _| f.target.clone()).unwrap_or_default();
        let clash = if *index == 0 {
            Some(target)
        } else {
            this.update(cx, |f, cx| {
                import_apply::clash(&f.shell.read(cx).store, name, used)
            })
            .ok()
            .flatten()
        };
        let mut reuse = *index == 0;
        if *index > 0 && clash.is_some() {
            let (tx, rx) = futures::channel::oneshot::channel();
            cx.update(|cx| {
                let mut options = bay_runtime::prompts::dialog::ConfirmOptions::new("Import as new Space?", "Import this data as a new Space to avoid data loss. If you replace a Space, your passwords, cookies, and payment info will be replaced, while your bookmarks and history will be combined.", "Import as new Space");
                options.cancel_title = Some("Replace this Space".into());
                crate::prompts::confirm(options, cx, move |new, _, _| { let _ = tx.send(!new); });
            });
            reuse = rx.await.unwrap_or(false);
            if this
                .update(cx, |f, _| f.cancel.load(Ordering::Relaxed))
                .unwrap_or(true)
            {
                break;
            }
        }
        let dest = if reuse {
            clash.unwrap_or_default()
        } else {
            this.update(cx, |f, cx| {
                f.shell.update(cx, |s, cx| {
                    let dest = import_apply::new_space(
                        &mut s.store,
                        name,
                        info["color"].as_str(),
                        info["emoji"].as_str(),
                    );
                    s.changed(cx);
                    dest
                })
            })
            .unwrap_or_default()
        };
        *index += 1;
        used.push(dest.clone());
        out.push((dest, data));
    }
    out
}

pub(super) fn unlock_primary(flow: &mut ImportFlow, password: &str, cx: &mut Context<ImportFlow>) {
    if password.is_empty() || flow.unlocking {
        return;
    }
    let Some(source) = flow.source.clone() else {
        return;
    };
    flow.unlocking = true;
    let job = flow.job.clone();
    let (password, locked, cancel) = (
        password.to_owned(),
        flow.locked.clone(),
        flow.cancel.clone(),
    );
    cx.spawn(async move |this, cx| {
        let opened = service(
            "import.unlock",
            json!({"job": job, "browser": source.id, "password": password}),
        )
        .await;
        let mut still = Vec::new();
        if opened["unlocked"] == true {
            for p in &locked {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let result = service(
                    "import.read",
                    json!({"job": job, "browser": source.id, "profile": p.id, "kinds": ["passwords"]}),
                )
                .await;
                if result.get("error").is_some() || logic::kept_locked(&source, &result) {
                    still.push(p.clone());
                    continue;
                }
                for space in &p.spaces {
                    let profile = this
                        .update(cx, |f, cx| f.shell.read(cx).store.engine_profile(space))
                        .unwrap_or_default();
                    let count =
                        passwords(&this, cx, &profile, &result["credentials"], &cancel).await;
                    let _ = this.update(cx, |f, _| f.counts.passwords += count);
                }
            }
        } else {
            still = locked.clone();
        }
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            f.unlocking = false;
            f.failures = logic::failures_after_unlock(&f.failures, &locked, &still);
            f.error = logic::still_locked_text(&locked, &still);
            f.locked = still;
            if f.locked.is_empty() {
                f.step = Step::Done;
            }
            cx.notify();
        });
    })
    .detach();
}

pub(super) fn safari(flow: &mut ImportFlow, path: Option<String>, cx: &mut Context<ImportFlow>) {
    if path.is_none() && bay_engine::macos::swift::ask("import.safariAccess", &json!({})) != true {
        return flow.set_step(Step::Safari, cx);
    }
    let kinds = ["bookmarks", "history", "tabs", "passwords", "cookies"]
        .map(str::to_owned)
        .into();
    begin(flow, &kinds, cx);
    let (job, cancel) = (flow.job.clone(), flow.cancel.clone());
    cx.spawn(async move |this, cx| {
        let data = service("import.safari", json!({"job": job, "path": path})).await;
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let _ = this.update(cx, |f, cx| {
            if let Some(error) = data["error"].as_str() {
                f.error = Some(error.into());
                f.step = Step::Safari;
                cx.notify();
                return;
            }
            let target = f.target.clone();
            f.shell.update(cx, |s, cx| {
                f.counts = import_apply::apply_safari(&mut s.store, &target, &data);
                f.counts.tabs = import_apply::apply_tabs(&mut s.store, &target, &data);
                s.changed(cx);
            });
        });
        let profile = this
            .update(cx, |f, cx| f.shell.read(cx).store.engine_profile(&f.target))
            .unwrap_or_default();
        if let Some(token) = data["vaultToken"].as_str() {
            let write = service(
                "import.write",
                json!({"job": job, "token": token, "profile": profile, "kinds": kinds}),
            )
            .await;
            let _ = this.update(cx, |f, _| {
                f.counts.cookies += number(&write, "cookies");
                f.counts.cards += number(&write, "cards");
                if write.get("error").is_some() {
                    failure(f, "cookies", "Safari");
                }
            });
        }
        let saved = passwords(&this, cx, &profile, &data["credentials"], &cancel).await;
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            if data.get("error").is_some() {
                return;
            }
            f.counts.passwords += saved;
            for (_, state) in &mut f.status {
                *state = Status::Done;
            }
            f.finish(cx);
        });
    })
    .detach();
}

pub(super) fn dia(flow: &mut ImportFlow, cx: &mut Context<ImportFlow>) {
    let choice = flow.choice;
    flow.unlocking = true;
    cx.spawn(async move |this, cx| {
        let status = service("import.diaStatus", json!({"ask": true})).await;
        let result = if status == "granted" {
            service("import.diaTabs", json!({})).await
        } else {
            json!({"error": "Allow Bay to read Dia's tabs in System Settings, then try again."})
        };
        let _ = this.update(cx, |f, cx| {
            if f.choice != choice {
                return;
            }
            f.unlocking = false;
            match serde_json::from_value::<DiaTabs>(result.clone()) {
                Ok(data) if result.get("error").is_none() => {
                    f.error = data.empty_text().map(str::to_owned);
                    if let Some(source) = &mut f.source {
                        source.profiles = data.browser_profiles();
                        f.source_profiles = logic::default_profiles(source);
                    }
                    f.dia = data;
                    if f.error.is_none() {
                        f.step = Step::Profiles;
                    }
                }
                _ => f.error = result["error"].as_str().map(str::to_owned),
            }
            cx.notify();
        });
    })
    .detach();
}

fn import_dia(flow: &mut ImportFlow, cx: &mut Context<ImportFlow>) {
    let profiles = flow.dia.profiles.clone();
    flow.counts = Counts::default();
    flow.shell.update(cx, |s, cx| {
        for p in profiles
            .iter()
            .filter(|p| flow.source_profiles.contains(&p.id))
        {
            flow.counts.tabs += import_apply::import_dia_profile(
                &mut s.store,
                &flow.target,
                p,
                flow.kinds.contains("pinnedTabs"),
                flow.kinds.contains("tabs"),
            );
        }
        s.changed(cx);
    });
    flow.step = Step::Done;
    cx.notify();
}
