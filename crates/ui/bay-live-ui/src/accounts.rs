//! Connecting and disconnecting accounts (activity/connections.ts, connectionService.ts): the check of what the person
//! entered, GitHub's device flow, Google's sign-in tab, and the secret kept in the secret store as the React app keeps
//! it. A disconnect moves the account's generation first, so an answer still on its way connects nothing.

use std::time::Duration;

use bay_live::connect::{self, Connected, Poll};
use bay_live::{LiveConfig, LiveError};
use gpui::{App, AsyncApp, ClipboardItem};
#[cfg(feature = "harness")]
use serde_json::{Value, json};

use super::connection::{Attempt, SecretCommit, prepare_secret};
use super::http::{self, EngineHttp};
use super::{now, with};
use crate::Host;
use bay_host::HostExt;

/// The sign-in an account is having: GitHub's code to type in, or Google's tab.
#[derive(Clone, Debug)]
pub struct Flow {
    pub id: u64,
    pub source: String,
    pub user_code: Option<String>,
    pub verification_uri: Option<String>,
    pub expires_at: i64,
    pub tab: Option<String>,
}

impl Flow {
    #[cfg(feature = "harness")]
    pub fn describe(&self) -> Value {
        json!({ "id": self.id, "source": self.source, "userCode": self.user_code, "verificationUri": self.verification_uri, "expiresAt": self.expires_at, "tab": self.tab })
    }
}

/// What a connection says when it's done: nothing, or what went wrong.
pub type Done = Box<dyn FnOnce(Result<(), String>, &mut App)>;

const CANCELLED: &str = "Canceled";

fn set_config(config: &mut LiveConfig, key: &str, value: String) {
    match key {
        "githubClientId" => config.github_client_id = value,
        "bitbucketUser" => config.bitbucket_user = value,
        "gitlabSite" => config.gitlab_site = value,
        "confluenceSite" => config.confluence_site = value,
        "confluenceEmail" => config.confluence_email = value,
        "googleClientId" => config.google_client_id = value,
        _ => {}
    }
}

/// Keeps what a connection gave back, unless the account was disconnected meanwhile.
async fn keep(
    source: &str,
    generation: u64,
    attempt: &Attempt,
    connected: Connected,
    cx: &AsyncApp,
) -> Result<(), String> {
    let secret = connected.secret;
    let config = connected.config;
    let account = connected.account;
    let (prepared, ready) = futures::channel::oneshot::channel();
    let (decide, decision) = std::sync::mpsc::channel();
    let write = cx.update(|cx| {
        let (secrets, account, queue) = with(|m| {
            (m.account_gen(source) == generation && attempt.active() && m.load_error.is_none())
                .then(|| {
                    (
                        m.secrets.clone(),
                        m.endpoints.secret_account(source),
                        m.secret_jobs.clone(),
                    )
                })
        })
        .flatten()?;
        let attempt = attempt.clone();
        Some(queue.run(cx.background_executor(), move || {
            prepare_secret(
                &attempt,
                &secret,
                || secrets.try_account(&account).map_err(|_| ()),
                |value| secrets.set_account(&account, value),
                || prepared.send(()).is_ok(),
                decision,
            )
        }))
    });
    let Some(write) = write else {
        return Err(CANCELLED.to_owned());
    };
    if ready.await.is_err() {
        return match write.await {
            Ok(SecretCommit::Cancelled) => Err(CANCELLED.to_owned()),
            _ => Err(format!("Couldn’t write to {}", secret_store())),
        };
    }
    let kept = cx.update(|cx| {
        let kept = with(|m| {
            if m.account_gen(source) != generation || m.load_error.is_some() || !attempt.active() {
                return Err(CANCELLED.to_owned());
            }
            let mut next = m.state.clone();
            for (key, value) in config {
                set_config(&mut next.config, key, value);
            }
            next.set_account(source, Some(account));
            super::save_state(&next)?;
            if !attempt.commit() {
                return Err(CANCELLED.to_owned());
            }
            m.state = next;
            m.dirty_since = None;
            m.blocked_secrets.remove(source);
            m.bump_account(source);
            Ok(())
        })
        .unwrap_or_else(|| Err(CANCELLED.to_owned()));
        if kept.is_ok() {
            super::cancel_source_refreshes(source);
            http::cancel_source(source);
            cx.refresh_windows();
        }
        let _ = decide.send(kept.is_ok());
        kept
    });
    match write.await {
        Ok(SecretCommit::Committed | SecretCommit::Cancelled) => kept,
        Ok(SecretCommit::RollbackFailed) => {
            let blocked = with(|m| {
                if m.account_gen(source) != generation {
                    return false;
                }
                m.blocked_secrets.insert(source.to_owned());
                m.bump_account(source);
                true
            });
            if blocked == Some(true) {
                super::cancel_source_refreshes(source);
                http::cancel_source(source);
            }
            Err(format!(
                "Couldn’t restore the previous secret in {}",
                secret_store()
            ))
        }
        _ => Err(CANCELLED.to_owned()),
    }
}

fn begin(source: &str) -> Option<(u64, bay_live::net::Endpoints, Attempt)> {
    http::cancel_sign_in(source);
    with(|m| {
        if m.load_error.is_some() {
            return None;
        }
        if let Some(old) = m.connections.remove(source) {
            old.cancel();
        }
        let attempt = Attempt::default();
        m.connections.insert(source.to_owned(), attempt.clone());
        Some((m.account_gen(source), m.endpoints.clone(), attempt))
    })
    .flatten()
}

fn finish(source: &str, attempt: &Attempt) {
    with(|m| {
        if m.connections
            .get(source)
            .is_some_and(|current| current.same(attempt))
        {
            m.connections.remove(source);
        }
    });
}

const fn secret_store() -> &'static str {
    if cfg!(target_os = "macos") {
        "the Keychain"
    } else if cfg!(target_os = "windows") {
        "Credential Manager"
    } else {
        "the keyring"
    }
}

/// Connects a source with what the person entered (connectGithub, connectGitlab…): `fields` in the sheet's order.
pub fn connect(
    source: &str,
    fields: Vec<String>,
    cx: &mut App,
    done: impl FnOnce(Result<(), String>, &mut App) + 'static,
) {
    let Some((generation, endpoints, attempt)) = begin(source) else {
        return done(Err("Live folders aren’t running".into()), cx);
    };
    let source = source.to_owned();
    cx.spawn(async move |cx| {
        let http = EngineHttp::account(&source, &attempt);
        let f = |i: usize| fields.get(i).map_or("", String::as_str);
        let at = now();
        let result: Result<Connected, LiveError> = match source.as_str() {
            "github" => connect::connect_github(&http, &endpoints, f(0), at).await,
            "gitlab" => connect::connect_gitlab(&http, &endpoints, f(0), f(1), at).await,
            "bitbucket" => connect::connect_bitbucket(&http, &endpoints, f(0), f(1), at).await,
            "notion" => connect::connect_notion(&http, &endpoints, f(0), at).await,
            "confluence" => {
                connect::connect_confluence(&http, &endpoints, f(0), f(1), f(2), at).await
            }
            _ => Err(LiveError::other("Sign in with Google in its own sheet")),
        };
        let answer = if !attempt.active() {
            Err(CANCELLED.to_owned())
        } else {
            match result {
                Ok(connected) => keep(&source, generation, &attempt, connected, cx).await,
                Err(error) => Err(error.message),
            }
        };
        finish(&source, &attempt);
        cx.update(|cx| done(answer, cx));
    })
    .detach();
}

/// Disconnects an account: its generation moves, its sign-in ends, its secret goes, then its account.
pub fn disconnect(source: &str, cx: &mut App) {
    with(|m| {
        m.bump_account(source);
        if let Some(attempt) = m.connections.remove(source) {
            attempt.cancel();
        }
        if m.flow.as_ref().is_some_and(|f| f.source == source) {
            m.flow = None;
        }
        m.state.set_account(source, None);
    });
    if let Some(deletion) = super::queue_secret_delete(source, cx) {
        let source = source.to_owned();
        cx.spawn(async move |_| {
            if deletion.await != Ok(true) {
                eprintln!(
                    "bay: couldn't reach {} to remove {source}'s secret",
                    secret_store()
                );
            }
        })
        .detach();
    }
    super::cancel_source_refreshes(source);
    http::cancel_source(source);
    super::change(cx, |_| ());
}

/// Ends the sign-in a source is having (cancelFlow): its wait stops, and a Google tab closes.
pub fn cancel_flow(host: &Host, source: &str, cx: &mut App) {
    let tab = with(|m| {
        if let Some(attempt) = m.connections.remove(source) {
            attempt.cancel();
        }
        let flow = m.flow.take_if(|f| f.source == source)?;
        flow.tab
    })
    .flatten();
    http::cancel_sign_in(source);
    if let Some(tab) = tab {
        host.edit(cx, |b| b.close_tab(&tab));
    }
    cx.refresh_windows();
}

fn flow_current(id: u64) -> bool {
    with(|m| m.flow.as_ref().is_some_and(|f| f.id == id)) == Some(true)
}

fn end_flow(id: u64) {
    with(|m| {
        if m.flow.as_ref().is_some_and(|f| f.id == id) {
            m.flow = None;
        }
    });
}

/// The window a sign-in's page opens in: the most recent one that isn't private.
fn browser_window(host: &Host, cx: &App) -> Option<String> {
    let b = host.store(cx);
    b.ui.focus_order
        .iter()
        .chain(b.window_order.iter())
        .find(|id| {
            b.windows
                .get(*id)
                .is_some_and(|w| !w.incognito && !w.is_small())
        })
        .cloned()
}

fn open_tab(host: &Host, url: &str, cx: &mut App) -> Option<String> {
    let window = browser_window(host, cx)?;
    let mut tab = None;
    let url = url.to_owned();
    host.edit(cx, |b| {
        tab = b.new_tab(
            &window,
            bay_state::store::NewTab {
                url: Some(url),
                ..Default::default()
            },
        );
    });
    tab
}

/// GitHub's device flow (startGithubDeviceFlow): the code, on the clipboard and in the sheet, GitHub's page in a tab,
/// and the poll until GitHub says yes, no, or the code is too old. A test instance's (the mock's) code stays off the
/// clipboard.
pub fn start_device_flow(host: &Host, client_id: &str, cx: &mut App, done: Done) {
    let client_id = client_id.trim().to_owned();
    cancel_flow(host, "github", cx);
    let Some((generation, endpoints, attempt)) = begin("github") else {
        return done(Err("Live folders aren’t available for saving".into()), cx);
    };
    let Some(id) = with(|m| {
        m.state.config.github_client_id = client_id.clone();
        m.next_id += 1;
        m.next_id
    }) else {
        return done(Err("Live folders aren’t running".into()), cx);
    };
    super::change(cx, |_| ());
    let host = host.clone();
    cx.spawn(async move |cx| {
        let http = EngineHttp::account("github", &attempt);
        let code = match connect::device_code(&http, &endpoints, &client_id).await {
            Ok(code) => code,
            Err(error) => {
                finish("github", &attempt);
                let error = if attempt.active() {
                    error.message
                } else {
                    CANCELLED.to_owned()
                };
                cx.update(|cx| done(Err(error), cx));
                return;
            }
        };
        let started = now();
        let mock = endpoints.mock.is_some();
        let begun = cx.update(|cx| {
            if !attempt.active() || with(|m| m.account_gen("github")) != Some(generation) {
                return false;
            }
            with(|m| {
                m.flow = Some(Flow {
                    id,
                    source: "github".into(),
                    user_code: Some(code.user_code.clone()),
                    verification_uri: Some(code.verification_uri.clone()),
                    expires_at: started + code.expires_in as i64 * 1000,
                    tab: None,
                })
            });
            if !mock {
                cx.write_to_clipboard(ClipboardItem::new_string(code.user_code.clone()));
            }
            open_tab(&host, &code.verification_uri, cx);
            cx.refresh_windows();
            true
        });
        if !begun {
            finish("github", &attempt);
            cx.update(|cx| done(Err(CANCELLED.into()), cx));
            return;
        }
        let mut interval = code.interval.max(1);
        let expires = started + code.expires_in as i64 * 1000;
        let outcome: Result<(), String> = loop {
            if now() >= expires {
                break Err("The code expired".into());
            }
            cx.background_executor()
                .timer(Duration::from_secs(interval))
                .await;
            if !attempt.active() || !flow_current(id) {
                break Err(CANCELLED.into());
            }
            match connect::poll_device(&http, &endpoints, &client_id, &code, interval).await {
                Poll::Wait(pace) => interval = pace.unwrap_or(interval),
                Poll::Failed(error) => {
                    break Err(if attempt.active() {
                        error.message
                    } else {
                        CANCELLED.to_owned()
                    });
                }
                Poll::Token(token) => {
                    let connected = connect::connect_github(&http, &endpoints, &token, now()).await;
                    break match connected {
                        Ok(connected) => keep("github", generation, &attempt, connected, cx).await,
                        Err(error) => Err(error.message),
                    };
                }
            }
        };
        end_flow(id);
        finish("github", &attempt);
        cx.update(|cx| {
            cx.refresh_windows();
            done(outcome, cx);
        });
    })
    .detach();
}

/// Signs in with Google (signInWithGoogle): its consent page in a tab, the code its redirect carries, the tokens.
/// The tab closing ends the sign-in.
pub fn sign_in_with_google(
    host: &Host,
    client_id: &str,
    client_secret: &str,
    cx: &mut App,
    done: Done,
) {
    let (client_id, client_secret) = (client_id.trim().to_owned(), client_secret.trim().to_owned());
    cancel_flow(host, "gdrive", cx);
    let Some((generation, endpoints, attempt)) = begin("gdrive") else {
        return done(Err("Live folders aren’t available for saving".into()), cx);
    };
    let Some(id) = with(|m| {
        m.next_id += 1;
        m.next_id
    }) else {
        return done(Err("Live folders aren’t running".into()), cx);
    };
    let verifier = connect::random(64);
    let state = connect::random(24);
    let url = connect::google_auth_url(&endpoints, &client_id, &verifier, &state);
    let Some(tab) = open_tab(host, &url, cx) else {
        finish("gdrive", &attempt);
        return done(Err("Open a browser window first".into()), cx);
    };
    with(|m| {
        m.flow = Some(Flow {
            id,
            source: "gdrive".into(),
            user_code: None,
            verification_uri: None,
            expires_at: 0,
            tab: Some(tab.clone()),
        })
    });
    let host = host.clone();
    cx.spawn(async move |cx| {
        let code: Result<String, String> = loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            if !attempt.active() || !flow_current(id) {
                break Err(CANCELLED.into());
            }
            let url = cx.update(|cx| host.store(cx).tabs.get(&tab).map(|t| t.url.clone()));
            let Some(url) = url else {
                break Err("Sign-in was canceled".into());
            };
            if let Some(answer) = connect::read_redirect(&url, &state) {
                break answer.map_err(|e| e.message);
            }
        };
        end_flow(id);
        cx.update(|cx| {
            if host.store(cx).tabs.contains_key(&tab) {
                host.edit(cx, |b| b.close_tab(&tab));
            }
        });
        let outcome = match code {
            Err(error) => Err(error),
            Ok(code) => {
                let http = EngineHttp::account("gdrive", &attempt);
                match connect::connect_google(
                    &http,
                    &endpoints,
                    &client_id,
                    &client_secret,
                    &code,
                    &verifier,
                    now(),
                )
                .await
                {
                    Ok(connected) => keep("gdrive", generation, &attempt, connected, cx).await,
                    Err(error) => Err(error.message),
                }
            }
        };
        finish("gdrive", &attempt);
        cx.update(|cx| done(outcome, cx));
    })
    .detach();
}

/// A cancellation the person asked for says nothing.
pub fn is_cancelled(message: &str) -> bool {
    message == CANCELLED
}
