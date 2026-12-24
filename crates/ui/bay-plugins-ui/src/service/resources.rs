//! Only the desktop supplies the current profile, native chooser and secret store.
use super::*;

pub(crate) fn deliver(id: &str, generation: u64, event: Value) -> bool {
    with_live(id, generation, |l| {
        let Some(p) = l.portable.as_mut().filter(|p| p.approved()) else {
            return false;
        };
        if let Err(e) = p.host.send(json!({"kind":"event","event":event}), false) {
            p.log(e);
        }
        true
    })
    .unwrap_or(false)
}

fn bound(store: &Browser, id: &str, generation: u64) -> bool {
    let Ok(scope) = plugin_browser::scope(store) else {
        return false;
    };
    with_live(id, generation, |l| {
        l.portable
            .as_ref()
            .is_some_and(|p| p.scope.as_ref() == Some(&scope) && p.approved())
    })
    .unwrap_or(false)
}

pub(super) async fn dispatch(
    desktop: &Desktop,
    id: &str,
    turn: &Turn,
    method: &str,
    args: Value,
    cx: &mut AsyncApp,
) -> Answer {
    if !args.is_object() || !cx.update(|cx| bound(desktop.store(cx), id, turn.generation)) {
        return Err("Resource unavailable in this window or profile".into());
    }
    let (resources, host, package) = with_live(id, turn.generation, |l| {
        let p = l.portable.as_ref()?;
        Some((p.resources.clone(), p.host.clone(), p.package.clone()))
    })
    .flatten()
    .ok_or("Plugin stopped")?;
    let name = args["name"].as_str().unwrap_or_default();
    resources.authorize(method, name, turn.user_activation)?;
    let grants = approvals().ok_or("Approval unavailable")?;
    let turn = turn.clone();
    let active = turn.user_activation;
    let generation = turn.generation;
    let turn_id = turn.id;
    let check = move || host.is_current(&turn) && plugin_install::still_approved(&grants, &package);
    let result = match method {
        "clipboard.read" => {
            let read = cx.update(|cx| cx.read_from_clipboard_async());
            let text = read.await.ok().flatten().and_then(|item| item.text());
            // Reading can take a while on Linux: the plugin may have stopped or lost its approval meanwhile.
            if !check() {
                return Err("Stale request".into());
            }
            if text.as_ref().is_some_and(|s| s.len() > 65536) {
                return Err("Clipboard text exceeds limit".into());
            }
            Ok(json!(text))
        }
        "clipboard.write" => {
            let text = args["text"]
                .as_str()
                .filter(|s| s.len() <= 65536)
                .ok_or("Invalid clipboard text")?;
            cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned())));
            Ok(json!(true))
        }
        "files.pick" => with_live(id, generation, |l| {
            let p = l.portable.as_mut().ok_or("Plugin stopped")?;
            if p.picker.is_some() {
                return Err("A folder request is already open".into());
            }
            p.picker = Some((turn_id, name.to_owned()));
            Ok(json!(true))
        })
        .ok_or("Plugin stopped")?,
        "secrets.get" | "secrets.set" | "secrets.delete" => {
            let key = format!("@v2:{name}");
            let account = secret_account(id, &key);
            let value = match method {
                "secrets.set" => Some(
                    args["value"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 4096)
                        .ok_or("Invalid secret")?
                        .to_owned(),
                ),
                _ => None,
            };
            // Record only the account name before writing so uninstall can clean up
            // even if a generation stops between the keychain write and its reply.
            if value.is_some() {
                change_saved(|saved| {
                    saved.mark_secret(id, &key, true);
                    Ok(())
                })?;
            }
            let read = method == "secrets.get";
            let queue = MODEL.with_borrow(|m| m.secret_jobs.clone());
            let result = queue
                .run(cx.background_executor(), move || -> Answer {
                    if !resources.active() || !check() {
                        return Err("Plugin stopped".into());
                    }
                    let store = Secrets::for_process();
                    if read {
                        store
                            .try_account(&account)
                            .map(|v| json!(v))
                            .map_err(|_| "Secret store unavailable".into())
                    } else if store.set_account(&account, value.as_deref()) {
                        Ok(json!(true))
                    } else {
                        Err("Secret store unavailable".into())
                    }
                })
                .await
                .map_err(|_| "Secret request canceled")?;
            if result.is_ok() && method == "secrets.delete" && current(id, generation) {
                change_saved(|saved| {
                    saved.mark_secret(id, &key, false);
                    Ok(())
                })?;
            }
            result
        }
        _ => {
            let method = method.to_owned();
            cx.background_executor()
                .spawn(async move {
                    if !check() {
                        return Err("Stale request".into());
                    }
                    resources.call(&method, args, active)
                })
                .await
        }
    };
    if !cx.update(|cx| bound(desktop.store(cx), id, generation)) {
        return Err("Profile changed".into());
    }
    result
}

// Opening a native panel can take longer than a JavaScript turn. Only open
// after a successful command. Its eventual answer carries no user activation.
pub(super) fn finish_picker(desktop: &Desktop, id: &str, turn: &Turn, ok: bool, cx: &mut AsyncApp) {
    let generation = turn.generation;
    let Some((name, resources)) = with_live(id, generation, |l| {
        let p = l.portable.as_mut()?;
        let (owner, name) = p.picker.as_ref()?;
        if *owner != turn.id {
            return None;
        }
        if !ok || !l.runs.contains_key(owner) {
            p.picker = None;
            return None;
        }
        Some((name.clone(), p.resources.clone()))
    })
    .flatten() else {
        return;
    };
    let desktop = desktop.clone();
    let id = id.to_owned();
    cx.update(|cx| {
        cx.spawn(async move |cx| {
            let (tx, rx) = oneshot::channel();
            cx.update(|cx| {
                if bound(desktop.store(cx), &id, generation) {
                    let parent = services::ServiceParent::capture(cx, None);
                    bay_platform::files::choose_folder_titled(
                        parent,
                        "Grant Folder Access",
                        &resources.folder_prompt(&name),
                        move |folder| {
                            let _ = tx.send(folder);
                        },
                    );
                }
            });
            let folder = rx.await.ok().flatten();
            let granted = if let Some(path) = folder
                && cx.update(|cx| bound(desktop.store(cx), &id, generation))
            {
                let root = name.clone();
                cx.background_executor()
                    .spawn(async move { resources.grant(&root, path.into()).is_ok() })
                    .await
            } else {
                false
            };
            with_live(&id, generation, |l| {
                if let Some(p) = &mut l.portable {
                    p.picker = None
                }
            });
            deliver(
                &id,
                generation,
                json!({"name":"files.picked","data":{"name":name,"granted":granted}}),
            );
        })
        .detach();
    });
}
