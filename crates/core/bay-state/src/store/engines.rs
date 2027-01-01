//! Which engine a tab's page runs in, Chromium or WebKit (store/engines.ts, lib/siteDomain.ts). Chromium is Bay's
//! default engine. Known streaming sites can open in WebKit for FairPlay. The person can change
//! that: a mode for the whole browser, a default engine, rules for single sites and a pick on any tab. A page's links
//! stay on its engine; a typed address leaves for its own site's engine. A build without WebKit, or one where Bay
//! switched it off, keeps every page in Chromium (`Browser::set_webkit_on`).

use serde_json::Value;

use super::{Browser, Settings};
use crate::model::{EnginePick, Tab};

pub const CHROMIUM: &str = "chromium";
pub const WEBKIT: &str = "webkit";

/// Sites whose video is DRM-protected, subdomains included.
pub const PROTECTED_VIDEO_SITES: [&str; 15] = [
    "netflix.com",
    "mubi.com",
    "disneyplus.com",
    "max.com",
    "hbomax.com",
    "primevideo.com",
    "hulu.com",
    "tv.apple.com",
    "music.apple.com",
    "open.spotify.com",
    "peacocktv.com",
    "paramountplus.com",
    "crunchyroll.com",
    "hotstar.com",
    "jiohotstar.com",
];

const COUNTRY_SECOND_LEVELS: [&str; 19] = [
    "ac", "co", "com", "edu", "go", "gob", "gov", "gv", "ltd", "me", "mil", "ne", "net", "nic",
    "nom", "or", "org", "plc", "sch",
];

/// Hosting suffixes where each customer's subdomain is its own site.
const SHARED_HOSTS: [&str; 17] = [
    "github.io",
    "gitlab.io",
    "vercel.app",
    "netlify.app",
    "pages.dev",
    "workers.dev",
    "herokuapp.com",
    "appspot.com",
    "web.app",
    "firebaseapp.com",
    "blogspot.com",
    "cloudfront.net",
    "azurewebsites.net",
    "fly.dev",
    "onrender.com",
    "glitch.me",
    "myshopify.com",
];

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn is_ipv4(host: &str) -> bool {
    let mut count = 0usize;
    for p in host.split('.') {
        count += 1;
        if count > 4 || !(1..=3).contains(&p.len()) || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    count == 4
}

/// A host's registrable domain ("eTLD+1"): "accounts.example.co.uk" → "example.co.uk". IPs and one-label hosts are
/// their own site. Without the Public Suffix List: country codes' common second levels and common hosting suffixes.
pub fn registrable_domain(hostname: &str) -> String {
    let host = hostname.to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    if !host.contains('.') || is_ipv4(host) || host.contains(':') {
        return host.to_owned();
    }
    let labels: Vec<&str> = host.split('.').collect();
    let keep = if let Some(shared) = SHARED_HOSTS.iter().find(|s| host_matches_domain(host, s)) {
        shared.split('.').count() + 1
    } else {
        let tld = labels[labels.len() - 1];
        let second = labels[labels.len() - 2];
        if labels.len() >= 3 && tld.len() == 2 && COUNTRY_SECOND_LEVELS.contains(&second) {
            3
        } else {
            2
        }
    };
    labels[labels.len().saturating_sub(keep)..].join(".")
}

/// The engine's name in the app's words.
pub fn engine_name(engine: &str) -> &'static str {
    if engine == WEBKIT {
        "WebKit"
    } else {
        "Chromium"
    }
}

/// The symbol that stands for the engine.
pub fn engine_symbol(engine: &str) -> &'static str {
    if engine == WEBKIT { "safari" } else { "globe" }
}

/// The engine that isn't `engine`.
pub fn other_engine(engine: &str) -> &'static str {
    if engine == WEBKIT { CHROMIUM } else { WEBKIT }
}

/// A web page's site: its scheme and host:port key, its host, and its registrable domain.
struct Site {
    key: String,
    host: String,
    domain: String,
}

fn site(url: &str) -> Option<Site> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return None;
    }
    let host = u.host_str()?.to_lowercase();
    let authority = match u.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    Some(Site {
        key: format!("{}://{authority}", u.scheme()),
        domain: registrable_domain(&host),
        host,
    })
}

/// A site's key: scheme, host and port, for web pages only.
pub fn site_of(url: &str) -> Option<String> {
    site(url).map(|s| s.key)
}

/// A web page's registrable domain, which site rules key by.
pub fn site_domain_of(url: &str) -> Option<String> {
    site(url).map(|s| s.domain)
}

fn host_matches_domain_icase(host: &str, domain: &str) -> bool {
    host.eq_ignore_ascii_case(domain)
        || (host.len() > domain.len()
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
            && host.as_bytes()[host.len() - domain.len()..].eq_ignore_ascii_case(domain.as_bytes()))
}

/// Fast zero-alloc host extraction for `https://` URLs (falls back to `url::Url::parse` on unusual inputs).
fn https_host_fast(url: &str) -> Option<&str> {
    let head = url.as_bytes().get(..8)?;
    if !head.eq_ignore_ascii_case(b"https://") {
        return None;
    }
    let rest = &url[8..];
    let authority = rest.split(['/', '?', '#']).next()?;
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if hostport.is_empty() || hostport.starts_with('[') || hostport.contains('%') {
        return None;
    }
    let host = hostport.rsplit_once(':').map_or(hostport, |(h, p)| {
        if p.bytes().all(|b| b.is_ascii_digit()) {
            h
        } else {
            hostport
        }
    });
    let host = host.strip_suffix('.').unwrap_or(host);
    (!host.is_empty()).then_some(host)
}

pub fn protected_video_site(url: &str) -> bool {
    if !starts_with_ignore_ascii_case(url, b"https://") {
        return false;
    }
    if let Some(host) = https_host_fast(url) {
        return PROTECTED_VIDEO_SITES
            .iter()
            .any(|d| host_matches_domain_icase(host, d));
    }
    let Some(site) = site(url).filter(|s| s.key.starts_with("https://")) else {
        return false;
    };
    PROTECTED_VIDEO_SITES
        .iter()
        .any(|d| host_matches_domain(&site.host, d))
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &[u8]) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Bay's and Chrome's own pages, extensions and DevTools exist only in Chromium.
fn chromium_only(url: &str) -> bool {
    const PREFIXES: [&[u8]; 6] = [
        b"bay:",
        b"chrome:",
        b"chrome-extension:",
        b"chrome-untrusted:",
        b"devtools:",
        b"view-source:",
    ];
    PREFIXES
        .iter()
        .any(|p| starts_with_ignore_ascii_case(url, p))
}

fn web_or_file(url: &str) -> bool {
    starts_with_ignore_ascii_case(url, b"http:")
        || starts_with_ignore_ascii_case(url, b"https:")
        || starts_with_ignore_ascii_case(url, b"file:")
}

impl Settings {
    /// "automatic", "chromium" or "webkit".
    pub fn engine_mode(&self) -> &str {
        self.str("engineMode").unwrap_or("automatic")
    }

    pub fn default_engine(&self) -> &str {
        self.str("defaultEngine").unwrap_or(CHROMIUM)
    }

    pub fn streaming_in_webkit(&self) -> bool {
        self.flag("streamingInWebKit").unwrap_or(true)
    }

    fn has_site_engines(&self) -> bool {
        self.0
            .get("siteEngines")
            .and_then(Value::as_object)
            .is_some_and(|m| !m.is_empty())
    }

    /// The person's rule for a site's registrable domain.
    pub fn site_engine(&self, domain: &str) -> Option<&str> {
        self.0
            .get("siteEngines")
            .and_then(|m| m.get(domain))
            .and_then(Value::as_str)
    }

    /// The one engine every page opens in, in Chromium or WebKit mode.
    fn single_engine(&self) -> Option<&str> {
        match self.engine_mode() {
            "automatic" => None,
            mode => Some(mode),
        }
    }
}

/// The settings engine choice reads, with whether WebKit is there.
#[derive(Clone, Copy)]
struct Rules<'a> {
    settings: &'a Settings,
    webkit_on: bool,
}

impl Rules<'_> {
    fn can_use_webkit(&self, url: &str) -> bool {
        self.webkit_on && !url.is_empty() && web_or_file(url)
    }

    fn default_engine(&self) -> String {
        if !self.webkit_on {
            return CHROMIUM.to_owned();
        }
        self.settings
            .single_engine()
            .unwrap_or(self.settings.default_engine())
            .to_owned()
    }

    fn site_rule(&self, url: &str) -> Option<String> {
        if !self.settings.has_site_engines() {
            return None;
        }
        site_domain_of(url).and_then(|d| self.settings.site_engine(&d).map(str::to_owned))
    }

    fn chosen_engine(&self, url: &str) -> Option<String> {
        if !self.can_use_webkit(url) {
            return None;
        }
        self.settings
            .single_engine()
            .map(str::to_owned)
            .or_else(|| self.site_rule(url))
            .or_else(|| {
                (self.settings.streaming_in_webkit() && protected_video_site(url))
                    .then(|| WEBKIT.to_owned())
            })
    }

    fn engine_for_url(&self, url: &str) -> String {
        if !self.can_use_webkit(url) {
            return CHROMIUM.to_owned();
        }
        self.chosen_engine(url)
            .unwrap_or_else(|| self.default_engine())
    }
}

/// What a tab's engine switch offers (Site Controls, the tab menu, the command bar): its page's engine and the other
/// one, its site and the site's rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineSwitch {
    pub engine: String,
    pub other: String,
    pub site: String,
    pub rule: Option<String>,
}

impl Browser {
    fn rules(&self) -> Rules<'_> {
        Rules {
            settings: &self.settings,
            webkit_on: self.webkit_on,
        }
    }

    /// WebKit is there to open pages in: the build has it, and Bay hasn't switched it off.
    pub fn webkit_on(&self) -> bool {
        self.webkit_on
    }

    pub fn set_webkit_on(&mut self, on: bool) {
        self.webkit_on = on;
    }

    /// A page WebKit can show: a web page or a file, while WebKit is on.
    pub fn can_use_webkit(&self, url: &str) -> bool {
        self.rules().can_use_webkit(url)
    }

    /// The engine pages open in when nothing else decides: the mode's, else the default engine.
    pub fn default_engine(&self) -> String {
        self.rules().default_engine()
    }

    /// The person's rule for a page's site.
    pub fn site_rule(&self, url: &str) -> Option<String> {
        self.rules().site_rule(url)
    }

    /// The engine a page's site asks for, if anything does: the mode's single engine, the site's rule, then WebKit
    /// for a streaming site.
    pub fn chosen_engine(&self, url: &str) -> Option<String> {
        self.rules().chosen_engine(url)
    }

    /// A fresh page's engine at an address: Chromium for Bay's own pages, else its site's choice, else the default.
    pub fn engine_for_url(&self, url: &str) -> String {
        self.rules().engine_for_url(url)
    }

    fn engine_of_str<'a>(&'a self, t: &'a Tab, depth: u8) -> &'a str {
        let address = page_address(t);
        if !self.webkit_on || chromium_only(address) {
            return CHROMIUM;
        }
        if let Some(engine) = &t.engine {
            return engine.as_str();
        }
        if let Some(id) = &t.adopt_id {
            if id.starts_with("webkit:") {
                return WEBKIT;
            }
            if id.starts_with("nncore:") || id.starts_with("tab:") {
                return CHROMIUM;
            }
            if let Some(source) = id
                .strip_prefix("clone:")
                .and_then(|s| self.tabs.get(s))
                .filter(|_| depth < 8)
            {
                return self.engine_of_str(source, depth + 1);
            }
        }
        if let Some(single) = self.settings.single_engine() {
            return single;
        }
        // Session restore drops the last page's engine, but keeps the person's per-site tab pick.
        if let Some(pick) = tab_pick(t, address) {
            return pick;
        }
        let opener = t.opener_id.as_ref().and_then(|o| self.tabs.get(o));
        if let Some(engine) = opener
            .filter(|o| !o.url.is_empty() || o.navigation.is_some())
            .and_then(|o| o.engine.as_deref())
        {
            return engine;
        }
        let rules = self.rules();
        if !rules.can_use_webkit(address) {
            return CHROMIUM;
        }
        if self.settings.has_site_engines()
            && let Some(domain) = site_domain_of(address)
            && let Some(rule) = self.settings.site_engine(&domain)
        {
            return rule;
        }
        if self.settings.streaming_in_webkit() && protected_video_site(address) {
            return WEBKIT;
        }
        self.settings.default_engine()
    }

    /// Borrowed variant of `tab_engine` avoiding per-tab `String` allocations on hot paths.
    pub fn tab_engine_str(&self, tab_id: &str) -> &str {
        self.tabs
            .get(tab_id)
            .map_or(CHROMIUM, |t| self.engine_of_str(t, 0))
    }

    /// The tab's engine now: its page's, else its adopted page's, the mode's, its pick, its opener's, then its address's.
    pub fn tab_engine(&self, tab_id: &str) -> String {
        self.tab_engine_str(tab_id).to_owned()
    }

    /// The engine the settings want the tab in: Chromium-only pages, the single-engine mode, the tab's own pick, the
    /// site's rule, streaming sites, the default engine.
    pub fn wanted_engine(&self, tab_id: &str) -> String {
        self.wanted_engine_under(&self.settings, tab_id)
    }

    /// The engine `settings` would want the tab in (the ones before a change).
    pub fn wanted_engine_under(&self, settings: &Settings, tab_id: &str) -> String {
        let rules = Rules {
            settings,
            webkit_on: self.webkit_on,
        };
        let Some(t) = self.tabs.get(tab_id) else {
            return CHROMIUM.to_owned();
        };
        let url = page_address(t);
        if !rules.can_use_webkit(url) {
            return CHROMIUM.to_owned();
        }
        if let Some(single) = settings.single_engine() {
            // A page Chromium made for the tab (an extension's, a pop-up) keeps Chromium: extensions exist only there.
            let chromium_driven = t
                .adopt_id
                .as_ref()
                .is_some_and(|a| a.starts_with("nncore:") || a.starts_with("tab:"));
            return if single == WEBKIT && chromium_driven {
                CHROMIUM
            } else {
                single
            }
            .to_owned();
        }
        tab_pick(t, url).map_or_else(|| rules.engine_for_url(url), str::to_owned)
    }

    /// An address the person typed: its site's choice (the tab's pick while it stays on the site), else the default.
    pub fn typed_navigation_engine(&self, tab: &Tab, url: &str) -> String {
        if !self.can_use_webkit(url) {
            return CHROMIUM.to_owned();
        }
        let pick = if self.settings.single_engine().is_none() {
            tab_pick(tab, url)
        } else {
            None
        };
        pick.map_or_else(|| self.engine_for_url(url), str::to_owned)
    }

    /// The engine a tab's icon is marked with: a web page in the engine other pages don't open in.
    pub fn engine_mark(&self, tab_id: &str) -> Option<String> {
        let t = self.tabs.get(tab_id)?;
        if !self.can_use_webkit(shown_address(t)) {
            return None;
        }
        let engine = self.tab_engine(tab_id);
        (engine != self.default_engine()).then_some(engine)
    }

    /// What the tab's engine switch offers: only for a web page in Automatic mode with WebKit there.
    pub fn engine_switch_for(&self, tab_id: &str) -> Option<EngineSwitch> {
        let t = self.tabs.get(tab_id)?;
        let url = shown_address(t);
        let site = site_domain_of(url)?;
        if !self.can_use_webkit(url) || self.settings.engine_mode() != "automatic" {
            return None;
        }
        let engine = self.tab_engine(tab_id);
        Some(EngineSwitch {
            other: other_engine(&engine).to_owned(),
            engine,
            site,
            rule: self.site_rule(url),
        })
    }

    /// A tab keeps the engine its first view chose (persistEngine).
    pub fn keep_engine(&mut self, tab_id: &str, engine: &str) {
        if self.webkit_on
            && let Some(t) = self.tabs.get_mut(tab_id).filter(|t| t.engine.is_none())
        {
            t.engine = Some(engine.to_owned());
        }
    }

    /// The tab's page opens in `engine` at `url`, dropping the page it adopted; a tab with no page just takes the engine.
    pub fn move_to_engine(&mut self, tab_id: &str, engine: &str, url: &str) {
        let Some(t) = self.tabs.get(tab_id) else {
            return;
        };
        let navigation = t.wants_page().then(|| self.navigation_to(url, true));
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.engine = Some(engine.to_owned());
            if navigation.is_some() {
                t.adopt_id = None;
                t.navigation = navigation;
            }
        }
    }

    /// A sleeping tab takes the engine, for when it's next shown: a page Chromium could give it back isn't that one's.
    pub fn take_engine(&mut self, tab_id: &str, engine: &str) {
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.engine = Some(engine.to_owned());
            t.wake_adopt_id = None;
        }
    }

    /// Reopen in… done: the engine stays the tab's while it's on this site, unless the site's own choice already makes
    /// it (a later rule still reaches the tab then).
    pub fn keep_engine_pick(&mut self, tab_id: &str, engine: &str, site: &str) {
        let Some(t) = self.tabs.get(tab_id) else {
            return;
        };
        let follows = self.engine_for_url(shown_address(t)) == engine;
        let pick = (!follows).then(|| EnginePick {
            engine: engine.to_owned(),
            site: site.to_owned(),
            extra: Default::default(),
        });
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.engine_pick = pick;
        }
    }

    /// The site's rule (None removes it), `replacing` another site's when a rule's site was edited.
    pub fn set_site_rule(&mut self, site: &str, engine: Option<&str>, replacing: Option<&str>) {
        let mut rules = self
            .settings
            .value("siteEngines")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        rules.remove(site);
        if let Some(old) = replacing {
            rules.remove(old);
        }
        if let Some(engine) = engine {
            rules.insert(site.to_owned(), engine.into());
        }
        self.update_settings([("siteEngines".to_owned(), Value::Object(rules))]);
    }

    /// The tab's own address, else the one it's going to.
    pub fn shown_address(&self, tab_id: &str) -> &str {
        self.tabs.get(tab_id).map_or("", shown_address)
    }
}

fn shown_address(t: &Tab) -> &str {
    if t.url.is_empty() {
        t.navigation.as_ref().map_or("", |n| n.url.as_str())
    } else {
        &t.url
    }
}

fn page_address(t: &Tab) -> &str {
    t.navigation.as_ref().map_or(&t.url, |n| &n.url)
}

/// The engine the person picked for the tab with Reopen in…, while the tab stays on that site.
pub fn tab_pick<'a>(t: &'a Tab, url: &str) -> Option<&'a str> {
    let pick = t.engine_pick.as_ref()?;
    let engine = pick.engine.as_str();
    (matches!(engine, CHROMIUM | WEBKIT) && Some(&pick.site) == site_domain_of(url).as_ref())
        .then_some(engine)
}
