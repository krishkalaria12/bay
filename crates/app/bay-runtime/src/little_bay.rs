//! Little Bay and links from other apps (components/littleBay/actions.ts, putAway.ts): where an incoming link opens
//! (a matching link rule, else Settings › Links' default), Open in Bay (⌘O) moving a Little Bay's page into a main
//! window, and the Little Bays left alone that are put away.

use bay_state::store::{
    Browser, CreateWindow, LinkDestination, NewTab, matching_link_rule,
    normalize_external_link_rules, normalize_link_destination,
};

const HOUR_MS: f64 = 60. * 60_000.;

/// PageField's File label or breadcrumb host, including non-hierarchical addresses.
pub fn page_host(url: &str) -> String {
    use bay_core::input::{app_urls::app_url_origin, idn::display_host, url::parse_url};

    if url.starts_with("file:") {
        "File".to_owned()
    } else {
        app_url_origin(url).unwrap_or_else(|| {
            parse_url(url).map_or_else(
                || url.to_owned(),
                |parsed| {
                    let host = display_host(&parsed.host);
                    host.strip_prefix("www.").unwrap_or(&host).to_owned()
                },
            )
        })
    }
}

/// LittleBayWindow.tsx Progress: a width eased out over 200 ms, retargeted from its displayed width.
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    from: f64,
    to: f64,
    at: f64,
}

impl Progress {
    pub fn new(progress: f64) -> Self {
        Self {
            from: progress.max(0.08),
            to: progress.max(0.08),
            at: 0.,
        }
    }

    pub fn retarget(&mut self, progress: f64, now: f64, reduced: bool) {
        let progress = progress.max(0.08);
        if reduced {
            *self = Self::new(progress);
        } else if progress != self.to {
            self.from = self.value(now);
            self.to = progress;
            self.at = now;
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        let t = ((now - self.at) / 0.2).clamp(0., 1.);
        self.from + (self.to - self.from) * (1. - (1. - t).powi(2))
    }

    pub fn moving(&self, now: f64) -> bool {
        self.from != self.to && now < self.at + 0.2
    }
}

/// Where links open when no rule matches (defaultLinkDestination): the saved choice, else Little Bay when "open links
/// in Little Bay" is on, else the space last shown. With one window per space and no choice made, it's the window last
/// in front.
pub fn default_destination(b: &Browser) -> LinkDestination {
    b.settings
        .value("externalLinkDefault")
        .and_then(normalize_link_destination)
        .unwrap_or_else(|| {
            if !b.one_window_per_space() && b.settings.flag("openLinksInLittleBay") == Some(true) {
                LinkDestination::LittleBay
            } else {
                LinkDestination::MostRecentSpace
            }
        })
}

/// Links with no rule open in Little Bay, or in the main window if they did: the choice Settings › Links makes.
pub fn toggle_default(b: &mut Browser) {
    let kind = match default_destination(b) {
        LinkDestination::LittleBay => "mostRecentSpace",
        _ => "littleBay",
    };
    b.update_settings([(
        "externalLinkDefault".to_owned(),
        serde_json::json!({ "kind": kind }),
    )]);
}

/// Where one incoming link goes: the best matching rule for it and the app it came from, else the default. A
/// rule's space that's gone falls back to the default too.
pub fn destination_for(b: &Browser, url: &str, source_app: Option<&str>) -> LinkDestination {
    let rules = normalize_external_link_rules(b.settings.value("externalLinkRules"));
    match matching_link_rule(&rules, url, source_app).map(|r| r.destination.clone()) {
        Some(LinkDestination::Space { space_id, .. }) if !b.spaces.contains_key(&space_id) => {
            default_destination(b)
        }
        Some(found) => found,
        None => default_destination(b),
    }
}

/// A user opening a link in a tab still expects a tab. Reuse only Space destinations and never
/// adopt a WebContents from a different profile. The caller excludes popups and same-tab requests.
pub fn new_tab_space(b: &Browser, window_id: &str, url: &str) -> Option<String> {
    let window = b.windows.get(window_id)?;
    if window.incognito || !bay_core::input::space_routes::eligible_tab_link(url) {
        return None;
    }
    // Legacy "Contains" can match the path or query of an unrelated site. Only explicit domain
    // rules opt in to routing an in-browser navigation to a different sign-in.
    let mut rules = normalize_external_link_rules(b.settings.value("externalLinkRules"));
    rules.retain(|rule| rule.match_type == Some(bay_state::store::LinkMatchType::Domain));
    let LinkDestination::Space { space_id, .. } =
        &matching_link_rule(&rules, url, None)?.destination
    else {
        return None;
    };
    (b.spaces.contains_key(space_id) && !bay_state::store::is_incognito_space(space_id))
        .then(|| space_id.clone())
}

/// Only web pages and files open in Little Bay; anything else goes to a main window.
fn opens_in_little_bay(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("file:")
}

/// A cold launch exclusively for Little Bay links needs no synthetic main window. Leave restored windows, mixed
/// destinations, and application links to the ordinary launch and link paths.
pub fn open_startup(b: &mut Browser, batches: &[(Vec<String>, Option<String>)]) -> bool {
    if !b.windows.is_empty()
        || batches.iter().all(|(urls, _)| urls.is_empty())
        || !batches.iter().all(|(urls, source_app)| {
            urls.iter().all(|url| {
                opens_in_little_bay(url)
                    && !crate::sharing::collections::is_shared_collection_url(url)
                    && destination_for(b, url, source_app.as_deref()) == LinkDestination::LittleBay
            })
        })
    {
        return false;
    }
    for (urls, source_app) in batches {
        open_external(b, urls, source_app.as_deref());
    }
    true
}

/// Opens links from another app (openExternalUrls) where each one's destination says. The window to bring forward.
pub fn open_external(b: &mut Browser, urls: &[String], source_app: Option<&str>) -> Option<String> {
    let links = urls.iter().map(|url| (url.clone(), None)).collect();
    open_links(b, links, source_app)
}

/// Opens links that came together, each with where a plugin `decided`, if one did.
pub fn open_links(
    b: &mut Browser,
    links: Vec<(String, Option<LinkDestination>)>,
    source_app: Option<&str>,
) -> Option<String> {
    b.opening_together(|b| {
        links
            .into_iter()
            .filter_map(|(url, decided)| open_link(b, &url, source_app, decided))
            .last()
    })
}

/// Opens one link from another app where a plugin `decided`, else where the rules say.
fn open_link(
    b: &mut Browser,
    url: &str,
    source_app: Option<&str>,
    decided: Option<LinkDestination>,
) -> Option<String> {
    // A shared collection's link is the app's own question, not a page (handleSharedCollectionUrl).
    if crate::sharing::collections::is_shared_collection_url(url) {
        return None;
    }
    let target = decided.unwrap_or_else(|| destination_for(b, url, source_app));
    let space_id = match &target {
        LinkDestination::Space { space_id, .. } => space_id.clone(),
        LinkDestination::MostRecentSpace => b.most_recent_space(),
        _ => b.settings.default_space_id().to_owned(),
    };
    let front = match target {
        LinkDestination::LittleBay if opens_in_little_bay(url) => b.create_window(CreateWindow {
            small: true,
            url: Some(url.to_owned()),
            space_id: Some(space_id),
            ..Default::default()
        }),
        LinkDestination::NewWindow => b.create_window(CreateWindow {
            url: Some(url.to_owned()),
            space_id: Some(space_id),
            ..Default::default()
        }),
        _ => open_in_main_window_for(b, url, &space_id),
    };
    b.set_focused_window(&front);
    Some(front)
}

/// A new tab in the frontmost main window on the space (else the frontmost main window), or a new window when there's
/// none. The blank window a launch opens takes the link itself.
fn open_in_main_window_for(b: &mut Browser, url: &str, space_id: &str) -> String {
    let Some(target) = b.main_window_for(Some(space_id)) else {
        return b.create_window(CreateWindow {
            url: Some(url.to_owned()),
            space_id: Some(space_id.to_owned()),
            ..Default::default()
        });
    };
    let view = b.view_tab_ids(&target, None);
    let panel_open = b.window_ui.get(&target).is_some_and(|ui| ui.panel.open);
    let blank = (view.len() == 1)
        .then(|| b.tabs.get(&view[0]))
        .flatten()
        .filter(|t| {
            t.url.is_empty() && t.navigation.is_none() && t.space_id == space_id && !panel_open
        })
        .map(|t| t.id.clone());
    match blank {
        Some(tab) => b.navigate(&tab, url, true),
        None => {
            b.new_tab(
                &target,
                NewTab {
                    url: Some(url.to_owned()),
                    space_id: Some(space_id.to_owned()),
                    ..Default::default()
                },
            );
        }
    }
    target
}

/// Open in Bay (⌘O): a Little Bay's page moves into the frontmost main window on its space (a new window when
/// there's none). An empty Little Bay takes you to its chosen space without moving a blank tab.
pub fn open_in_main_window(b: &mut Browser, window_id: &str) -> Option<String> {
    let w = b.windows.get(window_id)?;
    if !w.is_small() || w.incognito {
        return None;
    }
    let window_space = w.space_id.clone();
    let tab = b
        .active_tab_id(window_id, None)
        .and_then(|id| b.tabs.get(&id))
        .cloned();
    let space = tab.as_ref().map_or(window_space, |t| t.space_id.clone());
    let main = b.main_window_for(Some(&space));
    let target = match tab.filter(|t| !t.url.is_empty()) {
        Some(tab) => b.move_tabs_to_window(&[tab.id], main.as_deref()),
        None => {
            b.close_window(window_id);
            if let Some(main) = main {
                b.switch_space(&main, &space);
                Some(main)
            } else {
                Some(b.create_window(CreateWindow {
                    space_id: Some(space),
                    ..Default::default()
                }))
            }
        }
    };
    if let Some(id) = &target {
        b.set_focused_window(id);
    }
    target
}

/// The Little Bays to put away (littleBaysToPutAway): unused for the setting's hours since they were last in front
/// (`used_at`) or opened. `in_use` (the window in front while Bay is the active app) and one playing sound stay.
pub fn to_put_away(
    b: &Browser,
    now: f64,
    used_at: impl Fn(&str) -> Option<f64>,
    in_use: Option<&str>,
) -> Vec<String> {
    let Some(hours) = b
        .settings
        .value("littleBayPutAwayAfterHours")
        .and_then(|v| v.as_f64())
        .filter(|h| *h > 0.)
    else {
        return Vec::new();
    };
    let mut ids: Vec<String> = b
        .windows
        .values()
        .filter(|w| w.is_small() && Some(w.id.as_str()) != in_use)
        .filter(|w| {
            !b.active_tab_id(&w.id, None)
                .and_then(|t| b.live.get(&t))
                .is_some_and(|l| l.playing_audio)
        })
        .filter(|w| now - used_at(&w.id).unwrap_or(0.).max(w.created_at.0) >= hours * HOUR_MS)
        .map(|w| w.id.clone())
        .collect();
    ids.sort();
    ids
}

/// Whether the put-away sweep has anything to look at: a time to put away after, and a Little Bay.
pub fn put_away_needed(b: &Browser) -> bool {
    b.settings
        .value("littleBayPutAwayAfterHours")
        .is_some_and(|v| v.as_f64().is_some())
        && b.windows.values().any(|w| w.is_small())
}

/// Menu commands that act on a window's tabs, sidebar or spaces (LITTLE_BAY_DISABLED_COMMANDS): Little Bay has one
/// page and none of those, so they're off while it's in front.
pub const DISABLED_COMMANDS: &[&str] = &[
    "nextTab",
    "previousTab",
    "selectTab",
    "selectLastTab",
    "togglePin",
    "togglePinRow",
    "moveTabDown",
    "moveTabUp",
    "duplicateTab",
    "toggleSidebar",
    "toggleTabLayout",
    "toggleAddressBar",
    "openSplitPane",
    "splitActions",
    "focusNextPane",
    "focusPreviousPane",
    "removeFromSplit",
    "closeTabGroup",
    "closeAllTabs",
    "cleanUpTabs",
    "tidyTabs",
    "newTabInGroup",
    "newGroupWithTabs",
    "searchTabs",
    "renameTab",
    "changeTabIcon",
    "returnToPinnedUrl",
    "tabSwitcher",
    "moveTabToSpace",
    "moveTabToWindow",
    "mergeAllWindows",
    "switchSpace",
    "nextSpace",
    "previousSpace",
    "openSpaceMenu",
    "bookmarkAllTabs",
    "keepTab",
    "closeOtherTabs",
];

/// What Little Bay runs on its own page (LITTLE_BAY_PAGE_COMMANDS); everything else goes to the main window.
const PAGE_COMMANDS: &[&str] = &[
    "clearCookiesAndCache",
    "print",
    "printWithSystemDialog",
    "savePage",
    "capture",
    "captureFullPage",
    "capturePortrait",
    "caretBrowsing",
    "emailPageLocation",
    "stop",
    "share",
    "copyUrl",
    "copyUrlAsMarkdown",
    "findInPage",
    "findAndReplace",
    "jumpToSelection",
    "useSelectionForFind",
    "findNext",
    "findPrevious",
    "reload",
    "forceReload",
    "zoomIn",
    "zoomOut",
    "zoomReset",
    "devTools",
    "toggleDevTools",
    "inspectElements",
    "javaScriptConsole",
    "viewSource",
    "back",
    "forward",
    "bookmarkPage",
    "addBookmarkToFolder",
    "openBookmark",
    "toggleMute",
    "cast",
    "openExtension",
    "addExtension",
    "autofill",
    "reopenClosedTab",
    "restoreClosed",
    "downloads",
];

/// Where a menu command goes when a Little Bay is in front (runLittleBayCommand).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routed {
    /// Little Bay did it: ⌘W, ⌘L or ⌘O.
    Done,
    /// The Little Bay's page takes it.
    Here,
    /// The frontmost main window takes it (none: as with no window at all).
    Main(Option<String>),
}

/// Runs the commands Little Bay answers itself, and says where the others go: ⌘W closes it (or its field, on a
/// page), ⇧⌘W closes it, ⌘L opens its field on the page's address, ⌘O moves the page into Bay.
pub fn route_command(b: &mut Browser, command: &str, window_id: &str) -> Routed {
    let tab = b
        .active_tab_id(window_id, None)
        .and_then(|id| b.tabs.get(&id))
        .cloned();
    match command {
        "closeTab" => {
            let panel_open = b.window_ui.get(window_id).is_some_and(|ui| ui.panel.open);
            let page = tab.as_ref().is_some_and(|t| !t.url.is_empty());
            let find_open = tab
                .as_ref()
                .is_some_and(|t| b.find.get(&t.id).is_some_and(|f| f.open));
            if panel_open && page {
                b.close_panel(window_id);
            } else if let (true, Some(t)) = (find_open, &tab) {
                b.set_find(&t.id, |f| f.open = false);
            } else {
                b.close_window(window_id);
            }
            Routed::Done
        }
        "focusCommandBar" => {
            let url = tab.map(|t| t.url).unwrap_or_default();
            b.open_panel(window_id, &url);
            Routed::Done
        }
        "openFile" => {
            open_in_main_window(b, window_id);
            Routed::Done
        }
        // The window in front closes, never the main window behind it.
        "closeWindow" => Routed::Here,
        _ if PAGE_COMMANDS.contains(&command) => Routed::Here,
        _ => Routed::Main(b.main_window_for(None)),
    }
}

/// ⌥⌘N and Little Bay's shortcut and button: a Little Bay with its field open, ready to type. Its window.
pub fn open_new(b: &mut Browser) -> String {
    let id = b.create_window(CreateWindow {
        small: true,
        ..Default::default()
    });
    b.open_panel(&id, "");
    b.set_focused_window(&id);
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::Clock;
    use serde_json::json;

    fn browser() -> Browser {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(std::cell::Cell::new(1_764_000_000_000.0)),
        );
        b.create_window(CreateWindow::default());
        b
    }

    fn set(b: &mut Browser, key: &str, value: serde_json::Value) {
        b.update_settings([(key.to_owned(), value)]);
    }

    #[test]
    fn cold_launch_for_little_bay_has_no_main_window() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let url = "https://github.com/login/device";
        assert!(open_startup(&mut b, &[(vec![url.into()], None)]));
        assert_eq!(b.windows.len(), 1);
        assert!(b.windows.values().all(|w| w.is_small()));
        assert!(b.main_window_for(None).is_none());
        assert_eq!(
            b.tabs.values().filter(|t| t.destination() == url).count(),
            1
        );
    }

    #[test]
    fn startup_keeps_ordinary_launch_and_restored_windows() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let links = [(vec!["https://example.com/".into()], None)];
        assert!(!open_startup(&mut b, &[]));
        assert!(!open_startup(&mut b, &[(Vec::new(), None)]));
        set(&mut b, "openLinksInLittleBay", json!(false));
        assert!(!open_startup(&mut b, &links));
        assert!(b.windows.is_empty());
        set(&mut b, "openLinksInLittleBay", json!(true));
        let main = b.create_window(CreateWindow::default());
        assert!(!open_startup(&mut b, &links));
        assert_eq!(b.windows.len(), 1);
        assert!(b.windows.contains_key(&main));
    }

    #[test]
    fn startup_respects_link_rules_and_does_not_consume_mixed_or_app_links() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        set(
            &mut b,
            "externalLinkRules",
            json!([
                {"id": "r1", "pattern": "github.com", "matchType": "domain", "sourceApp": "com.apple.Terminal", "destination": {"kind": "mostRecentSpace"}}
            ]),
        );
        let urls = vec![
            "https://example.com/".into(),
            "https://github.com/login/device".into(),
        ];
        assert!(!open_startup(
            &mut b,
            &[(urls, Some("com.apple.Terminal".into()))]
        ));
        assert!(!open_startup(
            &mut b,
            &[(
                vec!["https://example.com/".into(), "bay://share/#abc".into()],
                None
            )]
        ));
        assert!(b.windows.is_empty());
    }

    #[test]
    fn cold_launch_preserves_all_little_bay_links_in_order() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let urls = ["https://example.com/one", "https://example.com/two"];
        assert!(open_startup(
            &mut b,
            &[(vec![urls[0].into()], None), (vec![urls[1].into()], None)]
        ));
        assert_eq!(b.windows.len(), 2);
        assert!(b.windows.values().all(|w| w.is_small()));
        for url in urls {
            assert_eq!(
                b.tabs.values().filter(|t| t.destination() == url).count(),
                1
            );
        }
        let focused = b.ui.focused_window_id.as_deref().unwrap();
        let active = b.active_tab_id_ref(focused, None).unwrap();
        assert_eq!(b.tabs[active].destination(), urls[1]);
    }

    #[test]
    fn links_open_in_the_space_last_shown_without_little_bay() {
        let mut b = browser();
        set(&mut b, "openLinksInLittleBay", json!(false));
        let main = b.main_window_for(None).unwrap();
        let before = b.tabs.len();
        let front = open_external(&mut b, &["https://example.com/".into()], None);
        assert_eq!(front.as_deref(), Some(main.as_str()));
        assert_eq!(b.windows.len(), 1);
        // The launch's blank tab takes the link, or a new tab opens.
        assert!(b.tabs.len() <= before + 1);
        assert!(
            b.tabs
                .values()
                .any(|t| t.url == "https://example.com/" || t.navigation.is_some())
        );
    }

    #[test]
    fn a_shared_collections_link_is_left_to_the_app() {
        let mut b = browser();
        let (windows, tabs) = (b.windows.len(), b.tabs.len());
        assert_eq!(
            open_external(&mut b, &["bay://share/#abc".into()], None),
            None
        );
        assert_eq!((b.windows.len(), b.tabs.len()), (windows, tabs));
    }

    #[test]
    fn little_bay_takes_links_by_default_but_not_other_schemes() {
        let mut b = browser();
        assert_eq!(default_destination(&b), LinkDestination::LittleBay);
        let front = open_external(&mut b, &["https://example.com/".into()], None).unwrap();
        assert!(b.windows[&front].is_small());
        let front = open_external(&mut b, &["mailto:a@example.com".into()], None).unwrap();
        assert!(!b.windows[&front].is_small());
    }

    #[test]
    fn a_rule_beats_the_default_and_can_ask_for_the_app() {
        let mut b = browser();
        set(&mut b, "openLinksInLittleBay", json!(false));
        set(
            &mut b,
            "externalLinkRules",
            json!([
                {"id": "r1", "pattern": "github.com", "matchType": "contains", "sourceApp": "com.tinyspeck.slackmacgap", "destination": {"kind": "newWindow"}},
                {"id": "r2", "pattern": "figma.com", "matchType": "contains", "destination": {"kind": "littleBay"}},
                {"id": "r3", "pattern": "gone.example", "matchType": "contains", "destination": {"kind": "space", "spaceId": "nope"}}
            ]),
        );
        let gh = "https://github.com/acme";
        assert_eq!(
            destination_for(&b, gh, Some("com.tinyspeck.slackmacgap")),
            LinkDestination::NewWindow
        );
        assert_eq!(
            destination_for(&b, gh, Some("com.apple.mail")),
            LinkDestination::MostRecentSpace
        );
        assert_eq!(
            destination_for(&b, "https://www.figma.com/file/x", None),
            LinkDestination::LittleBay
        );
        assert_eq!(
            destination_for(&b, "https://gone.example/", None),
            LinkDestination::MostRecentSpace
        );
    }

    #[test]
    fn specific_domains_route_links_without_carrying_openers_across_profiles() {
        use crate::pages::{OpenRequest, open_from_page};
        let mut b = browser();
        let main = b.main_window_for(None).unwrap();
        let personal = b.windows[&main].space_id.clone();
        let from = b.active_tab_id(&main, None).unwrap();
        let work = b.create_space("Work", None, None, None, None);
        set(
            &mut b,
            "externalLinkRules",
            json!([
                {"id":"legacy", "pattern":"example.org", "matchType":"contains", "destination":{"kind":"space", "spaceId":work}},
                {"id":"parent", "pattern":"example.org", "matchType":"domain", "destination":{"kind":"space", "spaceId":personal}},
                {"id":"child", "pattern":"Docs.example.org", "matchType":"domain", "destination":{"kind":"space", "spaceId":work}}
            ]),
        );
        let url = "https://api.docs.example.org/news";
        assert_eq!(new_tab_space(&b, &main, url), Some(work.clone()));
        assert_eq!(
            new_tab_space(&b, &main, "https://blog.example.org/"),
            Some(personal.clone())
        );
        assert_eq!(
            new_tab_space(&b, &main, "https://other.net/?u=example.org"),
            None
        );
        assert!(
            matches!(destination_for(&b, url, None), LinkDestination::Space {space_id, ..} if space_id == work)
        );
        assert_eq!(new_tab_space(&b, &main, "https://evil-example.org/"), None);
        assert_eq!(
            new_tab_space(&b, &main, "https://docs.example.org/login"),
            None
        );
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert_eq!(new_tab_space(&b, &private, url), None);
        let request = |kind: &str| OpenRequest {
            disposition: kind.into(),
            url: url.into(),
            adopt_id: Some("tab:42".into()),
            point: None,
        };
        open_from_page(&mut b, &from, request("popup"));
        assert_eq!(b.windows[&main].space_id, personal);
        open_from_page(&mut b, &from, request("background"));
        assert_eq!(b.windows[&main].space_id, personal);
        let routed = b
            .tabs
            .values()
            .find(|t| t.space_id == work && t.url == url)
            .unwrap();
        assert_eq!(routed.opener_id, None);
        assert_eq!(routed.adopt_id, None);
        open_from_page(&mut b, &from, request("current"));
        assert_eq!(b.tabs[&from].space_id, personal);
        open_from_page(&mut b, &from, request("foreground"));
        assert_eq!(b.windows[&main].space_id, work);
        b.delete_space(&work);
        assert_eq!(new_tab_space(&b, &main, url), Some(personal));
        assert_eq!(new_tab_space(&b, &main, "https://unrelated.net/"), None);
    }

    #[test]
    fn open_in_bay_moves_the_page_and_closes_the_little_bay() {
        let mut b = browser();
        let main = b.main_window_for(None).unwrap();
        let small = b.create_window(CreateWindow {
            small: true,
            url: Some("https://example.com/".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&small, None).unwrap();
        assert_eq!(
            open_in_main_window(&mut b, &small).as_deref(),
            Some(main.as_str())
        );
        assert!(!b.windows.contains_key(&small));
        assert_eq!(b.tabs[&tab].window_id, main);
        assert_eq!(open_in_main_window(&mut b, &main), None);
    }

    #[test]
    fn choosing_a_space_before_typing_keeps_the_command_bar_and_main_window() {
        let mut b = browser();
        let main = b.main_window_for(None).unwrap();
        let original = b.windows[&main].space_id.clone();
        let work = b.create_space("Work", None, None, None, None);
        let small = open_new(&mut b);
        let panel = b.window_ui[&small].panel.clone();
        let tab = b.active_tab_id(&small, None).unwrap();

        assert!(!b.switch_little_bay_space(&main, &work));
        assert!(!b.switch_little_bay_space(&small, "missing"));
        assert!(!b.switch_little_bay_space(&small, &original));
        assert!(b.switch_little_bay_space(&small, &work));
        assert_eq!(b.windows[&main].space_id, original);
        assert_eq!(b.windows[&small].space_id, work);
        assert_eq!(b.active_tab_id_ref(&small, Some(&original)), None);
        assert_eq!(b.active_tab_id_ref(&small, None), Some(tab.as_str()));
        assert_eq!(b.tabs[&tab].space_id, work);
        assert!(b.tabs[&tab].navigation.is_none());
        assert_eq!(b.window_ui[&small].panel, panel);
        assert_eq!(b.ui.focused_window_id.as_deref(), Some(small.as_str()));

        assert_eq!(open_in_main_window(&mut b, &small), Some(main.clone()));
        assert_eq!(b.windows[&main].space_id, work);
        assert!(!b.tabs.contains_key(&tab));
    }

    #[test]
    fn switching_spaces_keeps_the_page_in_little_bay_until_open_in_bay() {
        let mut b = browser();
        let main = b.main_window_for(None).unwrap();
        let work = b.create_space("Work", None, None, None, None);
        let other = b.create_window(CreateWindow {
            space_id: Some(work.clone()),
            ..Default::default()
        });
        b.set_focused_window(&main);
        let small = open_external(&mut b, &["https://example.com/".into()], None).unwrap();
        let tab = b.active_tab_id(&small, None).unwrap();
        assert!(b.switch_little_bay_space(&small, &work));
        assert_eq!(b.view_tab_ids(&small, None), std::slice::from_ref(&tab));
        for window in [&main, &other] {
            assert!(!b.view_tab_ids(window, None).contains(&tab));
        }
        assert_eq!(route_command(&mut b, "openFile", &small), Routed::Done);
        assert!(!b.windows.contains_key(&small));
        assert_eq!(b.ui.focused_window_id.as_deref(), Some(other.as_str()));
        assert_eq!(b.active_tab_id_ref(&other, None), Some(tab.as_str()));
        assert_eq!(b.tabs[&tab].space_id, work);
        assert!(!b.switch_little_bay_space(&small, &work));
    }

    #[test]
    fn close_window_closes_the_little_bay_not_the_main_window() {
        let mut b = browser();
        let main = b.main_window_for(None).unwrap();
        let small = open_new(&mut b);
        assert_eq!(route_command(&mut b, "closeWindow", &small), Routed::Here);
        assert_eq!(
            route_command(&mut b, "nextTab", &small),
            Routed::Main(Some(main))
        );
    }

    #[test]
    fn little_bays_left_alone_are_put_away() {
        let mut b = browser();
        let small = b.create_window(CreateWindow {
            small: true,
            url: Some("https://example.com/".into()),
            ..Default::default()
        });
        let opened = b.windows[&small].created_at.0;
        let hours = 6. * HOUR_MS;
        assert!(put_away_needed(&b));
        assert!(to_put_away(&b, opened + hours - 1., |_| None, None).is_empty());
        assert_eq!(
            to_put_away(&b, opened + hours, |_| None, None),
            std::slice::from_ref(&small)
        );
        // Used since: its time counts from then. In front: it stays.
        assert!(to_put_away(&b, opened + hours, |_| Some(opened + 1.), None).is_empty());
        assert!(to_put_away(&b, opened + hours, |_| None, Some(&small)).is_empty());
        set(&mut b, "littleBayPutAwayAfterHours", json!(null));
        assert!(!put_away_needed(&b));
        assert!(to_put_away(&b, opened + hours, |_| None, None).is_empty());
    }
}
