//! Which failure an engine's load error is. Chromium's net:: codes (Android) and NSURLError descriptions (iOS) for the
//! failures people actually hit.

use std::sync::LazyLock;

use regex::Regex;

/// Which failure it was, so the screen can say it in the reader's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PageErrorId {
    Offline,
    NotFound,
    Timeout,
    Refused,
    Certificate,
    Unknown,
}

static KNOWN: LazyLock<[(Regex, PageErrorId); 5]> = LazyLock::new(|| {
    use PageErrorId::{Certificate, NotFound, Offline, Refused, Timeout};
    [
        (
            "INTERNET_DISCONNECTED|NETWORK_CHANGED|appears to be offline|network connection was lost",
            Offline,
        ),
        (
            "NAME_NOT_RESOLVED|hostname could not be found",
            NotFound,
        ),
        ("TIMED_OUT|timed out", Timeout),
        (
            "CONNECTION_REFUSED|ADDRESS_UNREACHABLE|could not connect to the server",
            Refused,
        ),
        ("CERT|SSL|certificate|secure connection", Certificate),
    ]
    .map(|(pattern, id)| (Regex::new(&format!("(?i-u:{pattern})")).unwrap(), id))
});

/// Which of the known failures a load failure is, or `Unknown` when none matches.
fn page_error_id(message: &str) -> PageErrorId {
    KNOWN
        .iter()
        .find(|(pattern, _)| pattern.is_match(message))
        .map_or(PageErrorId::Unknown, |(_, id)| *id)
}

/// What the screen for a page that failed to load says, and whether it can fix itself.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageErrorNotice {
    pub id: PageErrorId,
    /// The words' key: one sentence.
    pub message: String,
    /// The phone was offline, so the app loads the page again when the connection returns.
    pub offline: bool,
}

/// `connected` is whether the phone has a connection. Without one a site can't be found or reached either, and that says
/// nothing about the site. A certificate that failed was reached, so it stays what it is.
#[uniffi::export]
pub fn page_error_notice(message: &str, connected: bool) -> PageErrorNotice {
    let id = match page_error_id(message) {
        PageErrorId::Certificate => PageErrorId::Certificate,
        _ if !connected => PageErrorId::Offline,
        id => id,
    };
    let message = match id {
        PageErrorId::Offline => "pageError.offline.sentence",
        PageErrorId::NotFound => "pageError.notFound.sentence",
        PageErrorId::Timeout => "pageError.timeout.sentence",
        PageErrorId::Refused => "pageError.refused.sentence",
        PageErrorId::Certificate => "pageError.certificate.sentence",
        PageErrorId::Unknown => "pageError.unknown.sentence",
    };
    PageErrorNotice {
        id,
        message: message.into(),
        offline: id == PageErrorId::Offline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::message;

    #[test]
    fn every_failure_has_one_sentence_and_only_being_offline_loads_again_by_itself() {
        for (text, connected, id) in [
            ("net::ERR_INTERNET_DISCONNECTED", true, PageErrorId::Offline),
            (
                "The network connection was lost.",
                true,
                PageErrorId::Offline,
            ),
            ("net::ERR_NAME_NOT_RESOLVED", true, PageErrorId::NotFound),
            ("net::ERR_NAME_NOT_RESOLVED", false, PageErrorId::Offline),
            ("The request timed out.", true, PageErrorId::Timeout),
            ("net::ERR_CONNECTION_REFUSED", true, PageErrorId::Refused),
            (
                "net::ERR_CERT_DATE_INVALID",
                false,
                PageErrorId::Certificate,
            ),
            ("net::ERR_FAILED", true, PageErrorId::Unknown),
            ("net::ERR_FAILED", false, PageErrorId::Offline),
        ] {
            let notice = page_error_notice(text, connected);
            assert_eq!(notice.id, id, "{text}");
            assert_eq!(notice.offline, id == PageErrorId::Offline);
            let sentence = message("en", &notice.message);
            assert!(
                sentence.ends_with('.') && sentence.matches(". ").count() == 0,
                "{sentence}"
            );
        }
    }
}
