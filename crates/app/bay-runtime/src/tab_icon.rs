//! A tab's icon before its page has one (components/ui/primitives.tsx FaviconFallback): the host's initial.

use bay_core::input::idn::display_host;
use bay_state::Browser;

/// Keep the page's icon for cancellation, but bypass every site-derived icon
/// (including cache hits and bundled icons) while a different site is pending.
pub fn show_globe(b: &Browser, tab_id: &str) -> bool {
    b.live.get(tab_id).is_some_and(|l| l.pending_site_change)
        && b.tabs.get(tab_id).is_some_and(|t| t.custom_icon.is_none())
}

/// The parts before a site's name that say nothing about it.
const PLAIN_PARTS: [&str; 5] = ["www.", "web.", "app.", "open.", "m."];

/// The letter that stands for a site with no icon, everywhere: the first of its name ("web.telegram.org" is T, Unicode
/// for punycode). Empty for an address with no host or an IP address, which get a globe instead.
pub fn host_initial(url: &str) -> String {
    let Some(host) = page_host(url) else {
        return String::new();
    };
    if host.starts_with('[') || host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return String::new();
    }
    let shown = display_host(&host.to_lowercase());
    let shown = PLAIN_PARTS
        .iter()
        .find_map(|part| shown.strip_prefix(part).filter(|rest| rest.contains('.')))
        .unwrap_or(&shown);
    shown
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// The host of an http(s) or ftp address (`^(?:https?|ftp)://(?:[^@/?#]*@)?([^/?#:]+)`).
fn page_host(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    if !["http", "https", "ftp"]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(scheme))
    {
        return None;
    }
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if host.starts_with('[') {
        host
    } else {
        &host[..host.find(':').unwrap_or(host.len())]
    };
    (!host.is_empty()).then_some(host)
}
