//! Arc's Previews (components/previews/knownSites.ts, site/previewService.ts): a pinned or favorite tab on a site Bay
//! knows shows what's new there on hover. The data comes from the site itself, asked from inside its own signed-in tab
//! (no tokens): Gmail's unread feed, GitHub's pull requests.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Instant;

use bay_core::js::encode_uri_component;
use bay_state::model::Tab;
use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// The sites with a preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewSite {
    Gmail,
    Github,
}

impl PreviewSite {
    /// Its name, as the card says it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Gmail => "Gmail",
            Self::Github => "GitHub",
        }
    }

    fn host(self) -> &'static str {
        match self {
            Self::Gmail => "mail.google.com",
            Self::Github => "github.com",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mail {
    pub subject: String,
    pub from: String,
    pub snippet: String,
    pub url: String,
    /// Milliseconds since the epoch; 0 when the feed didn't say.
    pub at: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GmailData {
    pub unread: u64,
    pub mails: Vec<Mail>,
}

/// A pull request's review, as GitHub marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    Approved,
    Changes,
    Required,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pull {
    pub title: String,
    pub repo: String,
    pub number: u64,
    pub url: String,
    pub at: f64,
    pub review: Option<Review>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GithubData {
    pub authored: Vec<Pull>,
    pub requested: Vec<Pull>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PreviewData {
    Gmail(GmailData),
    Github(GithubData),
}

/// What a site's preview came to.
#[derive(Clone, Debug, PartialEq)]
pub enum SitePreview {
    Ready(PreviewData),
    /// The page is on the site's sign-in.
    SignedOut,
    /// The page has no view, or is somewhere else.
    Unloaded,
    /// The page did not answer.
    Unreadable,
}

/// A live page token and its navigation generation, supplied by the host.
pub type PreviewDocument = (u64, u64);

struct PreviewEntry {
    document: PreviewDocument,
    answer: Option<(Instant, SitePreview)>,
    pending: bool,
}

/// Preview answers and requests belong to a document, rather than its reusable tab ID.
#[derive(Default)]
pub struct PreviewCache {
    entries: HashMap<String, PreviewEntry>,
}

impl PreviewCache {
    pub fn get(&self, tab: &str, document: PreviewDocument) -> Option<&(Instant, SitePreview)> {
        self.entries
            .get(tab)
            .filter(|entry| entry.document == document)?
            .answer
            .as_ref()
    }

    /// Returns false when this document already has a request in progress.
    pub fn begin(&mut self, tab: &str, document: PreviewDocument) -> bool {
        let entry = self.entries.entry(tab.to_owned()).or_insert(PreviewEntry {
            document,
            answer: None,
            pending: false,
        });
        if entry.document != document {
            *entry = PreviewEntry {
                document,
                answer: None,
                pending: false,
            };
        }
        let fresh = !entry.pending;
        entry.pending = true;
        fresh
    }

    /// A stale completion cannot publish an answer or clear a newer document's request.
    pub fn finish(
        &mut self,
        tab: &str,
        document: PreviewDocument,
        current: Option<PreviewDocument>,
        preview: SitePreview,
        at: Instant,
    ) -> bool {
        let Some(entry) = self.entries.get_mut(tab) else {
            return false;
        };
        if entry.document != document || !entry.pending {
            return false;
        }
        entry.pending = false;
        if current != Some(document) {
            entry.answer = None;
            return false;
        }
        entry.answer = Some((at, preview));
        true
    }

    /// Installs a harness answer for the document the host is currently showing.
    pub fn prime(
        &mut self,
        tab: &str,
        document: PreviewDocument,
        preview: SitePreview,
        at: Instant,
    ) {
        self.entries.insert(
            tab.to_owned(),
            PreviewEntry {
                document,
                answer: Some((at, preview)),
                pending: false,
            },
        );
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.entries.retain(|tab, _| keep(tab));
    }
}

fn host_of(url: &str) -> String {
    bay_core::input::url::parse_url(url).map_or_else(String::new, |p| p.host.to_lowercase())
}

/// The site a pinned or favorite tab previews, by the page it's pinned to: none for other tabs.
pub fn preview_site_of(tab: &Tab) -> Option<PreviewSite> {
    if !(tab.pinned || tab.pinned_row == Some(true)) {
        return None;
    }
    let page = tab
        .pinned_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .unwrap_or(&tab.url);
    match host_of(page).as_str() {
        "mail.google.com" => Some(PreviewSite::Gmail),
        "github.com" => Some(PreviewSite::Github),
        _ => None,
    }
}

/// Where a tab is, for asking its site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Site,
    SignIn,
    Elsewhere,
}

static GITHUB_SIGN_IN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://github\.com/(login|session)").expect("pattern"));
static SIGN_IN_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/(login|signin)\b").expect("pattern"));

/// Where a tab is: on the site, on a sign-in page (Google's accounts, a /login), or elsewhere. Only a tab on the site
/// can ask it.
pub fn tab_place(site: PreviewSite, url: &str) -> Place {
    let host = host_of(url);
    if host == site.host() {
        return if GITHUB_SIGN_IN.is_match(url) {
            Place::SignIn
        } else {
            Place::Site
        };
    }
    if host == "accounts.google.com" || SIGN_IN_PATH.is_match(url) {
        return Place::SignIn;
    }
    Place::Elsewhere
}

static GMAIL_ACCOUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/mail/u/(\d+)").expect("pattern"));

/// The Gmail account a tab shows: /mail/u/1/ is the second signed-in account.
pub fn gmail_account(url: &str) -> u32 {
    GMAIL_ACCOUNT
        .captures(url)
        .and_then(|c| c[1].parse().ok())
        .unwrap_or(0)
}

pub fn gmail_feed_url(account: u32) -> String {
    format!("https://mail.google.com/mail/u/{account}/feed/atom")
}

fn github_search(query: &str) -> String {
    format!(
        "https://github.com/search?type=pullrequests&q={}",
        encode_uri_component(query)
    )
}

/// GitHub's search, as JSON (what its own page asks for): the pull requests you opened, and those waiting on your
/// review.
pub fn github_pulls_urls() -> [String; 2] {
    [
        github_search("is:open is:pr author:@me archived:false"),
        github_search("is:open is:pr review-requested:@me archived:false"),
    ]
}

/// The site's addresses to fetch for a tab on it.
pub fn urls_for(site: PreviewSite, tab_url: &str) -> Vec<String> {
    match site {
        PreviewSite::Gmail => vec![gmail_feed_url(gmail_account(tab_url))],
        PreviewSite::Github => github_pulls_urls().to_vec(),
    }
}

/// Runs in the tab: fetches each address from the site with the tab's own sign-in, and posts every answer back.
pub fn fetch_script(site: PreviewSite, urls: &[String]) -> String {
    let headers = match site {
        PreviewSite::Gmail => json!({}),
        PreviewSite::Github => {
            json!({ "Accept": "application/json", "X-Requested-With": "XMLHttpRequest" })
        }
    };
    format!(
        r#"
const one = (u) => fetch(u, {{ credentials: "include", headers: {headers} }}).then(
  async (r) => ({{ status: r.status, url: r.url, body: r.ok ? await r.text() : "" }}),
  (e) => ({{ error: String(e) }}),
);
Promise.all({urls}.map(one)).then((all) => post("result", JSON.stringify(all)));"#,
        urls = Value::from(urls.to_vec()),
    )
}

/// A page's answer to one fetch.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetched {
    Answer {
        status: u64,
        url: String,
        body: String,
    },
    Error,
}

#[derive(Deserialize)]
struct RawFetched {
    error: Option<Value>,
    #[serde(default)]
    status: u64,
    #[serde(default)]
    url: String,
    #[serde(default)]
    body: String,
}

impl From<RawFetched> for Fetched {
    fn from(r: RawFetched) -> Self {
        if r.error.is_some() {
            Self::Error
        } else {
            Self::Answer {
                status: r.status,
                url: r.url,
                body: r.body,
            }
        }
    }
}

static SIGN_IN_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/(login|signin|ServiceLogin)\b|accounts\.google\.com").expect("pattern")
});

/// A sign-in page in place of the data: the site sent the request to its login, or (GitHub's search) answered a
/// signed-out visitor.
pub fn signed_out(f: &Fetched) -> bool {
    let Fetched::Answer { status, url, body } = f else {
        return false;
    };
    if *status == 401 || *status == 403 || SIGN_IN_URL.is_match(url) {
        return true;
    }
    search_route(body).is_some_and(|r| r.logged_in == Some(false))
}

// MARK: Gmail

fn decode(s: &str) -> String {
    html_escape::decode_html_entities(s).into_owned()
}

fn parse_time(text: &str) -> f64 {
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .map(|t| t.timestamp_millis() as f64)
        .unwrap_or(0.)
}

/// Gmail's unread feed (Atom 0.3): how many are unread, and the newest ones. None when it isn't that feed.
pub fn parse_gmail_feed(xml: &str) -> Option<GmailData> {
    let mut reader = Reader::from_str(xml);
    let (mut is_feed, mut saw_count, mut fullcount) = (false, false, 0u64);
    let (mut mails, mut cur, mut tag) =
        (Vec::new(), None::<HashMap<String, String>>, String::new());
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                tag = e.name().as_ref().to_owned();
                match tag.as_str() {
                    "feed" => is_feed = true,
                    "fullcount" => saw_count = true,
                    "entry" => cur = Some(HashMap::new()),
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == "link" => {
                if let Some(m) = cur.as_mut()
                    && !m.contains_key("url")
                    && let Some(h) = e.attributes().flatten().find(|a| a.key.as_ref() == "href")
                {
                    m.insert("url".into(), decode(&h.value));
                }
            }
            Ok(Event::Text(e)) => {
                if cur.is_none() && tag == "fullcount" {
                    fullcount = e.trim().parse().unwrap_or(0);
                } else if let Some(m) = cur.as_mut() {
                    m.entry(tag.clone()).or_default().push_str(e.as_ref());
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(m) = cur.as_mut() {
                    m.entry(tag.clone())
                        .or_default()
                        .push_str(&decode(&format!("&{};", e.as_ref())));
                }
            }
            Ok(Event::End(e)) => {
                if e.name().as_ref() == "entry"
                    && let Some(mut m) = cur.take()
                {
                    let mut take = |k: &str| m.remove(k).unwrap_or_default().trim().to_owned();
                    let (name, email, issued, modified) = (
                        take("name"),
                        take("email"),
                        take("issued"),
                        take("modified"),
                    );
                    mails.push(Mail {
                        subject: take("title"),
                        from: if name.is_empty() { email } else { name },
                        snippet: take("summary"),
                        url: take("url"),
                        at: parse_time(if issued.is_empty() {
                            &modified
                        } else {
                            &issued
                        }),
                    });
                }
                tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    (is_feed && saw_count).then_some(GmailData {
        unread: if fullcount > 0 {
            fullcount
        } else {
            mails.len() as u64
        },
        mails,
    })
}

// MARK: GitHub

#[derive(Deserialize)]
struct GhRoute {
    logged_in: Option<bool>,
    results: Option<Vec<GhItem>>,
}
#[derive(Deserialize)]
struct GhItem {
    number: u64,
    repo: Value,
    hl_title: Option<String>,
    title: Option<String>,
    #[serde(default)]
    created: String,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn search_route(body: &str) -> Option<GhRoute> {
    let v: Value = serde_json::from_str(body).ok()?;
    serde_json::from_value(v.pointer("/payload/blackbirdSearchRoute")?.clone()).ok()
}

/// GitHub names the review state differently across its pages (reviewDecision, reviewState…): any of them will do.
fn review_of(item: &Map<String, Value>) -> Option<Review> {
    item.iter()
        .filter(|(k, _)| k.to_lowercase().contains("review"))
        .filter_map(|(_, v)| v.as_str())
        .find_map(|v| match v.to_uppercase().as_str() {
            s if s.contains("APPROVED") => Some(Review::Approved),
            s if s.contains("CHANGES_REQUESTED") => Some(Review::Changes),
            s if s.contains("REVIEW_REQUIRED") => Some(Review::Required),
            _ => None,
        })
}

/// GitHub's pull request search (JSON): its pull requests, newest first (empty for none). None when it isn't that.
pub fn parse_github_pulls(body: &str) -> Option<Vec<Pull>> {
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("pattern"));
    let mut pulls: Vec<Pull> = search_route(body)?
        .results?
        .into_iter()
        .filter_map(|item| {
            let r = item.repo.get("repository")?;
            let repo = format!(
                "{}/{}",
                r.get("owner_login")?.as_str()?,
                r.get("name")?.as_str()?
            );
            let raw = item.hl_title.or(item.title).unwrap_or_default();
            Some(Pull {
                title: decode(&TAGS.replace_all(&raw, "")),
                url: format!("https://github.com/{repo}/pull/{}", item.number),
                repo,
                number: item.number,
                at: parse_time(&item.created),
                review: review_of(&item.extra),
            })
        })
        .collect();
    pulls.sort_by(|a, b| b.at.total_cmp(&a.at));
    Some(pulls)
}

/// What the page's answer (the fetch script's JSON list, or None when it didn't answer) comes to.
pub fn interpret(site: PreviewSite, answer: Option<&str>) -> SitePreview {
    let all: Vec<Fetched> = answer
        .and_then(|a| serde_json::from_str::<Vec<RawFetched>>(a).ok())
        .map(|v| v.into_iter().map(Fetched::from).collect())
        .unwrap_or_default();
    if all.is_empty() {
        return SitePreview::Unreadable;
    }
    if all.iter().any(signed_out) {
        return SitePreview::SignedOut;
    }
    match site {
        PreviewSite::Gmail => match &all[0] {
            // A fetch the page couldn't make (on Google's sign-in, another origin) is a signed-out tab too.
            Fetched::Error => SitePreview::SignedOut,
            Fetched::Answer { body, .. } => parse_gmail_feed(body)
                .map_or(SitePreview::Unreadable, |d| {
                    SitePreview::Ready(PreviewData::Gmail(d))
                }),
        },
        PreviewSite::Github => {
            let lists: Vec<Option<Vec<Pull>>> = all
                .iter()
                .map(|f| match f {
                    Fetched::Answer { body, .. } => parse_github_pulls(body),
                    Fetched::Error => None,
                })
                .collect();
            match (
                lists.first().cloned().flatten(),
                lists.get(1).cloned().flatten(),
            ) {
                (Some(authored), Some(requested)) => {
                    SitePreview::Ready(PreviewData::Github(GithubData {
                        authored,
                        requested,
                    }))
                }
                _ => SitePreview::Unreadable,
            }
        }
    }
}

/// How long ago, as the previews say it: "just now", "5 min ago", "3 hr ago", "yesterday", "4 days ago".
pub fn ago(at: f64, now: f64) -> String {
    let min = ((now - at).max(0.) / 60_000.).floor() as u64;
    if min < 1 {
        return "just now".into();
    }
    if min < 60 {
        return format!("{min} min ago");
    }
    let hr = min / 60;
    if hr < 24 {
        return format!("{hr} hr ago");
    }
    match hr / 24 {
        1 => "yesterday".into(),
        days => format!("{days} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_reject_previous_documents_and_preserve_the_current_request() {
        let mut cache = PreviewCache::default();
        let first = (7, 1);
        let other = (7, 2);
        let returned = (7, 3);
        let replaced = (8, 0);
        let at = Instant::now();
        let private = SitePreview::Ready(PreviewData::Gmail(GmailData {
            unread: 12,
            mails: Vec::new(),
        }));
        cache.prime("tab", first, private, at);
        assert!(cache.get("tab", first).is_some());
        assert!(cache.get("tab", other).is_none());
        assert!(
            cache.get("tab", returned).is_none(),
            "returning to the same URL is a new document"
        );
        assert!(
            cache.get("tab", replaced).is_none(),
            "replacement page tokens cannot reuse the answer"
        );

        assert!(cache.begin("tab", first));
        assert!(!cache.finish("tab", first, Some(other), SitePreview::Unreadable, at));
        assert!(
            cache.get("tab", first).is_none(),
            "navigation rejects an in-flight answer"
        );
        assert!(cache.begin("tab", returned));
        assert!(!cache.finish("tab", first, Some(returned), SitePreview::Unreadable, at));
        assert!(
            !cache.begin("tab", returned),
            "the stale completion must not clear the newer request"
        );
        assert!(cache.finish("tab", returned, Some(returned), SitePreview::SignedOut, at));
        assert_eq!(
            cache.get("tab", returned).map(|(_, answer)| answer),
            Some(&SitePreview::SignedOut)
        );
        assert!(cache.begin("tab", returned));
        cache.retain(|_| false);
        assert!(!cache.finish("tab", returned, None, SitePreview::Unreadable, at));
        assert!(
            cache.get("tab", returned).is_none(),
            "a closed tab's late answer cannot recreate its preview"
        );
    }
    fn tab(pinned: bool, pinned_row: bool, url: &str, pinned_url: &str) -> Tab {
        let mut t: Tab = serde_json::from_value(json!({
            "id": "t", "windowId": "w", "spaceId": "s", "url": url, "title": "", "pinned": pinned,
            "muted": false, "zoom": 1, "createdAt": 0, "lastActiveAt": 0
        }))
        .expect("a tab");
        t.pinned_row = pinned_row.then_some(true);
        t.pinned_url = (!pinned_url.is_empty()).then(|| pinned_url.to_owned());
        t
    }

    #[test]
    fn only_a_pinned_or_favorite_tab_on_a_known_site_has_a_preview() {
        assert_eq!(
            preview_site_of(&tab(
                false,
                true,
                "https://mail.google.com/mail/u/0/#inbox",
                ""
            )),
            Some(PreviewSite::Gmail)
        );
        assert_eq!(
            preview_site_of(&tab(true, false, "https://github.com/pulls", "")),
            Some(PreviewSite::Github)
        );
        assert_eq!(
            preview_site_of(&tab(
                false,
                true,
                "https://news.ycombinator.com/",
                "https://github.com/"
            )),
            Some(PreviewSite::Github),
            "away from its pin"
        );
        assert_eq!(
            preview_site_of(&tab(false, false, "https://mail.google.com/", "")),
            None
        );
        assert_eq!(
            preview_site_of(&tab(false, true, "https://example.com/", "")),
            None
        );
        assert_eq!(gmail_account("https://mail.google.com/mail/u/2/#inbox"), 2);
        assert_eq!(gmail_account("https://mail.google.com/mail/"), 0);
    }

    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?><feed version="0.3" xmlns="http://purl.org/atom/ns#">
<title>Gmail - Inbox for me@example.com</title><tagline>New messages in your Gmail Inbox</tagline><fullcount>12</fullcount>
<link rel="alternate" href="https://mail.google.com/mail" type="text/html" /><modified>2026-10-10T08:00:00Z</modified>
<entry><title>Lunch &amp; plans</title><summary>Are we still on for Friday? I&#39;ll book</summary>
<link rel="alternate" href="https://mail.google.com/mail?account_id=me@example.com&amp;message_id=18f&amp;view=conv&amp;extsrc=atom" type="text/html" />
<modified>2026-10-10T07:30:00Z</modified><issued>2026-10-10T07:30:00Z</issued><id>tag:gmail.google.com,2004:1</id>
<author><name>Ana Ruiz</name><email>ana@example.com</email></author></entry>
<entry><title></title><summary></summary><link rel="alternate" href="https://mail.google.com/mail?message_id=19a" type="text/html" />
<issued>2026-10-09T22:00:00Z</issued><author><email>noreply@example.com</email></author></entry>
</feed>"#;

    #[test]
    fn gmail_feed_gives_the_unread_count_and_each_mail() {
        let data = parse_gmail_feed(FEED).unwrap();
        assert_eq!(data.unread, 12, "the inbox's count, not just the entries");
        assert_eq!(data.mails.len(), 2);
        assert_eq!(
            data.mails[0],
            Mail {
                subject: "Lunch & plans".into(),
                from: "Ana Ruiz".into(),
                snippet: "Are we still on for Friday? I'll book".into(),
                url: "https://mail.google.com/mail?account_id=me@example.com&message_id=18f&view=conv&extsrc=atom".into(),
                at: parse_time("2026-10-10T07:30:00Z"),
            }
        );
        assert!(data.mails[0].at > 0.);
        assert_eq!(
            data.mails[1].from, "noreply@example.com",
            "no name: the address"
        );
        assert_eq!(
            parse_gmail_feed("<!doctype html><title>Sign in</title>"),
            None
        );
    }

    fn search(results: Value, logged_in: bool) -> String {
        json!({ "payload": { "blackbirdSearchRoute": { "results": results, "logged_in": logged_in, "type": "pullrequests" } }, "title": "Search" }).to_string()
    }

    fn pr() -> Value {
        json!({
            "author_name": "someone",
            "created": "2026-10-08T23:52:17.000+05:30",
            "hl_title": "docs: add <em>windows</em> port &amp; plan",
            "number": 1,
            "repo": { "repository": { "id": 1, "name": "bay", "owner_id": 2, "owner_login": "someone" } },
            "reviewable_state": "ready",
            "state": "open"
        })
    }

    #[test]
    fn a_github_search_gives_each_pull_request_newest_first() {
        let mut older = pr();
        older["number"] = json!(7);
        older["created"] = json!("2026-09-25T15:45:13.000Z");
        older["repo"] = json!({ "repository": { "name": "ferret", "owner_login": "someone" } });
        older["review_decision"] = json!("APPROVED");
        let pulls = parse_github_pulls(&search(json!([older, pr()]), true)).unwrap();
        assert_eq!(
            pulls[0],
            Pull {
                title: "docs: add windows port & plan".into(),
                repo: "someone/bay".into(),
                number: 1,
                url: "https://github.com/someone/bay/pull/1".into(),
                at: parse_time("2026-10-08T23:52:17.000+05:30"),
                review: None,
            }
        );
        assert_eq!(pulls[1].url, "https://github.com/someone/ferret/pull/7");
        assert_eq!(pulls[1].review, Some(Review::Approved));
        assert_eq!(parse_github_pulls(&search(json!([]), true)), Some(vec![]));
        assert_eq!(
            parse_github_pulls(
                &json!({"payload": {"pullsDashboardSurfaceLayoutRoute": {}}}).to_string()
            ),
            None
        );
        assert_eq!(parse_github_pulls("<html>Sign in to GitHub</html>"), None);
        let answer = |body: String| Fetched::Answer {
            status: 200,
            url: "https://github.com/search?type=pullrequests".into(),
            body,
        };
        assert!(signed_out(&answer(search(json!([]), false))));
        assert!(!signed_out(&answer(search(json!([pr()]), true))));
        assert!(
            fetch_script(PreviewSite::Github, &github_pulls_urls())
                .contains(r#""Accept":"application/json""#)
        );
        assert!(github_pulls_urls()[0].contains("is%3Aopen%20is%3Apr%20author%3A%40me"));
    }

    #[test]
    fn a_request_sent_to_sign_in_means_signed_out() {
        let at = |status, url: &str, body: &str| Fetched::Answer {
            status,
            url: url.into(),
            body: body.into(),
        };
        assert!(signed_out(&at(
            200,
            "https://github.com/login?return_to=%2Fpulls",
            ""
        )));
        assert!(signed_out(&at(
            200,
            "https://accounts.google.com/v3/signin/identifier",
            ""
        )));
        assert!(signed_out(&at(
            401,
            "https://mail.google.com/mail/u/0/feed/atom",
            ""
        )));
        assert!(!signed_out(&at(
            200,
            "https://mail.google.com/mail/u/0/feed/atom",
            FEED
        )));
        assert!(!signed_out(&Fetched::Error));
    }

    #[test]
    fn a_tab_asks_its_site_only_from_the_site() {
        assert_eq!(
            tab_place(
                PreviewSite::Gmail,
                "https://mail.google.com/mail/u/0/#inbox"
            ),
            Place::Site
        );
        assert_eq!(
            tab_place(
                PreviewSite::Gmail,
                "https://accounts.google.com/v3/signin/identifier?continue=https://mail.google.com/mail/u/0/"
            ),
            Place::SignIn
        );
        assert_eq!(
            tab_place(PreviewSite::Gmail, "https://workspace.google.com/gmail/"),
            Place::Elsewhere
        );
        assert_eq!(
            tab_place(PreviewSite::Github, "https://github.com/"),
            Place::Site
        );
        assert_eq!(
            tab_place(
                PreviewSite::Github,
                "https://github.com/login?return_to=%2Fpulls"
            ),
            Place::SignIn
        );
        assert_eq!(
            tab_place(PreviewSite::Github, "https://news.ycombinator.com/"),
            Place::Elsewhere
        );
    }

    #[test]
    fn the_pages_answer_comes_to_a_preview() {
        let feed = json!([{ "status": 200, "url": "https://mail.google.com/mail/u/0/feed/atom", "body": FEED }]).to_string();
        assert!(matches!(
            interpret(PreviewSite::Gmail, Some(&feed)),
            SitePreview::Ready(PreviewData::Gmail(GmailData { unread: 12, .. }))
        ));
        assert_eq!(interpret(PreviewSite::Gmail, None), SitePreview::Unreadable);
        assert_eq!(
            interpret(PreviewSite::Gmail, Some(r#"[{"error": "TypeError"}]"#)),
            SitePreview::SignedOut
        );
        let both = json!([
            { "status": 200, "url": "u", "body": search(json!([pr()]), true) },
            { "status": 200, "url": "u", "body": search(json!([]), true) }
        ])
        .to_string();
        assert!(matches!(
            interpret(PreviewSite::Github, Some(&both)),
            SitePreview::Ready(PreviewData::Github(GithubData { ref authored, ref requested }))
                if authored.len() == 1 && requested.is_empty()
        ));
    }
}
