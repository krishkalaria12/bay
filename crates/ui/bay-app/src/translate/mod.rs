//! Page translation: asks the page for passages and the Mac for translations, following one document at a time.

pub mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::platform::services;
use bay_runtime::translate::{self as model, Batch, Outcome, Sample, Status, Translations};
use gpui::{App, AsyncApp, Entity};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::capture::toast::{Toast, show};

#[derive(Default)]
struct State {
    tabs: Translations,
    requests: HashMap<String, u64>,
    seq: u64,
    progress: model::ProgressToasts,
    #[cfg(debug_assertions)]
    batches: u64,
}

thread_local! { static STATE: RefCell<State> = RefCell::default(); }

fn fake() -> bool {
    std::env::var_os("BAY_FAKE_TRANSLATOR").is_some() && std::env::var_os("BAY_DATA_DIR").is_some()
}

pub fn available() -> bool {
    crate::platform::capabilities::CURRENT.on_device_translation
        && (fake() || services::ask("translate.available", &json!({})).as_bool() == Some(true))
}

pub fn state(tab: &str) -> model::TranslateState {
    STATE.with_borrow(|s| s.tabs.state(tab))
}

pub fn language_name(language: &str) -> String {
    services::ask("translate.languageName", &json!({ "language": language }))
        .as_str()
        .unwrap_or(language)
        .to_owned()
}

fn user_languages() -> Vec<String> {
    strings(&services::ask("translate.userLanguages", &json!({})))
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

pub fn default_target() -> String {
    model::default_target(&user_languages())
}

pub fn never(shell: &Shell, tab: &str) -> bool {
    shell.store.tabs.get(tab).is_some_and(|t| {
        model::is_never_translated(
            shell.store.settings.value("neverTranslateSites"),
            shell
                .store
                .settings
                .str("defaultSpaceId")
                .unwrap_or("default"),
            &t.space_id,
            &t.url,
        )
    })
}

/// A page read has a deadline: closing a view can leave its callback unanswered.
async fn page(
    shell: &Entity<Shell>,
    tab: &str,
    op: &str,
    args: &[Value],
    cx: &mut AsyncApp,
) -> Option<Value> {
    let (tx, rx) = futures::channel::oneshot::channel();
    cx.update(|cx| {
        shell
            .read(cx)
            .evaluate_in(tab, &model::translator_call(op, args), move |a| {
                let _ = tx.send(a);
            })
    });
    let timer = Box::pin(cx.background_executor().timer(Duration::from_secs(3)));
    let answer = match futures::future::select(rx, timer).await {
        futures::future::Either::Left((a, _)) => a.ok().flatten(),
        futures::future::Either::Right(_) => None,
    }?;
    serde_json::from_str(&answer).ok()
}

async fn language(sample: &Sample) -> Option<String> {
    let detected = if let Some(text) = sample.detectable() {
        crate::tidy::ask("translate.detect", json!({ "text": text })).await
    } else {
        Value::Null
    };
    sample.language(detected.as_str())
}

fn request(tab: &str, cx: &mut App) -> u64 {
    hide_progress(STATE.with_borrow_mut(|s| s.progress.cancel(tab)), cx);
    STATE.with_borrow_mut(|s| {
        s.seq += 1;
        s.requests.insert(tab.to_owned(), s.seq);
        s.seq
    })
}

fn current(tab: &str, generation: u64) -> bool {
    STATE.with_borrow(|s| s.requests.get(tab) == Some(&generation))
}

/// Reads the language after a load finishes, ignoring a reply from an older URL or translation request.
pub fn detect(shell: &Entity<Shell>, tab: &str, cx: &mut App) {
    if !available() {
        return;
    }
    let Some(url) = shell.read(cx).store.tabs.get(tab).map(|t| t.url.clone()) else {
        return;
    };
    STATE.with_borrow_mut(|s| {
        s.tabs
            .retain(|id| shell.read(cx).store.tabs.contains_key(id))
    });
    if model::site_of(&url).is_empty() {
        STATE.with_borrow_mut(|s| {
            s.tabs.clear(tab);
            s.requests.remove(tab);
        });
        return;
    }
    let (shell, tab) = (shell.clone(), tab.to_owned());
    let generation = STATE.with_borrow(|s| s.requests.get(&tab).copied());
    cx.spawn(async move |cx| {
        let Some(value) = page(&shell, &tab, "sample", &[], cx).await else {
            return;
        };
        let Some(sample) = Sample::parse(&value) else {
            return;
        };
        let found = language(&sample).await;
        let mut source = model::source_language(found.as_deref(), &user_languages());
        if let Some(from) = &source {
            let status = pair_status(from, &default_target()).await;
            if status == "unsupported" {
                source = None;
            }
        }
        cx.update(|cx| {
            if shell
                .read(cx)
                .store
                .tabs
                .get(&tab)
                .is_none_or(|t| t.url != url)
                || STATE.with_borrow(|s| s.requests.get(&tab).copied()) != generation
            {
                return;
            }
            if never(shell.read(cx), &tab) {
                source = None;
            }
            STATE.with_borrow_mut(|s| s.tabs.detected(&tab, sample.active, source));
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A navigation cancels work even on a reload to the same URL.
pub fn loading(tab: &str, cx: &mut App) {
    request(tab, cx);
    STATE.with_borrow_mut(|s| s.tabs.clear(tab));
}

pub fn follow(shell: &Shell, cx: &mut App) {
    let closed =
        STATE.with_borrow_mut(|s| s.progress.closed(|id| shell.store.tabs.contains_key(id)));
    for toast in closed {
        hide_progress(Some(toast), cx);
    }
    STATE.with_borrow_mut(|s| {
        s.tabs.retain(|id| shell.store.tabs.contains_key(id));
        s.requests.retain(|id, _| shell.store.tabs.contains_key(id));
    });
}

async fn pair_status(source: &str, target: &str) -> String {
    if fake() {
        return "installed".to_owned();
    }
    crate::tidy::ask(
        "translate.status",
        json!({ "source": source, "target": target }),
    )
    .await
    .as_str()
    .unwrap_or("unsupported")
    .to_owned()
}

fn toast(shell: &Entity<Shell>, tab: &str, title: String, cx: &mut App) {
    if let Some(window) = shell
        .read(cx)
        .store
        .tabs
        .get(tab)
        .map(|t| t.window_id.clone())
    {
        show(cx, &window, Toast::new("translate", title));
    }
}

/// Show Original cancels pending work before it puts the original text back.
pub fn revert(shell: &Entity<Shell>, tab: &str, quiet: bool, cx: &mut App) {
    let generation = request(tab, cx);
    let before = STATE.with_borrow_mut(|s| s.tabs.revert(tab));
    if !quiet
        && before.translated
        && let Some(source) = before.source
    {
        toast(
            shell,
            tab,
            format!("Translated back to {}", language_name(&source)),
            cx,
        );
    }
    let (shell, tab) = (shell.clone(), tab.to_owned());
    cx.spawn(async move |cx| {
        if current(&tab, generation) {
            page(&shell, &tab, "revert", &[], cx).await;
        }
    })
    .detach();
    cx.refresh_windows();
}

fn hide_progress(progress: Option<model::ProgressToast>, cx: &mut App) {
    if let Some(progress) = progress {
        crate::capture::toast::hide_key(cx, &progress.window, &progress.key);
    }
}

pub fn toggle(shell: &Entity<Shell>, tab: &str, cx: &mut App) {
    if state(tab).status == Status::Idle {
        translate(shell, tab, &default_target(), cx);
    } else {
        revert(shell, tab, false, cx);
    }
}

pub fn set_never(shell: &Entity<Shell>, tab: &str, on: bool, cx: &mut App) {
    let s = shell.read(cx);
    let Some(t) = s.store.tabs.get(tab) else {
        return;
    };
    let Some(sites) = model::never_translate_sites(
        s.store.settings.value("neverTranslateSites"),
        &t.space_id,
        &t.url,
        on,
    ) else {
        return;
    };
    crate::app::update_store(shell, cx, |b| {
        b.update_settings([("neverTranslateSites".to_owned(), sites)])
    });
    if on {
        revert(shell, tab, true, cx);
        STATE.with_borrow_mut(|s| s.tabs.forget_source(tab));
    } else {
        detect(shell, tab, cx);
    }
    cx.refresh_windows();
}

struct Job {
    tab: String,
    token: String,
    source: String,
    target: String,
    generation: u64,
    started: Instant,
}

async fn ours(shell: &Entity<Shell>, job: &Job, cx: &mut AsyncApp) -> bool {
    current(&job.tab, job.generation)
        && STATE.with_borrow(|s| s.tabs.ours(&job.tab, &job.token))
        && page(shell, &job.tab, "identity", &[], cx)
            .await
            .as_ref()
            .and_then(Value::as_str)
            == Some(&job.token)
}

async fn drain(
    shell: &Entity<Shell>,
    job: &Job,
    progress: bool,
    cx: &mut AsyncApp,
) -> Result<bool, String> {
    loop {
        if !ours(shell, job, cx).await {
            return Ok(false);
        }
        let value = page(
            shell,
            &job.tab,
            "next",
            &[
                json!(job.token),
                json!(model::BATCH),
                json!(model::BATCH_CHARS),
            ],
            cx,
        )
        .await;
        let Some(batch) = value.as_ref().and_then(Batch::parse) else {
            return Ok(false);
        };
        if batch.gone || !ours(shell, job, cx).await {
            return Ok(false);
        }
        if !batch.passages.is_empty() {
            #[cfg(debug_assertions)]
            STATE.with_borrow_mut(|s| s.batches += 1);
            let translated = if fake() {
                batch
                    .blocks()
                    .iter()
                    .map(|b| {
                        Some(
                            b.iter()
                                .map(|t| model::fake_translation(t, &job.target))
                                .collect(),
                        )
                    })
                    .collect()
            } else {
                model::parse_blocks(
                &crate::tidy::ask(
                    "translate.blocks",
                    json!({ "source": job.source, "target": job.target, "blocks": batch.blocks() }),
                )
                .await,
            )
            };
            let (mut results, loose) = batch.split(&translated);
            if !loose.is_empty() {
                let texts: Vec<_> = loose.iter().map(|(_, t)| t).collect();
                let answer = crate::tidy::ask(
                    "translate.texts",
                    json!({ "source": job.source, "target": job.target, "texts": texts }),
                )
                .await;
                if let Some(error) = answer.get("error").and_then(Value::as_str) {
                    return Err(error.to_owned());
                }
                let texts = strings(answer.get("value").unwrap_or(&Value::Null));
                if texts.len() != loose.len() {
                    return Err("the translation didn't answer".to_owned());
                }
                results.extend(
                    loose
                        .into_iter()
                        .zip(texts)
                        .map(|((id, _), text)| (id, text)),
                );
            }
            if !ours(shell, job, cx).await {
                return Ok(false);
            }
            if !results.is_empty() {
                let applied = page(
                    shell,
                    &job.tab,
                    "apply",
                    &[json!(results), json!(job.token)],
                    cx,
                )
                .await;
                if applied != Some(json!(true)) {
                    return Ok(false);
                }
            }
        }
        if progress
            && let Some((title, message)) = model::progress_text(
                batch.done,
                batch.total,
                job.started.elapsed().as_millis() as u64,
                &language_name(&job.target),
            )
        {
            cx.update(|cx| {
                if !current(&job.tab, job.generation) {
                    return;
                }
                if let Some(progress) =
                    STATE.with_borrow(|s| s.progress.get(&job.tab, job.generation).cloned())
                {
                    show(
                        cx,
                        &progress.window,
                        Toast::new("translate", title)
                            .message(message)
                            .key(progress.key)
                            .sticky(),
                    );
                }
            });
        }
        if !batch.more {
            return Ok(true);
        }
    }
}

/// Starts a translation from the original document, then follows text added to it until it is replaced.
pub fn translate(shell: &Entity<Shell>, tab: &str, target: &str, cx: &mut App) {
    if !available() {
        return;
    }
    let Some(url) = shell.read(cx).store.tabs.get(tab).map(|t| t.url.clone()) else {
        return;
    };
    if model::site_of(&url).is_empty() {
        return;
    }
    let generation = request(tab, cx);
    let window = shell.read(cx).store.tabs[tab].window_id.clone();
    STATE.with_borrow_mut(|s| {
        s.tabs.revert(tab);
        s.progress.start(tab, &window, generation);
    });
    let (shell, tab, target) = (shell.clone(), tab.to_owned(), target.to_owned());
    cx.spawn(async move |cx| {
        let outcome = run(&shell, &tab, &target, generation, cx).await;
        cx.update(|cx| {
            hide_progress(
                STATE.with_borrow_mut(|s| s.progress.finish(&tab, generation)),
                cx,
            );
            if !current(&tab, generation) {
                return;
            }
            if let Some(title) = model::outcome_text(&outcome, language_name) {
                toast(&shell, &tab, title, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

async fn run(
    shell: &Entity<Shell>,
    tab: &str,
    target: &str,
    generation: u64,
    cx: &mut AsyncApp,
) -> Outcome {
    if !current(tab, generation) {
        return Outcome::Stopped;
    }
    page(shell, tab, "revert", &[], cx).await;
    let sample = page(shell, tab, "sample", &[], cx)
        .await
        .and_then(|v| Sample::parse(&v));
    let source = if let Some(sample) = sample {
        language(&sample).await
    } else {
        None
    };
    let Some(source) = source else {
        return Outcome::UnknownLanguage;
    };
    if model::base_language(&source) == model::base_language(target) {
        return Outcome::SameLanguage {
            target: target.to_owned(),
        };
    }
    let status = pair_status(&source, target).await;
    if !current(tab, generation) {
        return Outcome::Stopped;
    }
    if status == "unsupported" {
        return Outcome::Unsupported {
            source,
            target: target.to_owned(),
        };
    }
    if status == "supported" {
        let answer = crate::tidy::ask(
            "translate.prepare",
            json!({ "source": source, "target": target }),
        )
        .await;
        if let Some(reason) = answer.get("error").and_then(Value::as_str) {
            return Outcome::Failed {
                reason: reason.to_owned(),
            };
        }
    }
    if !current(tab, generation) {
        return Outcome::Stopped;
    }
    let salt = cx.update(|cx| shell.read(cx).store.now() as u64);
    let token = STATE.with_borrow_mut(|s| s.tabs.begin(tab, &source, target, salt));
    let job = Job {
        tab: tab.to_owned(),
        token,
        source,
        target: target.to_owned(),
        generation,
        started: Instant::now(),
    };
    cx.update(|cx| cx.refresh_windows());
    if page(shell, tab, "start", &[json!(job.token)], cx).await != Some(json!(true)) {
        STATE.with_borrow_mut(|s| s.tabs.ended(tab, &job.token));
        return Outcome::Failed {
            reason: "the page isn't ready".to_owned(),
        };
    }
    match drain(shell, &job, true, cx).await {
        Ok(true) => {}
        result => {
            if current(tab, generation) {
                page(shell, tab, "revert", &[], cx).await;
                STATE.with_borrow_mut(|s| s.tabs.ended(tab, &job.token));
            }
            return match result {
                Err(reason) => Outcome::Failed { reason },
                _ => Outcome::Stopped,
            };
        }
    }
    STATE.with_borrow_mut(|s| s.tabs.translated(tab, &job.token));
    cx.update(|cx| {
        hide_progress(
            STATE.with_borrow_mut(|s| s.progress.finish(tab, generation)),
            cx,
        );
        toast(
            shell,
            tab,
            format!("Translated to {}", language_name(target)),
            cx,
        );
        cx.refresh_windows();
    });
    loop {
        cx.background_executor()
            .timer(Duration::from_millis(model::FOLLOW_MS))
            .await;
        if !current(tab, generation) {
            return Outcome::Stopped;
        }
        if drain(shell, &job, false, cx).await == Ok(true) {
            continue;
        }
        if ours(shell, &job, cx).await {
            continue;
        }
        STATE.with_borrow_mut(|s| s.tabs.ended(tab, &job.token));
        cx.update(|cx| cx.refresh_windows());
        return Outcome::Stopped;
    }
}

pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) {
    let text = |k: &str| command.get(k).and_then(Value::as_str).unwrap_or_default();
    let tab = text("tab");
    match text("do") {
        "fixture" if std::env::var_os("BAY_BACKGROUND").is_some() => {
            let source = command["source"].as_str().unwrap_or("es");
            let target = command["target"].as_str().unwrap_or("en");
            STATE.with_borrow_mut(|s| {
                s.tabs.clear(tab);
                s.tabs.detected(tab, false, Some(source.to_owned()));
                if command["status"] == "translating" || command["status"] == "translated" {
                    let token = s.tabs.begin(tab, source, target, 0);
                    if command["status"] == "translated" {
                        s.tabs.translated(tab, &token);
                    }
                }
            });
            cx.refresh_windows();
        }
        "inspect" => {
            let (shell, tab) = (shell.clone(), tab.to_owned());
            cx.spawn(async move |cx| {
                eprintln!(
                    "bay-dev translate page: {}",
                    page(&shell, &tab, "sample", &[], cx)
                        .await
                        .unwrap_or_default()
                );
            })
            .detach();
        }
        "detect" => detect(shell, tab, cx),
        "translate" => translate(
            shell,
            tab,
            command
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or(&default_target()),
            cx,
        ),
        "revert" => revert(shell, tab, false, cx),
        "never" => set_never(
            shell,
            tab,
            command.get("on").and_then(Value::as_bool).unwrap_or(true),
            cx,
        ),
        _ => {}
    }
}

pub fn describe(tab: &str) -> Value {
    let s = state(tab);
    let value = json!({ "source": s.source, "status": format!("{:?}", s.status), "target": s.target, "token": s.token });
    #[cfg(debug_assertions)]
    let value = {
        let mut value = value;
        value["batches"] = json!(STATE.with_borrow(|s| s.batches));
        value
    };
    value
}
