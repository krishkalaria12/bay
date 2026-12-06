//! A tab's icon before its page has one (components/ui/primitives.tsx FaviconFallback): the host's initial.

use bay_core::input::idn::display_host;

/// The first letter of the page's host, as the sidebar shows it on a tile (no "www.", Unicode for punycode); empty
/// for an address with no host or an IP address, which get a globe instead.
pub fn host_initial(url: &str) -> String {
    let Some(host) = page_host(url) else {
        return String::new();
    };
    if host.starts_with('[') || host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return String::new();
    }
    let shown = display_host(&host.to_lowercase());
    let shown = shown.strip_prefix("www.").unwrap_or(&shown);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_initial_is_the_hosts_first_letter_without_www() {
        assert_eq!(host_initial("https://www.example.com/a"), "E");
        assert_eq!(host_initial("http://user@bay.app:8080/"), "B");
        assert_eq!(host_initial("ftp://files.org"), "F");
    }

    #[test]
    fn addresses_without_a_name_have_no_initial() {
        assert_eq!(host_initial("https://127.0.0.1/"), "");
        assert_eq!(host_initial("http://[::1]/"), "");
        assert_eq!(host_initial("bay://settings"), "");
        assert_eq!(host_initial(""), "");
    }
}
