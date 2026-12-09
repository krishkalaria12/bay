//! Import from another browser, in process on every desktop: each import job's session (what was unlocked for it, and
//! the cookies and cards read for the engine), the readers on a worker (bay_import), and the writes through the
//! engine's own import calls. Only Dia's tabs, which Dia gives over Apple events, stay with Swift. Main thread only.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
    unlocked: HashMap<String, Arc<(PathBuf, Unlocked)>>,
    kept: HashMap<String, Kept>,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<String, Session>> = RefCell::default();
    static EXECUTORS: RefCell<Option<(ForegroundExecutor, BackgroundExecutor)>> = const { RefCell::new(None) };
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(0) };
}

/// The verbs answered here rather than by Swift on macOS: all of import's but Dia's and the settings panes.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn handles(verb: &str) -> bool {
    verb == "sync.readPasswords"
        || verb
            .strip_prefix("import.")
            .is_some_and(|rest| !matches!(rest, "diaStatus" | "diaTabs" | "openDia" | "settings"))
}

/// Where reads run and their answers land; before this, they run in place.
pub(crate) fn start(cx: &gpui::App) {
    EXECUTORS.set(Some((
        cx.foreground_executor().clone(),
        cx.background_executor().clone(),
    )));
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// A test instance (BAY_BACKGROUND): it reads only stand-in data and never asks the Keychain.
fn testing() -> bool {
    env("BAY_BACKGROUND").as_deref() == Some("1")
}

fn unavailable() -> Failure {
    Failure::new("notFound", "Browser is unavailable")
}

#[cfg(not(target_os = "macos"))]
fn sources() -> Vec<Source> {
    let var = |name| env(name).map(PathBuf::from);
    if cfg!(windows) {
        desktop::windows_sources(var("LOCALAPPDATA").as_deref(), var("APPDATA").as_deref())
    } else {
        var("HOME").map_or_else(Vec::new, |home| {
            desktop::linux_sources(&home, var("XDG_CONFIG_HOME").as_deref())
        })
    }
}

/// Browser `id`'s data folder, to unlock.
fn source(id: &str) -> Result<Source, Failure> {
    #[cfg(target_os = "macos")]
    return super::places()
        .and_then(|places| places.import_source(id))
        .ok_or_else(unavailable);
    #[cfg(not(target_os = "macos"))]
    sources()
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(unavailable)
}

/// A browser's profile by id.
fn resolve(id: &str, profile: &str) -> Result<(Source, Value), Failure> {
    #[cfg(target_os = "macos")]
    return super::places()
        .ok_or_else(unavailable)?
        .resolve(id, profile);
    #[cfg(not(target_os = "macos"))]
    {
        let all = sources();
        desktop::resolve(&all, id, profile).map(|(source, found)| (source.clone(), found))
    }
}

/// Safari's home: BAY_IMPORT_SAFARI_HOME, the one beside BAY_IMPORT_ROOT's Library, or the person's (none in a test).
fn safari_home() -> Option<PathBuf> {
    if let Some(home) = env("BAY_IMPORT_SAFARI_HOME") {
        return Some(home.into());
    }
    if let Some(root) = env("BAY_IMPORT_ROOT") {
        return Path::new(&root).parent()?.parent().map(Path::to_path_buf);
    }
    (cfg!(target_os = "macos") && !testing())
        .then(|| env("HOME").map(PathBuf::from))
        .flatten()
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

/// A read's answer, with what it kept for the engine under a token.
fn kept(job: &str, cancel: &Arc<AtomicBool>, result: Result<(Value, Sensitive), Failure>) -> Value {
    if !alive(job, cancel) {
        return cancelled();
    }
    match result {
        Ok((mut result, data)) => {
            if let Some(token) = keep(job, data, Instant::now()) {
                result["vaultToken"] = json!(token);
            }
            result
        }
        Err(e) => failure(&e),
    }
}

/// What a verb answers at once: `import.begin`, `import.debug` and `import.safariAccess`.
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
        "import.safariAccess" => {
            Value::Bool(safari_home().is_some_and(|home| bay_import::safari::has_access(&home)))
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
        "import.begin" | "import.debug" | "import.safariAccess" => return done(ask(verb, args)),
        #[cfg(not(target_os = "macos"))]
        "import.list" => return on_worker(|| Value::Array(desktop::list(&sources())), done),
        #[cfg(target_os = "macos")]
        "sync.readPasswords" => return engine_passwords(&text("profile"), done),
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
            // Safari and Dia's tabs have nothing to unlock.
            let plain = bay_import::browsers::find(&browser)
                .is_some_and(|b| b.family == bay_import::browsers::Family::Safari)
                || browser == bay_import::browsers::DIA_TABS_ID;
            if plain {
                return done(json!({"unlocked": true}));
            }
            on_worker(
                move || {
                    if testing()
                        && let Some(ms) = env("BAY_IMPORT_TEST_UNLOCK_DELAY_MS")
                            .and_then(|ms| ms.parse::<u64>().ok())
                    {
                        std::thread::sleep(Duration::from_millis(ms.min(5000)));
                    }
                    let source = source(&browser)?;
                    let unlocked = match source.family {
                        desktop::Family::Firefox => Unlocked::Firefox(password),
                        _ => Unlocked::Chromium(chromium_key(&source)?),
                    };
                    Ok((browser, source.root, unlocked))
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
                    let (source, found) = resolve(&browser, &profile)?;
                    // A key unlocked for another folder of the same name doesn't open this one.
                    let unlocked = unlocked
                        .as_ref()
                        .filter(|u| u.0 == source.root)
                        .map(|u| &u.1);
                    desktop::read(
                        &source,
                        &found,
                        &kinds,
                        spaces.as_deref(),
                        unlocked,
                        Cancel(&flag),
                    )
                },
                move |result| done(kept(&job, &cancel, result)),
            );
        }
        "import.safari" => {
            let path = text("path");
            let flag = cancel.clone();
            on_worker(
                move || {
                    if !path.is_empty() {
                        return bay_import::safari::load_export(Path::new(&path), Cancel(&flag));
                    }
                    let home = safari_home()
                        .ok_or_else(|| Failure::new("notFound", "No Safari fixture home"))?;
                    bay_import::safari::load(&home, Cancel(&flag))
                },
                move |result| done(kept(&job, &cancel, result)),
            );
        }
        "import.write" => {
            let token = text("token");
            let expired = || json!({"error": "The imported secrets expired. Run the import again", "code": "notFound"});
            let Some(kept) = session(&job, |s| s.kept.remove(&token)).flatten() else {
                return done(expired());
            };
            if kept.read_at.elapsed() > KEPT_FOR {
                return done(expired());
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
                    let (source, found) = resolve(&browser, &profile)?;
                    let path = PathBuf::from(found["path"].as_str().unwrap_or_default());
                    Ok(json!(desktop::extensions(
                        &path,
                        source.family == desktop::Family::Firefox
                    )))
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
        "import.extension" => extension(args, job, cancel, Box::new(done)),
        _ => done(
            json!({"error": "This import operation is unavailable on this desktop", "code": "unsupported"}),
        ),
    }
}

/// A profile name the engine takes: letters, digits, '-' and '_' ("" is the default profile).
fn profile_name(profile: &str) -> bool {
    profile
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Where Bay's profile keeps the extensions it imported as copies (the engine loads them from there for good).
fn imported_extensions(profile: &str) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let root = bay_engine::macos::data_directory();
    #[cfg(not(target_os = "macos"))]
    let root: Option<PathBuf> = None;
    let folder = if profile.is_empty() {
        "Default".to_owned()
    } else {
        format!("Profile {profile}")
    };
    Some(root?.join(folder).join("Imported Extensions"))
}

/// What an extension import found in the source profile, before the engine's turn.
struct Selection {
    info: Value,
    expected: Option<String>,
    store: bool,
    source_path: PathBuf,
    prepared: Option<PathBuf>,
}

/// Imports extension `id` into Bay's `profile`: a Chrome Web Store one by its id, anything else as a copy Bay's profile
/// owns. The engine verifies, installs and moves its storage.
fn extension(args: &Value, job: String, cancel: Arc<AtomicBool>, done: Box<dyn FnOnce(Value)>) {
    let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
    let (browser, source_profile, id, profile) =
        (text("browser"), text("source"), text("id"), text("profile"));
    if !profile_name(&profile) {
        return done(
            json!({"error": "Unknown extension or destination profile", "code": "unsupported"}),
        );
    }
    let imported = imported_extensions(&profile);
    on_worker(
        move || -> Result<Selection, Failure> {
            let (source, found) = resolve(&browser, &source_profile)?;
            let firefox = source.family == desktop::Family::Firefox;
            let source_path = PathBuf::from(found["path"].as_str().unwrap_or_default());
            let info = desktop::extensions(&source_path, firefox)
                .into_iter()
                .find(|e| e["id"] == id.as_str())
                .ok_or_else(|| {
                    Failure::new("notFound", "The source extension is no longer installed")
                })?;
            let store = info["webStoreUrl"].is_string();
            let expected = info["destinationId"]
                .as_str()
                .map(String::from)
                .or_else(|| (store && !firefox).then(|| id.clone()));
            if expected
                .as_deref()
                .is_some_and(|e| !bay_import::extensions::is_extension_id(e))
            {
                return Err(Failure::new(
                    "unsupported",
                    "The extension has an invalid destination identity",
                ));
            }
            let verified = expected.as_ref().is_some_and(|e| {
                info["webStoreUrl"] == format!("https://chromewebstore.google.com/detail/{e}")
            });
            if store && !verified {
                return Err(Failure::new(
                    "unsupported",
                    "The extension does not have a verified Chrome Web Store identity",
                ));
            }
            let prepared = if store {
                None
            } else {
                let folder = bay_import::extensions::folder_id(expected.as_deref(), &id);
                let root = imported.ok_or_else(|| {
                    Failure::new(
                        "unsupported",
                        "Unpacked extension import is unavailable on this desktop",
                    )
                })?;
                Some(bay_import::extensions::prepare(
                    &source_path,
                    firefox,
                    &id,
                    &root.join(folder),
                )?)
            };
            Ok(Selection {
                info,
                expected,
                store,
                source_path,
                prepared,
            })
        },
        move |result| {
            if !alive(&job, &cancel) {
                return done(cancelled());
            }
            let selection = match result {
                Ok(selection) => selection,
                Err(e) => return done(failure(&e)),
            };
            spawn(async move {
                let reply = install(&profile, selection).await;
                done(if alive(&job, &cancel) {
                    answer(reply)
                } else {
                    cancelled()
                });
            });
        },
    );
}

async fn install(profile: &str, selection: Selection) -> Result<Value, Failure> {
    let Selection {
        info,
        #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
        mut expected,
        store,
        source_path,
        prepared,
    } = selection;
    // The engine names a copy's id itself when the source never did.
    #[cfg(target_os = "macos")]
    if expected.is_none()
        && let Some(path) = &prepared
    {
        expected = bay_engine::macos::extensions::inspect(&path.to_string_lossy())
            .and_then(|json| serde_json::from_str::<Value>(&json).ok())
            .and_then(|v| v["id"].as_str().map(String::from));
    }
    let mut args = json!({
        "sourceId": info["id"], "sourceProfilePath": source_path.to_string_lossy(), "source": info["source"],
        "store": store, "enabled": info["enabled"], "pinned": info["pinned"],
    });
    if let Some(expected) = &expected {
        args["id"] = json!(expected);
    }
    if let Some(path) = &prepared {
        args["path"] = json!(path.to_string_lossy());
    }
    let reply = engine("nn_extensions_import", profile, args).await;
    let unreadable = |message: &str| Failure::new("unreadable", message);
    if let Some(message) = reply["error"].as_str() {
        if let Some(path) = &prepared
            && reply["retainsPath"] != true
            && removable(path, profile).await
        {
            let _ = std::fs::remove_dir_all(path);
        }
        return Err(unreadable(message));
    }
    let installed_id = reply["id"]
        .as_str()
        .filter(|id| bay_import::extensions::is_extension_id(id));
    let (Some(installed_id), Some(installed), Some(mode @ ("store" | "local"))) = (
        installed_id,
        reply["installed"].as_bool(),
        reply["updateMode"].as_str(),
    ) else {
        if let Some(path) = &prepared
            && removable(path, profile).await
        {
            let _ = std::fs::remove_dir_all(path);
        }
        return Err(unreadable(
            "The engine returned an invalid extension import result",
        ));
    };
    if !installed && let Some(path) = &prepared {
        let _ = std::fs::remove_dir_all(path);
    }
    let mut warnings: Vec<Value> = if installed {
        info["warnings"].as_array().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let more = reply["warnings"].as_array().cloned().unwrap_or_default();
    let local = match (mode, store, installed) {
        ("local", true, false) => Some(
            "Kept the existing local extension installation. Automatic updates are unavailable.",
        ),
        ("local", _, true) if info["source"] != "firefox" => {
            Some("Imported as a local extension. Automatic updates are unavailable.")
        }
        _ => None,
    };
    for warning in more.into_iter().chain(local.map(|w| json!(w))) {
        if warning.is_string() && !warnings.contains(&warning) {
            warnings.push(warning);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let event = if installed { "installed" } else { "configured" };
        let changed = json!({"profile": profile, "id": installed_id, "event": event});
        bay_engine::macos::extensions::report("changed", &changed.to_string());
    }
    Ok(json!({
        "id": installed_id, "installed": installed, "storageImported": reply["storageImported"].as_i64().unwrap_or(0),
        "warnings": warnings, "updateMode": mode,
    }))
}

/// Whether no installed extension still loads from `prepared`: after an unclear failure, the engine may keep it.
async fn removable(prepared: &Path, profile: &str) -> bool {
    let list = engine("nn_extensions_list", profile, json!({})).await;
    let Some(extensions) = list["extensions"]
        .as_array()
        .filter(|_| list.get("error").is_none())
    else {
        return false;
    };
    !extensions.iter().any(|e| {
        e["path"]
            .as_str()
            .is_some_and(|path| Path::new(path).starts_with(prepared))
    })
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

/// The source browser's Chromium key, from its Keychain item (asked only now: macOS may show its prompt).
/// BAY_IMPORT_TEST_SECRET stands in for the item's secret; a test instance never asks the Keychain.
#[cfg(target_os = "macos")]
fn chromium_key(source: &Source) -> Result<bay_import::Plain, Failure> {
    let (service, account) = bay_import::browsers::find(source.product)
        .and_then(|b| b.keychain)
        .ok_or_else(unavailable)?;
    if let Some(secret) = env("BAY_IMPORT_TEST_SECRET") {
        return Ok(desktop::mac_key(secret.as_bytes()));
    }
    if testing() {
        return Err(Failure::new("locked", "No fixture keychain secret"));
    }
    keychain_key(service, account)
}

#[cfg(target_os = "macos")]
fn keychain_key(service: &str, account: &str) -> Result<bay_import::Plain, Failure> {
    match bay_secrets::keychain_safe_storage(service, account) {
        Ok(Some(secret)) => Ok(desktop::mac_key(&Zeroizing::new(secret))),
        Ok(None) => Err(Failure::new(
            "notFound",
            format!("No {service} item in the Keychain"),
        )),
        Err(bay_secrets::SecretError::Locked) => Err(Failure::new(
            "locked",
            format!("Access to {service} was denied"),
        )),
        Err(_) => Err(Failure::new(
            "locked",
            format!("The Keychain couldn't read {service}"),
        )),
    }
}

/// Bay's own saved passwords in engine profile `profile`, for phone sync: `[]` when it keeps none, null when one won't
/// open, so sync never reads a locked store as deleted.
#[cfg(target_os = "macos")]
fn engine_passwords(profile: &str, done: impl FnOnce(Value) + 'static) {
    let root = bay_engine::macos::data_directory();
    let (Some(root), true) = (root, profile_name(profile)) else {
        return done(Value::Null);
    };
    let mock = bay_engine::macos::uses_mock_keychain();
    let folder = if profile.is_empty() {
        "Default".to_owned()
    } else {
        format!("Profile {profile}")
    };
    on_worker(
        move || {
            let key = if mock {
                desktop::mac_key(b"mock_password")
            } else {
                match keychain_key("Bay Safe Storage", "Bay") {
                    Ok(key) => key,
                    Err(e) if e.code == "notFound" => return json!([]),
                    Err(_) => return Value::Null,
                }
            };
            let mut unlock = bay_import::Unlock {
                key: Some(key),
                unsealed_is_plain: true,
                opener: None,
            };
            let never = AtomicBool::new(false);
            match desktop::engine_passwords(&root.join(folder), &mut unlock, Cancel(&never)) {
                Ok(passwords) => passwords,
                Err(e) if e.code == "notFound" => json!([]),
                Err(_) => Value::Null,
            }
        },
        done,
    );
}

fn spawn(future: impl std::future::Future<Output = ()> + 'static) {
    match EXECUTORS.with_borrow(Clone::clone) {
        Some((foreground, _)) => foreground.spawn(future).detach(),
        None => futures::executor::block_on(future),
    }
}

/// An engine call, answered here.
async fn engine(name: &str, profile: &str, args: Value) -> Value {
    #[cfg(target_os = "macos")]
    let native = bay_engine::macos::NativeEngine;
    #[cfg(not(target_os = "macos"))]
    let native = bay_engine::chromium::NativeEngine;
    let (answer, answered) = futures::channel::oneshot::channel();
    let call = bay_engine::api::Call {
        name: name.into(),
        profile: profile.into(),
        args,
    };
    bay_engine::api::call(
        &native,
        call,
        Box::new(move |value| {
            let _ = answer.send(value);
        }),
    );
    answered
        .await
        .unwrap_or_else(|_| json!({"error": "host stopped"}))
}

/// Cookies in batches of at most `size`, a domain's together: each engine call replaces the cookies of the domains it
/// carries, so a domain split across two would lose the first part. Only a domain with more than `size` is split.
fn cookie_batches(cookies: &[Value], size: usize) -> Vec<Vec<&Value>> {
    let mut order: Vec<String> = Vec::new();
    let mut by_domain: HashMap<String, Vec<&Value>> = HashMap::new();
    for cookie in cookies {
        let domain = cookie["domain"].as_str().unwrap_or_default().to_lowercase();
        if !by_domain.contains_key(&domain) {
            order.push(domain.clone());
        }
        by_domain.entry(domain).or_default().push(cookie);
    }
    let mut batches: Vec<Vec<&Value>> = Vec::new();
    let mut current: Vec<&Value> = Vec::new();
    for domain in order {
        let group = by_domain.remove(&domain).unwrap_or_default();
        if !current.is_empty() && current.len() + group.len() > size {
            batches.push(std::mem::take(&mut current));
        }
        for cookie in group {
            current.push(cookie);
            if current.len() == size {
                batches.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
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
    let mut totals = json!({"cookies": 0, "cookiesRejected": 0, "cookiesReplaced": 0, "addresses": 0, "cards": 0});
    let add = |totals: &mut Value, to: &str, reply: &Value, from: &str| {
        totals[to] = json!(totals[to].as_i64().unwrap_or(0) + reply[from].as_i64().unwrap_or(0));
    };
    let mut batches: Vec<(&str, &str, Value)> = Vec::new();
    if kinds.iter().any(|k| k == "cookies") {
        totals["cookiesRejected"] = json!(data.dropped_cookies);
        for batch in cookie_batches(&data.cookies, BATCH) {
            batches.push((
                "nn_cookies_import",
                "cookiesFailed",
                json!({"cookies": batch}),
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
            // The first refusal is the one to tell.
            if totals.get("error").is_none() {
                totals["error"] = match &reply["error"] {
                    Value::String(error) => json!(error),
                    _ if reply.is_object() => json!("The browser engine refused this import"),
                    _ => json!("The browser engine could not finish the import"),
                };
            }
            continue;
        }
        if name == "nn_cookies_import" {
            for (to, from) in [
                ("cookies", "imported"),
                ("cookiesRejected", "rejected"),
                ("cookiesReplaced", "replaced"),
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
        assert_eq!(
            answer_of("import.unlock", json!({"job": "b", "browser": "safari"})),
            json!({"unlocked": true})
        );
        answer_of("import.forget", json!({"job": "b"}));
        assert!(
            handles("import.safari") && handles("sync.readPasswords") && !handles("import.diaTabs")
        );
    }

    #[test]
    fn a_refused_write_keeps_the_data_under_a_successor_token() {
        assert_eq!(ask("import.begin", &json!({"job": "w"})), true);
        let mut data = Sensitive::default();
        data.cookies.push(json!({"name": "a", "value": "secret"}));
        data.dropped_cookies = 2;
        let token = keep("w", data, Instant::now()).unwrap();
        assert!(keep("w", Sensitive::default(), Instant::now()).is_none());
        // No engine here: the engine call fails, the cookies stay for another try.
        let written = answer_of(
            "import.write",
            json!({"job": "w", "token": token, "profile": "p", "kinds": ["cookies"]}),
        );
        assert_eq!(written["cookiesFailed"], 1);
        assert_eq!(written["cookiesRejected"], 2);
        assert!(written["error"].is_string());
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

    #[test]
    fn a_domains_cookies_travel_in_one_batch() {
        let cookie = |domain: &str| json!({"domain": domain});
        let cookies = [
            cookie("a"),
            cookie("b"),
            cookie("A"),
            cookie("b"),
            cookie("c"),
            cookie("c"),
            cookie("c"),
        ];
        let domains: Vec<Vec<&str>> = cookie_batches(&cookies, 4)
            .iter()
            .map(|b| b.iter().map(|c| c["domain"].as_str().unwrap()).collect())
            .collect();
        assert_eq!(domains, [vec!["a", "A", "b", "b"], vec!["c", "c", "c"]]);
        // A domain with more than a batch is split.
        let many = vec![cookie("d"); 5];
        let sizes: Vec<usize> = cookie_batches(&many, 2).iter().map(Vec::len).collect();
        assert_eq!(sizes, [2, 2, 1]);
    }
}
