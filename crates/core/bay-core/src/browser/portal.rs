//! Only main-frame reports enter this policy. No URL guesses, TLS errors, redirects or
//! network requests. A hotspot may return HTTP 511 in place of the requested document.
use crate::input::address::is_web_url;

/// `code` is the engine's machine-readable error, never a localized description.
/// A 511 from an authenticated HTTPS origin isn't evidence of an intercepting hotspot.
#[uniffi::export]
pub fn network_sign_in(url: &str, code: &str, captive: bool) -> bool {
    if !is_web_url(url) {
        return false;
    }
    if code == "HTTP_511" {
        return url
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"));
    }
    captive
        && matches!(
            code.strip_prefix("net::").unwrap_or(code),
            "ERR_INTERNET_DISCONNECTED"
                | "ERR_NETWORK_CHANGED"
                | "ERR_NAME_NOT_RESOLVED"
                | "ERR_ADDRESS_UNREACHABLE"
                | "ERR_CONNECTION_REFUSED"
                | "ERR_CONNECTION_TIMED_OUT"
                | "ERR_TIMED_OUT"
                | "ERR_CONNECTION_RESET"
                | "ERR_CONNECTION_CLOSED"
                | "ERR_DNS_TIMED_OUT"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_requires_a_positive_signal_and_a_network_failure() {
        let url = "https://example.org/article";
        for code in [
            "ERR_INTERNET_DISCONNECTED",
            "net::ERR_NAME_NOT_RESOLVED",
            "ERR_TIMED_OUT",
        ] {
            assert!(!network_sign_in(url, code, false));
            assert!(network_sign_in(url, code, true));
        }
        for code in [
            "ERR_CERT_AUTHORITY_INVALID",
            "net::ERR_CERT_DATE_INVALID",
            "ERR_SSL_PROTOCOL_ERROR",
            "NSURLErrorDomain:-1202",
            "ERR_BLOCKED_BY_CLIENT",
            "ERR_ABORTED",
            "ERR_FAILED",
            "ERR_TIMED_OUT ERR_CERT",
            "HTTP_511",
            "",
        ] {
            assert!(!network_sign_in(url, code, true), "{code}");
        }
    }

    #[test]
    fn portal_fallback_only_accepts_an_explicit_http_challenge() {
        let url = "http://example.org/login";
        assert!(network_sign_in(url, "HTTP_511", false));
        for code in [
            "HTTP_401",
            "HTTP_407",
            "HTTP_302",
            "HTTP_200",
            "511",
            "ERR_TIMED_OUT",
        ] {
            assert!(!network_sign_in(url, code, false));
        }
        for other in [
            "http://user:pass@example.com",
            "file:///login",
            "bay://login",
            "data:text/html,511",
            "invalid",
        ] {
            assert!(!network_sign_in(other, "HTTP_511", true));
            assert!(!network_sign_in(other, "ERR_TIMED_OUT", true));
        }
    }
}
