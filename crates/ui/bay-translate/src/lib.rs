//! Page translation: asks the page for passages and the Mac for translations, following one document at a time.

pub mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use bay_host::{AppHost, HostExt, Toast};
use bay_platform::services;
use bay_runtime::translate::{self as model, Batch, Outcome, Sample, Status, Translations};
use gpui::{App, AsyncApp};
use serde_json::{Value, json};

/// A tab's page and the controls that launched translation.
pub trait TranslateHost: AppHost {
    fn evaluate(&self, tab: &str, script: &str, cx: &App, done: Box<dyn FnOnce(Option<String>)>);
    fn close_controls(&self, tab: &str, cx: &mut App);
    /// Menu replies must not keep the browser alive.
    fn downgrade(&self) -> Box<dyn Fn() -> Option<Host>>;
}

pub type Host = std::rc::Rc<dyn TranslateHost>;

#[derive(PartialEq)]
enum RuleDecision {
    // Automatic matching has finished or the person took over.
    Done,
    Applied,
}

struct Request {
    generation: u64,
    space: String,
    private: bool,
}

#[derive(Default)]
struct State {
    tabs: Translations,
    requests: HashMap<String, Request>,
    private_rules: HashMap<String, model::TranslationRules>,
    // Repeated navigation reports must not undo Show Original.
    decided: HashMap<String, RuleDecision>,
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
    bay_platform::capabilities::CURRENT.on_device_translation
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

/// A page read has a deadline: closing a view can leave its callback unanswered.
async fn page(
    host: &Host,
    tab: &str,
    op: &str,
    args: &[Value],
    cx: &mut AsyncApp,
) -> Option<Value> {
    let (tx, rx) = futures::channel::oneshot::channel();
    cx.update(|cx| {
        host.evaluate(
            tab,
            &model::translator_call(op, args),
            cx,
            Box::new(move |a| {
                let _ = tx.send(a);
            }),
        )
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
        bay_platform::services::answer("translate.detect", json!({ "text": text })).await
    } else {
        Value::Null
    };
    sample.language(detected.as_str())
}

fn request(host: &Host, tab: &str, cx: &mut App) -> u64 {
    hide_progress(STATE.with_borrow_mut(|s| s.progress.cancel(tab)), cx);
    let browser = host.store(cx);
    STATE.with_borrow_mut(|s| {
        s.seq += 1;
        if let Some(t) = browser.tabs.get(tab) {
            s.requests.insert(
                tab.to_owned(),
                Request {
                    generation: s.seq,
                    space: t.space_id.clone(),
                    private: private(browser, tab),
                },
            );
        }
        s.seq
    })
}

fn generation(tab: &str) -> Option<u64> {
    STATE.with_borrow(|s| s.requests.get(tab).map(|r| r.generation))
}

fn current(tab: &str, expected: u64) -> bool {
    generation(tab) == Some(expected)
}

fn private(browser: &bay_state::Browser, tab: &str) -> bool {
    browser.tabs.get(tab).is_none_or(|t| {
        bay_state::store::is_incognito_space(&t.space_id)
            || browser
                .windows
                .get(&t.window_id)
                .is_none_or(|w| w.incognito)
    })
}

fn rules(browser: &bay_state::Browser, tab: &str) -> model::TranslationRules {
    let Some(t) = browser.tabs.get(tab) else {
        return Default::default();
    };
    let mut rules = if private(browser, tab) {
        STATE.with_borrow(|s| s.private_rules.get(tab).cloned().unwrap_or_default())
    } else {
        model::space_rules(browser, &t.space_id)
    };
    // Keep existing per-space exceptions, including the default space's private-window policy.
    if model::never_translate_tab(browser, tab) {
        rules.set_excluded(&t.url, true);
    }
    rules
}

fn plan(
    browser: &bay_state::Browser,
    tab: &str,
    source: &str,
    installed: Option<&str>,
) -> model::TranslationPlan {
    let Some(t) = browser.tabs.get(tab) else {
        return Default::default();
    };
    rules(browser, tab).plan(&t.url, source, installed)
}

/// Offer a new rule only after a successful write. An existing choice can
/// still be removed after its language pack has been uninstalled.
fn always_choice(browser: &bay_state::Browser, tab: &str) -> Option<(String, String, bool)> {
    let s = state(tab);
    let source = s.source?;
    let choice = plan(browser, tab, &source, None);
    if choice.excluded {
        return None;
    }
    let target = match s.status {
        Status::Translated => model::base_language(&s.target?),
        Status::Idle => choice.target.clone()?,
        Status::Translating => return None,
    };
    let checked = choice.target.as_ref() == Some(&target);
    Some((source, target, checked))
}

fn set_always(host: &Host, tab: &str, cx: &mut App) {
    let browser = host.store(cx);
    let Some(t) = browser.tabs.get(tab) else {
        return;
    };
    let Some((source, target, checked)) = always_choice(browser, tab) else {
        return;
    };
    let enabled = !checked;
    let mut choices = rules(browser, tab);
    if private(browser, tab) {
        STATE.with_borrow_mut(|s| {
            s.private_rules
                .entry(tab.to_owned())
                .or_default()
                .set_pair(&source, &target, enabled);
        });
    } else if choices.set_pair(&source, &target, enabled) {
        let space = t.space_id.clone();
        host.edit(cx, |b| model::save_pairs(b, &space, &choices));
    }
    if state(tab).status == Status::Idle {
        STATE.with_borrow_mut(|s| s.decided.remove(tab));
        detect(host, tab, cx);
    }
    cx.refresh_windows();
}

fn target(browser: &bay_state::Browser, tab: &str) -> String {
    plan(
        browser,
        tab,
        state(tab).source.as_deref().unwrap_or_default(),
        None,
    )
    .target
    .unwrap_or_else(default_target)
}

fn period(host: &Host, tab: &str, cx: &App) -> Option<u64> {
    host.sharing_period()
        .filter(|_| !private(host.store(cx), tab))
}

/// One probe per document. Recheck the URL, request generation and current rules after
/// language detection and the provider's availability query, including on wake.
pub fn detect(host: &Host, tab: &str, cx: &mut App) {
    if !available()
        || host
            .store(cx)
            .live
            .get(tab)
            .is_some_and(|live| live.is_loading)
        || STATE.with_borrow(|s| s.decided.contains_key(tab))
    {
        return;
    }
    let Some(url) = host.store(cx).tabs.get(tab).map(|t| t.url.clone()) else {
        return;
    };
    let generation = request(host, tab, cx);
    let period = period(host, tab, cx);
    if model::site_of(&url).is_empty() {
        STATE.with_borrow_mut(|s| s.tabs.clear(tab));
        return;
    }
    if plan(host.store(cx), tab, "", None).excluded {
        STATE.with_borrow_mut(|s| {
            s.tabs.clear(tab);
            s.decided.insert(tab.to_owned(), RuleDecision::Done);
        });
        host.finished(
            period,
            bay_host::FeatureOutcome::TranslationRule("excluded"),
        );
        cx.refresh_windows();
        return;
    }
    let (host, tab) = (host.clone(), tab.to_owned());
    cx.spawn(async move |cx| {
        if !current(&tab, generation) {
            return;
        }
        let probe = generation.to_string();
        let Some(value) = page(&host, &tab, "sample", &[json!(probe), json!(url)], cx).await else {
            return;
        };
        let Some(sample) = Sample::parse(&value) else {
            return;
        };
        let found = language(&sample).await;
        if !current(&tab, generation) {
            return;
        }
        let from = found.as_deref().unwrap_or_default();
        let saved = cx
            .update(|cx| plan(host.store(cx), &tab, from, None))
            .target;
        let mut source = if saved.is_some() {
            found.clone()
        } else {
            model::source_language(found.as_deref(), &user_languages())
        };
        let target = saved.clone().unwrap_or_else(default_target);
        let status = if let Some(source_id) = &source {
            let status = pair_status(source_id, &target).await;
            if status == "unsupported" && saved.is_none() {
                source = None;
            }
            status
        } else {
            String::new()
        };
        cx.update(|cx| {
            if !current(&tab, generation)
                || host.store(cx).tabs.get(&tab).is_none_or(|t| t.url != url)
            {
                return;
            }
            let choice = plan(
                host.store(cx),
                &tab,
                from,
                (status == "installed").then_some(target.as_str()),
            );
            if choice.excluded {
                source = None;
            }
            STATE.with_borrow_mut(|s| {
                s.tabs.detected(&tab, sample.active, source);
                s.tabs.needs_download(&tab, status == "supported");
                if saved.is_some() {
                    s.decided.insert(tab.clone(), RuleDecision::Done);
                }
            });
            if saved.is_some() && !sample.active {
                if choice.apply {
                    start(&host, &tab, &target, Some((from.to_owned(), probe)), cx);
                } else if choice.excluded {
                    host.finished(
                        period,
                        bay_host::FeatureOutcome::TranslationRule("excluded"),
                    );
                } else if choice.target == saved {
                    host.finished(
                        period,
                        bay_host::FeatureOutcome::TranslationRule("unsupported"),
                    );
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A navigation cancels work even on a reload to the same URL.
pub fn loading(tab: &str, cx: &mut App) {
    let progress = STATE.with_borrow_mut(|s| {
        s.tabs.clear(tab);
        s.requests.remove(tab);
        s.decided.remove(tab);
        s.progress.cancel(tab)
    });
    hide_progress(progress, cx);
}

pub fn follow(browser: &bay_state::Browser, cx: &mut App) {
    let closed = STATE.with_borrow_mut(|s| {
        // Moving a tab can replace its profile without changing its ID or URL.
        s.requests.retain(|id, request| {
            browser.tabs.get(id).is_some_and(|t| {
                t.space_id == request.space && private(browser, id) == request.private
            })
        });
        let requests = &s.requests;
        s.tabs.retain(|id| requests.contains_key(id));
        s.decided.retain(|id, _| requests.contains_key(id));
        s.private_rules
            .retain(|id, _| browser.tabs.contains_key(id) && private(browser, id));
        s.progress.closed(|id| requests.contains_key(id))
    });
    for toast in closed {
        hide_progress(Some(toast), cx);
    }
}

async fn pair_status(source: &str, target: &str) -> String {
    if fake() {
        return "installed".to_owned();
    }
    bay_platform::services::answer(
        "translate.status",
        json!({ "source": source, "target": target }),
    )
    .await
    .as_str()
    .unwrap_or("unsupported")
    .to_owned()
}

fn toast(host: &Host, tab: &str, title: String, cx: &mut App) {
    if let Some(window) = host.store(cx).tabs.get(tab).map(|t| t.window_id.clone()) {
        host.toast(cx, &window, Toast::new("translate", title));
    }
}

/// Show Original cancels pending work before it puts the original text back.
fn revert(host: &Host, tab: &str, quiet: bool, cx: &mut App) {
    let generation = request(host, tab, cx);
    let automatic = STATE.with_borrow(|s| s.decided.get(tab) == Some(&RuleDecision::Applied));
    let before = STATE.with_borrow_mut(|s| s.tabs.revert(tab));
    if !quiet && before.translated && automatic {
        host.finished(
            period(host, tab, cx),
            bay_host::FeatureOutcome::TranslationRule("reverted"),
        );
    }
    if !quiet
        && before.translated
        && let Some(source) = before.source
    {
        toast(
            host,
            tab,
            format!("Translated back to {}", language_name(&source)),
            cx,
        );
    }
    let (host, tab) = (host.clone(), tab.to_owned());
    cx.spawn(async move |cx| {
        if current(&tab, generation) {
            page(&host, &tab, "revert", &[], cx).await;
        }
    })
    .detach();
    cx.refresh_windows();
}

fn hide_progress(progress: Option<model::ProgressToast>, cx: &mut App) {
    if let Some(progress) = progress {
        bay_host::host(cx).hide_toast(cx, &progress.window, &progress.key);
    }
}

pub fn toggle(host: &Host, tab: &str, cx: &mut App) {
    if state(tab).status == Status::Idle {
        translate(host, tab, &target(host.store(cx), tab), cx);
    } else {
        revert(host, tab, false, cx);
    }
}

fn set_never(host: &Host, tab: &str, on: bool, cx: &mut App) {
    let s = host.store(cx);
    let Some(t) = s.tabs.get(tab) else {
        return;
    };
    if private(s, tab) {
        if model::never_translate_tab(s, tab) {
            return;
        }
        STATE.with_borrow_mut(|state| {
            state
                .private_rules
                .entry(tab.to_owned())
                .or_default()
                .set_excluded(&t.url, on);
        });
    } else if let Some(sites) = model::never_translate_sites(
        s.settings.value("neverTranslateSites"),
        &t.space_id,
        &t.url,
        on,
    ) {
        host.edit(cx, |b| {
            b.update_settings([("neverTranslateSites".to_owned(), sites)])
        });
    } else {
        return;
    }
    if on {
        revert(host, tab, true, cx);
        STATE.with_borrow_mut(|s| s.tabs.forget_source(tab));
    } else {
        STATE.with_borrow_mut(|s| s.decided.remove(tab));
        detect(host, tab, cx);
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
    applied: bool,
}

async fn ours(host: &Host, job: &Job, cx: &mut AsyncApp) -> bool {
    current(&job.tab, job.generation)
        && STATE.with_borrow(|s| s.tabs.ours(&job.tab, &job.token))
        && page(host, &job.tab, "identity", &[], cx)
            .await
            .as_ref()
            .and_then(Value::as_str)
            == Some(&job.token)
}

async fn drain(
    host: &Host,
    job: &mut Job,
    progress: bool,
    cx: &mut AsyncApp,
) -> Result<bool, String> {
    loop {
        if !ours(host, job, cx).await {
            return Ok(false);
        }
        let value = page(
            host,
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
        if batch.gone || !ours(host, job, cx).await {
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
                let answer = bay_platform::services::answer(
                    "translate.blocks",
                    json!({ "source": job.source, "target": job.target, "blocks": batch.blocks() }),
                )
                .await;
                model::parse_blocks(&answer)
            };
            let (mut results, loose) = batch.split(&translated);
            if !loose.is_empty() {
                let texts: Vec<_> = loose.iter().map(|(_, t)| t).collect();
                let answer = bay_platform::services::answer(
                    "translate.texts",
                    json!({ "source": job.source, "target": job.target, "texts": texts }),
                )
                .await;
                if let Some(error) = answer.get("error").and_then(Value::as_str) {
                    return Err(error.to_owned());
                }
                let texts = strings(answer.get("value").unwrap_or(&Value::Null));
                if texts.len() != loose.len() {
                    return Err("the translation didn’t answer".to_owned());
                }
                results.extend(
                    loose
                        .into_iter()
                        .zip(texts)
                        .map(|((id, _), text)| (id, text)),
                );
            }
            if !ours(host, job, cx).await {
                return Ok(false);
            }
            if !results.is_empty() {
                let applied = page(
                    host,
                    &job.tab,
                    "apply",
                    &[json!(results), json!(job.token)],
                    cx,
                )
                .await;
                match applied {
                    Some(Value::Bool(true)) => job.applied = true,
                    Some(Value::Null) => {} // The site replaced every node in this batch.
                    _ => return Ok(false),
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
                    host.toast(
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
fn translate(host: &Host, tab: &str, target: &str, cx: &mut App) {
    start(host, tab, target, None, cx);
}

fn start(host: &Host, tab: &str, target: &str, automatic: Option<(String, String)>, cx: &mut App) {
    if !available() {
        return;
    }
    let Some(url) = host.store(cx).tabs.get(tab).map(|t| t.url.clone()) else {
        return;
    };
    if model::site_of(&url).is_empty() {
        return;
    }
    let generation = request(host, tab, cx);
    let window = host.store(cx).tabs[tab].window_id.clone();
    STATE.with_borrow_mut(|s| {
        s.tabs.revert(tab);
        s.decided.insert(tab.to_owned(), RuleDecision::Done);
        s.progress.start(tab, &window, generation);
    });
    let period = period(host, tab, cx);
    let (host, tab, target) = (host.clone(), tab.to_owned(), target.to_owned());
    cx.spawn(async move |cx| {
        let outcome = run(&host, &tab, &target, generation, period, automatic, cx).await;
        cx.update(|cx| {
            hide_progress(
                STATE.with_borrow_mut(|s| s.progress.finish(&tab, generation)),
                cx,
            );
            if !current(&tab, generation) {
                return;
            }
            if !matches!(outcome, Outcome::Stopped) {
                host.finished(period, bay_host::FeatureOutcome::Translated(false));
            }
            if let Some(title) = model::outcome_text(&outcome, language_name) {
                toast(&host, &tab, title, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

async fn run(
    host: &Host,
    tab: &str,
    target: &str,
    generation: u64,
    period: Option<u64>,
    automatic: Option<(String, String)>,
    cx: &mut AsyncApp,
) -> Outcome {
    if !current(tab, generation) {
        return Outcome::Stopped;
    }
    let auto = automatic.is_some();
    let (source, probe) = if let Some(saved) = automatic {
        saved
    } else {
        page(host, tab, "revert", &[], cx).await;
        if !current(tab, generation) {
            return Outcome::Stopped;
        }
        let probe = generation.to_string();
        let Some(sample) = page(host, tab, "sample", &[json!(probe)], cx)
            .await
            .and_then(|v| Sample::parse(&v))
        else {
            return Outcome::UnknownLanguage;
        };
        let Some(source) = language(&sample).await else {
            return Outcome::UnknownLanguage;
        };
        (source, probe)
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
    if auto {
        let choice = cx.update(|cx| {
            plan(
                host.store(cx),
                tab,
                &source,
                (status == "installed").then_some(target),
            )
        });
        if !choice.apply {
            let outcome = if choice.excluded {
                "excluded"
            } else {
                "unsupported"
            };
            host.finished(period, bay_host::FeatureOutcome::TranslationRule(outcome));
            return Outcome::Stopped;
        }
    }
    if status == "unsupported" {
        return Outcome::Unsupported {
            source,
            target: target.to_owned(),
        };
    }
    if !auto && status == "supported" {
        let answer = bay_platform::services::answer(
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
    let salt = cx.update(|cx| host.store(cx).now() as u64);
    let token = STATE.with_borrow_mut(|s| s.tabs.begin(tab, &source, target, salt));
    let mut job = Job {
        tab: tab.to_owned(),
        token,
        source,
        target: target.to_owned(),
        generation,
        started: Instant::now(),
        applied: false,
    };
    cx.update(|cx| cx.refresh_windows());
    if page(host, tab, "start", &[json!(job.token), json!(probe)], cx).await != Some(json!(true)) {
        STATE.with_borrow_mut(|s| s.tabs.ended(tab, &job.token));
        return Outcome::Failed {
            reason: "the page isn’t ready".to_owned(),
        };
    }
    loop {
        let result = drain(host, &mut job, true, cx).await;
        if result == Ok(true) {
            if job.applied {
                break;
            }
            // A page can start with no visible passages. Keep watching until
            // one was actually written before offering a rule or reporting it.
            cx.background_executor()
                .timer(Duration::from_millis(model::FOLLOW_MS))
                .await;
        } else {
            if current(tab, generation) {
                page(host, tab, "revert", &[], cx).await;
                STATE.with_borrow_mut(|s| s.tabs.ended(tab, &job.token));
            }
            return match result {
                Err(reason) => Outcome::Failed { reason },
                _ => Outcome::Stopped,
            };
        }
    }
    if !current(tab, generation) {
        return Outcome::Stopped;
    }
    STATE.with_borrow_mut(|s| {
        s.tabs.translated(tab, &job.token);
        if auto {
            s.decided.insert(tab.to_owned(), RuleDecision::Applied);
        }
    });
    if auto {
        host.finished(period, bay_host::FeatureOutcome::TranslationRule("applied"));
    }
    host.finished(period, bay_host::FeatureOutcome::Translated(true));
    cx.update(|cx| {
        hide_progress(
            STATE.with_borrow_mut(|s| s.progress.finish(tab, generation)),
            cx,
        );
        toast(
            host,
            tab,
            view::label("translation.translated").replace("{target}", &language_name(target)),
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
        if drain(host, &mut job, false, cx).await == Ok(true) {
            continue;
        }
        if ours(host, &job, cx).await {
            continue;
        }
        STATE.with_borrow_mut(|s| s.tabs.ended(tab, &job.token));
        cx.update(|cx| cx.refresh_windows());
        return Outcome::Stopped;
    }
}

pub fn dev(command: &Value, host: &Host, cx: &mut App) {
    let text = |k: &str| command.get(k).and_then(Value::as_str).unwrap_or_default();
    let tab = text("tab");
    match text("do") {
        "fixture" if std::env::var_os("BAY_BACKGROUND").is_some() => {
            request(host, tab, cx);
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
            let (host, tab) = (host.clone(), tab.to_owned());
            cx.spawn(async move |cx| {
                eprintln!(
                    "bay-dev translate page: {}",
                    page(&host, &tab, "sample", &[], cx)
                        .await
                        .unwrap_or_default()
                );
            })
            .detach();
        }
        "detect" => detect(host, tab, cx),
        "translate" => translate(
            host,
            tab,
            command
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or(&default_target()),
            cx,
        ),
        "revert" => revert(host, tab, false, cx),
        "always" => set_always(host, tab, cx),
        "never" => set_never(
            host,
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
