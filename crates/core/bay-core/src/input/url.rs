//! What typed text means as an address: parsing, the host, fixing up what's typed into a full address, search URLs,
//! pasted text, and how an address shows.

use super::app_urls::{is_app_url, to_app_url, to_app_url_cow};
use super::clean::clean_url;
use super::idn::display_host_cow;
use super::{Pattern, fancy, pattern};
use crate::js;

pub const SEARCH_URL: &str = "https://www.google.com/search?q=";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: String,
    pub path: String,
    pub query: String,
    pub hash: String,
}

fn split_scheme(s: &str) -> Option<(&str, &str)> {
    let idx = s.find("://")?;
    let scheme = &s[..idx];
    let bytes = scheme.as_bytes();
    if bytes.is_empty()
        || !bytes[0].is_ascii_alphabetic()
        || !bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
    {
        return None;
    }
    Some((scheme, &s[idx + 3..]))
}

fn parse_url_slices(url: &str) -> Option<(&str, &str, &str, &str, &str, &str)> {
    let trimmed = js::trim(url);
    let (scheme, rest) = split_scheme(trimmed)?;
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut authority = &rest[..auth_end];
    if let Some(at) = authority.rfind('@') {
        authority = &authority[at + 1..];
    }
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']')?;
        let host = &authority[..=close];
        let after = &authority[close + 1..];
        if after.is_empty() {
            (host, "")
        } else {
            let p = after.strip_prefix(':')?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (host, p)
        }
    } else if let Some((h, p)) = authority.split_once(':') {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (h, p)
    } else {
        (authority, "")
    };
    let tail = &rest[auth_end..];
    let (before_hash, hash) = match tail.find('#') {
        Some(i) => (&tail[..i], &tail[i..]),
        None => (tail, ""),
    };
    let (path, query) = match before_hash.find('?') {
        Some(i) => (&before_hash[..i], &before_hash[i..]),
        None => (before_hash, ""),
    };
    Some((scheme, host, port, path, query, hash))
}

pub fn parse_url(url: &str) -> Option<ParsedUrl> {
    let (scheme, host, port, path, query, hash) = parse_url_slices(url)?;
    Some(ParsedUrl {
        scheme: scheme.to_ascii_lowercase(),
        host: if host.is_ascii() {
            host.to_ascii_lowercase()
        } else {
            host.to_lowercase()
        },
        port: port.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        hash: hash.to_owned(),
    })
}

/// The host without "www.", or "" when the text isn't an address.
#[uniffi::export]
pub fn host_of(url: &str) -> String {
    let Some((_, host, _, _, _, _)) = parse_url_slices(url) else {
        return String::new();
    };
    let host = if host
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("www."))
    {
        &host[4..]
    } else {
        host
    };
    if host.is_ascii() {
        host.to_ascii_lowercase()
    } else {
        host.to_lowercase()
    }
}

const KNOWN_SCHEMES: &[&str] = &[
    "http",
    "https",
    "file",
    "about",
    "data",
    "blob",
    "mailto",
    "tel",
    "sms",
    "facetime",
    "ftp",
    "view-source",
    "bay",
    "chrome",
    "chrome-extension",
    "devtools",
    "x-apple.systempreferences",
    "itms-apps",
    "slack",
    "zoommtg",
    "vscode",
    "cursor",
    "notion",
    "figma",
    "spotify",
    "linear",
    "obsidian",
    "raycast",
];

const KNOWN_TLDS: &str = "com net org edu gov mil int info biz name pro mobi app dev io ai co me tv cc gg sh fm ly so to xyz online site tech store \
blog shop cloud page news live art design studio agency media digital network systems solutions services software \
email chat social link click space website world today life fun games game zone wiki tools codes run build host \
rocks ninja guru expert academy school university health care money finance bank capital fund law legal travel \
photos photo pics gallery video music film movie radio audio events social group team community church city \
london nyc paris berlin tokyo africa asia eu aero coop museum jobs cat post tel travel moe onl one top vip win \
work works company business center global plus inc ltd llc gmbh srl cafe restaurant pizza bar pub coffee wine beer \
fashion style shoes clothing jewelry watch camera computer phone mobile download security domains hosting \
google youtube gmail android chrome amazon apple microsoft windows office azure aws netflix meta search \
local localhost test internal lan arpa onion \
ac ad ae af ag ai al am ao aq ar as at au aw ax az ba bb bd be bf bg bh bi bj bm bn bo br bs bt bw by bz ca cc \
cd cf cg ch ci ck cl cm cn co cr cu cv cw cx cy cz de dj dk dm do dz ec ee eg er es et eu fi fj fk fm fo fr ga \
gd ge gf gg gh gi gl gm gn gp gq gr gs gt gu gw gy hk hm hn hr ht hu id ie il im in io iq ir is it je jm jo jp \
ke kg kh ki km kn kp kr kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc md me mg mh mk ml mm mn mo mp mq mr ms \
mt mu mv mw mx my mz na nc ne nf ng ni nl no np nr nu nz om pa pe pf pg ph pk pl pm pn pr ps pt pw py qa re ro \
rs ru rw sa sb sc sd se sg sh si sk sl sm sn so sr ss st su sv sx sy sz tc td tf tg th tj tk tl tm tn to tr tt \
tv tw tz ua ug uk us uy uz va vc ve vg vi vn vu wf ws ye yt za zm zw";

fn known_tld(tld: &str) -> bool {
    KNOWN_TLDS.split(' ').any(|known| known == tld)
}

static LOCAL_SUFFIX: Pattern =
    Pattern::new(|| pattern(r"\.(local|localhost|test|internal|lan|home\.arpa)$"));
static IPV4: Pattern = Pattern::new(|| pattern(r"^([0-9]{1,3}\.){3}[0-9]{1,3}$"));

fn is_local_host(host: &str) -> bool {
    host == "localhost"
        || host.starts_with('[')
        || IPV4.is_match(host)
        || LOCAL_SUFFIX.is_match(host)
}

/// Only the explicit web translation action may navigate here. Never forward credentials,
/// fragments, private tabs, local addresses or an already translated page.
#[uniffi::export]
pub fn translation_fallback(url: &str, target: &str, privately: bool) -> Option<String> {
    let mut page = url::Url::parse(url).ok()?;
    let host = page.domain()?.trim_end_matches('.');
    if privately
        || !matches!(page.scheme(), "http" | "https")
        || !page.username().is_empty()
        || page.password().is_some()
        || !host.contains('.')
        || is_local_host(host)
        || host.ends_with(".onion")
        || host.ends_with(".translate.goog")
        || host == "translate.google.com"
        || target.is_empty()
    {
        return None;
    }
    page.set_fragment(None);
    let mut service = url::Url::parse("https://translate.google.com/translate").ok()?;
    service
        .query_pairs_mut()
        .append_pair("sl", "auto")
        .append_pair("tl", target)
        .append_pair("u", page.as_str());
    Some(service.into())
}

#[test]
fn translation_fallback_only_for_public_web_pages() {
    let page = "https://example.com/news?a=1&b=%2F";
    let link = translation_fallback(&format!("{page}#secret"), "fr", false).unwrap();
    let result = url::Url::parse(&link).unwrap();
    let query = result
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(query["sl"], "auto");
    assert_eq!(query["tl"], "fr");
    assert_eq!(query["u"], page);
    assert!(translation_fallback(page, "fr", true).is_none());
    for url in [
        "file:///secret",
        "https://name:pass@example.com",
        "http://localhost:8000",
        "https://127.0.0.1",
        "https://intranet",
        "http://router.local.",
        "https://example-com.translate.goog/",
        "https://translate.google.com/translate",
    ] {
        assert!(translation_fallback(url, "fr", false).is_none(), "{url}");
    }
}

/// JavaScript's `\s`: Unicode white space and the byte-order mark.
fn has_space(text: &str) -> bool {
    text.chars().any(|c| c.is_whitespace() || c == '\u{feff}')
}

fn replace_space(text: &str, with: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_whitespace() || c == '\u{feff}' {
                with.to_owned()
            } else {
                c.to_string()
            }
        })
        .collect()
}

static SCHEME_OR_PATH: Pattern = Pattern::new(|| pattern(r"^([A-Za-z][A-Za-z0-9+.-]*://|/[^\s/])"));
static BARE_SCHEMES: Pattern =
    Pattern::new(|| pattern(r"(?i)^(about|data|mailto|tel|sms|facetime|view-source):"));
static SCHEME: Pattern = Pattern::new(|| pattern(r"^([A-Za-z][A-Za-z0-9+.-]*):"));
static HOST: std::sync::LazyLock<fancy_regex::Regex> = std::sync::LazyLock::new(|| {
    fancy(
        r"(?i)^(localhost|\[[0-9a-f:.]+\]|([0-9]{1,3}\.){3}[0-9]{1,3}|([a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+([a-z][a-z0-9-]*[a-z0-9]|xn--[a-z0-9-]+))\.?(:[0-9]{1,5})?(?=[/?#]|$)",
    )
});

/// What typed text opens as an address, or `None` when it reads as a search.
#[uniffi::export]
pub fn fixup_url(raw: &str) -> Option<String> {
    fixup(raw).map(|url| to_app_url(&url))
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SelectedAddress {
    pub url: String,
    pub host: String,
}

/// Never hand a selection to the OS as a scheme or a path. Show the same ASCII host the browser will use.
#[uniffi::export]
pub fn selected_address(text: &str) -> Option<SelectedAddress> {
    let text = js::trim(text);
    if text.len() > 8192
        || has_space(text)
        || text.contains(['\\', '\0'])
        || text.chars().any(char::is_control)
    {
        return None;
    }
    let url = fixup_url(text)?;
    let parts = parse_url(&url)?;
    if !matches!(parts.scheme.as_str(), "https" | "http") || parts.host.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(&url).ok()?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    Some(SelectedAddress {
        host: parsed.host_str()?.to_owned(),
        url,
    })
}

/// An empty string dismisses the actions. Ignore unrelated page events.
#[uniffi::export]
pub fn parse_page_selection(message: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Selection {
        r#type: String,
        text: String,
    }
    let selection: Selection = serde_json::from_str(message).ok()?;
    (selection.r#type == "selection" && selection.text.len() <= 8192).then_some(selection.text)
}

#[test]
fn selected_addresses_are_web_only() {
    let address = selected_address(" example.com/a?x=1#test ").unwrap();
    assert_eq!(address.url, "https://example.com/a?x=1#test");
    assert_eq!(address.host, "example.com");
    assert_eq!(
        selected_address("http://Example.com:8080/test")
            .unwrap()
            .host,
        "example.com"
    );
    for text in [
        "read example.com",
        "file:///tmp/a",
        "javascript:alert(1)",
        "/etc/hosts",
        "data:text/plain,abc",
        "https://good.com@evil.com",
        "https://a.test/ more",
        "https:///evil.test",
        "https://example.com:99999",
    ] {
        assert_eq!(selected_address(text), None, "{text}");
    }
    assert_eq!(
        parse_page_selection(r#"{"type":"selection","text":""}"#).as_deref(),
        Some("")
    );
    assert!(parse_page_selection(r#"{"type":"media","text":"a"}"#).is_none());
}

fn fixup(raw: &str) -> Option<String> {
    let input = js::trim(raw);
    if input.is_empty() || (has_space(input) && !SCHEME_OR_PATH.is_match(input)) {
        return None;
    }
    if BARE_SCHEMES.is_match(input) {
        return Some(input.to_owned());
    }
    let scheme = SCHEME.captures(input).map(|m| m[1].to_lowercase());
    if let Some(scheme) = &scheme {
        let after = &input[scheme.len() + 1..];
        let known = KNOWN_SCHEMES.contains(&scheme.as_str());
        if known && (after.starts_with("//") || !after.starts_with(|c: char| c.is_ascii_digit())) {
            return Some(format!(
                "{scheme}{}",
                replace_space(&input[scheme.len()..], "%20")
            ));
        }
        if !known && after.starts_with("//") {
            return Some(input.to_owned());
        }
    }
    if input.starts_with('/') && !input.starts_with("//") {
        return Some(format!("file://{}", replace_space(input, "%20")));
    }
    let host = HOST.captures(input).ok().flatten()?;
    let name_raw = host.get(1)?.as_str().to_lowercase();
    let name = name_raw.strip_suffix('.').unwrap_or(&name_raw);
    let numeric = name.chars().all(|c| c.is_ascii_digit() || c == '.');
    let tld = if name.contains('.') && !numeric && !name.starts_with('[') {
        &name[name.rfind('.')? + 1..]
    } else {
        ""
    };
    let rest = &input[host.get(0)?.end()..];
    let explicit = host.get(5).is_some() || !rest.is_empty();
    if !tld.is_empty() && !known_tld(tld) && !tld.starts_with("xn--") && !explicit {
        return None;
    }
    Some(format!(
        "{}://{input}",
        if is_local_host(name) { "http" } else { "https" }
    ))
}

/// A search address: the words in place of `%s`, or after the template.
pub fn search_url_for(template: &str, query: &str) -> String {
    let q = js::encode_uri_component(js::trim(query));
    if template.contains("%s") {
        template.replace("%s", &q)
    } else {
        format!("{template}{q}")
    }
}

pub fn resolve_input(raw: &str, search: &str) -> String {
    let input = js::trim(raw);
    if input.is_empty() {
        return String::new();
    }
    if let Some(rest) = input.strip_prefix('?') {
        return if rest.is_empty() {
            String::new()
        } else {
            search_url_for(search, rest)
        };
    }
    fixup_url(input).unwrap_or_else(|| search_url_for(search, input))
}

/// What pasted text does: open an address, or search for the words.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, uniffi::Enum)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PasteAction {
    Go { url: String },
    Search { query: String },
}

static ABOUT_OR_DATA: Pattern = Pattern::new(|| pattern(r"(?i)^(about|data):"));

#[uniffi::export]
pub fn classify_paste(text: &str) -> Option<PasteAction> {
    let trimmed = js::trim(text);
    if trimmed.is_empty() {
        return None;
    }
    if !has_space(trimmed)
        && let Some(url) = fixup_url(trimmed).filter(|url| !ABOUT_OR_DATA.is_match(url))
    {
        return Some(PasteAction::Go {
            url: clean_url(&url),
        });
    }
    let collapsed = trimmed
        .split(|c: char| c.is_whitespace() || c == '\u{feff}')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    // `replace(/\s+/g, " ")` keeps the text's own ends, which `trim` already took.
    Some(PasteAction::Search {
        query: js::slice(&collapsed.join(" "), 2000),
    })
}

/// An address as the field shows it: no scheme, no "www.", the host in Unicode where that's safe.
pub fn url_for_display(url: &str) -> String {
    if matches!(
        url.as_bytes().first(),
        Some(b'b' | b'B' | b'c' | b'C' | b'a' | b'A')
    ) {
        let app = to_app_url_cow(url);
        if is_app_url(&app) {
            if let Some(after_scheme) = app.find("//").map(|i| i + 2) {
                let auth_end = after_scheme
                    + app[after_scheme..]
                        .find(['/', '?', '#'])
                        .unwrap_or(app.len() - after_scheme);
                if app.as_bytes().get(auth_end) == Some(&b'/') {
                    let tail = &app[auth_end + 1..];
                    if tail.is_empty() || tail.starts_with(['?', '#']) {
                        return format!("{}{tail}", &app[..auth_end]);
                    }
                }
            }
            return app.into_owned();
        }
    }
    let rest = split_scheme(url).map_or(url, |(_, after)| after);
    let host_end = rest.find(['/', '?', '#', ':']).unwrap_or(rest.len());
    let host_shown = display_host_cow(&rest[..host_end]);
    let host_slice = if host_shown
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("www."))
    {
        &host_shown[4..]
    } else {
        &host_shown
    };
    let mut out = String::with_capacity(host_slice.len() + (rest.len() - host_end));
    out.push_str(host_slice);
    out.push_str(&rest[host_end..]);
    out
}
