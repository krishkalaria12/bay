//! Import from another browser on Windows and Linux, in process: each import job's session (what was unlocked for
//! it, and the cookies and cards read for the engine), the readers on a worker (bay_import::desktop), and the writes
//! through the engine's own import calls. macOS's is Swift's (bay-engine/swift/Import.swift). Main thread only.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bay_import::desktop::{self, Sensitive, Source, Unlocked};
use bay_import::{Cancel, Failure};
use gpui::{BackgroundExecutor, ForegroundExecutor};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// How long what a read kept for the engine stays: one import, not a session's worth.
const KEPT_FOR: Duration = Duration::from_secs(600);
/// Cookies, addresses or cards per engine call.
const BATCH: usize = 500;

struct Kept {
    data: Sensitive,
    read_at: Instant,
}

#[derive(Default)]
struct Session {
    cancel: Arc<AtomicBool>,
    /// By browser id: the data folder it was unlocked for, and its key or password.
    unlocked: HashMap<String, Arc<(std::path::PathBuf, Unlocked)>>,
    kept: HashMap<String, Kept>,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<String, Session>> = RefCell::default();
    static EXECUTORS: RefCell<Option<(ForegroundExecutor, BackgroundExecutor)>> = const { RefCell::new(None) };
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(0) };
}

/// Where reads run and their answers land; before this, they run in place.
pub(crate) fn start(cx: &gpui::App) {
    EXECUTORS.set(Some((
        cx.foreground_executor().clone(),
        cx.background_executor().clone(),
    )));
}

fn sources() -> Vec<Source> {
    let var = |name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    };
    if cfg!(windows) {
        desktop::windows_sources(var("LOCALAPPDATA").as_deref(), var("APPDATA").as_deref())
    } else {
        var("HOME").map_or_else(Vec::new, |home| {
            desktop::linux_sources(&home, var("XDG_CONFIG_HOME").as_deref())
        })
    }
}

fn failure(e: &Failure) -> Value {
    json!({"error": e.message, "code": e.code})
}

fn cancelled() -> Value {
    json!({"error": "Import ended", "code": "cancelled"})
}

fn answer(result: Result<Value, Failure>) -> Value {
    result.unwrap_or_else(|e| failure(&e))
}

/// Runs `work` on a worker, then `then` with its result here.
fn on_worker<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    match EXECUTORS.with_borrow(Clone::clone) {
        Some((foreground, background)) => {
            let task = background.spawn(async move { work() });
            foreground.spawn(async move { then(task.await) }).detach();
        }
        None => then(work()),
    }
}

fn session<T>(job: &str, f: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSIONS.with_borrow_mut(|all| all.get_mut(job).map(f))
}

/// Whether `job`'s session is the one `cancel` belongs to, still going.
fn alive(job: &str, cancel: &Arc<AtomicBool>) -> bool {
    !cancel.load(Ordering::Relaxed)
        && session(job, |s| Arc::ptr_eq(&s.cancel, cancel)).unwrap_or(false)
}

/// Keeps `data` for the engine in `job`'s session: its token, or None when there's nothing to keep.
fn keep(job: &str, data: Sensitive, read_at: Instant) -> Option<String> {
    if data.is_empty() || read_at.elapsed() > KEPT_FOR {
        return None;
    }
    let token = format!("{job}/kept-{}", NEXT_TOKEN.replace(NEXT_TOKEN.get() + 1));
    session(job, |s| {
        s.kept.retain(|_, kept| kept.read_at.elapsed() <= KEPT_FOR);
        s.kept.insert(token.clone(), Kept { data, read_at });
    })?;
    Some(token)
}

/// What a verb answers at once: `import.begin` and `import.debug`.
pub(crate) fn ask(verb: &str, args: &Value) -> Value {
    match verb {
        "import.begin" => {
            let Some(job) = args["job"].as_str().filter(|j| !j.is_empty()) else {
                return Value::Bool(false);
            };
            Value::Bool(SESSIONS.with_borrow_mut(|all| {
                !all.contains_key(job) && all.insert(job.to_owned(), Session::default()).is_none()
            }))
        }
        "import.debug" => {
            let mut jobs: Vec<String> = SESSIONS.with_borrow(|all| all.keys().cloned().collect());
            jobs.sort();
            json!({"jobs": jobs})
        }
        _ => {
            json!({"error": "Import operation requires an asynchronous reply", "code": "async_only"})
        }
    }
}

/// Answers an import verb; `done` hears it here.
pub(crate) fn call(verb: &str, args: &Value, done: impl FnOnce(Value) + 'static) {
    let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
    let job = text("job");
    match verb {
        "import.begin" | "import.debug" => return done(ask(verb, args)),
        "import.list" => return on_worker(|| Value::Array(desktop::list(&sources())), done),
        "import.forget" => {
            if let Some(session) = SESSIONS.with_borrow_mut(|all| all.remove(&job)) {
                session.cancel.store(true, Ordering::Relaxed);
            }
            return done(Value::Bool(true));
        }
        _ => {}
    }
    let Some(cancel) = session(&job, |s| s.cancel.clone()) else {
        return done(cancelled());
    };
    match verb {
        "import.unlock" => {
            let (browser, password) = (text("browser"), Zeroizing::new(text("password")));
            on_worker(
                move || {
                    let all = sources();
                    let source = all
                        .iter()
                        .find(|s| s.id == browser)
                        .ok_or_else(|| Failure::new("notFound", "Browser is unavailable"))?;
                    let unlocked = match source.family {
                        desktop::Family::Firefox => Unlocked::Firefox(password),
                        _ => Unlocked::Chromium(chromium_key(source)?),
                    };
                    Ok((browser, source.root.clone(), unlocked))
                },
                move |result| {
                    if !alive(&job, &cancel) {
                        return done(cancelled());
                    }
                    done(match result {
                        Ok((browser, root, unlocked)) => {
                            session(&job, |s| {
                                s.unlocked.insert(browser, Arc::new((root, unlocked)))
                            });
                            json!({"unlocked": true})
                        }
                        Err(e) => failure(&e),
                    })
                },
            );
        }
        "import.read" => {
            let (browser, profile) = (text("browser"), text("profile"));
            let kinds: Vec<String> =
                serde_json::from_value(args["kinds"].clone()).unwrap_or_default();
            let spaces = args["spaces"].as_array().cloned();
            let unlocked = session(&job, |s| s.unlocked.get(&browser).cloned()).flatten();
            let flag = cancel.clone();
            on_worker(
                move || {
                    let all = sources();
                    let (source, found) = desktop::resolve(&all, &browser, &profile)?;
                    // A key unlocked for another folder of the same name doesn't open this one.
                    let unlocked = unlocked
                        .as_ref()
                        .filter(|u| u.0 == source.root)
                        .map(|u| &u.1);
                    desktop::read(
                        source,
                        &found,
                        &kinds,
                        spaces.as_deref(),
                        unlocked,
                        Cancel(&flag),
                    )
                },
                move |result| {
                    if !alive(&job, &cancel) {
                        return done(cancelled());
                    }
                    done(match result {
                        Ok((mut result, data)) => {
                            if let Some(token) = keep(&job, data, Instant::now()) {
                                result["vaultToken"] = json!(token);
                            }
                            result
                        }
                        Err(e) => failure(&e),
                    })
                },
            );
        }
        "import.write" => {
            let token = text("token");
            let Some(kept) = session(&job, |s| s.kept.remove(&token)).flatten() else {
                return done(
                    json!({"error": "The imported secrets expired. Run the import again", "code": "notFound"}),
                );
            };
            if kept.read_at.elapsed() > KEPT_FOR {
                return done(
                    json!({"error": "The imported secrets expired. Run the import again", "code": "notFound"}),
                );
            }
            let kinds: Vec<String> =
                serde_json::from_value(args["kinds"].clone()).unwrap_or_default();
            let profile = text("profile");
            spawn(async move {
                let mut written = write(&profile, &kinds, &kept.data, &job, &cancel).await;
                if !alive(&job, &cancel) {
                    return done(cancelled());
                }
                // The old token was single-use; its successor carries the same data to another Space, by the deadline.
                if let Some(next) = keep(&job, kept.data, kept.read_at) {
                    written["token"] = json!(next);
                }
                done(written);
            });
        }
        "import.extensions" => {
            let (browser, profile) = (text("browser"), text("profile"));
            on_worker(
                move || {
                    let all = sources();
                    let (source, found) = desktop::resolve(&all, &browser, &profile)?;
                    if source.family == desktop::Family::Firefox {
                        return Ok(json!([]));
                    }
                    bay_import::extensions(std::path::Path::new(
                        found["path"].as_str().unwrap_or_default(),
                    ))
                },
                move |result| {
                    done(if alive(&job, &cancel) {
                        answer(result)
                    } else {
                        cancelled()
                    })
                },
            );
        }
        "import.extension" => {
            let (browser, source_profile, id, profile) =
                (text("browser"), text("source"), text("id"), text("profile"));
            on_worker(
                move || {
                    let all = sources();
                    let (source, found) = desktop::resolve(&all, &browser, &source_profile)?;
                    let path = found["path"].as_str().unwrap_or_default().to_owned();
                    desktop::extension_source(source, std::path::Path::new(&path), &id)?;
                    Ok((id, path))
                },
                move |result| {
                    if !alive(&job, &cancel) {
                        return done(cancelled());
                    }
                    let (id, path) = match result {
                        Ok(found) => found,
                        Err(e) => return done(failure(&e)),
                    };
                    let args = json!({"id": id, "sourceId": id, "sourceProfilePath": path, "source": "chromium",
                        "store": true, "enabled": true, "pinned": false});
                    spawn(async move {
                        let reply = engine("nn_extensions_import", &profile, args).await;
                        let valid = reply.get("error").is_some()
                            || (reply["id"] == json!(id)
                                && reply["installed"].is_boolean()
                                && matches!(reply["updateMode"].as_str(), Some("store" | "local")));
                        done(if !alive(&job, &cancel) {
                            cancelled()
                        } else if valid {
                            reply
                        } else {
                            json!({"error": "Invalid engine extension import reply", "code": "invalid_result"})
                        });
                    });
                },
            );
        }
        _ => done(
            json!({"error": "This import operation is unavailable on this desktop", "code": "unsupported"}),
        ),
    }
}

/// The source browser's Chromium key: DPAPI's on Windows.
#[cfg(windows)]
fn chromium_key(source: &Source) -> Result<bay_import::Plain, Failure> {
    desktop::windows_key(&source.root)
}

/// The source browser's Chromium key, from its Safe Storage password (asked only now, on the person's say-so).
#[cfg(target_os = "linux")]
fn chromium_key(source: &Source) -> Result<bay_import::Plain, Failure> {
    let (application, folder, entry) = desktop::linux_safe_storage(source.product)?;
    let password = bay_secrets::browser_safe_storage(application, folder, entry)
        .map(Zeroizing::new)
        .map_err(|_| {
            Failure::new(
                "locked",
                "The source browser Safe Storage secret is unavailable",
            )
        })?;
    Ok(desktop::linux_key(&password))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn chromium_key(_: &Source) -> Result<bay_import::Plain, Failure> {
    Err(Failure::new(
        "unsupported",
        "Browser secrets open on Windows and Linux",
    ))
}

fn spawn(future: impl std::future::Future<Output = ()> + 'static) {
    match EXECUTORS.with_borrow(Clone::clone) {
        Some((foreground, _)) => foreground.spawn(future).detach(),
        None => futures::executor::block_on(future),
    }
}

/// An engine call, answered here.
async fn engine(name: &str, profile: &str, args: Value) -> Value {
    let (answer, answered) = futures::channel::oneshot::channel();
    let call = bay_engine::api::Call {
        name: name.into(),
        profile: profile.into(),
        args,
    };
    bay_engine::api::call(
        &bay_engine::chromium::NativeEngine,
        call,
        Box::new(move |value| {
            let _ = answer.send(value);
        }),
    );
    answered
        .await
        .unwrap_or_else(|_| json!({"error": "host stopped"}))
}

/// The kept cookies, addresses and cards written into `profile` in batches, with what each kind came to. A refused
/// batch ends its kind there.
async fn write(
    profile: &str,
    kinds: &[String],
    data: &Sensitive,
    job: &str,
    cancel: &Arc<AtomicBool>,
) -> Value {
    let mut totals = json!({"cookies": 0, "cookiesRejected": 0, "cookiesExisting": 0, "addresses": 0, "cards": 0});
    let add = |totals: &mut Value, to: &str, reply: &Value, from: &str| {
        totals[to] = json!(totals[to].as_i64().unwrap_or(0) + reply[from].as_i64().unwrap_or(0));
    };
    let mut batches: Vec<(&str, &str, Value)> = Vec::new();
    if kinds.iter().any(|k| k == "cookies") {
        for chunk in data.cookies.chunks(BATCH) {
            batches.push((
                "nn_cookies_import",
                "cookiesFailed",
                json!({"cookies": chunk}),
            ));
        }
    }
    if kinds.iter().any(|k| k == "autofill") {
        let slice = |list: &[Value], at: usize| {
            list.get(at..(at + BATCH).min(list.len()))
                .unwrap_or_default()
                .to_vec()
        };
        for at in (0..data.addresses.len().max(data.cards.len())).step_by(BATCH) {
            let args =
                json!({"addresses": slice(&data.addresses, at), "cards": slice(&data.cards, at)});
            batches.push(("nn_autofill_import", "autofillFailed", args));
        }
    }
    let mut failed: Option<&str> = None;
    for (name, failure, args) in batches {
        if failed == Some(failure) {
            continue;
        }
        if !alive(job, cancel) {
            break;
        }
        let reply = engine(name, profile, args).await;
        if !reply.is_object() || reply.get("error").is_some() {
            failed = Some(failure);
            totals[failure] = json!(1);
            totals["error"] = match &reply["error"] {
                Value::String(error) => json!(error),
                _ if reply.is_object() => json!("The browser engine refused this import"),
                _ => json!("The browser engine could not finish the import"),
            };
            continue;
        }
        if name == "nn_cookies_import" {
            for (to, from) in [
                ("cookies", "imported"),
                ("cookiesRejected", "rejected"),
                ("cookiesExisting", "existing"),
            ] {
                add(&mut totals, to, &reply, from);
            }
        } else {
            add(&mut totals, "addresses", &reply, "addresses");
            add(&mut totals, "cards", &reply, "cards");
        }
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer_of(verb: &str, args: Value) -> Value {
        let got = std::rc::Rc::new(RefCell::new(Value::Null));
        let slot = got.clone();
        call(verb, &args, move |value| *slot.borrow_mut() = value);
        got.take()
    }

    #[test]
    fn a_job_is_owned_once_and_ends_with_forget() {
        assert_eq!(ask("import.begin", &json!({"job": ""})), false);
        assert_eq!(ask("import.begin", &json!({"job": "b"})), true);
        assert_eq!(ask("import.begin", &json!({"job": "a"})), true);
        assert_eq!(ask("import.begin", &json!({"job": "a"})), false);
        assert_eq!(ask("import.debug", &json!({})), json!({"jobs": ["a", "b"]}));
        assert_eq!(answer_of("import.forget", json!({"job": "a"})), true);
        assert_eq!(answer_of("import.forget", json!({"job": "a"})), true);
        assert_eq!(
            answer_of("import.read", json!({"job": "a", "kinds": []}))["code"],
            "cancelled"
        );
        assert_eq!(
            answer_of("import.write", json!({"job": "b", "token": "none"}))["code"],
            "notFound"
        );
        assert_eq!(
            answer_of("import.chooseFile", json!({"job": "b"}))["code"],
            "unsupported"
        );
        answer_of("import.forget", json!({"job": "b"}));
    }

    #[test]
    fn a_refused_write_keeps_the_data_under_a_successor_token() {
        assert_eq!(ask("import.begin", &json!({"job": "w"})), true);
        let mut data = Sensitive::default();
        data.cookies.push(json!({"name": "a", "value": "secret"}));
        let token = keep("w", data, Instant::now()).unwrap();
        assert!(keep("w", Sensitive::default(), Instant::now()).is_none());
        // No engine host here: the engine call fails, the cookies stay for another try.
        let written = answer_of(
            "import.write",
            json!({"job": "w", "token": token, "profile": "p", "kinds": ["cookies"]}),
        );
        assert_eq!(written["cookiesFailed"], 1);
        assert_eq!(written["error"], "host stopped");
        let next = written["token"].as_str().unwrap().to_owned();
        assert_ne!(next, token);
        assert_eq!(
            answer_of("import.write", json!({"job": "w", "token": token}))["code"],
            "notFound"
        );
        let nothing = answer_of(
            "import.write",
            json!({"job": "w", "token": next, "kinds": ["autofill"]}),
        );
        assert_eq!(nothing["cookies"], 0);
        assert!(nothing.get("error").is_none());
        answer_of("import.forget", json!({"job": "w"}));
    }
}
