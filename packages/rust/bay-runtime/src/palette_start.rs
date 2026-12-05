//! What the command palette lists before anything is typed (commandBar/panelStart.ts): the window's recent tabs and
//! the space's most visited sites, or, opened on a page with ⌘L, that page's own actions.

use std::collections::HashMap;

use bay_core::input::suggest::{Suggestion, display_url};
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
        display_url(url)
    } else {
        title.to_owned()
    };
    let rows = vec![
        PaletteRow::Action {
            action: action("copyUrl", "Copy Link", "link", Some("⇧⌘C")),
            detail: display_url(url),
        },
        PaletteRow::Action {
            action: action(
                "copyUrlAsMarkdown",
                "Copy Markdown Link",
                "doc.plaintext",
                Some("⌥⇧⌘C"),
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
    let mut recent: Vec<&&Tab> = tabs
        .iter()
        .filter(|t| t.id != current_tab_id && !t.url.is_empty())
        .collect();
    recent.sort_by(|a, b| b.last_active_at.0.total_cmp(&a.last_active_at.0));
    let recent: Vec<PaletteRow> = recent
        .into_iter()
        .take(RECENT_TABS)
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
    let frequent = frequent_sites(history);
    let mut sections = Vec::new();
    if !recent.is_empty() {
        sections.push(PaletteSection {
            id: "recent",
            title: Some("Recent Tabs"),
            rows: recent,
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

/// The sites with the most visits (ties to the latest), each opening its origin with its latest page's icon.
fn frequent_sites(history: &[HistoryEntry]) -> Vec<PaletteRow> {
    struct Site<'a> {
        visits: f64,
        last_visit: f64,
        page: &'a HistoryEntry,
        order: usize,
    }
    let mut sites: HashMap<String, Site> = HashMap::new();
    for page in history {
        let lower = page.url.get(..8).unwrap_or(&page.url).to_ascii_lowercase();
        let web = lower.starts_with("http://") || lower.starts_with("https://");
        let host = if web {
            host_of(&page.url)
        } else {
            String::new()
        };
        if host.is_empty() {
            continue;
        }
        let order = sites.len();
        let site = sites.entry(host).or_insert(Site {
            visits: 0.,
            last_visit: page.last_visit.0,
            page,
            order,
        });
        site.visits += page.visits.0;
        if page.last_visit.0 > site.last_visit {
            site.last_visit = page.last_visit.0;
            site.page = page;
        }
    }
    let mut sites: Vec<(String, Site)> = sites.into_iter().collect();
    sites.sort_by(|a, b| {
        b.1.visits
            .total_cmp(&a.1.visits)
            .then(b.1.last_visit.total_cmp(&a.1.last_visit))
            .then(a.1.order.cmp(&b.1.order))
    });
    sites
        .into_iter()
        .take(FREQUENT_SITES)
        .filter_map(|(host, site)| {
            let parts = parse_url(&site.page.url)?;
            let port = if parts.port.is_empty() {
                String::new()
            } else {
                format!(":{}", parts.port)
            };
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
    fn page_actions_show_the_link_and_its_markdown_title() {
        let rows = &current_page_actions("https://bay.dev/docs/", "")[0].rows;
        let details: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| match r {
                PaletteRow::Action { action, detail } => (action.id.as_str(), detail.as_str()),
                PaletteRow::Page { .. } => ("", ""),
            })
            .collect();
        assert_eq!(
            details,
            [
                ("copyUrl", "bay.dev/docs"),
                ("copyUrlAsMarkdown", "[bay.dev/docs]"),
                ("duplicateTab", "")
            ]
        );
    }
}
