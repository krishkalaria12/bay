//! Sequential import reads and writes. Cancellation is checked before every destination and native write.

use super::*;
use gpui::{AsyncApp, WeakEntity};
use serde_json::json;

pub(super) async fn service(name: &str, args: Value) -> Value {
    let (tx, rx) = futures::channel::oneshot::channel();
    crate::platform::services::call(name, &args, move |v| {
        let _ = tx.send(v);
    });
    rx.await.unwrap_or(Value::Null)
}

fn active(
    this: &WeakEntity<ImportFlow>,
    cx: &mut AsyncApp,
    job: &str,
    cancel: &AtomicBool,
) -> bool {
    !cancel.load(Ordering::Relaxed) && this.update(cx, |f, _| f.job == job).unwrap_or(false)
}

fn begin(flow: &mut ImportFlow, kinds: &BTreeSet<String>, cx: &mut Context<ImportFlow>) {
    if flow.ready_job.take().is_none() {
        flow.prepare_job();
    }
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
            if !active(&this, cx, &job, &cancel) { break }
            let result = service("import.read", json!({"job": job, "browser": source.id, "profile": id, "kinds": kinds, "spaces": source.is_arc().then_some(&spaces)})).await;
            if !active(&this, cx, &job, &cancel) || result["code"] == "cancelled" { break }
            if result.get("error").is_some() || result.is_null() {
                let _ = this.update(cx, |f, _| { for kind in &kinds { failure(f, kind, &name); } });
                continue;
            }
            let destinations = destinations(&this, cx, (&job, &cancel), &result, &name, &mut index, &mut used).await;
            let mut token = result["vaultToken"].as_str().map(str::to_owned);
            let mut landed = Vec::new();
            for (space, data) in destinations {
                if !active(&this, cx, &job, &cancel) { break }
                let profile = this.update(cx, |f, cx| f.shell.read(cx).store.engine_profile(&space)).unwrap_or_default();
                let counts = this.update(cx, |f, cx| f.shell.update(cx, |s, cx| {
                    let counts = import_apply::apply_records(&mut s.store, &space, &result, &source.name);
                    s.changed(cx);
                    counts
                })).unwrap_or_default();
                let _ = this.update(cx, |f, _| f.counts.add(&counts));
                if let Some(t) = token.take() {
                    let write = service("import.write", json!({"job": job, "token": t, "profile": profile, "kinds": kinds})).await;
                    if !active(&this, cx, &job, &cancel) { break }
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
                let saved = passwords(&this, cx, &job, &profile, &result["credentials"], &cancel).await;
                if !active(&this, cx, &job, &cancel) { break }
                let _ = this.update(cx, |f, _| {
                    f.counts.passwords += saved;
                    if saved < import_apply::password_rows(&result["credentials"]).len() { failure(f, "passwords", &name); }
                });
                for ext in result["extensions"].as_array().into_iter().flatten() {
                    if !active(&this, cx, &job, &cancel) { break }
                    let reply = service("import.extension", json!({"job": job, "browser": source.id, "source": id, "id": ext["id"], "profile": profile})).await;
                    if !active(&this, cx, &job, &cancel) { break }
                    let _ = this.update(cx, |f, _| {
                        if reply.get("error").is_some() || reply.is_null() { failure(f, "extensions", &name); }
                        else {
                            f.counts.extensions += usize::from(reply["installed"] == true);
                            f.counts.extension_settings += number(&reply, "storageImported");
                        }
                    });
                }
                if !active(&this, cx, &job, &cancel) { break }
                let _ = this.update(cx, |f, cx| f.shell.update(cx, |s, cx| {
                    f.counts.tabs += import_apply::apply_tabs(&mut s.store, &space, &result);
                    if let Some(data) = data { f.counts.tabs += import_apply::apply_space(&mut s.store, &space, &data); }
                    s.changed(cx);
                }));
                landed.push(space);
            }
            let _ = this.update(cx, |f, cx| {
                if f.choice != choice || f.job != job || cancel.load(Ordering::Relaxed) { return }
                for kind in result["failed"].as_array().into_iter().flatten().filter_map(Value::as_str) { failure(f, kind, &name); }
                if logic::kept_locked(&source, &result) { f.locked.push(Locked { id: id.clone(), name: name.clone(), spaces: landed }); }
                f.notes.extend(logic::warning_notes(&result));
                cx.notify();
            });
        }
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            if cancel.load(Ordering::Relaxed) || f.choice != choice || f.job != job { return }
            for (kind, status) in &mut f.status { *status = if f.failures.iter().any(|e| e.kind == *kind) { Status::Failed } else { Status::Done }; }
            if f.locked.is_empty() || !f.ask_primary_password {
                if !f.locked.is_empty() { f.notes.push(logic::locked_note(&source.name, &f.locked)); }
                f.finish(cx);
            } else { f.step = Step::PrimaryPassword; }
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
    job: &str,
    profile: &str,
    rows: &Value,
    cancel: &AtomicBool,
) -> usize {
    let mut saved = 0;
    for (origin, username, password) in import_apply::password_rows(rows) {
        if !active(this, cx, job, cancel) {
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
    run: (&str, &AtomicBool),
    result: &Value,
    name: &str,
    index: &mut usize,
    used: &mut Vec<String>,
) -> Vec<(String, Option<Value>)> {
    let (job, cancel) = run;
    let spaces: Vec<Option<Value>> = match result["spaces"].as_array().filter(|s| !s.is_empty()) {
        Some(spaces) => spaces.iter().cloned().map(Some).collect(),
        None => vec![None],
    };
    let mut out = Vec::new();
    for data in spaces {
        if !active(this, cx, job, cancel) {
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
            if !active(this, cx, job, cancel) {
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
    flow.prepare_job();
    flow.unlocking = true;
    let choice = flow.choice;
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
        let mut writes = Vec::new();
        if opened["unlocked"] == true {
            for p in &locked {
                if !active(&this, cx, &job, &cancel) { break }
                let result = service(
                    "import.read",
                    json!({"job": job, "browser": source.id, "profile": p.id, "kinds": ["passwords"]}),
                )
                .await;
                if !active(&this, cx, &job, &cancel) { break }
                if logic::password_retry_read_failed(&result) {
                    still.push(p.clone());
                    if result.is_null() || result.get("error").is_some() {
                        continue;
                    }
                }
                for space in &p.spaces {
                    if !active(&this, cx, &job, &cancel) { break }
                    let profile = this
                        .update(cx, |f, cx| f.shell.read(cx).store.engine_profile(space))
                        .unwrap_or_default();
                    let count =
                        passwords(&this, cx, &job, &profile, &result["credentials"], &cancel).await;
                    writes.push((p.id.clone(), import_apply::password_rows(&result["credentials"]).len(), count));
                    let _ = this.update(cx, |f, _| {
                        if f.job == job && f.choice == choice && !cancel.load(Ordering::Relaxed) { f.counts.passwords += count; }
                    });
                }
            }
        } else {
            still = locked.clone();
        }
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            if f.job != job || f.choice != choice || cancel.load(Ordering::Relaxed) { return }
            f.unlocking = false;
            let outcome = logic::password_retry_outcome(&f.failures, &locked, &still, &writes);
            f.failures = outcome.failures;
            f.error = outcome.error;
            f.locked = outcome.remaining;
            for (kind, state) in &mut f.status {
                *state = if f.failures.iter().any(|e| e.kind == *kind) { Status::Failed } else { Status::Done };
            }
            if f.locked.is_empty() {
                f.step = Step::Done;
            }
            cx.notify();
        });
    })
    .detach();
}

pub(super) fn safari(flow: &mut ImportFlow, path: Option<String>, cx: &mut Context<ImportFlow>) {
    if path.is_none() && crate::platform::services::ask("import.safariAccess", &json!({})) != true {
        return flow.set_step(Step::Safari, cx);
    }
    let kinds = if path.is_some() {
        ["bookmarks", "history", "tabs", "passwords", "cookies"]
            .map(str::to_owned)
            .into()
    } else {
        ["bookmarks", "history", "tabs"]
            .into_iter()
            .chain(flow.safari_cookies.then_some("cookies"))
            .map(str::to_owned)
            .collect()
    };
    begin(flow, &kinds, cx);
    let (job, cancel) = (flow.job.clone(), flow.cancel.clone());
    cx.spawn(async move |this, cx| {
        let data = service("import.safari", json!({"job": job, "path": path})).await;
        if !active(&this, cx, &job, &cancel) {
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
        if data.get("error").is_some() || data.is_null() {
            service("import.forget", json!({"job": job})).await;
            return;
        }
        let profile = this
            .update(cx, |f, cx| f.shell.read(cx).store.engine_profile(&f.target))
            .unwrap_or_default();
        if let Some(token) = data["vaultToken"].as_str() {
            let write = service(
                "import.write",
                json!({"job": job, "token": token, "profile": profile, "kinds": kinds}),
            )
            .await;
            if !active(&this, cx, &job, &cancel) {
                return;
            }
            let _ = this.update(cx, |f, _| {
                f.counts.cookies += number(&write, "cookies");
                f.counts.cards += number(&write, "cards");
                if write.get("error").is_some() {
                    failure(f, "cookies", "Safari");
                }
            });
        }
        let saved = passwords(&this, cx, &job, &profile, &data["credentials"], &cancel).await;
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            if data.get("error").is_some() {
                return;
            }
            if f.job != job || cancel.load(Ordering::Relaxed) {
                return;
            }
            f.counts.passwords += saved;
            if saved < import_apply::password_rows(&data["credentials"]).len() {
                failure(f, "passwords", "Safari");
            }
            f.notes.extend(logic::warning_notes(&data));
            for (kind, state) in &mut f.status {
                *state = if f.failures.iter().any(|e| e.kind == *kind) {
                    Status::Failed
                } else {
                    Status::Done
                };
            }
            f.finish(cx);
        });
    })
    .detach();
}

pub(super) fn dia(flow: &mut ImportFlow, ask: bool, cx: &mut Context<ImportFlow>) {
    if flow.unlocking {
        return;
    }
    flow.prepare_job();
    let job = flow.job.clone();
    let cancel = flow.cancel.clone();
    let choice = flow.choice;
    flow.unlocking = true;
    flow.error = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let status = service("import.diaStatus", json!({"ask": ask})).await;
        if !active(&this, cx, &job, &cancel) {
            return;
        }
        let status = logic::DiaStatus::parse(status.as_str().unwrap_or("denied"));
        let _ = this.update(cx, |f, cx| {
            f.dia_status = if status == logic::DiaStatus::Granted {
                logic::DiaStatus::Reading
            } else {
                status
            };
            if status != logic::DiaStatus::Granted {
                f.unlocking = false;
            }
            cx.notify();
        });
        if status != logic::DiaStatus::Granted {
            if status == logic::DiaStatus::NotRunning {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(logic::DIA_POLL_MS))
                        .await;
                    if !active(&this, cx, &job, &cancel) {
                        return;
                    }
                    let waiting = this
                        .update(cx, |f, _| {
                            f.step == Step::Dia && f.dia_status == logic::DiaStatus::NotRunning
                        })
                        .unwrap_or(false);
                    if !waiting {
                        return;
                    }
                    let status = service("import.diaStatus", json!({"ask": false})).await;
                    if status != "notRunning" {
                        let _ = this.update(cx, |f, cx| {
                            if f.job == job && !cancel.load(Ordering::Relaxed) {
                                dia(f, false, cx);
                            }
                        });
                        return;
                    }
                }
            }
            return;
        }
        let result = service("import.diaTabs", json!({})).await;
        let _ = this.update(cx, |f, cx| {
            if f.choice != choice || f.job != job || cancel.load(Ordering::Relaxed) {
                return;
            }
            f.unlocking = false;
            f.dia_status = match result["code"].as_str() {
                Some("notRunning") => logic::DiaStatus::NotRunning,
                Some("locked") => logic::DiaStatus::Denied,
                _ => logic::DiaStatus::Granted,
            };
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
                _ if !matches!(
                    f.dia_status,
                    logic::DiaStatus::NotRunning | logic::DiaStatus::Denied
                ) =>
                {
                    f.error = result["error"].as_str().map(|e| format!("{e}. Try again."));
                }
                _ => {}
            }
            cx.notify();
        });
    })
    .detach();
}

fn import_dia(flow: &mut ImportFlow, cx: &mut Context<ImportFlow>) {
    let profiles: Vec<_> = flow
        .dia
        .profiles
        .iter()
        .filter(|p| flow.source_profiles.contains(&p.id))
        .cloned()
        .collect();
    let kinds = flow.kinds.clone();
    begin(flow, &kinds, cx);
    let (job, cancel) = (flow.job.clone(), flow.cancel.clone());
    cx.spawn(async move |this, cx| {
        let mut index = 0;
        let mut used = Vec::new();
        for profile in profiles {
            if !active(&this, cx, &job, &cancel) {
                break;
            }
            let result = json!({"profile": {"name": profile.name}});
            let targets = destinations(
                &this,
                cx,
                (&job, &cancel),
                &result,
                &profile.name,
                &mut index,
                &mut used,
            )
            .await;
            for (target, _) in targets {
                if !active(&this, cx, &job, &cancel) {
                    break;
                }
                let _ = this.update(cx, |f, cx| {
                    f.shell.update(cx, |s, cx| {
                        f.counts.tabs += import_apply::import_dia_profile(
                            &mut s.store,
                            &target,
                            &profile,
                            kinds.contains("pinnedTabs"),
                            kinds.contains("tabs"),
                        );
                        s.changed(cx);
                    })
                });
            }
        }
        service("import.forget", json!({"job": job})).await;
        let _ = this.update(cx, |f, cx| {
            if f.job == job && !cancel.load(Ordering::Relaxed) {
                for (_, state) in &mut f.status {
                    *state = Status::Done;
                }
                f.finish(cx);
            }
        });
    })
    .detach();
}
