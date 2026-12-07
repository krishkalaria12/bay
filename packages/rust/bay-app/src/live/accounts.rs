//! Connecting and disconnecting accounts (activity/connections.ts, connectionService.ts): the check of what the person
//! entered, GitHub's device flow, Google's sign-in tab, and the secret kept in the secret store as the React app keeps
//! it. A disconnect moves the account's generation first, so an answer still on its way connects nothing.

use std::time::Duration;

use bay_live::connect::{self, Connected, Poll};
use bay_live::{LiveConfig, LiveError};
use gpui::{App, AsyncApp, ClipboardItem, Entity};
use serde_json::{Value, json};

use super::http::{self, EngineHttp};
use super::{now, with};
use crate::app::{Shell, update_store};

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
    pub fn describe(&self) -> Value {
        json!({ "id": self.id, "source": self.source, "userCode": self.user_code, "verificationUri": self.verification_uri, "expiresAt": self.expires_at, "tab": self.tab })
    }
}

/// What a connection says when it's done: nothing, or what went wrong.
pub type Done = Box<dyn FnOnce(Result<(), String>, &mut App)>;

const CANCELLED: &str = "Cancelled";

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
    connected: Connected,
    cx: &AsyncApp,
) -> Result<(), String> {
    let secret = connected.secret;
    let config = connected.config;
    let account = connected.account;
    let write = cx.update(|cx| {
        let current = with(|m| m.account_gen(source)) == Some(generation);
        current
            .then(|| super::queue_secret_write(source, Some(secret), cx))
            .flatten()
    });
    let Some(write) = write else {
        return Err(CANCELLED.to_owned());
    };
    if write.await != Ok(true) {
        return Err(format!("Couldn't write to {}", secret_store()));
    }
    cx.update(|cx| {
        let kept = with(|m| {
            if m.account_gen(source) != generation {
                return Err(CANCELLED.to_owned());
            }
            for (key, value) in config {
                set_config(&mut m.state.config, key, value);
            }
            m.state.set_account(source, Some(account));
            Ok(())
        })
        .unwrap_or_else(|| Err(CANCELLED.to_owned()));
        super::change(cx, |_| ());
        kept
    })
}

fn secret_store() -> &'static str {
    "the Keychain"
}

/// Connects a source with what the person entered (connectGithub, connectGitlab…): `fields` in the sheet's order.
pub fn connect(
    source: &str,
    fields: Vec<String>,
    cx: &mut App,
    done: impl FnOnce(Result<(), String>, &mut App) + 'static,
) {
    let Some((generation, endpoints)) = with(|m| (m.account_gen(source), m.endpoints.clone()))
    else {
        return done(Err("Live folders aren't running".into()), cx);
    };
    let source = source.to_owned();
    cx.spawn(async move |cx| {
        let http = EngineHttp::account(&source);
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
        let answer = match result {
            Ok(connected) => keep(&source, generation, connected, cx).await,
            Err(error) => Err(error.message),
        };
        cx.update(|cx| done(answer, cx));
    })
    .detach();
}

/// Disconnects an account: its generation moves, its sign-in ends, its secret goes, then its account.
pub fn disconnect(source: &str, cx: &mut App) {
    with(|m| {
        m.bump_account(source);
        if m.flow.as_ref().is_some_and(|f| f.source == source) {
            m.flow = None;
        }
        m.state.set_account(source, None);
    });
    if let Some(write) = super::queue_secret_write(source, None, cx) {
        let source = source.to_owned();
        cx.spawn(async move |_| {
            if write.await != Ok(true) {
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
pub fn cancel_flow(shell: &Entity<Shell>, source: &str, cx: &mut App) {
    let tab = with(|m| {
        let flow = m.flow.take_if(|f| f.source == source)?;
        flow.tab
    })
    .flatten();
    http::cancel_sign_in(source);
    if let Some(tab) = tab {
        update_store(shell, cx, |b| b.close_tab(&tab));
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
fn browser_window(shell: &Entity<Shell>, cx: &App) -> Option<String> {
    let b = &shell.read(cx).store;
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

fn open_tab(shell: &Entity<Shell>, url: &str, cx: &mut App) -> Option<String> {
    let window = browser_window(shell, cx)?;
    let mut tab = None;
    let url = url.to_owned();
    update_store(shell, cx, |b| {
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
pub fn start_device_flow(shell: &Entity<Shell>, client_id: &str, cx: &mut App, done: Done) {
    let client_id = client_id.trim().to_owned();
    let Some((generation, endpoints, id)) = with(|m| {
        m.state.config.github_client_id = client_id.clone();
        m.flow = None;
        m.next_id += 1;
        (m.account_gen("github"), m.endpoints.clone(), m.next_id)
    }) else {
        return done(Err("Live folders aren't running".into()), cx);
    };
    super::change(cx, |_| ());
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let http = EngineHttp::account("github");
        let code = match connect::device_code(&http, &endpoints, &client_id).await {
            Ok(code) => code,
            Err(error) => {
                cx.update(|cx| done(Err(error.message), cx));
                return;
            }
        };
        let started = now();
        let mock = endpoints.mock.is_some();
        cx.update(|cx| {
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
            open_tab(&shell, &code.verification_uri, cx);
            cx.refresh_windows();
        });
        let mut interval = code.interval.max(1);
        let expires = started + code.expires_in as i64 * 1000;
        let outcome: Result<(), String> = loop {
            if now() >= expires {
                break Err("The code expired".into());
            }
            cx.background_executor()
                .timer(Duration::from_secs(interval))
                .await;
            if !flow_current(id) {
                break Err(CANCELLED.into());
            }
            match connect::poll_device(&http, &endpoints, &client_id, &code, interval).await {
                Poll::Wait(pace) => interval = pace.unwrap_or(interval),
                Poll::Failed(error) => break Err(error.message),
                Poll::Token(token) => {
                    let connected = connect::connect_github(&http, &endpoints, &token, now()).await;
                    break match connected {
                        Ok(connected) => keep("github", generation, connected, cx).await,
                        Err(error) => Err(error.message),
                    };
                }
            }
        };
        end_flow(id);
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
    shell: &Entity<Shell>,
    client_id: &str,
    client_secret: &str,
    cx: &mut App,
    done: Done,
) {
    let (client_id, client_secret) = (client_id.trim().to_owned(), client_secret.trim().to_owned());
    cancel_flow(shell, "gdrive", cx);
    let Some((generation, endpoints, id)) = with(|m| {
        m.next_id += 1;
        (m.account_gen("gdrive"), m.endpoints.clone(), m.next_id)
    }) else {
        return done(Err("Live folders aren't running".into()), cx);
    };
    let verifier = connect::random(64);
    let state = connect::random(24);
    let url = connect::google_auth_url(&endpoints, &client_id, &verifier, &state);
    let Some(tab) = open_tab(shell, &url, cx) else {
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
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let code: Result<String, String> = loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            if !flow_current(id) {
                break Err(CANCELLED.into());
            }
            let url = cx.update(|cx| shell.read(cx).store.tabs.get(&tab).map(|t| t.url.clone()));
            let Some(url) = url else {
                break Err("Sign-in was cancelled".into());
            };
            if let Some(answer) = connect::read_redirect(&url, &state) {
                break answer.map_err(|e| e.message);
            }
        };
        end_flow(id);
        cx.update(|cx| {
            if shell.read(cx).store.tabs.contains_key(&tab) {
                update_store(&shell, cx, |b| b.close_tab(&tab));
            }
        });
        let outcome = match code {
            Err(error) => Err(error),
            Ok(code) => {
                let http = EngineHttp::account("gdrive");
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
                    Ok(connected) => keep("gdrive", generation, connected, cx).await,
                    Err(error) => Err(error.message),
                }
            }
        };
        cx.update(|cx| done(outcome, cx));
    })
    .detach();
}

/// A cancellation the person asked for says nothing.
pub fn is_cancelled(message: &str) -> bool {
    message == CANCELLED
}
