use std::collections::HashSet;

use percent_encoding::percent_decode_str;
use serde::Deserialize;
use url::Url;

use crate::modifiers::host_matches;

/// Tracking parameters to strip from navigations (`@bay/core` `TRACKING_PARAMS`).
#[derive(Debug, Default, Deserialize)]
pub struct TrackingParams {
    global: HashSet<String>,
    prefixes: Vec<String>,
    sites: Vec<SiteParams>,
}

#[derive(Debug, Deserialize)]
struct SiteParams {
    hosts: Vec<String>,
    params: Vec<String>,
    #[serde(default)]
    prefixes: Vec<String>,
}

impl TrackingParams {
    pub fn from_json(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    pub fn clean(&self, url: &str) -> Option<String> {
        let query_start = url
            .find(['?', '#'])
            .filter(|&i| url[i..].starts_with('?'))?;
        let parsed = Url::parse(url).ok()?;
        let hostname = matches!(parsed.scheme(), "http" | "https")
            .then(|| parsed.host_str())??
            .to_ascii_lowercase();
        let (base, rest) = url.split_at(query_start);
        let (query, hash) = rest.find('#').map_or((rest, ""), |i| rest.split_at(i));
        let pairs: Vec<&str> = query[1..].split('&').collect();
        let kept: Vec<&str> = pairs
            .iter()
            .copied()
            .filter(|pair| {
                !pair.is_empty()
                    && !self.is_tracking(
                        &decode_name(pair.split('=').next().unwrap_or("")),
                        &hostname,
                    )
            })
            .collect();
        if kept.len() == pairs.len() {
            return None;
        }
        let query = if kept.is_empty() {
            String::new()
        } else {
            format!("?{}", kept.join("&"))
        };
        Some(format!("{base}{query}{hash}"))
    }

    fn is_tracking(&self, name: &str, hostname: &str) -> bool {
        if self.global.contains(name) || self.prefixes.iter().any(|p| name.starts_with(p.as_str()))
        {
            return true;
        }
        let host = hostname.strip_prefix("www.").unwrap_or(hostname);
        self.sites
            .iter()
            .filter(|site| site.hosts.iter().any(|h| host_matches(host, h)))
            .any(|site| {
                site.params.iter().any(|p| p == name)
                    || site.prefixes.iter().any(|p| name.starts_with(p.as_str()))
            })
    }
}

fn decode_name(raw: &str) -> String {
    let plus_spaced = raw.replace('+', " ");
    percent_decode_str(&plus_spaced)
        .decode_utf8()
        .map_or_else(|_| raw.to_lowercase(), |s| s.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> TrackingParams {
        TrackingParams::from_json(
            r#"{"global":["gclid","fbclid"],"prefixes":["utm_"],"sites":[{"hosts":["youtube.com"],"params":["si"]}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn strips_global_prefixed_and_site_parameters() {
        let p = params();
        assert_eq!(
            p.clean("https://a.com/x?utm_source=n&id=4&gclid=9#top")
                .as_deref(),
            Some("https://a.com/x?id=4#top")
        );
        assert_eq!(
            p.clean("https://www.youtube.com/watch?v=1&si=abc")
                .as_deref(),
            Some("https://www.youtube.com/watch?v=1")
        );
        assert_eq!(
            p.clean("https://a.com/?fbclid=1").as_deref(),
            Some("https://a.com/")
        );
        assert_eq!(
            p.clean("https://a.com/?UTM%5FSOURCE=1&q=2").as_deref(),
            Some("https://a.com/?q=2")
        );
    }

    #[test]
    fn leaves_clean_and_non_web_urls_alone() {
        let p = params();
        assert_eq!(p.clean("https://a.com/x?id=4"), None);
        assert_eq!(p.clean("https://a.com/#utm_source=1"), None);
        assert_eq!(p.clean("https://other.com/?si=1"), None);
        assert_eq!(p.clean("mailto:a@b.c?utm_source=1"), None);
    }
}
