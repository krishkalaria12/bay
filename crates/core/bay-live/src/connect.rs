//! Connecting accounts (activity/connectionService.ts): each service's check of what the person entered, GitHub's
//! device flow, Google's sign-in and its token's refresh.

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::github::{VIEWER_QUERY, body, github_answer};
use crate::gitlab::gitlab_base;
use crate::net::{
    Endpoints, Http, Request, basic, form, notion_headers, opt_text, ptr_str, request, text,
};
use crate::types::{LiveAccount, LiveError, LiveErrorKind};

pub const GOOGLE_REDIRECT: &str = "http://127.0.0.1:53682/bay-oauth";
pub const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/drive.metadata.readonly";

/// What a connection gives back: the secret to keep, the account, and the settings it changes (config's fields).
#[derive(Clone, Debug, PartialEq)]
pub struct Connected {
    pub secret: String,
    pub account: LiveAccount,
    pub config: Vec<(&'static str, String)>,
}

fn account(login: String, name: Option<String>, avatar: Option<String>, now: i64) -> LiveAccount {
    LiveAccount {
        login,
        name,
        avatar,
        connected_at: now,
    }
}

async fn post_form(
    http: &dyn Http,
    url: String,
    fields: &[(&str, &str)],
) -> Result<Value, LiveError> {
    let req = Request::post(url, form(fields))
        .header("Content-Type", "application/x-www-form-urlencoded");
    request(http, req).await
}

/// GitHub with a token the person pasted (connectGithub).
pub async fn connect_github(
    http: &dyn Http,
    ep: &Endpoints,
    token: &str,
    now: i64,
) -> Result<Connected, LiveError> {
    let secret = token.trim().to_owned();
    let req = Request::post(ep.github_graphql(), body(VIEWER_QUERY, json!({})))
        .header("Authorization", format!("Bearer {secret}"))
        .header("Content-Type", "application/json");
    let answer = github_answer(request(http, req).await?)?;
    let viewer = answer
        .pointer("/data/viewer")
        .filter(|v| v.is_object())
        .ok_or_else(|| {
            LiveError::new(LiveErrorKind::SignedOut, "GitHub didn't accept the token")
        })?;
    Ok(Connected {
        secret,
        account: account(
            text(viewer, "login"),
            opt_text(viewer, "name"),
            opt_text(viewer, "avatarUrl"),
            now,
        ),
        config: Vec::new(),
    })
}

/// Bitbucket with the person's name and an API token (connectBitbucket).
pub async fn connect_bitbucket(
    http: &dyn Http,
    ep: &Endpoints,
    user: &str,
    token: &str,
    now: i64,
) -> Result<Connected, LiveError> {
    let (user, token) = (user.trim(), token.trim());
    let me = request(
        http,
        Request::get(format!("{}/user", ep.bitbucket()))
            .header("Authorization", basic(user, token)),
    )
    .await?;
    Ok(Connected {
        secret: token.to_owned(),
        account: account(
            text(&me, "account_id"),
            opt_text(&me, "display_name"),
            ptr_str(&me, "/links/avatar/href").map(str::to_owned),
            now,
        ),
        config: vec![("bitbucketUser", user.to_owned())],
    })
}

/// GitLab (gitlab.com or a self-managed site) with a personal access token (connectGitlab).
pub async fn connect_gitlab(
    http: &dyn Http,
    ep: &Endpoints,
    site: &str,
    token: &str,
    now: i64,
) -> Result<Connected, LiveError> {
    let base = gitlab_base(site).ok_or_else(|| {
        LiveError::new(
            LiveErrorKind::NotConfigured,
            "Enter the GitLab site's https address",
        )
    })?;
    let token = token.trim();
    let me = request(
        http,
        Request::get(format!("{}/user", ep.gitlab(&base))).header("PRIVATE-TOKEN", token),
    )
    .await?;
    Ok(Connected {
        secret: token.to_owned(),
        account: account(
            text(&me, "username"),
            opt_text(&me, "name"),
            opt_text(&me, "avatar_url"),
            now,
        ),
        config: vec![("gitlabSite", base)],
    })
}

/// Notion with an integration secret (connectNotion).
pub async fn connect_notion(
    http: &dyn Http,
    ep: &Endpoints,
    token: &str,
    now: i64,
) -> Result<Connected, LiveError> {
    let token = token.trim();
    let me = request(
        http,
        notion_headers(Request::get(format!("{}/users/me", ep.notion())), token),
    )
    .await?;
    let workspace = ptr_str(&me, "/bot/workspace_name").map(str::to_owned);
    let login = workspace
        .clone()
        .or_else(|| opt_text(&me, "name"))
        .unwrap_or_else(|| "Notion".into());
    Ok(Connected {
        secret: token.to_owned(),
        account: account(login, workspace, None, now),
        config: Vec::new(),
    })
}

/// A Confluence site as typed, as its address (no trailing slash, https when it has no scheme).
pub fn confluence_base(site: &str) -> String {
    let site = site.trim().trim_end_matches('/');
    let lower = site.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        site.to_owned()
    } else {
        format!("https://{site}")
    }
}

/// Confluence with a site, an email and an API token (connectConfluence).
pub async fn connect_confluence(
    http: &dyn Http,
    ep: &Endpoints,
    site: &str,
    email: &str,
    token: &str,
    now: i64,
) -> Result<Connected, LiveError> {
    let base = confluence_base(site);
    let (email, token) = (email.trim(), token.trim());
    let url = format!("{}/wiki/rest/api/user/current", ep.confluence(&base));
    let me = request(
        http,
        Request::get(url).header("Authorization", basic(email, token)),
    )
    .await?;
    Ok(Connected {
        secret: token.to_owned(),
        account: account(
            text(&me, "accountId"),
            opt_text(&me, "displayName"),
            None,
            now,
        ),
        config: vec![
            ("confluenceSite", base),
            ("confluenceEmail", email.to_owned()),
        ],
    })
}

// MARK: GitHub's device flow

/// The code the person types in on GitHub, and the poll's pace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

pub async fn device_code(
    http: &dyn Http,
    ep: &Endpoints,
    client_id: &str,
) -> Result<DeviceCode, LiveError> {
    let json = post_form(
        http,
        format!("{}/login/device/code", ep.github_web()),
        &[("client_id", client_id), ("scope", "repo read:org")],
    )
    .await?;
    Ok(serde_json::from_value(json).unwrap_or_default())
}

/// One poll's answer: the token, keep waiting (at a new pace when GitHub asks for a slower one), or the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Poll {
    Token(String),
    Wait(Option<u64>),
    Failed(LiveError),
}

/// What a poll's answer means (pollDevice). `interval`: the pace now, in seconds.
pub fn read_poll(json: &Value, interval: u64) -> Poll {
    if let Some(token) = opt_text(json, "access_token") {
        return Poll::Token(token);
    }
    match json["error"].as_str() {
        Some("slow_down") => Poll::Wait(Some(json["interval"].as_u64().unwrap_or(interval + 5))),
        None | Some("authorization_pending") => Poll::Wait(None),
        Some(err) => Poll::Failed(LiveError::new(
            LiveErrorKind::SignedOut,
            if err == "access_denied" {
                "Access was denied"
            } else {
                err
            },
        )),
    }
}

pub async fn poll_device(
    http: &dyn Http,
    ep: &Endpoints,
    client_id: &str,
    code: &DeviceCode,
    interval: u64,
) -> Poll {
    let res = post_form(
        http,
        format!("{}/login/oauth/access_token", ep.github_web()),
        &[
            ("client_id", client_id),
            ("device_code", &code.device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )
    .await;
    match res {
        Ok(json) => read_poll(&json, interval),
        Err(error) => Poll::Failed(error),
    }
}

// MARK: Google

const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

/// A state or a verifier: characters a URL carries as they are.
pub fn random(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    bytes
        .iter()
        .map(|b| CHARS[*b as usize % CHARS.len()] as char)
        .collect()
}

/// Google's consent page for this request.
pub fn google_auth_url(ep: &Endpoints, client_id: &str, verifier: &str, state: &str) -> String {
    format!(
        "{}?{}",
        ep.google_auth(),
        form(&[
            ("client_id", client_id.trim()),
            ("redirect_uri", GOOGLE_REDIRECT),
            ("response_type", "code"),
            ("scope", GOOGLE_SCOPE),
            ("code_challenge", verifier),
            ("code_challenge_method", "plain"),
            ("state", state),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ])
    )
}

fn decode_form(text: &str) -> String {
    percent_decode_str(&text.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

/// A redirect's query: what the provider sent back (query).
pub fn query_param(url: &str, name: &str) -> Option<String> {
    let search = url.split('#').next()?.split_once('?')?.1;
    search.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (decode_form(k) == name).then(|| decode_form(v))
    })
}

/// What the sign-in tab's address means: not there yet, the code, or why it ended.
pub fn read_redirect(url: &str, state: &str) -> Option<Result<String, LiveError>> {
    if !url.starts_with(GOOGLE_REDIRECT) {
        return None;
    }
    if query_param(url, "state").as_deref() != Some(state) {
        return Some(Err(LiveError::other("Sign-in didn't match this request")));
    }
    Some(query_param(url, "code").ok_or_else(|| {
        LiveError::new(
            LiveErrorKind::SignedOut,
            query_param(url, "error").unwrap_or_else(|| "Google didn't grant access".into()),
        )
    }))
}

#[derive(Serialize, Deserialize)]
struct GoogleTokens {
    access_token: String,
    refresh_token: String,
    expires_at: f64,
    client_secret: String,
}

fn google_secret(access: &str, refresh: &str, expires_at: i64, client_secret: &str) -> String {
    json!({ "access_token": access, "refresh_token": refresh, "expires_at": expires_at, "client_secret": client_secret })
        .to_string()
}

/// The code the redirect carried, exchanged for tokens; then who signed in (connectGoogle).
pub async fn connect_google(
    http: &dyn Http,
    ep: &Endpoints,
    client_id: &str,
    client_secret: &str,
    code: &str,
    verifier: &str,
    now: i64,
) -> Result<Connected, LiveError> {
    let json = post_form(
        http,
        ep.google_token(),
        &[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", code),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", GOOGLE_REDIRECT),
        ],
    )
    .await?;
    let refresh = opt_text(&json, "refresh_token").ok_or_else(|| {
        LiveError::new(
            LiveErrorKind::SignedOut,
            "Google didn't return a refresh token",
        )
    })?;
    let access = text(&json, "access_token");
    let expires = json["expires_in"].as_i64().unwrap_or(0);
    let about = request(
        http,
        Request::get(format!("{}/about?fields=user", ep.drive()))
            .header("Authorization", format!("Bearer {access}")),
    )
    .await
    .ok();
    let u = |k| {
        about
            .as_ref()
            .and_then(|a| ptr_str(a, k))
            .map(str::to_owned)
    };
    Ok(Connected {
        secret: google_secret(&access, &refresh, now + expires * 1000, client_secret),
        account: account(
            u("/user/emailAddress").unwrap_or_else(|| "Google Drive".into()),
            u("/user/displayName"),
            u("/user/photoLink"),
            now,
        ),
        config: vec![("googleClientId", client_id.to_owned())],
    })
}

/// Google Drive's access token from the kept tokens, refreshed when it's due (token).
pub async fn google_token(
    http: &dyn Http,
    ep: &Endpoints,
    stored: &str,
    client_id: &str,
    now: i64,
) -> Result<(String, Option<String>), LiveError> {
    let tokens: GoogleTokens = serde_json::from_str(stored).map_err(|_| {
        LiveError::new(LiveErrorKind::SignedOut, "The stored sign-in is not usable")
    })?;
    if tokens.expires_at as i64 > now + 60_000 {
        return Ok((tokens.access_token, None));
    }
    let json = post_form(
        http,
        ep.google_token(),
        &[
            ("client_id", client_id),
            ("client_secret", &tokens.client_secret),
            ("refresh_token", &tokens.refresh_token),
            ("grant_type", "refresh_token"),
        ],
    )
    .await?;
    let fresh = text(&json, "access_token");
    let expires = json["expires_in"].as_i64().unwrap_or(0);
    let kept = google_secret(
        &fresh,
        &tokens.refresh_token,
        now + expires * 1000,
        &tokens.client_secret,
    );
    Ok((fresh, Some(kept)))
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;

    use super::*;
    use crate::sources::tests::Mock;

    fn mock() -> Endpoints {
        Endpoints::with_mock(Some("http://127.0.0.1:9411"))
    }

    #[test]
    fn github_accepts_a_token_it_knows() {
        let http = Mock::new();
        let ok = block_on(connect_github(&http, &mock(), " mock-token ", 5)).unwrap();
        assert_eq!(ok.secret, "mock-token");
        assert_eq!(
            (ok.account.login.as_str(), ok.account.name.as_deref()),
            ("octo-dev", Some("Octo Dev"))
        );
        let refused = block_on(connect_github(&http, &mock(), "nope", 5)).unwrap_err();
        assert_eq!(refused.kind, LiveErrorKind::SignedOut);
    }

    #[test]
    fn the_others_check_what_the_person_entered() {
        let http = Mock::new();
        let notion = block_on(connect_notion(&http, &mock(), "mock-notion", 0)).unwrap();
        assert_eq!(
            (
                notion.account.login.as_str(),
                notion.account.name.as_deref()
            ),
            ("Acme", Some("Acme"))
        );
        let gitlab = block_on(connect_gitlab(
            &http,
            &mock(),
            "gitlab.com",
            "glpat-mock",
            0,
        ))
        .unwrap();
        assert_eq!(
            gitlab.config,
            [("gitlabSite", "https://gitlab.com".to_owned())]
        );
        assert_eq!(gitlab.account.login, "octo");
        let bad_site = block_on(connect_gitlab(&http, &mock(), "http://x", "t", 0)).unwrap_err();
        assert_eq!(bad_site.message, "Enter the GitLab site's https address");
        let confluence = block_on(connect_confluence(
            &http,
            &mock(),
            "acme.atlassian.net/",
            "me@acme.com",
            "t",
            0,
        ))
        .unwrap();
        assert_eq!(
            confluence.config[0],
            ("confluenceSite", "https://acme.atlassian.net".to_owned())
        );
        assert_eq!(confluence.account.name.as_deref(), Some("Octo Dev"));
    }

    #[test]
    fn the_device_polls_answers() {
        assert_eq!(
            read_poll(&json!({ "access_token": "t" }), 5),
            Poll::Token("t".into())
        );
        assert_eq!(
            read_poll(&json!({ "error": "authorization_pending" }), 5),
            Poll::Wait(None)
        );
        assert_eq!(
            read_poll(&json!({ "error": "slow_down" }), 5),
            Poll::Wait(Some(10))
        );
        assert_eq!(
            read_poll(&json!({ "error": "slow_down", "interval": 7 }), 5),
            Poll::Wait(Some(7))
        );
        let Poll::Failed(denied) = read_poll(&json!({ "error": "access_denied" }), 5) else {
            panic!("denied ends it");
        };
        assert_eq!(denied.message, "Access was denied");
    }

    #[test]
    fn googles_redirect_carries_the_code_for_this_request() {
        let url = google_auth_url(&mock(), " id ", "v", "s1");
        assert!(url.starts_with("http://127.0.0.1:9411/google/auth?client_id=id&redirect_uri=http%3A%2F%2F127.0.0.1%3A53682%2Fbay-oauth"));
        assert_eq!(read_redirect("https://accounts.google.com/x", "s1"), None);
        assert_eq!(
            read_redirect(&format!("{GOOGLE_REDIRECT}?code=a%2Fb&state=s1"), "s1"),
            Some(Ok("a/b".into()))
        );
        assert_eq!(
            read_redirect(&format!("{GOOGLE_REDIRECT}?code=c&state=other"), "s1")
                .unwrap()
                .unwrap_err()
                .message,
            "Sign-in didn't match this request"
        );
        assert_eq!(
            read_redirect(
                &format!("{GOOGLE_REDIRECT}?error=access_denied&state=s1"),
                "s1"
            )
            .unwrap()
            .unwrap_err()
            .message,
            "access_denied"
        );
        assert_eq!(random(24).len(), 24);
        assert_ne!(random(24), random(24));
    }

    #[test]
    fn googles_token_is_refreshed_only_when_due() {
        let http = Mock::new();
        let stored = google_secret("a", "r", 1_000_000, "s");
        assert_eq!(
            block_on(google_token(&http, &mock(), &stored, "id", 0)).unwrap(),
            ("a".into(), None)
        );
        assert!(http.asked.borrow().is_empty());
        assert_eq!(
            block_on(google_token(&http, &mock(), "junk", "id", 0))
                .unwrap_err()
                .kind,
            LiveErrorKind::SignedOut
        );
    }

    #[test]
    fn seeded_device_polling_preserves_server_tokens_and_slows_default_retries() {
        const SEED: u64 = 0x9011_2026_1208;
        let mut state = SEED;
        for case in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let interval = state % 3600;
            assert_eq!(
                read_poll(&serde_json::json!({"error": "slow_down"}), interval),
                Poll::Wait(Some(interval + 5)),
                "seed={SEED:#x} case={case}"
            );
            assert_eq!(
                read_poll(
                    &serde_json::json!({"error": "authorization_pending"}),
                    interval
                ),
                Poll::Wait(None),
                "seed={SEED:#x} case={case}"
            );
            let token = format!("token-{state:x}");
            assert_eq!(
                read_poll(&serde_json::json!({"access_token": token}), interval),
                Poll::Token(token),
                "seed={SEED:#x} case={case}"
            );
        }
    }
}
