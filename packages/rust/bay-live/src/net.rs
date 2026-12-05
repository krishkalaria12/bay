//! Requests to the services (activity/net.ts): where they go (the services, or a local mock in tests), what an answer
//! means, and the encodings they need.

use std::collections::BTreeMap;

use futures::future::LocalBoxFuture;
use serde_json::Value;

use crate::types::{LiveError, LiveErrorKind};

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
    let header = |name: &str| res.headers.get(name).map(String::as_str);
    if res.status == 401 {
        return Err(LiveError::new(LiveErrorKind::SignedOut, "Signed out"));
    }
    if res.status == 403 && header("x-github-sso").is_some() {
        return Err(LiveError::new(LiveErrorKind::Sso, "Needs Single Sign-On"));
    }
    if res.status == 429 || (res.status == 403 && header("x-ratelimit-remaining") == Some("0")) {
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
            format!("{} {text}", res.status).trim().to_owned(),
        ));
    }
    serde_json::from_str(&res.body).map_err(|_| LiveError::other("The answer wasn't readable"))
}

/// Sends the request and reads its answer as JSON (request, with `Accept: application/json`).
pub async fn request(http: &dyn Http, request: Request) -> Result<Value, LiveError> {
    let request = if request.header_value("Accept").is_none() {
        request.header("Accept", "application/json")
    } else {
        request
    };
    answer(http.send(request).await)
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A value as a URL's query carries it (encodeURIComponent).
pub fn encode_component(text: &str) -> String {
    encode(text)
}

/// Fields as a form body (form).
pub fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let (a, b, c) = (
            chunk[0] as u32,
            chunk.get(1).copied().unwrap_or(0) as u32,
            chunk.get(2).copied().unwrap_or(0) as u32,
        );
        let n = (a << 16) | (b << 8) | c;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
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
            .filter(|b| {
                ["http://127.0.0.1:", "http://localhost:"]
                    .iter()
                    .any(|p| b.starts_with(p))
            })
            .map(str::to_owned);
        Self { mock }
    }

    fn or(&self, path: &str, real: String) -> String {
        self.mock.as_ref().map_or(real, |m| format!("{m}{path}"))
    }

    pub fn github_graphql(&self) -> String {
        self.or("/github/graphql", "https://api.github.com/graphql".into())
    }
    pub fn github_web(&self) -> String {
        self.or("/github", "https://github.com".into())
    }
    pub fn bitbucket(&self) -> String {
        self.or("/bitbucket/2.0", "https://api.bitbucket.org/2.0".into())
    }
    pub fn gitlab(&self, site: &str) -> String {
        self.or("/gitlab/api/v4", format!("{site}/api/v4"))
    }
    pub fn gitlab_graphql(&self, site: &str) -> String {
        self.or("/gitlab/api/graphql", format!("{site}/api/graphql"))
    }
    pub fn notion(&self) -> String {
        self.or("/notion/v1", "https://api.notion.com/v1".into())
    }
    pub fn confluence(&self, site: &str) -> String {
        self.or("/confluence", site.trim_end_matches('/').to_owned())
    }
    pub fn google_auth(&self) -> String {
        self.or(
            "/google/auth",
            "https://accounts.google.com/o/oauth2/v2/auth".into(),
        )
    }
    pub fn google_token(&self) -> String {
        self.or(
            "/google/token",
            "https://oauth2.googleapis.com/token".into(),
        )
    }
    pub fn drive(&self) -> String {
        self.or(
            "/google/drive/v3",
            "https://www.googleapis.com/drive/v3".into(),
        )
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

/// The string at `key`, or "".
pub(crate) fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The string at `key`, if there is one.
pub(crate) fn opt_text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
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
    fn encodes_forms_and_basic_auth() {
        assert_eq!(
            form(&[("a b", "x&y=z"), ("c", "é")]),
            "a%20b=x%26y%3Dz&c=%C3%A9"
        );
        assert_eq!(basic("me", "secret"), "Basic bWU6c2VjcmV0");
        assert_eq!(base64("ab"), "YWI=");
        assert_eq!(base64("a"), "YQ==");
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

    #[test]
    fn reads_times_as_milliseconds() {
        assert_eq!(parse_time("1970-01-01T00:00:01Z"), 1000);
        assert_eq!(parse_time("1970-01-01T00:00:01.500+00:00"), 1500);
        assert_eq!(parse_time("nope"), 0);
    }
}
