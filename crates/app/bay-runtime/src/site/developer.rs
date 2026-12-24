//! Developer Mode (developer/devMode.ts, localDevSites.ts): a site being built gets its whole address over the page, an
//! inspector and one-click DevTools. Turned on per site (its host and port); a local server is offered it the first
//! time it's shown.

use std::collections::{BTreeMap, BTreeSet};

use bay_state::Browser;
use bay_state::store::Settings;
use serde_json::{Value, json};

/// The site a URL is on, as Developer Mode keeps it: "localhost:3000", "app.test"; "" for anything but http(s).
pub fn site_key(url: &str) -> String {
    authority(url).to_lowercase()
}

// Normal browsing needs only the borrowed host to decide whether to make an offer.
fn authority(url: &str) -> &str {
    let Some((scheme, rest)) = url.split_once("://") else {
        return "";
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return "";
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit_once('@').map_or(authority, |(_, h)| h)
}

/// A site's host without its port; an IPv6 one keeps its brackets.
fn hostname(site: &str) -> &str {
    if site.starts_with('[') {
        return site.find(']').map_or(site, |end| &site[..=end]);
    }
    match site.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => site,
    }
}

/// A server on this machine or the local network: what someone building a site runs it on. A private address counts
/// only with a port, since a router's or a printer's page is on one without.
pub fn is_local_dev_site(url: &str) -> bool {
    let site = authority(url);
    if site.is_empty() {
        return false;
    }
    let host = hostname(site);
    if host.eq_ignore_ascii_case("localhost")
        || matches!(host, "[::1]" | "0.0.0.0")
        || [".localhost", ".local", ".test"].iter().any(|end| {
            host.get(host.len().saturating_sub(end.len())..)
                .is_some_and(|s| s.eq_ignore_ascii_case(end))
        })
    {
        return true;
    }
    let Ok(address) = host.parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    address.is_loopback() || (address.is_private() && site.len() > host.len())
}

fn sites(settings: &Settings) -> impl Iterator<Item = &str> {
    settings
        .value("developerSites")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

pub fn is_developer_url(settings: &Settings, url: &str) -> bool {
    let mut enabled = sites(settings).peekable();
    if enabled.peek().is_none() {
        return false;
    }
    let site = site_key(url);
    !site.is_empty() && enabled.any(|s| s == site)
}

/// The settings change that turns a site on or off.
pub fn sites_patch(settings: &Settings, site: &str, on: bool) -> Value {
    let mut next: Vec<&str> = sites(settings).filter(|s| *s != site).collect();
    if on {
        next.push(site);
    }
    json!({ "developerSites": next })
}

/// What the app does for an inspector's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    CopyPath(String),
    CopyElement(String),
    Exit,
    Elements,
}

/// What a page's inspector or JSON viewer sent (onDeveloperMessage): untrusted, as everything from a page. An
/// inspector's counts only while the tab shows one.
pub fn read_message(data: &Value, developer: bool, inspecting: bool) -> Option<Message> {
    let text = |most: usize| -> Option<String> {
        Some(data.get("text")?.as_str()?.chars().take(most).collect())
    };
    match data.get("type")?.as_str()? {
        "copyJsonPath" if developer => text(2_000).map(Message::CopyPath),
        "exit" if inspecting => Some(Message::Exit),
        "copy" if inspecting => text(200_000).map(Message::CopyElement),
        "elements" if inspecting => Some(Message::Elements),
        _ => None,
    }
}

/// Ordinary sessions don't pay for the inspector, offers, or per-tab tracking.
/// A saved developer site, a local server or an explicit command creates the session.
#[derive(Clone, Debug, Default)]
pub struct Developer(Option<Box<Session>>);

/// Offers and inspectors (useDeveloperUi): the site offered on a tab until it's answered, the tabs whose page shows the
/// inspector, and the sites answered this session, which aren't offered again until the app starts over.
#[derive(Clone, Debug, Default)]
struct Session {
    offers: BTreeMap<String, String>,
    inspecting: BTreeSet<String>,
    declined: BTreeSet<String>,
    /// Each tab's load as last seen, and whether its site was in Developer Mode.
    seen: std::collections::HashMap<String, (bool, bool)>,
    had_dev_sites: bool,
}

/// The page scripts to run after a change.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Run {
    /// The inspector, on or off.
    Inspector(String, bool),
    JsonViewer(String),
}

impl Developer {
    pub fn offer(&self, tab_id: &str) -> Option<&str> {
        self.0.as_ref()?.offers.get(tab_id).map(String::as_str)
    }

    pub fn inspecting(&self, tab_id: &str) -> bool {
        self.0
            .as_ref()
            .is_some_and(|s| s.inspecting.contains(tab_id))
    }

    /// A site was answered or switched: no tab is offered it again.
    pub fn settle(&mut self, site: &str) {
        let session = self.0.get_or_insert_default();
        session.declined.insert(site.to_owned());
        session.offers.retain(|_, s| s != site);
    }

    /// True when it changed, so the page's script runs.
    pub fn set_inspecting(&mut self, tab_id: &str, on: bool) -> bool {
        if on {
            self.0
                .get_or_insert_default()
                .inspecting
                .insert(tab_id.to_owned())
        } else {
            self.0.as_mut().is_some_and(|s| s.inspecting.remove(tab_id))
        }
    }

    /// Follows the store (startDeveloperMode): offers a local server on the tab it was first shown on, shows a JSON
    /// page's tree once it's loaded or its site is turned on, and puts the inspector back on a new document.
    pub fn follow(&mut self, b: &Browser) -> Vec<Run> {
        if self.0.is_none()
            && sites(&b.settings).next().is_none()
            && !b.windows.keys().any(|window| {
                b.active_tab_id_ref(window, None)
                    .and_then(|id| b.tabs.get(id))
                    .is_some_and(|tab| is_local_dev_site(&tab.url))
            })
        {
            return Vec::new();
        }
        self.0.get_or_insert_default().follow(b)
    }
}

impl Session {
    fn follow(&mut self, b: &Browser) -> Vec<Run> {
        let url = |id: &str| b.tabs.get(id).map_or("", |t| t.url.as_str());
        let dev_sites: Vec<&str> = sites(&b.settings).collect();
        let has_dev_sites = !dev_sites.is_empty();
        let is_dev = |u: &str| {
            if !has_dev_sites || u.is_empty() {
                return false;
            }
            let site = site_key(u);
            !site.is_empty() && dev_sites.contains(&site.as_str())
        };
        if !self.offers.is_empty() {
            let declined = &self.declined;
            self.offers
                .retain(|id, site| site_key(url(id)) == *site && !declined.contains(site));
        }
        for window in b.windows.keys() {
            let Some(id) = b.active_tab_id_ref(window, None) else {
                continue;
            };
            if self.offers.contains_key(id) {
                continue;
            }
            let shown = url(id);
            if !is_local_dev_site(shown) || is_dev(shown) {
                continue;
            }
            let site = site_key(shown);
            if !self.declined.contains(&site) && !self.offers.values().any(|s| *s == site) {
                self.offers.insert(id.to_owned(), site);
            }
        }
        let mut out = Vec::new();
        if !has_dev_sites && self.inspecting.is_empty() {
            if self.had_dev_sites {
                self.seen.clear();
                self.had_dev_sites = false;
            }
            return out;
        }
        let just_enabled = has_dev_sites && !self.had_dev_sites;
        self.had_dev_sites = has_dev_sites;
        self.seen.retain(|id, _| b.live.contains_key(id));
        for (id, live) in &b.live {
            let developer = is_dev(url(id));
            let before = self
                .seen
                .get(id)
                .copied()
                .or_else(|| just_enabled.then_some((live.is_loading, false)));
            let loaded = before.is_some_and(|(loading, _)| loading) && !live.is_loading;
            let turned_on = !live.is_loading && before.is_some_and(|(_, on)| !on);
            if developer && (loaded || turned_on) {
                out.push(Run::JsonViewer(id.clone()));
            }
            if developer && loaded && self.inspecting.contains(id) {
                out.push(Run::Inspector(id.clone(), true));
            }
            if let Some(entry) = self.seen.get_mut(id) {
                *entry = (live.is_loading, developer);
            } else {
                self.seen.insert(id.clone(), (live.is_loading, developer));
            }
        }
        if !self.inspecting.is_empty() {
            let gone: Vec<String> = self
                .inspecting
                .iter()
                .filter(|id| !is_dev(url(id)))
                .cloned()
                .collect();
            for id in gone {
                self.inspecting.remove(&id);
                out.push(Run::Inspector(id, false));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};

    fn browser(url: &str) -> (Browser, String, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow::default());
        b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        );
        let tab = b.active_tab_id(&w, None).expect("a tab");
        (b, w, tab)
    }

    fn turn(b: &mut Browser, site: &str, on: bool) {
        let patch = sites_patch(&b.settings, site, on);
        b.update_settings(patch.as_object().expect("a patch").clone());
    }

    #[test]
    fn a_site_is_its_host_and_port() {
        assert_eq!(
            site_key("http://me:pw@LocalHost:3000/a?b#c"),
            "localhost:3000"
        );
        assert_eq!(site_key("https://app.test"), "app.test");
        assert_eq!(site_key("bay://history"), "");
        assert_eq!(site_key("file:///a"), "");
    }

    #[test]
    fn local_servers_are_this_machines_and_private_ports() {
        for url in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "http://[::1]:80",
            "https://app.test",
            "http://mac.local",
            "http://192.168.1.4:8080",
            "http://172.20.0.2:3000",
        ] {
            assert!(is_local_dev_site(url), "{url}");
        }
        for url in [
            "http://192.168.1.1",
            "http://172.32.0.2:3000",
            "https://example.com:3000",
            "https://localhost.example.com",
        ] {
            assert!(!is_local_dev_site(url), "{url}");
        }
    }

    #[test]
    fn ordinary_browsing_stays_dormant_until_the_first_local_site() {
        let (mut b, _, tab) = browser("https://news.example/");
        let mut d = Developer::default();
        assert!(d.follow(&b).is_empty());
        assert!(!d.set_inspecting(&tab, false));
        assert!(d.0.is_none());
        b.tabs.get_mut(&tab).unwrap().url = "http://User@Demo.LOCALHOST:8000/".into();
        assert!(d.follow(&b).is_empty());
        assert_eq!(d.offer(&tab), Some("demo.localhost:8000"));
        d.settle("demo.localhost:8000");
        assert!(d.follow(&b).is_empty());
        assert_eq!(d.offer(&tab), None);
    }

    #[test]
    fn saved_sites_wake_the_session_without_a_local_server() {
        let (mut b, _, tab) = browser("https://docs.example/");
        turn(&mut b, "docs.example", true);
        let mut d = Developer::default();
        assert!(d.follow(&b).contains(&Run::JsonViewer(tab.clone())));
        assert!(d.follow(&b).is_empty());
        assert!(d.set_inspecting(&tab, true));
        assert!(d.inspecting(&tab));
    }

    #[test]
    fn the_inspector_goes_with_its_site() {
        let (mut b, _, tab) = browser("http://localhost:3000/");
        turn(&mut b, "localhost:3000", true);
        let mut d = Developer::default();
        assert!(d.set_inspecting(&tab, true) && !d.set_inspecting(&tab, true));
        assert!(!d.follow(&b).contains(&Run::Inspector(tab.clone(), false)));
        turn(&mut b, "localhost:3000", false);
        assert!(d.follow(&b).contains(&Run::Inspector(tab.clone(), false)));
        assert!(!d.inspecting(&tab));
    }

    #[test]
    fn only_an_open_inspector_is_listened_to() {
        let copy = json!({ "type": "copy", "text": "<a>" });
        assert_eq!(read_message(&copy, true, false), None);
        assert_eq!(
            read_message(&copy, true, true),
            Some(Message::CopyElement("<a>".into()))
        );
        let path = json!({ "type": "copyJsonPath", "text": "$.a" });
        assert_eq!(read_message(&path, false, true), None);
        assert_eq!(
            read_message(&path, true, false),
            Some(Message::CopyPath("$.a".into()))
        );
        assert_eq!(read_message(&json!("exit"), true, true), None);
    }
}
