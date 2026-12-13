//! Saved Space destinations match whole DNS labels. Both hosts use the same URL parser,
//! so credentials, text elsewhere in a URL and lookalike suffixes cannot pick a Space.

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpaceRoute {
    pub domain: String,
    pub space_id: String,
}

/// Canonicalize a bare domain from the rule editor. Do not accept a URL, port or wildcard.
pub fn domain_key(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('.');
    if value.is_empty()
        || value.contains(['/', '?', '#', '@', '\\', ':', '*', '%'])
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url::Host::Domain(domain) = url::Host::parse(value).ok()? else {
        return None;
    };
    if domain.len() > 253
        || !domain.contains('.')
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(domain)
}

/// Only domain keys are persisted, never paths or query strings.
#[uniffi::export]
pub fn link_domain(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "https" | "http")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    domain_key(parsed.domain()?)
}

pub fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// The hosts separately exclude popup dispositions, private sessions and same-tab loads.
/// Some login flows also open ordinary links in a new tab. Keep those with their opener.
pub fn eligible_tab_link(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let sign_in = |part: &str| {
        matches!(
            part,
            "login"
                | "signin"
                | "sign-in"
                | "log-in"
                | "oauth"
                | "oauth2"
                | "authorize"
                | "auth"
                | "sso"
                | "saml"
                | "callback"
                | "oidc"
        )
    };
    !url.host_str()
        .is_some_and(|host| host.split('.').any(sign_in))
        && !url.path().to_ascii_lowercase().split('/').any(sign_in)
        && !url.query_pairs().any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "client_id"
                    | "response_type"
                    | "redirect_uri"
                    | "code"
                    | "id_token"
                    | "access_token"
                    | "samlrequest"
                    | "samlresponse"
            )
        })
        && !url
            .fragment()
            .is_some_and(|part| part.contains("access_token=") || part.contains("id_token="))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        Action,
        handle::BrowserStore,
        model::{create_tab, personal_space},
    };

    #[test]
    fn canonical_domains_reject_impostors_and_invalid_destinations() {
        assert_eq!(
            link_domain("https://CAFÉ.example.:8080/1"),
            Some("xn--caf-dma.example".into())
        );
        for value in [
            "https://github.com@evil.example",
            "data:text/plain,site.example",
            "http://localhost",
            "http://127.0.0.1",
        ] {
            assert_eq!(link_domain(value), None);
        }
        for value in [
            "https://site.example",
            "site.example:443",
            "*.site.example",
            "a..example",
            "example",
        ] {
            assert_eq!(domain_key(value), None);
        }
        assert!(eligible_tab_link("https://example.org/news"));
        for value in [
            "https://login.example.org/",
            "https://example.org/OAuth2/start",
            "https://example.org/?client_id=x",
            "https://example.org/#access_token=x",
        ] {
            assert!(!eligible_tab_link(value));
        }
    }

    #[test]
    fn phone_rules_survive_restart_choose_longest_domain_and_forget_deleted_spaces() {
        let directory = tempfile::tempdir().unwrap();
        let open = || {
            BrowserStore::open(
                directory.path().to_string_lossy().into_owned(),
                "home".into(),
                0,
            )
        };
        let store = open();
        let mut space = personal_space();
        space.id = "work".into();
        store.dispatch(Action::CreateSpace {
            space,
            blank_tab: create_tab("work-tab", 1, "", false, "work"),
        });
        assert!(!store.set_space_route("example.org".into(), Some("missing".into())));
        assert!(store.set_space_route("EXAMPLE.org".into(), Some("work".into())));
        assert!(store.set_space_route("docs.example.org".into(), Some("personal".into())));
        store.flush().unwrap();
        drop(store);
        let store = open();
        let route = |url: &str| store.space_route(url.into(), false).map(|r| r.space_id);
        assert_eq!(route("https://example.org/p"), Some("work".into()));
        assert_eq!(route("https://blog.example.org/"), Some("work".into()));
        assert_eq!(
            route("https://v2.docs.example.org/"),
            Some("personal".into())
        );
        assert_eq!(route("https://evil-example.org/"), None);
        assert_eq!(route("https://example.org.evil.net/"), None);
        assert_eq!(route("https://example.org/oauth/"), None);
        assert_eq!(store.space_route("https://example.org/".into(), true), None);
        store.dispatch(Action::NewTab {
            tab: create_tab("copy", 2, "https://docs.example.org/", false, "personal"),
            background: false,
        });
        assert_eq!(store.snapshot().active_space_id, "personal");
        store.dispatch(Action::NewTab {
            tab: create_tab("behind", 3, "https://example.org/", false, "work"),
            background: true,
        });
        assert_eq!(store.snapshot().active_tab_id, "copy");
        store.dispatch(Action::DeleteSpace {
            id: "work".into(),
            blank_tab: create_tab("blank", 4, "", false, "personal"),
        });
        assert_eq!(route("https://example.org/"), None);
        assert!(store.set_space_route("docs.example.org".into(), None));
        assert!(store.space_routes().is_empty());
    }
}
