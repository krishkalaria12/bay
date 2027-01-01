//! Tracking parameters taken out of addresses (`utm_*`, `fbclid`, a site's own sharing marks).

const GLOBAL_PARAMS: &[&str] = &[
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "gad_source",
    "gad_campaignid",
    "_ga",
    "_gl",
    "srsltid",
    "fbclid",
    "igshid",
    "msclkid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "yclid",
    "ysclid",
    "rdt_cid",
    "epik",
    "mc_cid",
    "mc_eid",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "elqtrackid",
    "elqtrack",
    "vero_id",
    "vero_conv",
    "_kx",
    "__s",
    "oly_anon_id",
    "oly_enc_id",
    "_openstat",
    "wickedid",
    "rb_clickid",
    "s_cid",
    "irclickid",
    "cjevent",
    "sscid",
    "zanpid",
    "ranmid",
    "raneaid",
    "ransiteid",
    "trk_contact",
    "trk_msg",
    "trk_module",
    "trk_sid",
];

const GLOBAL_PREFIXES: &[&str] = &["utm_", "pk_", "mtm_", "piwik_", "matomo_", "hsa_", "stm_"];

struct SiteParams {
    hosts: &'static [&'static str],
    params: &'static [&'static str],
    prefixes: &'static [&'static str],
}

const SITE_PARAMS: &[SiteParams] = &[
    SiteParams {
        hosts: &["youtube.com", "youtu.be", "music.youtube.com"],
        params: &["si", "pp", "feature"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["open.spotify.com"],
        params: &["si", "nd", "context"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["instagram.com"],
        params: &["igsh", "img_index"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["x.com", "twitter.com"],
        params: &["s", "t", "ref_src", "ref_url"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["threads.net", "threads.com"],
        params: &["xmt", "slof"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["tiktok.com"],
        params: &[
            "is_from_webapp",
            "sender_device",
            "sender_web_id",
            "_r",
            "_t",
        ],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["linkedin.com"],
        params: &[
            "trk",
            "trackingid",
            "lipi",
            "midtoken",
            "midsig",
            "trkemail",
            "eid",
        ],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["reddit.com"],
        params: &["share_id", "ref_source", "ref_campaign"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["medium.com"],
        params: &["source"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &["facebook.com"],
        params: &["mibextid", "sfnsn", "rdid", "share_url"],
        prefixes: &[],
    },
    SiteParams {
        hosts: &[
            "amazon.com",
            "amazon.co.uk",
            "amazon.de",
            "amazon.fr",
            "amazon.it",
            "amazon.es",
            "amazon.ca",
            "amazon.co.jp",
            "amazon.in",
            "amazon.com.au",
        ],
        params: &[
            "_encoding",
            "psc",
            "ref",
            "ref_",
            "tag",
            "linkcode",
            "linkid",
            "camp",
            "creative",
            "creativeasin",
            "content-id",
            "crid",
            "sprefix",
            "qid",
            "sr",
            "dib",
            "dib_tag",
        ],
        prefixes: &["pd_rd_", "pf_rd_"],
    },
];

#[inline]
fn host_matches_ascii(bare_host: &str, rule_host: &str) -> bool {
    let blen = bare_host.len();
    let hlen = rule_host.len();
    if blen == hlen {
        bare_host.eq_ignore_ascii_case(rule_host)
    } else if blen > hlen {
        bare_host.as_bytes()[blen - hlen - 1] == b'.'
            && bare_host.as_bytes()[blen - hlen..].eq_ignore_ascii_case(rule_host.as_bytes())
    } else {
        false
    }
}

#[inline]
fn host_matches_lower(bare_lower: &str, rule_host: &str) -> bool {
    let blen = bare_lower.len();
    let hlen = rule_host.len();
    if blen == hlen {
        bare_lower == rule_host
    } else if blen > hlen {
        bare_lower.as_bytes()[blen - hlen - 1] == b'.' && bare_lower.ends_with(rule_host)
    } else {
        false
    }
}

#[inline]
fn param_matches_ascii(name: &str, params: &[&str], prefixes: &[&str]) -> bool {
    params.iter().any(|p| name.eq_ignore_ascii_case(p))
        || prefixes.iter().any(|p| {
            name.len() >= p.len() && name.as_bytes()[..p.len()].eq_ignore_ascii_case(p.as_bytes())
        })
}

#[inline]
fn param_matches_lower(key: &str, params: &[&str], prefixes: &[&str]) -> bool {
    params.contains(&key) || prefixes.iter().any(|p| key.starts_with(p))
}

pub fn is_tracking_param(name: &str, hostname: &str) -> bool {
    if name.is_ascii() {
        if param_matches_ascii(name, GLOBAL_PARAMS, GLOBAL_PREFIXES) {
            return true;
        }
        if hostname.is_ascii() {
            let bare = hostname
                .get(..4)
                .filter(|p| p.eq_ignore_ascii_case("www."))
                .map_or(hostname, |_| &hostname[4..]);
            return SITE_PARAMS.iter().any(|rule| {
                rule.hosts.iter().any(|h| host_matches_ascii(bare, h))
                    && param_matches_ascii(name, rule.params, rule.prefixes)
            });
        }
        let lower_host = hostname.to_lowercase();
        let bare = lower_host.strip_prefix("www.").unwrap_or(&lower_host);
        return SITE_PARAMS.iter().any(|rule| {
            rule.hosts.iter().any(|h| host_matches_lower(bare, h))
                && param_matches_ascii(name, rule.params, rule.prefixes)
        });
    }
    let key = name.to_lowercase();
    if param_matches_lower(&key, GLOBAL_PARAMS, GLOBAL_PREFIXES) {
        return true;
    }
    let lower_host = hostname.to_lowercase();
    let bare = lower_host.strip_prefix("www.").unwrap_or(&lower_host);
    SITE_PARAMS.iter().any(|rule| {
        rule.hosts.iter().any(|h| host_matches_lower(bare, h))
            && param_matches_lower(&key, rule.params, rule.prefixes)
    })
}

/// The tracking-parameter table as JSON (`{ global, prefixes, sites: [{ hosts, params, prefixes }] }`), for the engines,
/// which strip the same parameters from main-frame navigations.
#[uniffi::export]
pub fn tracking_parameters_json() -> String {
    serde_json::json!({
        "global": GLOBAL_PARAMS,
        "prefixes": GLOBAL_PREFIXES,
        "sites": SITE_PARAMS
            .iter()
            .map(|site| serde_json::json!({ "hosts": site.hosts, "params": site.params, "prefixes": site.prefixes }))
            .collect::<Vec<_>>(),
    })
    .to_string()
}

/// The address without its tracking parameters.
#[uniffi::export]
pub fn clean_url(url: &str) -> String {
    if !url.contains('?') {
        return url.to_owned();
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return url.to_owned();
    }
    let hostname = parsed.host_str().unwrap_or_default();
    bay_url::strip_tracking(url, |name| is_tracking_param(name, hostname))
        .unwrap_or_else(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_preserves_signed_links_byte_for_byte() {
        for url in [
            "https://bucket.s3.amazonaws.com/a%2Fb?utm_source=x&X-Amz-Signature=ab%2F&x=1&x=2#top",
            "https://storage.googleapis.com/b/a?X-Goog-%53ignature=ab+cd&fbclid=q",
            "https://d.example/file?Expires=5&gclid=x&Signature=xyz&Key-Pair-Id=1",
            "https://youtu.be/clip?si=abc&SIG=ab%2Bc",
        ] {
            assert_eq!(clean_url(url), url);
        }
        assert_eq!(
            clean_url("https://youtu.be/clip?si=x&v=1&v=%2F&utm_source=sig#Signature"),
            "https://youtu.be/clip?v=1&v=%2F#Signature"
        );
    }

    #[test]
    fn zero_alloc_tracking_param_matches_case_subdomains_and_unicode() {
        assert!(is_tracking_param("UTM_SOURCE", "EXAMPLE.COM"));
        assert!(is_tracking_param("FBCLID", "example.com"));
        assert!(is_tracking_param("SI", "WWW.YOUTUBE.COM"));
        assert!(is_tracking_param("si", "m.youtube.com"));
        assert!(is_tracking_param("PD_RD_W", "smile.amazon.co.uk"));
        assert!(!is_tracking_param("si", "notyoutube.com"));
        assert!(!is_tracking_param("v", "youtube.com"));
        assert!(!is_tracking_param("q", "www.google.com"));
        assert!(is_tracking_param("si", "café.youtube.com"));
        assert!(!is_tracking_param("café", "www.youtube.com"));
        assert!(is_tracking_param("utm_café", "www.example.com"));
    }
}
