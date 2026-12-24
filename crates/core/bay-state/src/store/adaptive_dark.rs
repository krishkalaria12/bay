//! Adaptive Dark Mode: while Bay is dark, light websites are darkened at paint time. Off by default. A site can be
//! turned on or off on its own (`adaptiveDarkModeSites`, host → on); a site with no choice follows the setting.
//! The engine (engine/chromium/src/chrome/browser/bay/nn_adaptive_dark.cc) takes the same choices and decides per page.

use serde_json::{Map, Value, json};

use super::{Browser, Settings};

/// The most sites with their own choice, and the longest host name kept.
pub const MAX_SITES: usize = 4096;
pub const MAX_HOST_BYTES: usize = 253;
pub const SETTING_KEY: &str = "adaptiveDarkMode";
pub const SITES_KEY: &str = "adaptiveDarkModeSites";
pub(crate) const KEYS: [&str; 2] = [SETTING_KEY, SITES_KEY];

/// A site's own choice, or none (it follows the setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteChoice {
    Default,
    On,
    Off,
}

/// Why a site's choice can't change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleSiteError {
    /// Not an http(s) page.
    InvalidSite,
    /// The list is full and the site isn't on it.
    LimitReached,
}

/// A web page's site: its exact lowercase host, without sign-in or port. None for anything but http(s).
pub fn site_of(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host.starts_with('[') {
        format!("{}]", host.split(']').next()?)
    } else {
        host.split(':').next()?.to_owned()
    };
    valid_site(&host).then_some(host)
}

/// A host name the list may keep: not empty, not too long, letters, digits and `. - _ : [ ]` only.
pub fn valid_site(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST_BYTES
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        })
}

/// The pages that can adapt: web pages and local files, never the app's own or an extension's.
pub fn covers_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["https://", "http://", "file://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

/// Whether the setting is on (the default for sites with no choice).
pub fn everywhere(settings: &Settings) -> bool {
    settings.flag(SETTING_KEY).unwrap_or(false)
}

/// Each site's own choice, as saved.
pub fn sites(settings: &Settings) -> Map<String, Value> {
    settings
        .value(SITES_KEY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub fn site_choice(settings: &Settings, url: &str) -> SiteChoice {
    let Some(site) = site_of(url) else {
        return SiteChoice::Default;
    };
    match settings
        .value(SITES_KEY)
        .and_then(|sites| sites.get(&site))
        .and_then(Value::as_bool)
    {
        Some(true) => SiteChoice::On,
        Some(false) => SiteChoice::Off,
        None => SiteChoice::Default,
    }
}

/// Whether the page's site is chosen to adapt: its own choice, else the setting.
pub fn chosen_for(settings: &Settings, url: &str) -> bool {
    match site_choice(settings, url) {
        SiteChoice::On => true,
        SiteChoice::Off => false,
        SiteChoice::Default => everywhere(settings),
    }
}

/// Whether the page is darkened: Bay is dark, the page can adapt and its site is chosen.
pub fn adapts(settings: &Settings, url: &str, app_dark: bool) -> bool {
    app_dark && covers_url(url) && chosen_for(settings, url)
}

/// The list with `site` set to `on`; a choice the same as the setting is forgotten.
pub fn sites_with(
    sites: &Map<String, Value>,
    site: &str,
    on: bool,
    everywhere: bool,
) -> Map<String, Value> {
    let mut next = sites.clone();
    if on == everywhere {
        next.shift_remove(site);
    } else {
        next.insert(site.to_owned(), json!(on));
    }
    next
}

/// The saved or synced list as it may be used: valid hosts only, lowercase, boolean choices, at most MAX_SITES.
pub(crate) fn normalize_sites(sites: Option<&Value>) -> Map<String, Value> {
    let mut normalized = Map::new();
    for (site, on) in sites.and_then(Value::as_object).into_iter().flatten() {
        let Some(on) = on.as_bool().filter(|_| valid_site(site)) else {
            continue;
        };
        let site = site.to_ascii_lowercase();
        if normalized.len() < MAX_SITES || normalized.contains_key(&site) {
            normalized.insert(site, json!(on));
        }
    }
    normalized
}

/// Puts the two settings in shape after a load or a write.
pub(crate) fn normalize(settings: &mut Settings) {
    if settings.0.contains_key(SITES_KEY) {
        let sites = normalize_sites(settings.0.get(SITES_KEY));
        settings.set(SITES_KEY, sites);
    }
    if settings.0.get(SETTING_KEY).is_some_and(|v| !v.is_boolean()) {
        settings.set(SETTING_KEY, false);
    }
}

impl Browser {
    /// Turns the page's site the other way from how it is now; whether it's on afterwards.
    pub fn toggle_adaptive_dark_site(&mut self, url: &str) -> Result<bool, ToggleSiteError> {
        let site = site_of(url).ok_or(ToggleSiteError::InvalidSite)?;
        let on = !chosen_for(&self.settings, url);
        let everywhere = everywhere(&self.settings);
        let sites = sites(&self.settings);
        if on != everywhere && !sites.contains_key(&site) && sites.len() >= MAX_SITES {
            return Err(ToggleSiteError::LimitReached);
        }
        let next = sites_with(&sites, &site, on, everywhere);
        self.update_settings([(SITES_KEY.to_owned(), Value::Object(next))]);
        Ok(on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with(everywhere: bool, sites: &[(&str, bool)]) -> Settings {
        let mut settings = Settings::default();
        settings.set(SETTING_KEY, everywhere);
        let sites: Map<String, Value> = sites
            .iter()
            .map(|(site, on)| ((*site).to_owned(), json!(on)))
            .collect();
        settings.set(SITES_KEY, sites);
        settings
    }

    fn browser_with(everywhere: bool, sites: &[(&str, bool)]) -> Browser {
        let mut b = Browser::new(crate::store::resolve_typed, || 1_764_000_000_000.0);
        b.settings = settings_with(everywhere, sites);
        b
    }

    #[test]
    fn a_site_is_its_exact_lowercase_host() {
        assert_eq!(
            site_of("https://Docs.Example.com/a?b#c").as_deref(),
            Some("docs.example.com")
        );
        assert_eq!(
            site_of("http://user:pw@example.com:8080/").as_deref(),
            Some("example.com")
        );
        assert_eq!(site_of("http://[::1]:3000/").as_deref(), Some("[::1]"));
        assert_eq!(site_of("file:///tmp/a.html"), None);
        assert_eq!(site_of("bay://settings"), None);
        assert_eq!(site_of("https://"), None);
        assert_eq!(site_of(&format!("https://{}.com/", "a".repeat(260))), None);
    }

    #[test]
    fn the_default_is_off_and_dark_mode_is_required() {
        assert!(!everywhere(&Settings::default()));
        assert!(!adapts(&Settings::default(), "https://example.com/", true));
        let on = settings_with(true, &[]);
        assert!(adapts(&on, "https://example.com/", true));
        assert!(adapts(&on, "file:///tmp/page.html", true));
        assert!(!adapts(&on, "https://example.com/", false));
        assert!(!adapts(&on, "bay://settings", true));
        assert!(!adapts(&on, "chrome-extension://abc/popup.html", true));
    }

    #[test]
    fn a_site_choice_beats_the_default_both_ways() {
        let settings = settings_with(true, &[("off.example", false), ("on.example", true)]);
        assert_eq!(
            site_choice(&settings, "https://off.example/"),
            SiteChoice::Off
        );
        assert!(!adapts(&settings, "https://off.example/x", true));
        let off = settings_with(false, &[("on.example", true)]);
        assert!(adapts(&off, "https://on.example/", true));
        assert!(!adapts(&off, "https://other.example/", true));
    }

    #[test]
    fn toggling_a_site_back_to_the_default_forgets_it() {
        let mut b = browser_with(true, &[]);
        assert_eq!(
            b.toggle_adaptive_dark_site("https://news.example/"),
            Ok(false)
        );
        assert_eq!(
            b.settings.value(SITES_KEY),
            Some(&json!({"news.example": false}))
        );
        assert_eq!(
            b.toggle_adaptive_dark_site("https://news.example/"),
            Ok(true)
        );
        assert_eq!(b.settings.value(SITES_KEY), Some(&json!({})));
        assert_eq!(
            b.toggle_adaptive_dark_site("bay://settings"),
            Err(ToggleSiteError::InvalidSite)
        );
    }

    #[test]
    fn the_site_list_is_capped_for_new_sites_only() {
        let sites: Vec<(String, bool)> = (0..MAX_SITES)
            .map(|i| (format!("s{i}.example"), true))
            .collect();
        let refs: Vec<(&str, bool)> = sites.iter().map(|(s, on)| (s.as_str(), *on)).collect();
        let mut full = browser_with(false, &refs);
        assert_eq!(
            full.toggle_adaptive_dark_site("https://new.example/"),
            Err(ToggleSiteError::LimitReached)
        );
        assert_eq!(sites_of(&full).len(), MAX_SITES);
        assert_eq!(
            full.toggle_adaptive_dark_site("https://s1.example/"),
            Ok(false)
        );
    }

    fn sites_of(b: &Browser) -> Map<String, Value> {
        sites(&b.settings)
    }

    #[test]
    fn saved_and_written_site_lists_are_normalized_before_use() {
        let mut raw = Map::new();
        raw.insert("bad host/".into(), json!(true));
        raw.insert("UPPER.EXAMPLE".into(), json!(false));
        raw.insert("upper.example".into(), json!(true));
        raw.insert("not-a-bool.example".into(), json!("yes"));
        for i in 1..MAX_SITES {
            raw.insert(format!("s{i}.example"), json!(true));
        }
        raw.insert("overflow.example".into(), json!(false));
        let mut saved = Map::new();
        saved.insert(SITES_KEY.into(), Value::Object(raw.clone()));
        saved.insert(SETTING_KEY.into(), json!("on"));
        let loaded = Settings::restore(saved);
        let mut b = Browser::new(crate::store::resolve_typed, || 1_764_000_000_000.0);
        b.update_settings([(SITES_KEY.to_owned(), Value::Object(raw))]);
        let sites = sites(&loaded);
        assert_eq!(sites, sites_of(&b));
        assert_eq!(sites.len(), MAX_SITES);
        assert!(!sites.contains_key("bad host/"));
        assert!(!sites.contains_key("not-a-bool.example"));
        assert_eq!(sites.get("upper.example"), Some(&json!(true)));
        assert!(!sites.contains_key("UPPER.EXAMPLE"));
        assert!(!sites.contains_key("overflow.example"));
        assert!(!everywhere(&loaded));
    }
}
