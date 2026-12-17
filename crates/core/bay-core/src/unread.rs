//! Unread counts on favorites (lib/unreadBadges.ts): read from the page's title, which Gmail, Slack, X and the rest
//! keep up to date ("Inbox (3) - … - Gmail", "(2) Home / X"). A sleeping tab keeps the title it last had, so its count
//! stays until the page says otherwise. A site that marks new messages without a number ("* Slack", "• Discord") gets
//! a dot: never a number the title didn't give.

use std::sync::LazyLock;

use regex::Regex;

/// What a title says is waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    Count(u64),
    Dot,
}

struct SitePattern {
    hosts: Regex,
    count: Regex,
    dot: Option<Regex>,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// Checked in order; the first site whose host matches decides, else the general "(3) Title" most sites use.
static SITES: LazyLock<Vec<SitePattern>> = LazyLock::new(|| {
    vec![
        // "Inbox (3) - me@gmail.com - Gmail", "Inbox (1,234) - …" in any language; another label's count is that label's.
        SitePattern {
            hosts: re(r"^mail\.google\.com$"),
            count: re(r"^[^()-]+\((\d[\d,.]*)\) - "),
            dot: None,
        },
        // "(3) Slack | …"; "* Slack | …" with unread channels, "! Slack | …" with a mention.
        SitePattern {
            hosts: re(r"(^|\.)slack\.com$"),
            count: re(r"^\((\d[\d,.]*)\+?\)\s"),
            dot: Some(re(r"^[*!•]\s")),
        },
        // "(3) Discord | …"; "• Discord | …" with unread servers.
        SitePattern {
            hosts: re(r"(^|\.)discord\.com$"),
            count: re(r"^\((\d[\d,.]*)\+?\)\s"),
            dot: Some(re(r"^•\s")),
        },
        // Outlook: "(3) Mail - …" in its newer client; "Inbox (3) - …" in the older one.
        SitePattern {
            hosts: re(r"^outlook\.(office|office365|live)\.com$"),
            count: re(r"^(?:\((\d[\d,.]*)\)\s|Inbox \((\d[\d,.]*)\))"),
            dot: None,
        },
    ]
});

static GENERAL: LazyLock<Regex> = LazyLock::new(|| re(r"^\((\d[\d,.]*)\+?\)\s"));
static HOST: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^https?://(?:[^@/?#]*@)?([^/?#:]+)"));

fn host_of(url: &str) -> Option<String> {
    let host = HOST.captures(url)?.get(1)?.as_str().to_lowercase();
    Some(
        host.strip_prefix("www.")
            .map_or(host.clone(), str::to_owned),
    )
}

/// What a tab's title says is waiting on its site, or None: nothing, or not a page that says.
pub fn unread_from_title(url: &str, title: &str) -> Option<Unread> {
    let host = host_of(url)?;
    let text = title.trim();
    if text.is_empty() {
        return None;
    }
    let site = SITES.iter().find(|s| s.hosts.is_match(&host));
    let pattern = site.map_or(&*GENERAL, |s| &s.count);
    if let Some(caps) = pattern.captures(text) {
        let digits: String = caps
            .iter()
            .skip(1)
            .flatten()
            .next()
            .map(|m| m.as_str().replace([',', '.'], ""))
            .unwrap_or_default();
        match digits.parse::<u64>() {
            Ok(0) => return None,
            // "(2026) Annual report" is a year, unless a known site's format says otherwise.
            Ok(1900..=2099) if site.is_none() => return None,
            Ok(count) => return Some(Unread::Count(count)),
            Err(_) => {}
        }
    }
    site.and_then(|s| s.dot.as_ref())
        .filter(|dot| dot.is_match(text))
        .map(|_| Unread::Dot)
}

/// A pin can have been saved while the page showed a count. Never repeat that old
/// count in its name after the page updates, closes or the user hides badges.
pub(crate) fn pin_title(url: &str, title: &str) -> String {
    let Some(unread) = unread_from_title(url, title) else {
        return title.to_owned();
    };
    let text = title.trim();
    match unread {
        Unread::Dot => text
            .trim_start_matches(['!', '•', '*'])
            .trim_start()
            .to_owned(),
        Unread::Count(_) => {
            let Some((prefix, rest)) = text.split_once('(') else {
                return text.to_owned();
            };
            let Some((_, suffix)) = rest.split_once(')') else {
                return text.to_owned();
            };
            format!("{}{}", prefix.trim_end(), suffix).trim().to_owned()
        }
    }
}

/// As the badge shows it: "999+" past three digits.
pub fn unread_label(count: u64) -> String {
    if count > 999 {
        "999+".to_owned()
    } else {
        count.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmail_count_comes_from_its_title_and_clears_at_zero() {
        let url = "https://mail.google.com/mail/u/0/#inbox";
        let at = |t| unread_from_title(url, t);
        assert_eq!(
            at("Inbox (3) - me@gmail.com - Gmail"),
            Some(Unread::Count(3))
        );
        assert_eq!(
            at("Inbox (1,234) - me@gmail.com - Gmail"),
            Some(Unread::Count(1234))
        );
        assert_eq!(at("Inbox - me@gmail.com - Gmail"), None);
        assert_eq!(at("Inbox (0) - me@gmail.com - Gmail"), None);
        assert_eq!(at("Lunch on Friday - me@gmail.com - Gmail"), None);
        assert_eq!(
            at("Re: the plan - (2) more notes - me@gmail.com - Gmail"),
            None
        );
        assert_eq!(
            at("Posteingang (4) - me@gmail.com - Gmail"),
            Some(Unread::Count(4))
        );
    }

    #[test]
    fn chat_sites_give_a_count_or_a_dot() {
        let slack = "https://app.slack.com/client/T1/C1";
        assert_eq!(
            unread_from_title(slack, "(2) Slack | general | Acme"),
            Some(Unread::Count(2))
        );
        assert_eq!(
            unread_from_title(slack, "* Slack | general | Acme"),
            Some(Unread::Dot)
        );
        assert_eq!(
            unread_from_title(slack, "! Slack | general | Acme"),
            Some(Unread::Dot)
        );
        assert_eq!(unread_from_title(slack, "Slack | general | Acme"), None);
        let discord = "https://discord.com/channels/@me";
        assert_eq!(
            unread_from_title(discord, "• Discord | Friends"),
            Some(Unread::Dot)
        );
        assert_eq!(
            unread_from_title(discord, "(12) Discord | Friends"),
            Some(Unread::Count(12))
        );
    }

    #[test]
    fn most_sites_put_the_count_first_in_brackets() {
        assert_eq!(
            unread_from_title("https://x.com/home", "(5) Home / X"),
            Some(Unread::Count(5))
        );
        assert_eq!(
            unread_from_title("https://www.linkedin.com/feed/", "(9+) Feed | LinkedIn"),
            Some(Unread::Count(9))
        );
        assert_eq!(
            unread_from_title("https://web.whatsapp.com/", "(1) WhatsApp"),
            Some(Unread::Count(1))
        );
        assert_eq!(unread_from_title("https://example.com/", "* Example"), None);
        assert_eq!(
            unread_from_title("https://example.com/", "Release notes (2026)"),
            None
        );
    }

    #[test]
    fn outlook_reads_both_clients() {
        let url = "https://outlook.office.com/mail/";
        assert_eq!(
            unread_from_title(url, "(3) Mail - Ann - Outlook"),
            Some(Unread::Count(3))
        );
        assert_eq!(
            unread_from_title(url, "Inbox (7) - Ann - Outlook"),
            Some(Unread::Count(7))
        );
    }

    #[test]
    fn pages_that_arent_web_pages_have_no_count() {
        assert_eq!(unread_from_title("bay://settings", "(3) Settings"), None);
        assert_eq!(unread_from_title("", "(3) Nothing"), None);
        assert_eq!(unread_from_title("https://x.com/home", ""), None);
    }
}
