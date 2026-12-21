//! Requests to the services (activity/net.ts): where they go (the services, or a local mock in tests), what an answer
//! means, and the encodings they need.

use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::future::LocalBoxFuture;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use crate::types::{LiveError, LiveErrorKind};

/// `encodeURIComponent` unreserved set: ASCII alphanumerics plus `- _ . ! ~ * ' ( )`.
const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

/// A request to a service (ProviderRequest).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: "GET".into(),
            headers: Vec::new(),
            body: None,
        }
    }

    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            body: Some(body.into()),
            method: "POST".into(),
            ..Self::get(url)
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A service's answer: its status, its headers (names in lower case) and its body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl Response {
    pub fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            headers: BTreeMap::new(),
            body: body.to_string(),
        }
    }
}

/// How requests leave the app. `Err` is a request that got no answer at all.
pub trait Http {
    fn send(&self, request: Request) -> LocalBoxFuture<'_, Result<Response, ()>>;
}

/// What an answer means (request): its JSON, or the failure the person sees.
pub fn answer(response: Result<Response, ()>) -> Result<Value, LiveError> {
    let Ok(res) = response else {
        return Err(LiveError::new(LiveErrorKind::Network, "Couldn't connect"));
    };
    let hdr = |name: &str| res.headers.get(name).map(String::as_str);
    if res.status == 401 {
        return Err(LiveError::new(LiveErrorKind::SignedOut, "Signed out"));
    }
    if res.status == 403 && hdr("x-github-sso").is_some() {
        return Err(LiveError::new(LiveErrorKind::Sso, "Needs Single Sign-On"));
    }
    if res.status == 429 || (res.status == 403 && hdr("x-ratelimit-remaining") == Some("0")) {
        return Err(LiveError::new(
            LiveErrorKind::RateLimited,
            "Rate Limit Exceeded",
        ));
    }
    if !(200..300).contains(&res.status) {
        let text: String = res.body.chars().take(200).collect();
        let kind = if res.status == 403 {
            LiveErrorKind::SignedOut
        } else {
            LiveErrorKind::Other
        };
        return Err(LiveError::new(
            kind,
            format!("{} {text}", res.status).trim(),
        ));
    }
    serde_json::from_str(&res.body).map_err(|_| LiveError::other("The answer wasn't readable"))
}

/// Sends the request and reads its answer as JSON (request, with `Accept: application/json`).
pub async fn request(http: &dyn Http, request: Request) -> Result<Value, LiveError> {
    let req = if request.header_value("Accept").is_none() {
        request.header("Accept", "application/json")
    } else {
        request
    };
    answer(http.send(req).await)
}

/// A value as a URL's query carries it (encodeURIComponent).
pub fn encode_component(text: &str) -> String {
    utf8_percent_encode(text, URI_COMPONENT).to_string()
}

/// Fields as a form body (form).
pub fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn base64(text: &str) -> String {
    STANDARD.encode(text)
}

/// Basic authorization (basic).
pub fn basic(user: &str, secret: &str) -> String {
    format!("Basic {}", base64(&format!("{user}:{secret}")))
}

/// Notion's headers (notionHeaders).
pub fn notion_headers(request: Request, token: &str) -> Request {
    request
        .header("Authorization", format!("Bearer {token}"))
        .header("Notion-Version", "2022-06-28")
        .header("Content-Type", "application/json")
}

/// Where requests go (endpoints): the services, or a local mock (`BAY_LIVE_MOCK`, tests only) standing in for them.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Endpoints {
    pub mock: Option<String>,
}

impl Endpoints {
    /// The mock at `base`, when it's this Mac's own (127.0.0.1 or localhost); anything else is ignored.
    pub fn with_mock(base: Option<&str>) -> Self {
        let mock = base
            .map(|b| b.trim_end_matches('/'))
            .filter(|b| b.starts_with("http://127.0.0.1:") || b.starts_with("http://localhost:"))
            .map(str::to_owned);
        Self { mock }
    }

    fn or(&self, path: &str, real: impl Into<String>) -> String {
        self.mock
            .as_ref()
            .map_or_else(|| real.into(), |m| format!("{m}{path}"))
    }

    pub fn github_graphql(&self) -> String {
        self.or("/github/graphql", "https://api.github.com/graphql")
    }
    pub fn github_web(&self) -> String {
        self.or("/github", "https://github.com")
    }
    pub fn bitbucket(&self) -> String {
        self.or("/bitbucket/2.0", "https://api.bitbucket.org/2.0")
    }
    pub fn gitlab(&self, site: &str) -> String {
        self.or("/gitlab/api/v4", format!("{site}/api/v4"))
    }
    pub fn gitlab_graphql(&self, site: &str) -> String {
        self.or("/gitlab/api/graphql", format!("{site}/api/graphql"))
    }
    pub fn notion(&self) -> String {
        self.or("/notion/v1", "https://api.notion.com/v1")
    }
    pub fn confluence(&self, site: &str) -> String {
        self.or("/confluence", site.trim_end_matches('/'))
    }
    pub fn google_auth(&self) -> String {
        self.or(
            "/google/auth",
            "https://accounts.google.com/o/oauth2/v2/auth",
        )
    }
    pub fn google_token(&self) -> String {
        self.or("/google/token", "https://oauth2.googleapis.com/token")
    }
    pub fn drive(&self) -> String {
        self.or("/google/drive/v3", "https://www.googleapis.com/drive/v3")
    }

    /// The secret store's account for a source: a mock's are kept apart from the real ones.
    pub fn secret_account(&self, source: &str) -> String {
        if self.mock.is_some() {
            format!("mock:{source}")
        } else {
            source.to_owned()
        }
    }
}

// MARK: Reading answers

pub(crate) fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(crate) fn opt_text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

pub(crate) fn ptr_str<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path).and_then(Value::as_str)
}

pub(crate) fn number(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.).max(0.) as u64
}

pub(crate) fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// An ISO 8601 time as milliseconds (Date.parse), or 0.
pub fn parse_time(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text).map_or(0, |t| t.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(status: u16, headers: &[(&str, &str)], body: &str) -> Result<Response, ()> {
        Ok(Response {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.to_owned(),
        })
    }

    #[test]
    fn answers_mean_what_the_person_can_do() {
        let kind = |r| answer(r).unwrap_err().kind;
        assert_eq!(kind(Err(())), LiveErrorKind::Network);
        assert_eq!(kind(res(401, &[], "")), LiveErrorKind::SignedOut);
        assert_eq!(
            kind(res(403, &[("x-github-sso", "required")], "")),
            LiveErrorKind::Sso
        );
        assert_eq!(kind(res(429, &[], "")), LiveErrorKind::RateLimited);
        assert_eq!(
            kind(res(403, &[("x-ratelimit-remaining", "0")], "")),
            LiveErrorKind::RateLimited
        );
        assert_eq!(kind(res(403, &[], "")), LiveErrorKind::SignedOut);
        let other = answer(res(502, &[], "Bad gateway")).unwrap_err();
        assert_eq!(
            (other.kind, other.message.as_str()),
            (LiveErrorKind::Other, "502 Bad gateway")
        );
        assert_eq!(answer(res(200, &[], r#"{"a":1}"#)).unwrap()["a"], 1);
    }

    #[test]
    fn a_mock_is_only_this_macs_own() {
        let mock = Endpoints::with_mock(Some("http://127.0.0.1:9411/"));
        assert_eq!(
            mock.github_graphql(),
            "http://127.0.0.1:9411/github/graphql"
        );
        assert_eq!(mock.secret_account("github"), "mock:github");
        let real = Endpoints::with_mock(Some("https://evil.example.com"));
        assert_eq!(real.github_graphql(), "https://api.github.com/graphql");
        assert_eq!(
            real.gitlab("https://gitlab.com"),
            "https://gitlab.com/api/v4"
        );
        assert_eq!(real.secret_account("github"), "github");
    }
}
