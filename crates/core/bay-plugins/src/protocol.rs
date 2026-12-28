//! What a plugin's sandbox says (runtime.js) and what Bay lets it do (lib/plugins/protocol.ts): every call is checked
//! here against the plugin's manifest before the app acts on it. The sandbox's script is the plugin's, so nothing it
//! sends is trusted.

use serde_json::{Map, Value};
use url::Url;

use crate::manifest::{Manifest, Setting, SettingKind};

/// The most a message from a sandbox may be.
pub const MAX_MESSAGE: usize = 8 * 1024 * 1024;
pub const MAX_FETCH_BODY: usize = 5 * 1024 * 1024;
pub const MAX_STORED_VALUE: usize = 64 * 1024;
/// The most a plugin keeps in its storage, all keys together.
pub const MAX_STORAGE: usize = 1024 * 1024;
pub const MAX_VIEW_ITEMS: usize = 200;
pub const MAX_LIVE_ITEMS: usize = 200;

/// A message from a sandbox.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Ready,
    Log {
        level: String,
        text: String,
    },
    /// A run's answer: its value, or why it failed.
    Done {
        n: u64,
        answer: Result<Value, String>,
    },
    /// A call the plugin makes, unchecked.
    Call {
        n: u64,
        method: String,
        args: Vec<Value>,
    },
}

fn count(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|n| *n >= 1)
}

/// A message from a sandbox, or None for one Bay doesn't read.
pub fn message(text: &str) -> Option<Message> {
    if text.len() > MAX_MESSAGE {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    let text = |key: &str| object.get(key).and_then(Value::as_str);
    match text("t")? {
        "ready" => Some(Message::Ready),
        "log" => Some(Message::Log {
            level: text("level")?.to_owned(),
            text: text("text")?.to_owned(),
        }),
        "done" => {
            let n = count(object.get("n"))?;
            let ok = object.get("ok")?.as_bool()?;
            let error = match object.get("e") {
                None => None,
                Some(Value::String(e)) => Some(e.clone()),
                Some(_) => return None,
            };
            Some(Message::Done {
                n,
                answer: if ok {
                    Ok(object.get("v").cloned().unwrap_or(Value::Null))
                } else {
                    Err(error.unwrap_or_else(|| "The plugin failed".to_owned()))
                },
            })
        }
        "call" => Some(Message::Call {
            n: count(object.get("n"))?,
            method: text("m")?.to_owned(),
            args: object.get("a")?.as_array()?.clone(),
        }),
        _ => None,
    }
}

// MARK: Hosts

/// A web address's origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

/// A web address's origin, or None for one Bay won't fetch or open: no credentials, backslashes or spaces in it.
pub fn web_origin(address: &str) -> Option<Origin> {
    if address.len() > 8192
        || address
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = address.split_once("://")?;
    let mut letters = scheme.chars();
    if !letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !letters.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains(['@', '%']) {
        return None;
    }
    let url = Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    Some(Origin {
        scheme: url.scheme().to_owned(),
        host: url.host_str().filter(|h| !h.is_empty())?.to_owned(),
        port: url.port_or_known_default()?,
    })
}

/// Whether `address` is a web address Bay fetches or opens.
pub fn web_address(address: &str) -> bool {
    web_origin(address).is_some()
}

/// `scheme://authority` of an address, as the refusals name it.
fn origin_text(address: &str) -> &str {
    let Some((scheme, rest)) = address.split_once("://") else {
        return address;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    &address[..scheme.len() + 3 + end]
}

/// Whether `address` is on one of the manifest's hosts (`https://api.example.com`, `https://*.example.com:8443`).
pub fn host_allowed(patterns: &[String], address: &str) -> bool {
    let Some(origin) = web_origin(address) else {
        return false;
    };
    patterns.iter().any(|pattern| {
        let Some((scheme, rest)) = pattern.split_once("://") else {
            return false;
        };
        if !matches!(scheme, "http" | "https") {
            return false;
        }
        let (wildcard, rest) = match rest.strip_prefix("*.") {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let Some(pattern) = web_origin(&format!("{scheme}://{rest}")) else {
            return false;
        };
        pattern.scheme == origin.scheme
            && pattern.port == origin.port
            && (origin.host == pattern.host
                || wildcard && origin.host.ends_with(&format!(".{}", pattern.host)))
    })
}

/// Resolves a redirect before the host sends another request, checking the next origin against the manifest.
/// Credentials never cross origins; a 303, or a POST answered by 301/302, becomes a GET.
pub fn redirect(
    hosts: &[String],
    current: &str,
    status: u64,
    location: &str,
    init: &FetchInit,
) -> Result<(String, FetchInit), String> {
    let next = Url::parse(current)
        .and_then(|base| base.join(location))
        .map_err(|_| "The redirect has no valid address".to_owned())?
        .to_string();
    if !host_allowed(hosts, &next) {
        return Err(format!(
            "The request was sent on to {}, which the manifest doesn't list",
            origin_text(&next)
        ));
    }
    let mut init = init.clone();
    if web_origin(current) != web_origin(&next) {
        init.headers.retain(|(key, _)| {
            !matches!(
                key.to_ascii_lowercase().as_str(),
                "authorization" | "proxy-authorization" | "cookie"
            )
        });
    }
    if status == 303 && init.method != "HEAD"
        || matches!(status, 301 | 302) && init.method == "POST"
    {
        init.method = "GET".into();
        init.body = None;
        init.headers.retain(|(key, _)| {
            !matches!(
                key.to_ascii_lowercase().as_str(),
                "content-type" | "content-length"
            )
        });
    }
    Ok((next, init))
}

// MARK: Calls

/// What a fetch sends.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchInit {
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

/// A call the plugin may make, checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Fetch {
        url: String,
        init: FetchInit,
    },
    OpenTab {
        url: String,
        background: bool,
    },
    ActiveTab,
    Settings,
    StorageGet {
        key: String,
    },
    StorageSet {
        key: String,
        value: Value,
    },
    Notify {
        message: String,
    },
    /// A toolbar button's state: `{badge?, title?}`.
    Toolbar {
        id: String,
        state: Value,
    },
    /// A sidebar view's items: `[{id, title, subtitle?, icon?, url?}]`.
    View {
        id: String,
        items: Vec<Value>,
    },
    LiveRefresh {
        id: String,
    },
}

const METHODS: [&str; 6] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];

/// What the network stack sets itself, or what would let a plugin pose as a page or as Bay.
pub(crate) fn forbidden_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("proxy-")
        || lower.starts_with("sec-")
        || [
            "cookie",
            "cookie2",
            "host",
            "origin",
            "referer",
            "content-length",
            "connection",
            "keep-alive",
            "transfer-encoding",
            "upgrade",
            "te",
            "trailer",
            "expect",
            "via",
            "dnt",
        ]
        .contains(&lower.as_str())
}

/// A trimmed line of at most `max` characters with no control characters (protocol.ts Line); None for anything else.
fn line(value: &Value, max: usize, required: bool) -> Option<String> {
    let text = value.as_str()?.trim();
    (text.chars().count() <= max
        && !text.chars().any(char::is_control)
        && (!required || !text.is_empty()))
    .then(|| text.to_owned())
}

/// An object with no keys but `keys` (valibot's strictObject).
fn strict<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Map<String, Value>> {
    value
        .as_object()
        .filter(|o| o.keys().all(|k| keys.contains(&k.as_str())))
}

/// An optional field: absent is fine, present must check out.
fn optional<T>(
    object: &Map<String, Value>,
    key: &str,
    read: impl Fn(&Value) -> Option<T>,
) -> Option<Option<T>> {
    match object.get(key) {
        None => Some(None),
        Some(value) => read(value).map(Some),
    }
}

fn web_text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| web_address(s)).map(str::to_owned)
}

pub(crate) fn fetch_init(value: &Value) -> Option<FetchInit> {
    let init = strict(value, &["method", "headers", "body"])?;
    let method = init
        .get("method")?
        .as_str()
        .filter(|m| METHODS.contains(m))?;
    let headers = init.get("headers")?.as_object()?;
    if headers.len() > 64 {
        return None;
    }
    let mut pairs = Vec::new();
    for (name, value) in headers {
        let token = !name.is_empty()
            && name.len() <= 100
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_`|~-".contains(&b));
        let value = value
            .as_str()
            .filter(|v| v.chars().count() <= 8192 && !v.contains(['\r', '\n']))?;
        if !token {
            return None;
        }
        pairs.push((name.clone(), value.to_owned()));
    }
    let body = match init.get("body")? {
        Value::Null => None,
        Value::String(body) if body.len() <= MAX_FETCH_BODY => Some(body.clone()),
        _ => return None,
    };
    Some(FetchInit {
        method: method.to_owned(),
        headers: pairs,
        body,
    })
}

fn toolbar_state(value: &Value) -> Option<Value> {
    let state = strict(value, &["badge", "title"])?;
    let mut out = Map::new();
    if let Some(badge) = optional(state, "badge", |v| line(v, 4, false))? {
        out.insert("badge".into(), Value::String(badge));
    }
    if let Some(title) = optional(state, "title", |v| line(v, 60, true))? {
        out.insert("title".into(), Value::String(title));
    }
    Some(Value::Object(out))
}

fn symbol_name(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| {
            (1..=60).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
        })
        .map(str::to_owned)
}

fn view_item(value: &Value) -> Option<Value> {
    let item = strict(value, &["id", "title", "subtitle", "icon", "url"])?;
    let mut out = Map::new();
    out.insert(
        "id".into(),
        Value::String(line(item.get("id")?, 100, true)?),
    );
    out.insert(
        "title".into(),
        Value::String(line(item.get("title")?, 200, true)?),
    );
    if let Some(subtitle) = optional(item, "subtitle", |v| line(v, 300, false))? {
        out.insert("subtitle".into(), Value::String(subtitle));
    }
    if let Some(icon) = optional(item, "icon", symbol_name)? {
        out.insert("icon".into(), Value::String(icon));
    }
    if let Some(url) = optional(item, "url", web_text)? {
        out.insert("url".into(), Value::String(url));
    }
    Some(Value::Object(out))
}

fn named(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        None => "undefined".to_owned(),
        Some(_) => "null".to_owned(),
    }
}

/// The call a sandbox asked for, if its plugin may make it; otherwise why not, in a sentence for the plugin.
pub fn check(manifest: &Manifest, method: &str, args: &[Value]) -> Result<Call, String> {
    manifest.legacy_runtime()?;
    let first = args.first();
    let second = args.get(1);
    let text = first.and_then(Value::as_str);
    let contributes = &manifest.contributes;
    let permissions = &manifest.permissions;
    match method {
        "fetch" => {
            let url = text
                .filter(|u| web_address(u))
                .ok_or("bay.fetch takes an http or https address")?;
            if !host_allowed(&permissions.hosts, url) {
                return Err(format!(
                    "The plugin's manifest doesn't list {} in permissions.hosts",
                    origin_text(url)
                ));
            }
            let init = second
                .and_then(fetch_init)
                .ok_or("bay.fetch's options aren't ones Bay sends")?;
            if let Some((name, _)) = init.headers.iter().find(|(n, _)| forbidden_header(n)) {
                return Err(format!("bay.fetch can't set the {name} header"));
            }
            if init.body.is_some() && matches!(init.method.as_str(), "GET" | "HEAD") {
                return Err(format!("A {} request has no body", init.method));
            }
            Ok(Call::Fetch {
                url: url.to_owned(),
                init,
            })
        }
        "tabs.open" => {
            let empty = Value::Object(Map::new());
            let options = strict(second.unwrap_or(&empty), &["background"])
                .and_then(|o| optional(o, "background", Value::as_bool));
            match (text.filter(|u| web_address(u)), options) {
                (Some(url), Some(background)) => Ok(Call::OpenTab {
                    url: url.to_owned(),
                    background: background.unwrap_or(false),
                }),
                _ => Err("bay.tabs.open takes an http or https address".into()),
            }
        }
        "tabs.active" if permissions.tabs => Ok(Call::ActiveTab),
        "tabs.active" => Err("The plugin's manifest doesn't ask for permissions.tabs".into()),
        "settings.get" => Ok(Call::Settings),
        "storage.get" | "storage.set" => {
            let key = text
                .filter(|k| {
                    (1..=100).contains(&k.len())
                        && k.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
                })
                .ok_or("A storage key is 1–100 letters, digits, _ . : or -")?
                .to_owned();
            if method == "storage.get" {
                return Ok(Call::StorageGet { key });
            }
            let value = second.cloned().unwrap_or(Value::Null);
            if value.to_string().len() > MAX_STORED_VALUE {
                return Err(format!(
                    "A stored value is at most {} KB",
                    MAX_STORED_VALUE / 1024
                ));
            }
            Ok(Call::StorageSet { key, value })
        }
        "notify" => first
            .and_then(|v| line(v, 300, true))
            .map(|message| Call::Notify { message })
            .ok_or_else(|| "bay.notify takes a line of text".into()),
        "toolbar.set" => {
            let id = text
                .filter(|id| contributes.toolbar.iter().any(|b| b.id == *id))
                .ok_or_else(|| format!("The plugin adds no toolbar button \"{}\"", named(first)))?;
            let empty = Value::Object(Map::new());
            let state = toolbar_state(second.unwrap_or(&empty))
                .ok_or("A toolbar button takes a badge (4 characters at most) and a title")?;
            Ok(Call::Toolbar {
                id: id.to_owned(),
                state,
            })
        }
        "view.set" => {
            let id = text
                .filter(|id| contributes.sidebar_views.iter().any(|v| v.id == *id))
                .ok_or_else(|| format!("The plugin adds no sidebar view \"{}\"", named(first)))?;
            let items = second
                .and_then(Value::as_array)
                .filter(|items| items.len() <= MAX_VIEW_ITEMS)
                .and_then(|items| items.iter().map(view_item).collect::<Option<Vec<_>>>())
                .ok_or_else(|| {
                    format!(
                        "A view's items are up to {MAX_VIEW_ITEMS} of {{id, title, subtitle?, icon?, url?}}"
                    )
                })?;
            Ok(Call::View {
                id: id.to_owned(),
                items,
            })
        }
        "live.refresh" => text
            .filter(|id| contributes.live_sources.iter().any(|s| s.id == *id))
            .map(|id| Call::LiveRefresh { id: id.to_owned() })
            .ok_or_else(|| format!("The plugin adds no live source \"{}\"", named(first))),
        _ => Err(format!("Bay has no plugin call \"{method}\"")),
    }
}

// MARK: Answers

/// An item a plugin's live source answers.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveItem {
    pub id: String,
    pub url: String,
    pub title: String,
    pub subtitle: Option<String>,
    /// An avatar or site image, on the web.
    pub icon: Option<String>,
    pub updated_at: Option<f64>,
}

fn live_item(value: &Value) -> Option<LiveItem> {
    let item = strict(
        value,
        &["id", "url", "title", "subtitle", "icon", "updatedAt"],
    )?;
    Some(LiveItem {
        id: line(item.get("id")?, 200, true)?,
        url: web_text(item.get("url")?)?,
        title: line(item.get("title")?, 300, true)?,
        subtitle: optional(item, "subtitle", |v| line(v, 300, false))?,
        icon: optional(item, "icon", web_text)?,
        updated_at: optional(item, "updatedAt", |v| v.as_f64().filter(|n| n.is_finite()))?,
    })
}

/// A live source's answer: its items, or why Bay can't show them.
pub fn live_items(value: &Value) -> Result<Vec<LiveItem>, String> {
    value
        .as_array()
        .filter(|items| items.len() <= MAX_LIVE_ITEMS)
        .and_then(|items| items.iter().map(live_item).collect())
        .ok_or_else(|| {
            format!(
                "A live source answers up to {MAX_LIVE_ITEMS} of {{id, url, title, subtitle?, icon?, updatedAt?}}"
            )
        })
}

/// Where a plugin's decide hook sends a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkDecision {
    /// A space, by id or name.
    Space(String),
    LittleBay,
    NewWindow,
}

/// A decide hook's answer, or None when it leaves the link to Bay's rules.
pub fn link_decision(value: &Value) -> Option<LinkDecision> {
    if let Some(answer) = strict(value, &["space"]) {
        return line(answer.get("space")?, 200, true).map(LinkDecision::Space);
    }
    if strict(value, &["littleBay"]).is_some_and(|a| a.get("littleBay") == Some(&Value::Bool(true)))
    {
        return Some(LinkDecision::LittleBay);
    }
    if strict(value, &["newWindow"]).is_some_and(|a| a.get("newWindow") == Some(&Value::Bool(true)))
    {
        return Some(LinkDecision::NewWindow);
    }
    None
}

// MARK: Settings

/// A setting's value as its manifest allows it, or None (a secret is never one of these).
pub fn setting_value(setting: &Setting, value: &Value) -> Option<Value> {
    let fits = match &setting.kind {
        SettingKind::Text { .. } => value.as_str().is_some_and(|s| s.chars().count() <= 4096),
        SettingKind::Toggle { .. } => value.is_boolean(),
        SettingKind::Choice { options, .. } => value
            .as_str()
            .is_some_and(|s| options.iter().any(|o| o.value == s)),
        SettingKind::Secret { .. } => false,
    };
    fits.then(|| value.clone())
}

/// Recheck persisted preferences against the installed version. Secrets live separately.
pub fn saved_setting(setting: &Setting, saved: Option<&Value>, secret: Option<&str>) -> Value {
    if setting.is_secret() {
        return secret.map_or(Value::Null, |s| Value::String(s.to_owned()));
    }
    saved
        .and_then(|value| setting_value(setting, value))
        .unwrap_or_else(|| setting.default_value())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> Manifest {
        crate::manifest::check(
            &json!({
                "manifestVersion": 1,
                "id": "fixture",
                "name": "Fixture",
                "version": "1.0.0",
                "permissions": {"hosts": ["https://*.example.com:8443", "http://localhost:3000"]},
                "contributes": {
                    "commands": [{"id": "hello", "title": "Hello"}],
                    "toolbar": [{"id": "count", "title": "Count", "command": "hello"}],
                    "sidebarViews": [{"id": "list", "title": "List"}],
                    "liveSources": [{"id": "docs", "name": "Docs", "kind": "documents"}]
                }
            })
            .to_string(),
        )
        .expect("the fixture manifest checks out")
    }

    fn fetch(url: &str, init: Value) -> Result<Call, String> {
        check(&manifest(), "fetch", &[json!(url), init])
    }

    #[test]
    fn hosts_need_the_scheme_host_and_port() {
        let hosts = manifest().permissions.hosts;
        assert!(host_allowed(&hosts, "https://api.example.com:8443/x"));
        assert!(host_allowed(&hosts, "http://localhost:3000/a?b"));
        // A wildcard covers the domain itself too, as React's check does.
        assert!(host_allowed(&hosts, "https://example.com:8443/"));
        for url in [
            "https://api.example.com/x",
            "http://api.example.com:8443/",
            "https://api.example.com:8443@evil.test/",
            "https://evil.test/?https://api.example.com:8443",
            "https://example.com.evil:8443/",
            "https://api.example.com:8443\\@evil.test/",
            "https://api.example.com:8443/a b",
            "https://ap%69.example.com:8443/",
            "file:///tmp/a",
        ] {
            assert!(!host_allowed(&hosts, url), "{url}");
        }
    }

    #[test]
    fn ipv6_hosts_match_the_manifest_origin_and_port() {
        let hosts = vec!["http://[::1]:3000".into()];
        assert!(host_allowed(&hosts, "http://[::1]:3000/path"));
        assert!(!host_allowed(&hosts, "http://[::1]:3001/path"));
        assert!(!host_allowed(&hosts, "http://[::2]:3000/path"));
        assert!(!host_allowed(&hosts, "https://[::1]:3000/path"));
    }

    #[test]
    fn redirects_are_checked_before_the_next_request_and_drop_cross_origin_secrets() {
        let hosts = vec![
            "https://api.example.com".into(),
            "https://cdn.example.com".into(),
        ];
        let init = FetchInit {
            method: "POST".into(),
            headers: vec![
                ("Authorization".into(), "secret".into()),
                ("Content-Type".into(), "text/plain".into()),
            ],
            body: Some("payload".into()),
        };
        assert!(
            redirect(
                &hosts,
                "https://api.example.com/a",
                307,
                "https://other.test/b",
                &init
            )
            .is_err()
        );
        let (next, kept) =
            redirect(&hosts, "https://api.example.com/a", 307, "../b", &init).unwrap();
        assert_eq!(next, "https://api.example.com/b");
        assert_eq!(kept, init);
        let (_, changed) =
            redirect(&hosts, &next, 303, "https://cdn.example.com/b", &init).unwrap();
        assert_eq!(changed.method, "GET");
        assert_eq!(changed.body, None);
        assert!(changed.headers.is_empty());
    }

    #[test]
    fn fetches_are_checked_as_react_checks_them() {
        let get = json!({"method": "GET", "headers": {}, "body": null});
        assert!(matches!(
            fetch("https://a.example.com:8443/", get.clone()),
            Ok(Call::Fetch { .. })
        ));
        assert_eq!(
            fetch("https://other.test/x", get.clone()),
            Err(
                "The plugin's manifest doesn't list https://other.test in permissions.hosts".into()
            )
        );
        assert_eq!(
            fetch("ftp://a.example.com:8443/", get),
            Err("bay.fetch takes an http or https address".into())
        );
        assert_eq!(
            fetch(
                "https://a.example.com:8443/",
                json!({"method": "GET", "headers": {}})
            ),
            Err("bay.fetch's options aren't ones Bay sends".into())
        );
        assert_eq!(
            fetch(
                "https://a.example.com:8443/",
                json!({"method": "GET", "headers": {}, "body": "x"})
            ),
            Err("A GET request has no body".into())
        );
        for name in [
            "Cookie",
            "Origin",
            "Host",
            "Sec-Fetch-Site",
            "proxy-authorization",
        ] {
            assert_eq!(
                fetch(
                    "https://a.example.com:8443/",
                    json!({"method": "GET", "headers": {name: "x"}, "body": null})
                ),
                Err(format!("bay.fetch can't set the {name} header"))
            );
        }
    }

    #[test]
    fn calls_keep_to_the_manifest() {
        let m = manifest();
        assert_eq!(
            check(&m, "tabs.active", &[]),
            Err("The plugin's manifest doesn't ask for permissions.tabs".into())
        );
        assert_eq!(
            check(&m, "toolbar.set", &[json!("unknown"), json!({})]),
            Err("The plugin adds no toolbar button \"unknown\"".into())
        );
        assert_eq!(
            check(
                &m,
                "toolbar.set",
                &[json!("count"), json!({"badge": " 12 "})]
            ),
            Ok(Call::Toolbar {
                id: "count".into(),
                state: json!({"badge": "12"})
            })
        );
        assert!(
            check(
                &m,
                "toolbar.set",
                &[json!("count"), json!({"badge": "12345"})]
            )
            .is_err()
        );
        assert!(check(&m, "tabs.open", &[json!("javascript:alert(1)")]).is_err());
        assert_eq!(
            check(
                &m,
                "tabs.open",
                &[json!("https://example.com"), json!({"background": true})]
            ),
            Ok(Call::OpenTab {
                url: "https://example.com".into(),
                background: true
            })
        );
        assert!(check(&m, "storage.set", &[json!("../escape"), json!(1)]).is_err());
        assert_eq!(
            check(&m, "storage.set", &[json!("k"), json!("x".repeat(70_000))]),
            Err("A stored value is at most 64 KB".into())
        );
        assert_eq!(
            check(&m, "nope", &[]),
            Err("Bay has no plugin call \"nope\"".into())
        );
        assert_eq!(
            check(&m, "notify", &[json!("  hi  ")]),
            Ok(Call::Notify {
                message: "hi".into()
            })
        );
        assert!(check(&m, "notify", &[json!("a\nb")]).is_err());
        assert!(
            check(
                &m,
                "view.set",
                &[
                    json!("list"),
                    json!([{"id": "a", "title": "A", "icon": "BAD"}])
                ]
            )
            .is_err()
        );
        assert!(
            check(
                &m,
                "view.set",
                &[
                    json!("list"),
                    json!([{"id": "a", "title": "A", "url": "https://x.test/"}])
                ]
            )
            .is_ok()
        );
        assert!(check(&m, "live.refresh", &[json!("docs")]).is_ok());
        assert!(check(&m, "live.refresh", &[json!("other")]).is_err());
    }

    #[test]
    fn messages_bay_does_not_read_are_dropped() {
        assert_eq!(
            message(r#"{"t":"call","n":0,"m":"settings.get","a":[]}"#),
            None
        );
        let mut ready = r#"{"t":"ready"}"#.to_owned();
        assert_eq!(message(&ready), Some(Message::Ready));
        ready.extend(std::iter::repeat_n(' ', MAX_MESSAGE + 1 - ready.len()));
        assert_eq!(message(&ready), None);
        assert_eq!(
            message(r#"{"t":"done","n":2,"ok":false}"#),
            Some(Message::Done {
                n: 2,
                answer: Err("The plugin failed".into())
            })
        );
        assert_eq!(
            message(r#"{"t":"done","n":3,"ok":true}"#),
            Some(Message::Done {
                n: 3,
                answer: Ok(Value::Null)
            })
        );
    }

    #[test]
    fn live_items_are_web_addresses_and_nothing_else() {
        assert!(live_items(&json!([{"id": "x", "url": "file:///secret", "title": "X"}])).is_err());
        assert!(
            live_items(
                &json!([{"id": "x", "url": "https://example.com", "title": "X", "source": "other"}])
            )
            .is_err()
        );
        let items = live_items(
            &json!([{"id": " x ", "url": "https://example.com", "title": "X", "updatedAt": 5}]),
        )
        .expect("a good item");
        assert_eq!(items[0].id, "x");
        assert_eq!(items[0].updated_at, Some(5.0));
    }

    #[test]
    fn link_answers_are_one_of_three() {
        assert_eq!(
            link_decision(&json!({"space": "work", "newWindow": true})),
            None
        );
        assert_eq!(link_decision(&json!({"littleBay": false})), None);
        assert_eq!(link_decision(&json!(null)), None);
        assert_eq!(
            link_decision(&json!({"littleBay": true})),
            Some(LinkDecision::LittleBay)
        );
        assert_eq!(
            link_decision(&json!({"space": " Work "})),
            Some(LinkDecision::Space("Work".into()))
        );
    }

    #[test]
    fn upgrades_recheck_preferences_and_keep_secrets_separate() {
        let installed = crate::manifest::check(
            &json!({
                "manifestVersion": 1, "id": "demo", "version": "2", "name": "Demo",
                "settings": [
                    {"key":"flag", "title":"Flag", "type":"toggle", "default":true},
                    {"key":"mode", "title":"Mode", "type":"choice", "default":"b",
                     "options":[{"value":"a","title":"A"}, {"value":"b","title":"B"}]},
                    {"key":"token", "title":"Token", "type":"secret"},
                    {"key":"name", "title":"Name", "type":"text", "default":"new"}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let settings = &installed.settings;
        assert_eq!(
            saved_setting(&settings[0], Some(&json!("false")), None),
            json!(true)
        );
        assert_eq!(
            saved_setting(&settings[1], Some(&json!("removed")), None),
            json!("b")
        );
        assert_eq!(
            saved_setting(&settings[1], Some(&json!("a")), None),
            json!("a")
        );
        assert_eq!(
            saved_setting(&settings[2], Some(&json!("plaintext")), None),
            Value::Null
        );
        assert_eq!(
            saved_setting(&settings[2], Some(&json!("plaintext")), Some("keychain")),
            json!("keychain")
        );
        assert_eq!(
            saved_setting(&settings[3], None, Some("keychain")),
            json!("new")
        );
    }

    #[test]
    fn a_secret_is_never_a_setting_value() {
        let mut setting = Setting {
            key: "key".into(),
            title: "Key".into(),
            description: None,
            kind: SettingKind::Secret { default: () },
        };
        assert_eq!(setting_value(&setting, &json!("secret")), None);
        setting.kind = SettingKind::Text {
            default: String::new(),
        };
        assert_eq!(setting_value(&setting, &json!("text")), Some(json!("text")));
        setting.kind = SettingKind::Toggle { default: false };
        assert_eq!(setting_value(&setting, &json!("text")), None);
    }
}
