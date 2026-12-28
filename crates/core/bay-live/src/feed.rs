//! Anonymous RSS and Atom subscriptions. The host owns transport and cancellation.
//! Keep the address in the local folder, never in a source identifier or account.
use crate::{FolderKind, FolderState, LiveErrorKind, LiveFolder, LiveItem, LiveState, StatusError};
use roxmltree::{Document, Node, ParsingOptions};
use sha2::{Digest, Sha256};
use url::Url;

pub const INTERVAL_MS: i64 = 15 * 60_000;
pub const MAX_BYTES: usize = 1024 * 1024;
pub const MAX_RUNNING: usize = 2;
const MAX_FEEDS: usize = 16;
const MAX_ITEMS: usize = 50;

fn public_link(url: &Url) -> bool {
    matches!(url.scheme(), "https" | "http")
        && url.as_str().len() <= 2048
        && url.username().is_empty()
        && url.password().is_none()
        && !url.query_pairs().any(|(key, _)| {
            let key = key.to_ascii_lowercase();
            key == "sig"
                || key == "key"
                || [
                    "token",
                    "secret",
                    "signature",
                    "auth",
                    "password",
                    "api_key",
                    "apikey",
                    "api-key",
                    "session",
                ]
                .iter()
                .any(|word| key.contains(word))
        })
}

/// Only directly entered public HTTPS feeds. Transport must disable redirects, cookies,
/// credential storage and ambient authentication. Article links are never prefetched.
fn address(input: &str) -> Option<Url> {
    let input = input.trim();
    if input.len() > 2048 || input.chars().any(char::is_control) {
        return None;
    }
    let mut url = Url::parse(input).ok()?;
    url.set_fragment(None);
    let domain = url.domain()?.trim_end_matches('.');
    (url.scheme() == "https"
        && public_link(&url)
        && domain.contains('.')
        && !domain.ends_with(".localhost")
        && !domain.ends_with(".local")
        && url.port().is_none())
    .then_some(url)
}

impl LiveFolder {
    pub fn feed_url(&self) -> Option<&str> {
        if self.kind != FolderKind::Feed {
            return None;
        }
        self.extra.get("feedUrl")?.as_str()
    }

    pub fn feed_paused(&self) -> bool {
        self.kind == FolderKind::Feed
            && self.extra.get("paused").and_then(|v| v.as_bool()) == Some(true)
    }

    pub fn feed_due(&self, now: i64, manual: bool) -> bool {
        let interval = if manual { 30_000 } else { INTERVAL_MS };
        self.feed_url().is_some()
            && !self.feed_paused()
            && self
                .extra
                .get("feedAttempt")
                .and_then(|v| v.as_i64())
                .is_none_or(|last| {
                    now.saturating_sub(last) >= interval || last.saturating_sub(now) > INTERVAL_MS
                })
    }
}

pub struct Edition {
    title: Option<String>,
    items: Vec<LiveItem>,
}

fn child<'a, 'input>(parent: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    parent.children().find(|n| {
        n.is_element()
            && n.tag_name().name() == name
            && n.tag_name().namespace() == parent.tag_name().namespace()
    })
}

fn title(parent: Node<'_, '_>) -> Option<String> {
    let text: String = child(parent, "title")?
        .descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .flat_map(str::chars)
        .take(240)
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn entry(node: Node<'_, '_>, base: &Url, atom: bool) -> Option<LiveItem> {
    let identity = child(node, if atom { "id" } else { "guid" });
    let link = if atom {
        node.children()
            .find(|n| {
                n.is_element()
                    && n.tag_name().name() == "link"
                    && n.tag_name().namespace() == node.tag_name().namespace()
                    && matches!(n.attribute("rel"), None | Some("alternate"))
                    && n.has_attribute("href")
            })?
            .attribute("href")?
    } else {
        child(node, "link").and_then(|n| n.text()).or_else(|| {
            let guid = identity?;
            let value = guid.text()?;
            (guid.attribute("isPermaLink") != Some("false") && Url::parse(value).is_ok())
                .then_some(value)
        })?
    }
    .trim();
    if link.is_empty() || link.len() > 2048 {
        return None;
    }
    let url = base.join(link).ok()?;
    if !public_link(&url) {
        return None;
    }
    let identity = identity
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(url.as_str());
    Some(LiveItem {
        id: format!("feed:{}", hex::encode(Sha256::digest(identity.as_bytes()))),
        source: "feed".into(),
        title: title(node).unwrap_or_else(|| url.host_str().unwrap_or_default().to_owned()),
        subtitle: url.host_str()?.to_owned(),
        url: url.into(),
        icon: Some("symbol:doc.text".into()),
        updated_at: 0,
        section: None,
        pr: None,
        doc: None,
    })
}

/// Treat markup strictly as data. No DTDs, external resources, HTML rendering or enclosures.
pub fn parse(source: &str, body: &str) -> Option<Edition> {
    if body.len() > MAX_BYTES {
        return None;
    }
    let base = address(source)?;
    let doc = Document::parse_with_options(
        body,
        ParsingOptions {
            nodes_limit: 25_000,
            ..Default::default()
        },
    )
    .ok()?;
    let root = doc.root_element();
    let (channel, tag, atom) = match root.tag_name().name() {
        "feed" => (root, "entry", true),
        "rss" => (child(root, "channel")?, "item", false),
        _ => return None,
    };
    let mut items = Vec::new();
    for node in channel.children().filter(|n| {
        n.is_element()
            && n.tag_name().name() == tag
            && n.tag_name().namespace() == channel.tag_name().namespace()
    }) {
        if let Some(item) = entry(node, &base, atom)
            && !items
                .iter()
                .any(|it: &LiveItem| it.id == item.id || it.url == item.url)
        {
            items.push(item);
            if items.len() == MAX_ITEMS {
                break;
            }
        }
    }
    Some(Edition {
        title: title(channel),
        items,
    })
}

fn unavailable() -> StatusError {
    StatusError {
        source: "feed".into(),
        kind: LiveErrorKind::Network,
        message: "Feed unavailable".into(),
    }
}

impl LiveState {
    /// Persisted feed rows are untrusted too. They cannot supply remote icons or
    /// masquerade as an account-backed source after relaunch.
    pub(crate) fn restore_feeds(&mut self) {
        for (id, folder) in &mut self.folders {
            if folder.kind != FolderKind::Feed {
                continue;
            }
            folder.sources = vec!["feed".into()];
            if let Some(items) = self.items.get_mut(id) {
                items.retain(|it| {
                    it.source == "feed" && Url::parse(&it.url).is_ok_and(|u| public_link(&u))
                });
                items.truncate(MAX_ITEMS);
                for it in items {
                    it.icon = Some("symbol:doc.text".into());
                    it.pr = None;
                    it.doc = None;
                }
            }
            if !folder.feed_paused()
                && folder.extra.get("feedFailed").and_then(|v| v.as_bool()) == Some(true)
            {
                let status = self.status.entry(id.clone()).or_default();
                status.state = FolderState::Error;
                status.error = Some(unavailable());
            }
            if let Some(last_fetch) = folder.extra.get("feedFetched").and_then(|v| v.as_i64()) {
                self.status.entry(id.clone()).or_default().last_fetch = Some(last_fetch);
            }
        }
    }

    pub fn subscribe(&mut self, space: &str, input: &str, now: i64) -> Option<String> {
        let url = address(input)?;
        if self
            .folders
            .values()
            .filter(|f| f.kind == FolderKind::Feed)
            .count()
            >= MAX_FEEDS
            || self
                .space_folders(space)
                .iter()
                .any(|f| f.feed_url() == Some(url.as_str()))
        {
            return None;
        }
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).ok()?;
        let id = format!("feed-{}", hex::encode(bytes));
        let id = self.create_folder(id, space, FolderKind::Feed, None, now);
        let f = self.folders.get_mut(&id)?;
        f.name = url.host_str()?.into();
        f.extra.insert("feedUrl".into(), url.as_str().into());
        self.status.remove(&id);
        Some(id)
    }

    pub fn pause_feed(&mut self, id: &str, paused: bool) {
        if let Some(f) = self
            .folders
            .get_mut(id)
            .filter(|f| f.kind == FolderKind::Feed)
        {
            f.extra.insert("paused".into(), paused.into());
            self.status.remove(id);
            if !paused {
                f.extra.remove("feedFailed");
            }
        }
    }

    /// Reserve capacity before scheduling a request. Persist even failed attempts so a
    /// focus change or relaunch cannot turn a failing feed into a tight retry loop.
    pub fn begin_feed(&mut self, id: &str, now: i64, manual: bool) -> Option<String> {
        let running = self.status.iter().filter(|(key, s)| {
            s.state == FolderState::Updating
                && self
                    .folders
                    .get(*key)
                    .is_some_and(|f| f.kind == FolderKind::Feed)
        });
        if running.clone().any(|(key, _)| key == id) || running.count() >= MAX_RUNNING {
            return None;
        }
        let folder = self
            .folders
            .get_mut(id)
            .filter(|f| f.feed_due(now, manual))?;
        let url = address(folder.feed_url()?)?;
        folder.extra.insert("feedAttempt".into(), now.into());
        self.set_state(id, FolderState::Updating);
        Some(url.into())
    }

    /// Late responses cannot recreate a removed subscription or overwrite a newer refresh.
    pub fn finish_feed(
        &mut self,
        id: &str,
        started: i64,
        edition: Option<Edition>,
        now: i64,
    ) -> bool {
        let Some(folder) = self.folders.get_mut(id).filter(|f| {
            f.kind == FolderKind::Feed
                && !f.feed_paused()
                && f.extra.get("feedAttempt").and_then(|v| v.as_i64()) == Some(started)
                && self
                    .status
                    .get(id)
                    .is_some_and(|s| s.state == FolderState::Updating)
        }) else {
            return false;
        };
        let Some(mut edition) = edition else {
            folder.extra.insert("feedFailed".into(), true.into());
            self.set_error(id, unavailable());
            return true;
        };
        if !folder.extra.contains_key("feedFetched")
            && let Some(name) = edition.title
            && folder
                .feed_url()
                .and_then(address)
                .is_some_and(|url| url.host_str() == Some(folder.name.as_str()))
        {
            folder.name = name;
        }
        folder.extra.remove("feedFailed");
        folder.extra.insert("feedFetched".into(), now.into());
        // Preserve the publisher's order and previously read entries across sliding windows.
        let cached = self.items_of(id);
        for item in &mut edition.items {
            if !cached.iter().any(|old| old.id == item.id)
                && let Some(old) = cached.iter().find(|old| old.url == item.url)
            {
                item.id.clone_from(&old.id);
            }
        }
        let mut seen = std::collections::HashSet::new();
        edition.items.retain(|it| seen.insert(it.id.clone()));
        for old in cached {
            if edition.items.len() == MAX_ITEMS {
                break;
            }
            if seen.insert(old.id.clone()) && !edition.items.iter().any(|it| it.url == old.url) {
                edition.items.push(old.clone());
            }
        }
        self.apply_fetch(
            id,
            edition.items,
            &Default::default(),
            now,
            &Default::default(),
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://news.example/rss";
    const RSS: &str = r#"<rss xmlns:atom="http://www.w3.org/2005/Atom"><channel><title>A &amp; B</title>
        <item><guid>1</guid><title><![CDATA[First]]></title><atom:link href="/no"/><link>/one</link></item>
        <item><guid>1</guid><link>/duplicate</link></item>
        <item><guid>2</guid><link>/one</link></item>
        <item><link>javascript:alert(1)</link></item><item><link>https://user:pw@example.org/</link></item>
        </channel></rss>"#;
    const ATOM: &str = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>Two</title>
        <link rel="self" href="/ignore"/><link rel="alternate" href="two"/></entry>
        <entry><id>1</id><title>Edited</title><link href="/changed"/></entry></feed>"#;

    #[test]
    fn refresh_merge_read_and_relaunch_offline() {
        let mut s = LiveState::default();
        let id = s.subscribe("space", URL, 0).unwrap();
        assert!(
            s.subscribe("space", "https://NEWS.example/rss#fragment", 0)
                .is_none()
        );
        for (time, xml) in [(0, RSS), (INTERVAL_MS, ATOM), (2 * INTERVAL_MS, ATOM)] {
            assert_eq!(s.begin_feed(&id, time, false).as_deref(), Some(URL));
            assert!(s.accounts.is_empty());
            assert!(!crate::sources::requires_account("feed"));
            assert!(crate::sources::requires_account("gdrive"));
            assert!(s.finish_feed(&id, time, parse(URL, xml), time + 5));
            assert_eq!(s.folders[&id].name, "A & B");
            if time == 0 {
                assert_eq!(s.items_of(&id).len(), 1);
                assert_eq!(s.items_of(&id)[0].title, "First");
            }
        }
        assert_eq!(s.items_of(&id).len(), 2);
        assert_eq!(s.items_of(&id)[1].url, "https://news.example/changed");
        let item = s.items_of(&id)[0].id.clone();
        assert!(s.is_unread(&id, &item));
        s.mark_read(&id, None);
        let saved = s
            .save_into_checked(Some(r#"{"calendar":{"keep":true}}"#))
            .unwrap();
        assert!(saved.contains("calendar"));
        let mut restored = LiveState::load(Some(&saved));
        assert!(
            restored
                .begin_feed(&id, 2 * INTERVAL_MS + 1, false)
                .is_none()
        );
        assert!(restored.begin_feed(&id, 3 * INTERVAL_MS, false).is_some());
        restored.finish_feed(&id, 3 * INTERVAL_MS, None, 3 * INTERVAL_MS + 1);
        let mut restored = LiveState::load(Some(&restored.save_into_checked(None).unwrap()));
        assert_eq!(restored.status[&id].state, FolderState::Error);
        assert_eq!(restored.items_of(&id), s.items_of(&id));
        assert!(!restored.is_unread(&id, &item));
        assert!(
            restored
                .begin_feed(&id, 3 * INTERVAL_MS + 1, true)
                .is_none()
        );
    }

    #[test]
    fn bounded_and_revocable() {
        let mut s = LiveState::default();
        let id = s.subscribe("space", URL, 0).unwrap();
        let other = s.subscribe("other", URL, 0).unwrap();
        let third = s.subscribe("third", URL, 0).unwrap();
        assert!(s.begin_feed(&id, 0, false).is_some());
        assert!(s.begin_feed(&other, 0, false).is_some());
        assert!(s.begin_feed(&third, 0, false).is_none());
        s.pause_feed(&id, true);
        assert!(s.begin_feed(&id, INTERVAL_MS, true).is_none());
        s.pause_feed(&id, false);
        assert!(s.begin_feed(&id, INTERVAL_MS, true).is_some());
        assert!(!s.finish_feed(&id, 0, parse(URL, RSS), INTERVAL_MS + 1));
        s.remove_folder(&id);
        assert!(!s.finish_feed(&id, INTERVAL_MS, parse(URL, RSS), INTERVAL_MS + 2));
        assert!(s.begin_feed(&id, INTERVAL_MS * 2, false).is_none());
        assert!(s.items_of(&id).is_empty());
        let items = (0..100)
            .map(|i| format!("<item><link>/{i}</link></item>"))
            .collect::<String>();
        assert_eq!(
            parse(URL, &format!("<rss><channel>{items}</channel></rss>"))
                .unwrap()
                .items
                .len(),
            MAX_ITEMS
        );
    }

    #[test]
    fn untrusted_input_is_never_executed_or_forwarded() {
        for url in [
            "http://a.example/feed",
            "https://a.example/rss?%74oken=x",
            "https://a:b@a.example",
            "https://127.0.0.1",
            "https://localhost",
            "https://[::1]",
            "https://intranet.local",
            "file:///feed",
        ] {
            assert!(address(url).is_none(), "{url}");
        }
        for xml in [
            "<html/>",
            "<rss>",
            r#"<!DOCTYPE rss [<!ENTITY a SYSTEM "file:///local">]><rss><channel>&a;</channel></rss>"#,
        ] {
            assert!(parse(URL, xml).is_none());
        }
        let mut xml = RSS.to_owned();
        xml.extend(std::iter::repeat_n(' ', MAX_BYTES - xml.len()));
        assert!(parse(URL, &xml).is_some());
        xml.push(' ');
        assert!(parse(URL, &xml).is_none());
    }
}
