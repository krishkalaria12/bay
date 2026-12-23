//! What the command palette lists before anything is typed (commandBar/panelStart.ts): the window's recent tabs and
//! the space's most visited sites, or, opened on a page with ⌘L, that page's own actions.

use std::collections::{HashMap, HashSet};

use bay_core::input::search_history::SearchTemplates;
use bay_core::input::suggest::Suggestion;
use bay_core::input::url::{host_of, parse_url};
use bay_state::model::Tab;
use bay_state::store::HistoryEntry;

use crate::bar_actions::BarAction;

/// A titled run of rows ("Recent Tabs", "Frequent").
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSection {
    pub id: &'static str,
    pub title: Option<&'static str>,
    pub rows: Vec<PaletteRow>,
}

/// One row: a page (a frequent site carries its host) or one of the page's actions with what it shows beside it.
#[derive(Clone, Debug, PartialEq)]
pub enum PaletteRow {
    Page {
        suggestion: Suggestion,
        host: Option<String>,
    },
    Action {
        action: BarAction,
        detail: String,
    },
}

const RECENT_TABS: usize = 4;
const FALLBACK_RECENT_PAGES: usize = 3;
const FREQUENT_SITES: usize = 3;

/// Whether a tab's title already identifies its site (e.g. "YouTube", "Home / X", "Inbox - Gmail"),
/// so showing the host beside it would just be noise. Ambiguous titles like "Feed" return false.
pub fn title_names_site(title: &str, host: &str) -> bool {
    if title.is_empty() || host.is_empty() {
        return false;
    }
    let host = host.strip_prefix("www.").unwrap_or(host);
    let lower_title = title.to_lowercase();
    let mut parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        parts.pop();
    }
    parts.into_iter().any(|label| {
        let label = label.to_lowercase();
        if label.len() <= 2 {
            lower_title
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == label)
        } else {
            lower_title.contains(&label)
        }
    })
}

fn action(id: &str, title: &str, icon: &str, hint: Option<&str>) -> BarAction {
    BarAction {
        id: id.to_owned(),
        title: title.to_owned(),
        icon: icon.to_owned(),
        hint: hint.map(str::to_owned),
        keywords: Vec::new(),
    }
}

/// ⌘L on a page, nothing typed (currentPageActions): copy its link, as Markdown, or duplicate its tab.
pub fn current_page_actions(url: &str, title: &str) -> Vec<PaletteSection> {
    let title = if title.is_empty() {
        crate::command_bar::footer_address(url)
    } else {
        title.to_owned()
    };
    // These are the bar's own fixed Copy Link bindings, independent of menu overrides.
    let (copy, markdown) = if cfg!(target_os = "macos") {
        ("⇧⌘C", "⌥⇧⌘C")
    } else {
        ("Ctrl+Shift+C", "Ctrl+Alt+Shift+C")
    };
    let rows = vec![
        PaletteRow::Action {
            action: action("copyUrl", "Copy Link", "link", Some(copy)),
            detail: crate::command_bar::footer_address(url),
        },
        PaletteRow::Action {
            action: action(
                "copyUrlAsMarkdown",
                "Copy URL as Markdown",
                "doc.plaintext",
                Some(markdown),
            ),
            detail: format!("[{title}]"),
        },
        PaletteRow::Action {
            action: action("duplicateTab", "Duplicate Tab", "square.on.square", None),
            detail: String::new(),
        },
    ];
    vec![PaletteSection {
        id: "page",
        title: None,
        rows,
    }]
}

/// The palette's start (paletteStart): the four tabs used last besides the current one, then the three sites visited
/// most. `tabs` are the window's tabs in its space; `title` names a tab as the sidebar does.
pub fn palette_start(
    tabs: &[&Tab],
    history: &[HistoryEntry],
    current_tab_id: &str,
    title: impl Fn(&Tab) -> String,
) -> Vec<PaletteSection> {
    palette_start_inner(tabs, history, current_tab_id, None, title)
}

/// Start state aware of configured search engines: excludes search result pages from Frequent/Recent,
/// skips Frequent hosts already listed in Recent Tabs, and shows Recent history pages only when
/// fewer than two other tabs are open.
pub fn palette_start_for(
    tabs: &[&Tab],
    history: &[HistoryEntry],
    current_tab_id: &str,
    templates: &SearchTemplates,
    title: impl Fn(&Tab) -> String,
) -> Vec<PaletteSection> {
    palette_start_inner(tabs, history, current_tab_id, Some(templates), title)
}

fn palette_start_inner(
    tabs: &[&Tab],
    history: &[HistoryEntry],
    current_tab_id: &str,
    templates: Option<&SearchTemplates>,
    title: impl Fn(&Tab) -> String,
) -> Vec<PaletteSection> {
    // Top-K selection for RECENT_TABS without sorting all 500 tabs.
    let mut top: Vec<&Tab> = Vec::with_capacity(RECENT_TABS + 1);
    for &t in tabs {
        if t.id == current_tab_id || t.url.is_empty() {
            continue;
        }
        if top.len() == RECENT_TABS
            && t.last_active_at
                .0
                .total_cmp(&top[RECENT_TABS - 1].last_active_at.0)
                != std::cmp::Ordering::Greater
        {
            continue;
        }
        let pos = top
            .iter()
            .position(|prev| {
                t.last_active_at.0.total_cmp(&prev.last_active_at.0) == std::cmp::Ordering::Greater
            })
            .unwrap_or(top.len());
        top.insert(pos, t);
        if top.len() > RECENT_TABS {
            top.pop();
        }
    }
    let mut tab_hosts: HashSet<String> = HashSet::new();
    let recent: Vec<PaletteRow> = top
        .into_iter()
        .map(|t| {
            if let Some(host) = fast_web_host(&t.url) {
                tab_hosts.insert(host.into_owned());
            }
            PaletteRow::Page {
                suggestion: Suggestion::Page {
                    url: t.url.clone(),
                    title: title(t),
                    favicon: t.favicon.clone(),
                    tab_id: Some(t.id.clone()),
                    cleaned_id: None,
                    bookmarked: false,
                    visited: false,
                    location: None,
                },
                host: None,
            }
        })
        .collect();
    let is_search = |url: &str| templates.is_some_and(|t| t.recognize(url).is_some());
    let fallback_recent = if templates.is_some() && recent.len() < 2 {
        history
            .iter()
            .take(40)
            .filter(|page| {
                !page.title.is_empty()
                    && page.title != page.url
                    && !is_search(&page.url)
                    && !tabs.iter().any(|tab| tab.url == page.url)
                    && fast_web_host(&page.url).is_some()
            })
            .take(FALLBACK_RECENT_PAGES)
            .map(|page| PaletteRow::Page {
                suggestion: Suggestion::Page {
                    url: page.url.clone(),
                    title: page.title.clone(),
                    favicon: page.favicon.clone(),
                    tab_id: None,
                    cleaned_id: None,
                    bookmarked: false,
                    visited: true,
                    location: None,
                },
                host: None,
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let skip_hosts = templates.map(|_| &tab_hosts);
    let frequent = frequent_sites(history, skip_hosts, is_search);
    let mut sections = Vec::new();
    if !recent.is_empty() {
        sections.push(PaletteSection {
            id: "recent",
            title: Some("Recent Tabs"),
            rows: recent,
        });
    }
    if !fallback_recent.is_empty() {
        sections.push(PaletteSection {
            id: "recent_pages",
            title: Some("Recent"),
            rows: fallback_recent,
        });
    }
    if !frequent.is_empty() {
        sections.push(PaletteSection {
            id: "frequent",
            title: Some("Frequent"),
            rows: frequent,
        });
    }
    sections
}

/// Fast zero-alloc host extraction matching `host_of` for standard lowercase ASCII `http://` / `https://` URLs.
pub(crate) fn fast_web_host(url: &str) -> Option<std::borrow::Cow<'_, str>> {
    let b = url.as_bytes();
    let rest = if b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://") {
        &url[8..]
    } else if b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"http://") {
        &url[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('[')
        || authority.contains('%')
    {
        let h = host_of(url);
        return (!h.is_empty()).then_some(std::borrow::Cow::Owned(h));
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()) => h,
        _ => authority,
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return None;
    }
    if host
        .bytes()
        .all(|c| c.is_ascii() && !c.is_ascii_uppercase())
    {
        let trimmed = host.strip_prefix("www.").unwrap_or(host);
        if !trimmed.is_empty() && !trimmed.contains("xn--") {
            return Some(std::borrow::Cow::Borrowed(trimmed));
        }
    }
    let h = host_of(url);
    (!h.is_empty()).then_some(std::borrow::Cow::Owned(h))
}

/// The sites with the most visits (ties to the latest), each opening its origin with its latest page's icon.
fn frequent_sites(
    history: &[HistoryEntry],
    skip_hosts: Option<&HashSet<String>>,
    is_search: impl Fn(&str) -> bool,
) -> Vec<PaletteRow> {
    struct Site<'a> {
        visits: f64,
        last_visit: f64,
        page: &'a HistoryEntry,
        order: usize,
    }
    let mut sites: HashMap<std::borrow::Cow<'_, str>, Site<'_>> = HashMap::new();
    for page in history {
        if is_search(&page.url) {
            continue;
        }
        let Some(host) = fast_web_host(&page.url) else {
            continue;
        };
        if skip_hosts.is_some_and(|hosts| hosts.contains(host.as_ref())) {
            continue;
        }
        if let Some(site) = sites.get_mut(&host) {
            site.visits += page.visits.0;
            if page.last_visit.0 > site.last_visit {
                site.last_visit = page.last_visit.0;
                site.page = page;
            }
        } else {
            let order = sites.len();
            sites.insert(
                host,
                Site {
                    visits: page.visits.0,
                    last_visit: page.last_visit.0,
                    page,
                    order,
                },
            );
        }
    }
    // Select top FREQUENT_SITES without sorting the full map.
    let cmp_site = |a: &Site<'_>, b: &Site<'_>| {
        b.visits
            .total_cmp(&a.visits)
            .then(b.last_visit.total_cmp(&a.last_visit))
            .then(a.order.cmp(&b.order))
    };
    let mut top: Vec<(std::borrow::Cow<'_, str>, Site<'_>)> =
        Vec::with_capacity(FREQUENT_SITES + 1);
    for entry in sites {
        if top.len() == FREQUENT_SITES
            && cmp_site(&entry.1, &top[FREQUENT_SITES - 1].1) != std::cmp::Ordering::Less
        {
            continue;
        }
        let pos = top
            .iter()
            .position(|prev| cmp_site(&entry.1, &prev.1) == std::cmp::Ordering::Less)
            .unwrap_or(top.len());
        top.insert(pos, entry);
        if top.len() > FREQUENT_SITES {
            top.pop();
        }
    }
    top.into_iter()
        .filter_map(|(host, site)| {
            let parts = parse_url(&site.page.url)?;
            let port = if parts.port.is_empty() {
                String::new()
            } else {
                format!(":{}", parts.port)
            };
            let host = host.into_owned();
            Some(PaletteRow::Page {
                suggestion: Suggestion::Page {
                    url: format!("{}://{}{port}/", parts.scheme, parts.host),
                    title: host.clone(),
                    favicon: site.page.favicon.clone(),
                    tab_id: None,
                    cleaned_id: None,
                    bookmarked: false,
                    visited: false,
                    location: None,
                },
                host: Some(host),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::JsNumber;

    fn tab(id: &str, url: &str, at: f64) -> Tab {
        serde_json::from_value(serde_json::json!({
            "id": id, "windowId": "w", "spaceId": "s", "url": url, "title": format!("Tab {id}"), "pinned": false,
            "muted": false, "zoom": 1, "createdAt": 0, "lastActiveAt": at
        }))
        .expect("a tab")
    }

    fn visit(url: &str, visits: f64, last: f64) -> HistoryEntry {
        HistoryEntry {
            url: url.into(),
            title: String::new(),
            favicon: None,
            visits: JsNumber(visits),
            last_visit: JsNumber(last),
            visit_times: None,
        }
    }

    fn urls(section: &PaletteSection) -> Vec<String> {
        section
            .rows
            .iter()
            .map(|r| match r {
                PaletteRow::Page {
                    suggestion: Suggestion::Page { url, .. },
                    ..
                } => url.clone(),
                _ => String::new(),
            })
            .collect()
    }

    #[test]
    fn recent_tabs_skip_the_current_and_empty_ones_newest_first() {
        let tabs = [
            tab("a", "https://a.com/", 5.),
            tab("b", "https://b.com/", 9.),
            tab("c", "", 10.),
            tab("d", "https://d.com/", 1.),
            tab("e", "https://e.com/", 7.),
            tab("f", "https://f.com/", 3.),
        ];
        let refs: Vec<&Tab> = tabs.iter().collect();
        let start = palette_start(&refs, &[], "e", |t| t.title.clone());
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].title, Some("Recent Tabs"));
        assert_eq!(
            urls(&start[0]),
            [
                "https://b.com/",
                "https://a.com/",
                "https://f.com/",
                "https://d.com/"
            ]
        );
    }

    #[test]
    fn frequent_sites_sum_visits_by_host_and_open_the_origin() {
        let history = [
            visit("https://www.x.com/a", 2., 1.),
            visit("https://x.com/b", 2., 5.),
            visit("https://y.com:8080/z", 3., 2.),
            visit("http://z.com/", 1., 9.),
            visit("about:blank", 50., 1.),
            visit("https://w.com/", 1., 3.),
        ];
        let start = palette_start(&[], &history, "", |t| t.title.clone());
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].title, Some("Frequent"));
        assert_eq!(
            urls(&start[0]),
            ["https://x.com/", "https://y.com:8080/", "http://z.com/"]
        );
        let PaletteRow::Page {
            host,
            suggestion: Suggestion::Page { title, .. },
        } = &start[0].rows[0]
        else {
            panic!("a page");
        };
        assert_eq!((host.as_deref(), title.as_str()), (Some("x.com"), "x.com"));
    }

    #[test]
    fn start_for_skips_searches_and_open_tab_hosts_and_falls_back_when_few_tabs() {
        let templates = SearchTemplates::new(bay_core::input::engines::built_in_engines());
        let tabs = [
            tab("a", "https://github.com/", 9.),
            tab("b", "https://www.imdb.com/title/tt1/", 8.),
        ];
        let refs: Vec<&Tab> = tabs.iter().collect();
        let history = [
            visit("https://www.google.com/search?q=rust", 50., 10.),
            visit("https://github.com/pulls", 40., 9.),
            visit("https://linear.app/inbox", 10., 8.),
            visit("https://docs.rs/gpui", 5., 7.),
        ];
        let start = palette_start_for(&refs, &history, "", &templates, |t| t.title.clone());
        assert_eq!(start.len(), 2);
        assert_eq!(start[0].title, Some("Recent Tabs"));
        assert_eq!(start[1].title, Some("Frequent"));
        assert_eq!(urls(&start[1]), ["https://linear.app/", "https://docs.rs/"]);

        let mut page = visit("https://docs.rs/gpui", 5., 7.);
        page.title = "gpui - Rust".into();
        let start_few = palette_start_for(
            &refs[..1],
            &[
                visit("https://www.google.com/search?q=rust", 50., 10.),
                page,
            ],
            "",
            &templates,
            |t| t.title.clone(),
        );
        assert_eq!(start_few.len(), 3);
        assert_eq!(start_few[1].title, Some("Recent"));
        assert_eq!(urls(&start_few[1]), ["https://docs.rs/gpui"]);
    }

    #[test]
    fn title_names_site_distinguishes_ambiguous_titles() {
        assert!(!title_names_site("Feed", "github.com"));
        assert!(!title_names_site("Bay · Pull requests", "github.com"));
        assert!(title_names_site("YouTube", "youtube.com"));
        assert!(title_names_site("Home / X", "x.com"));
        assert!(!title_names_site("Index", "x.com"));
        assert!(title_names_site("Inbox (4,251) - Gmail", "mail.google.com"));
        assert!(title_names_site(
            "The Walking Dead (2010–2022) – IMDb",
            "imdb.com"
        ));
    }
}
