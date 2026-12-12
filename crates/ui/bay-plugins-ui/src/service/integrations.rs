//! The Chromium adapter owns the extension id. A stale callback can only disable
//! its own install. Teardown revokes authorization before contacting Chromium.
use super::*;
use bay_platform::extensions as engine;
use bay_runtime::{
    plugin_install,
    plugin_integration::{self, Integration},
    plugin_process::Turn,
};

struct Session {
    generation: u64,
    profile: String,
    integration: Integration,
    status: &'static str,
    extension: Option<String>,
    queued: bool,
}

thread_local! {
    static SESSIONS: RefCell<BTreeMap<String,Session>> = const { RefCell::new(BTreeMap::new()) };
    // One Chromium mutation per plugin, even across reloads with the same unpacked path.
    static BUSY: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

pub(super) async fn register(
    desktop: &Desktop,
    id: &str,
    turn: &Turn,
    args: Value,
    cx: &mut AsyncApp,
) -> Answer {
    if turn.kind != "start" || SESSIONS.with_borrow(|m| m.contains_key(id)) {
        return Err("Register one page integration during startup".into());
    }
    let scope = cx.update(|cx| plugin_browser::scope(desktop.store(cx)))?;
    let (package, resources) = with_live(id, turn.generation, |live| {
        let p = live.portable.as_ref()?;
        (p.scope.as_ref() == Some(&scope)).then(|| (p.package.clone(), p.resources.clone()))
    })
    .flatten()
    .ok_or("Stale integration scope")?;
    let source = root().ok_or("Missing plugin folder")?.join(id);
    let approvals = approvals().ok_or("Missing plugin approvals")?;
    let base = data_dir()
        .ok_or("Missing profile")?
        .root()
        .join("PluginPages");
    let profile = if scope.1 == bay_state::store::DEFAULT_SPACE_ID {
        String::new()
    } else {
        scope.1.clone()
    };
    let key = profile.clone();
    let integration = cx
        .background_executor()
        .spawn(async move {
            let approved = package.clone();
            plugin_integration::stage(&source, &package, &base, &key, args, move || {
                resources.active() && plugin_install::still_approved(&approvals, &approved)
            })
        })
        .await?;
    if !portable::valid(id, turn)
        || cx.update(|cx| plugin_browser::scope(desktop.store(cx)))? != scope
    {
        return Err("Integration startup expired".into());
    }
    SESSIONS.with_borrow_mut(|m| {
        if m.contains_key(id) {
            return Err("Already registered".into());
        }
        m.insert(
            id.to_owned(),
            Session {
                generation: turn.generation,
                profile,
                integration,
                status: "staged",
                extension: None,
                queued: false,
            },
        );
        Ok(Value::Bool(true))
    })
}

pub(super) fn ready(id: &str, _cx: &mut App) {
    SESSIONS.with_borrow_mut(|m| {
        if let Some(s) = m.get_mut(id)
            && s.status == "staged"
        {
            s.queued = true;
        }
    });
    launch(id);
}

fn launch(id: &str) {
    if BUSY.with_borrow(|busy| busy.contains(id)) {
        return;
    }
    let Some((profile, generation, path)) = SESSIONS.with_borrow_mut(|m| {
        let s = m.get_mut(id).filter(|s| s.queued)?;
        s.queued = false;
        s.status = "staging failed";
        s.integration.publish().ok()?;
        let path = s.integration.path().to_str()?.to_owned();
        s.status = "installing";
        Some((s.profile.clone(), s.generation, path))
    }) else {
        return;
    };
    BUSY.with_borrow_mut(|busy| busy.insert(id.to_owned()));
    let plugin = id.to_owned();
    engine::call(
        "install",
        &profile.clone(),
        &json!({"path":path}),
        move |answer| {
            let result = answer.and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
            let extension = result.as_ref().and_then(|v| v["id"].as_str());
            let current = SESSIONS.with_borrow_mut(|m| {
                let Some(s) = m.get_mut(&plugin).filter(|s| s.generation == generation) else {
                    return false;
                };
                s.status = if extension.is_some() {
                    "enabling"
                } else {
                    "install failed"
                };
                true
            });
            let Some(ext) = extension.map(str::to_owned) else {
                return finish(&plugin);
            };
            if !current {
                return disable(plugin, profile, ext);
            }
            engine::call(
                "setEnabled",
                &profile.clone(),
                &json!({"id":ext,"enabled":true}),
                move |raw| {
                    let enabled = raw
                        .and_then(|v| serde_json::from_str::<Value>(&v).ok())
                        .is_some_and(|v| v.get("error").is_none());
                    let armed = SESSIONS.with_borrow_mut(|m| {
                        let Some(s) = m.get_mut(&plugin).filter(|s| s.generation == generation)
                        else {
                            return false;
                        };
                        if enabled && s.integration.arm(&ext) {
                            s.status = "active";
                            s.extension = Some(ext.clone());
                            true
                        } else {
                            s.status = "activation failed";
                            false
                        }
                    });
                    if armed {
                        finish(&plugin);
                    } else {
                        disable(plugin, profile, ext);
                    }
                },
            );
        },
    );
}

fn finish(plugin: &str) {
    BUSY.with_borrow_mut(|busy| busy.remove(plugin));
    launch(plugin);
}

fn disable(plugin: String, profile: String, extension: String) {
    engine::call(
        "setEnabled",
        &profile,
        &json!({"id":extension,"enabled":false}),
        move |_| finish(&plugin),
    );
}

pub(crate) fn stop(id: &str) {
    let Some(session) = SESSIONS.with_borrow_mut(|m| m.remove(id)) else {
        return;
    };
    drop(session.integration);
    if let Some(ext) = session.extension {
        BUSY.with_borrow_mut(|busy| busy.insert(id.to_owned()));
        disable(id.to_owned(), session.profile, ext);
    }
}

pub(super) fn diagnostics(id: &str) -> Vec<String> {
    SESSIONS.with_borrow(|m| {
        m.get(id)
            .map(|s| {
                format!(
                    "Page integration {} · {}",
                    s.status,
                    s.integration.description()
                )
            })
            .into_iter()
            .collect()
    })
}
