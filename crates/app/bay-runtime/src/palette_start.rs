//! What the command palette lists before anything is typed (commandBar/panelStart.ts): the window's recent tabs and
//! the space's most visited sites, or, opened on a page with ⌘L, that page's own actions.

use std::collections::HashMap;

use bay_core::input::suggest::Suggestion;
use bay_core::input::url::{host_of, parse_url};
use bay_state::model::Tab;
use bay_state::store::HistoryEntry;

use crate::bar_actions::BarAction;

/// A titled run of rows ("Open Tabs", "Frequent").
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
const FREQUENT_SITES: usize = 3;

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
                "Copy Markdown Link",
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

/// The last four other tabs, two recent pages and the three most visited sites. `tabs` are the window's tabs in its space; `title` names a tab as the sidebar does.
pub fn palette_start(
    tabs: &[&Tab],
    history: &[HistoryEntry],
    current_tab_id: &str,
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
    let recent: Vec<PaletteRow> = top
        .into_iter()
        .map(|t| PaletteRow::Page {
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
        })
        .collect();
    let pages = history
        .iter()
        .take(32)
        .filter(|page| {
            !page.title.is_empty()
                && page.title != page.url
                && !tabs.iter().any(|tab| tab.url == page.url)
                && fast_web_host(&page.url).is_some()
        })
        .take(2)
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
        .collect::<Vec<_>>();
    let frequent = frequent_sites(history);
    let mut sections = Vec::new();
    if !recent.is_empty() {
        sections.push(PaletteSection {
            id: "tabs",
            title: Some("Open Tabs"),
            rows: recent,
        });
    }
    if !pages.is_empty() {
        sections.push(PaletteSection {
            id: "recent",
            title: Some("Recent"),
            rows: pages,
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
fn frequent_sites(history: &[HistoryEntry]) -> Vec<PaletteRow> {
    struct Site<'a> {
        visits: f64,
        last_visit: f64,
        page: &'a HistoryEntry,
        order: usize,
    }
    let mut sites: HashMap<std::borrow::Cow<'_, str>, Site<'_>> = HashMap::new();
    for page in history {
        let Some(host) = fast_web_host(&page.url) else {
            continue;
        };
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
        assert_eq!(start[0].title, Some("Open Tabs"));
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
}
