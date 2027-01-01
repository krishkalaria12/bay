//! Site Controls (components/site/SiteControls.tsx): the site's permissions and their pop-up choices, the ad blocker's
//! row, the connection's security and certificate, the footer's badge and the More menu.

use bay_engine_api::calls::{SiteDataCleared, SiteSettings};
use serde_json::Value;

use crate::library::boosts::BoostRow;

/// A permission row: its engine type, title, symbol and the choices its pop-up offers (PERMISSIONS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permission {
    pub kind: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub choices: &'static [&'static str],
}

pub const PERMISSIONS: [Permission; 6] = [
    Permission {
        kind: "popups",
        title: "Pop-ups and redirects",
        icon: "macwindow.on.rectangle",
        choices: &["allow", "block"],
    },
    Permission {
        kind: "camera",
        title: "Camera",
        icon: "video",
        choices: &["ask", "allow", "block"],
    },
    Permission {
        kind: "microphone",
        title: "Microphone",
        icon: "mic",
        choices: &["ask", "allow", "block"],
    },
    Permission {
        kind: "location",
        title: "Location",
        icon: "location",
        choices: &["ask", "allow", "block"],
    },
    Permission {
        kind: "notifications",
        title: "Notifications",
        icon: "bell",
        choices: &["ask", "allow", "block"],
    },
    Permission {
        kind: "sound",
        title: "Sound",
        icon: "speaker.wave.2",
        choices: &["allow", "block"],
    },
];

/// What a permission's value reads as (choiceTitle): Sound is Allowed or Muted.
pub fn choice_title(kind: &str, value: &str) -> &'static str {
    match (kind, value) {
        ("sound", "block") => "Muted",
        ("sound", _) => "Allowed",
        (_, "allow") => "Allowed",
        (_, "block") => "Blocked",
        _ => "Ask",
    }
}

/// The page's origin, for a web page only (originOf).
pub fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.origin().ascii_serialization())
}

/// The origin's host ("" for none).
pub fn host_of(origin: Option<&str>) -> String {
    origin
        .and_then(|o| url::Url::parse(o).ok())
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The type's value, "ask" when the engine has none.
pub fn setting_value<'a>(settings: &'a SiteSettings, kind: &str) -> &'a str {
    settings
        .settings
        .get(kind)
        .map_or("ask", |setting| setting.value.as_str())
}

/// What the permission's pop-up button says: its value, or "…" while the settings load.
pub fn permission_label(settings: Option<&SiteSettings>, kind: &str) -> &'static str {
    settings.map_or("…", |s| choice_title(kind, setting_value(s, kind)))
}

/// The ad blocker as the row needs it: on in Settings, and whether this site is let through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Blocker {
    pub enabled: bool,
    pub allowed: bool,
}

/// The ad blocker row's detail (Block ads and trackers).
pub fn blocker_detail(blocker: Option<Blocker>, blocked: Option<u32>) -> String {
    match blocker {
        None => "Loading…".into(),
        Some(b) if !b.enabled => "Off in Settings".into(),
        Some(b) if b.allowed => "Off for this site".into(),
        Some(_) => match blocked {
            None => "On for this site".into(),
            Some(0) => "Nothing blocked on this page".into(),
            Some(count) => format!("{count} blocked on this page"),
        },
    }
}

/// How the connection is (SecurityInfo's level).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    Secure,
    Mixed,
    Insecure,
    CertificateError,
    Local,
    #[default]
    None,
}

/// One side of a certificate (CertificatePrincipal).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Principal {
    pub common_name: String,
    pub display_name: String,
    pub organizations: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Certificate {
    pub subject: Principal,
    pub issuer: Principal,
    pub valid_from: f64,
    pub valid_until: f64,
    pub sha256: Option<String>,
}

/// The page's connection as the engine reports it (the page's "security" event, securityInfo).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SecurityInfo {
    pub level: Level,
    pub protocol: Option<String>,
    pub certificate: Option<Certificate>,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn principal(v: &Value) -> Principal {
    Principal {
        common_name: text(v, "commonName"),
        display_name: text(v, "displayName"),
        organizations: v
            .get("organizations")
            .and_then(Value::as_array)
            .map(|o| {
                o.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

impl SecurityInfo {
    pub fn parse(v: &Value) -> Option<Self> {
        let level = match v.get("level")?.as_str()? {
            "secure" => Level::Secure,
            "mixed" => Level::Mixed,
            "insecure" => Level::Insecure,
            "certificateError" => Level::CertificateError,
            "local" => Level::Local,
            _ => Level::None,
        };
        let certificate = v.get("certificate").filter(|c| c.is_object()).map(|c| {
            let number = |k: &str| c.get(k).and_then(Value::as_f64).unwrap_or_default();
            Certificate {
                subject: principal(c.get("subject").unwrap_or(&Value::Null)),
                issuer: principal(c.get("issuer").unwrap_or(&Value::Null)),
                valid_from: number("validFrom"),
                valid_until: number("validUntil"),
                sha256: c
                    .get("sha256")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            }
        });
        Some(Self {
            level,
            protocol: v
                .get("protocol")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            certificate,
        })
    }
}

/// The footer's badge: its symbol, its words, and whether it warns (red).
pub fn security_badge(security: Option<&SecurityInfo>) -> (&'static str, &'static str, bool) {
    match security.map(|s| s.level) {
        Some(Level::Secure) => ("lock", "Secure", false),
        None | Some(Level::None | Level::Local) => ("info.circle", "Local page", false),
        _ => ("exclamationmark.triangle", "Not secure", true),
    }
}

/// The address field's warning, for a page that isn't safe to type into.
pub fn insecure_warning(security: Option<&SecurityInfo>) -> Option<Level> {
    security
        .map(|s| s.level)
        .filter(|l| matches!(l, Level::Insecure | Level::CertificateError))
}

/// What colour a connection row's symbol takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Warning,
    Danger,
}

/// The connection row (ConnectionRow): its symbol, tone, title and detail.
pub struct Connection {
    pub icon: &'static str,
    pub tone: Tone,
    pub title: &'static str,
    pub detail: Option<String>,
}

pub fn connection(security: Option<&SecurityInfo>) -> Connection {
    let level = security.map_or(Level::None, |s| s.level);
    let secure = level == Level::Secure;
    let local = matches!(level, Level::Local | Level::None);
    let detail = match level {
        Level::CertificateError => Some(
            "The site’s certificate isn’t valid. Don’t enter passwords or payment details.".into(),
        ),
        Level::Mixed => Some("Parts of this page aren’t secure (such as images).".into()),
        Level::Insecure => Some("Don’t enter sensitive information on this site.".into()),
        Level::Secure => security.and_then(|s| s.certificate.as_ref()).map(|c| {
            let by = c
                .issuer
                .organizations
                .first()
                .filter(|o| !o.is_empty())
                .unwrap_or(&c.issuer.common_name);
            format!("Certificate issued by {by}")
        }),
        _ => None,
    };
    Connection {
        icon: if secure {
            "lock.fill"
        } else if local {
            "info.circle"
        } else {
            "exclamationmark.triangle.fill"
        },
        tone: match level {
            Level::CertificateError | Level::Insecure => Tone::Danger,
            Level::Mixed => Tone::Warning,
            _ => Tone::Plain,
        },
        title: if secure {
            "Connection is secure"
        } else if local {
            "This is a local or internal page"
        } else {
            "Connection is not secure"
        },
        detail,
    }
}

/// A date as the certificate shows it: "Nov 30, 2026", in the Mac's time zone.
pub fn certificate_date(ms: f64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_default()
}

/// The fingerprint in pairs (the engine writes it with or without colons), cut to its first sixteen with an ellipsis.
pub fn fingerprint(sha256: &str) -> String {
    let chars: Vec<char> = sha256.chars().filter(|c| *c != ':').collect();
    let pairs: Vec<String> = chars.chunks(2).map(|c| c.iter().collect()).collect();
    let spaced: String = pairs.join(" ").chars().take(47).collect();
    format!("{spaced}…")
}

/// The certificate's rows (CertificateDetails): label and value.
pub fn certificate_rows(security: &SecurityInfo) -> Vec<(&'static str, String)> {
    let Some(cert) = &security.certificate else {
        return Vec::new();
    };
    let or = |a: &str, b: &str| if a.is_empty() { b } else { a }.to_owned();
    let organizations = cert.subject.organizations.join(", ");
    let mut rows = vec![
        (
            "Issued to",
            or(&cert.subject.common_name, &cert.subject.display_name),
        ),
        ("Organization", or(&organizations, "—")),
        (
            "Issued by",
            or(&cert.issuer.common_name, &cert.issuer.display_name),
        ),
        ("Valid from", certificate_date(cert.valid_from)),
        ("Expires", certificate_date(cert.valid_until)),
    ];
    if let Some(protocol) = &security.protocol {
        rows.push(("Protocol", protocol.clone()));
    }
    if let Some(sha) = &cert.sha256 {
        rows.push(("SHA-256", fingerprint(sha)));
    }
    rows
}

/// What clearing a site's data did: how many cookies went, when they were counted, and whether its storage did.
/// Nothing did when there was no answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cleared {
    pub cookies: Option<u32>,
    pub storage: bool,
    /// None when the cache goes with the storage.
    pub cache: Option<bool>,
}

impl Cleared {
    /// A page's own answer, WebKit's or a private window's: `cookies` is a count, or false.
    pub fn parse(answer: &Value) -> Self {
        let flag = |key: &str| answer.get(key).and_then(Value::as_bool);
        let cookies = answer.get("cookies").and_then(Value::as_u64);
        Self {
            cookies: cookies.and_then(|n| n.try_into().ok()),
            storage: flag("storage") == Some(true),
            cache: flag("cache"),
        }
    }
}

impl From<SiteDataCleared> for Cleared {
    fn from(answer: SiteDataCleared) -> Self {
        Self {
            cookies: answer.cookies,
            storage: answer.storage,
            cache: None,
        }
    }
}

/// What Clear Cookies and Data says it did.
pub fn cleared_text(cleared: Cleared) -> String {
    if !cleared.storage {
        return "Couldn’t clear site data".into();
    }
    match cleared.cookies.filter(|n| *n > 0) {
        Some(n) => format!(
            "Cleared {n} cookie{} and site data",
            if n == 1 { "" } else { "s" }
        ),
        None => "Cleared site data".into(),
    }
}

/// Clear Cookies and Data's question: its title and message.
pub fn clear_question(host: &str) -> (String, &'static str) {
    (
        format!("Clear cookies and site data for {host}?"),
        "You’ll be signed out of this site, and its offline data will be deleted.",
    )
}

/// The command bar's Clear Cookies and Cache asks first (clearCookiesAndCache): its title and message.
pub fn clear_cache_question(host: &str) -> (String, &'static str) {
    (
        format!("Clear cookies and cache for {host}?"),
        "You’ll be signed out of this site, and its offline data will be deleted. Cached files are cleared for the whole space.",
    )
}

/// What Clear Cookies and Cache did: whether it worked, and its toast's title and message.
pub fn clear_cache_toast(host: &str, cleared: Cleared) -> (bool, &'static str, String) {
    if !cleared.storage || cleared.cache == Some(false) {
        return (
            false,
            "Couldn’t clear site data",
            format!("Cookies for {host} may still be there. Try again."),
        );
    }
    let cookies = cleared.cookies.unwrap_or(0);
    let message = if cookies > 0 {
        format!(
            "{} removed from {host}.",
            crate::settings_panes::plural(cookies as usize, "cookie")
        )
    } else {
        format!("Removed site data for {host}.")
    };
    (true, "Cookies and cache cleared", message)
}

/// An item in the More menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoreItem {
    Item {
        id: &'static str,
        title: String,
        symbol: Option<&'static str>,
        checked: bool,
        enabled: bool,
    },
    Separator,
}

fn item(id: &'static str, title: impl Into<String>, symbol: Option<&'static str>) -> MoreItem {
    MoreItem::Item {
        id,
        title: title.into(),
        symbol,
        checked: false,
        enabled: true,
    }
}

/// The More menu (more): Clear Cookies and Data for a web page, the Markdown link, the full-page captures, the
/// extension items and All Site Settings…. Translate's item comes with page translation (Phase 3e).
pub fn more_items(host: Option<&str>, details_open: bool) -> Vec<MoreItem> {
    let mut items = Vec::new();
    if let Some(host) = host {
        items.push(item(
            "clear",
            format!(
                "Clear Cookies and Data for {}…",
                bay_core::input::idn::display_host(host)
            ),
            Some("trash"),
        ));
    }
    items.extend([
        item("markdown", "Copy URL as Markdown", Some("link")),
        item("captureFullPage", "Capture Full Page", Some("camera")),
        item(
            "capturePortrait",
            "Capture in Portrait",
            Some("photo.on.rectangle"),
        ),
        MoreItem::Separator,
        item("manage", "Manage Extensions…", None),
        item("store", "Chrome Web Store…", None),
        item("unpacked", "Load Unpacked…", None),
        MoreItem::Separator,
        MoreItem::Item {
            id: "settings",
            title: "All Site Settings…".into(),
            symbol: None,
            checked: details_open,
            enabled: true,
        },
    ]);
    items
}

/// The site a page's Boosts are for (boostHost): its host without "www." or the last dot; none off the web.
pub fn boost_site(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    crate::library::boosts::boost_host(parsed.host_str()?)
}

/// The site's Boosts, oldest first (boostsForHost).
pub fn site_boosts(mut rows: Vec<BoostRow>, host: &str) -> Vec<BoostRow> {
    rows.retain(|b| b.host == host);
    rows.sort_by(|a, b| {
        a.created_at
            .total_cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

/// Between Site Controls' edge and what's on it, and between two of its tiles.
pub const GAP: f32 = 6.;
/// How many tiles are in a line.
const TILES: f32 = 5.;

/// An extension tile's width in a panel that wide.
pub fn tile_width(width: f32) -> f32 {
    let edges = 2. * (GAP + 1.);
    ((width - edges - GAP * (TILES - 1.)) / TILES).floor()
}

/// Where the panel opens under the sidebar's address field, from its start and kept in the window: (left, top, width,
/// the most it can be high).
pub fn sidebar_geometry(
    field_left: f32,
    field_bottom: f32,
    width: f32,
    window: (f32, f32),
) -> (f32, f32, f32, f32) {
    const EDGE: f32 = 8.;
    let width = width.min(window.0 - 2. * EDGE).max(0.);
    let left = field_left.min(window.0 - width - EDGE).max(EDGE);
    let top = field_bottom + GAP;
    (left, top, width, (window.1 - top - EDGE).max(0.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_line_of_tiles_fits_the_panel() {
        let line = tile_width(306.) * TILES + GAP * (TILES - 1.);
        assert!(line <= 306. - 2. * GAP);
        assert!(line > 306. - 2. * GAP - TILES - 2.);
    }

    #[test]
    fn the_sidebars_panel_stays_in_the_window() {
        let (left, top, width, height) = sidebar_geometry(10., 90., 306., (1200., 800.));
        assert_eq!((left, top, width, height), (10., 96., 306., 696.));
        // The sidebar on the right: the panel ends at the window's edge.
        assert_eq!(sidebar_geometry(970., 90., 306., (1200., 800.)).0, 886.);
        // A window narrower than the panel.
        let (left, _, width, _) = sidebar_geometry(10., 90., 306., (240., 800.));
        assert_eq!((left, width), (8., 224.));
    }

    #[test]
    fn the_ad_blocker_says_what_it_did_here() {
        let detail =
            |enabled, allowed, blocked| blocker_detail(Some(Blocker { enabled, allowed }), blocked);
        assert_eq!(detail(true, false, Some(3)), "3 blocked on this page");
        assert_eq!(detail(true, false, Some(0)), "Nothing blocked on this page");
        assert_eq!(detail(true, false, None), "On for this site");
        assert_eq!(detail(true, true, Some(3)), "Off for this site");
        assert_eq!(detail(false, false, Some(0)), "Off in Settings");
    }

    #[test]
    fn a_failed_profile_cache_is_not_reported_as_cleared() {
        let worked = |answer| clear_cache_toast("example.test", Cleared::parse(&answer)).0;
        assert!(!worked(json!({"storage":true,"cookies":0,"cache":false})));
        assert!(worked(json!({"storage":true,"cookies":0,"cache":true})));
        assert!(worked(json!({"storage":true,"cookies":0})));
    }

    #[test]
    fn site_data_is_cleared_only_when_the_answer_says_so() {
        let said = |answer| cleared_text(Cleared::parse(&answer));
        assert_eq!(
            said(json!({"cookies": 1, "storage": true})),
            "Cleared 1 cookie and site data"
        );
        assert_eq!(
            said(json!({"cookies": false, "storage": true})),
            "Cleared site data"
        );
        for answer in [json!({"cookies": false, "storage": false}), Value::Null] {
            assert_eq!(said(answer), "Couldn’t clear site data");
        }
    }

    #[test]
    fn only_web_pages_have_an_origin() {
        assert_eq!(
            origin_of("https://www.example.com/a?b#c").as_deref(),
            Some("https://www.example.com")
        );
        assert_eq!(
            origin_of("http://127.0.0.1:8123/x").as_deref(),
            Some("http://127.0.0.1:8123")
        );
        assert_eq!(origin_of("file:///tmp/a.html"), None);
        assert_eq!(origin_of("bay://history"), None);
        assert_eq!(origin_of("not a url"), None);
        assert_eq!(host_of(Some("http://127.0.0.1:8123")), "127.0.0.1");
        assert_eq!(host_of(None), "");
    }

    fn secure() -> SecurityInfo {
        SecurityInfo::parse(&json!({
            "level": "secure",
            "protocol": "TLS 1.3",
            "certificate": {
                "subject": {"commonName": "example.com", "displayName": "example.com", "organizations": []},
                "issuer": {"commonName": "R3", "displayName": "R3", "organizations": ["Let's Encrypt"]},
                "validFrom": 1_700_000_000_000_i64,
                "validUntil": 1_710_000_000_000_i64,
                "sha256": "AB12CD34EF56AB12CD34EF56AB12CD34EF56AB12CD34EF56AB12CD34EF56AB12",
                "chainLength": 3
            }
        }))
        .unwrap()
    }

    #[test]
    fn the_connection_is_described_by_its_level() {
        let s = secure();
        let c = connection(Some(&s));
        assert_eq!(c.title, "Connection is secure");
        assert_eq!(c.icon, "lock.fill");
        assert_eq!(
            c.detail.as_deref(),
            Some("Certificate issued by Let's Encrypt")
        );
        assert_eq!(security_badge(Some(&s)), ("lock", "Secure", false));
        let local = connection(None);
        assert_eq!(local.title, "This is a local or internal page");
        assert_eq!(security_badge(None), ("info.circle", "Local page", false));
        let bad = SecurityInfo::parse(&json!({"level": "certificateError"})).unwrap();
        let c = connection(Some(&bad));
        assert_eq!(c.tone, Tone::Danger);
        assert_eq!(c.title, "Connection is not secure");
        assert!(security_badge(Some(&bad)).2);
        assert_eq!(insecure_warning(Some(&bad)), Some(Level::CertificateError));
        let mixed = SecurityInfo::parse(&json!({"level": "mixed"})).unwrap();
        assert_eq!(connection(Some(&mixed)).tone, Tone::Warning);
        assert_eq!(insecure_warning(Some(&mixed)), None);
    }

    #[test]
    fn a_sites_boosts_are_its_own_oldest_first() {
        assert_eq!(
            boost_site("https://www.Example.com./a").as_deref(),
            Some("example.com")
        );
        assert_eq!(boost_site("file:///a"), None);
        let boost = |id: &str, host: &str, at: f64| BoostRow {
            id: id.into(),
            host: host.into(),
            name: id.into(),
            enabled: true,
            created_at: at,
            summary: String::new(),
        };
        let rows = vec![
            boost("c", "example.com", 2.),
            boost("b", "other.com", 1.),
            boost("a", "example.com", 2.),
            boost("d", "example.com", 1.),
        ];
        let ids: Vec<_> = site_boosts(rows, "example.com")
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(ids, ["d", "a", "c"]);
    }
}
