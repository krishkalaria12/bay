//! Bay's own pages: `bay://history`, and the engine's `chrome://` and `about:` names for them.

use std::borrow::Cow;

pub const APP_SCHEME: &str = "bay";

#[inline]
fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len()
        && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes()))
    .then(|| &s[prefix.len()..])
}

#[inline]
fn may_be_app_url(url: &str) -> bool {
    matches!(
        url.as_bytes().first(),
        Some(b'b' | b'B' | b'c' | b'C' | b'a' | b'A' | b'v' | b'V')
    )
}

#[inline]
fn lowercase_host(host: &str) -> String {
    if host.is_ascii() {
        host.to_ascii_lowercase()
    } else {
        host.to_lowercase()
    }
}

fn split_prefix<'a>(url: &'a str, scheme_colon: &str) -> Option<(&'static str, &'a str, &'a str)> {
    let (view_source, after_vs) = match strip_ascii_prefix(url, "view-source:") {
        Some(rest) => ("view-source:", rest),
        None => ("", url),
    };
    let after_scheme = strip_ascii_prefix(after_vs, scheme_colon)?;
    let after = after_scheme.strip_prefix("//").unwrap_or(after_scheme);
    let host_end = after.find(['/', '?', '#']).unwrap_or(after.len());
    Some((view_source, &after[..host_end], &after[host_end..]))
}

fn split_about(url: &str) -> Option<(&str, &str)> {
    let after = strip_ascii_prefix(url, "about:")?;
    for page in ["blank", "srcdoc"] {
        if let Some(tail) = strip_ascii_prefix(after, page)
            && (tail.is_empty() || tail.starts_with(['?', '#']))
        {
            return None;
        }
    }
    let bytes = after.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let end = bytes[1..]
        .iter()
        .position(|b| !(b.is_ascii_alphanumeric() || *b == b'-'))
        .map_or(bytes.len(), |i| i + 1);
    Some((&after[..end], &after[end..]))
}

pub(crate) fn to_app_url_cow(url: &str) -> Cow<'_, str> {
    if !may_be_app_url(url) {
        return Cow::Borrowed(url);
    }
    if let Some((view_source, host, rest)) =
        split_prefix(url, "bay:").or_else(|| split_prefix(url, "chrome:"))
    {
        return if host.is_empty() {
            Cow::Borrowed(url)
        } else {
            let host_lower = lowercase_host(host);
            Cow::Owned(format!("{view_source}{APP_SCHEME}://{host_lower}{rest}"))
        };
    }
    match split_about(url) {
        Some((host, rest)) => Cow::Owned(format!(
            "{APP_SCHEME}://{}{rest}",
            host.to_ascii_lowercase()
        )),
        None => Cow::Borrowed(url),
    }
}

/// An app or engine page's address as Bay names it: `chrome://x` and `about:x` become `bay://x`.
pub fn to_app_url(url: &str) -> String {
    to_app_url_cow(url).into_owned()
}

/// What the engine loads for an app page's address: `bay://x` becomes `chrome://x`; anything else is as it is.
pub fn to_engine_url(url: &str) -> String {
    if !matches!(url.as_bytes().first(), Some(b'b' | b'B' | b'v' | b'V')) {
        return url.to_owned();
    }
    match split_prefix(url, "bay:") {
        Some((view_source, host, rest)) if !host.is_empty() => {
            format!("{view_source}chrome://{}{rest}", lowercase_host(host))
        }
        _ => url.to_owned(),
    }
}

pub fn is_app_url(url: &str) -> bool {
    strip_ascii_prefix(url, "bay://")
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['/', '?', '#']))
}

/// `bay://<host>` for an app page's address.
pub fn app_url_origin(url: &str) -> Option<String> {
    if !matches!(
        url.as_bytes().first(),
        Some(b'b' | b'B' | b'c' | b'C' | b'a' | b'A')
    ) {
        return None;
    }
    let app = to_app_url_cow(url);
    if !is_app_url(&app) {
        return None;
    }
    split_prefix(&app, "bay:")
        .map(|(_, host, _)| format!("{APP_SCHEME}://{}", lowercase_host(host)))
}
