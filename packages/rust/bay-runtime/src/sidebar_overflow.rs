//! The lists in the New Tab row's ⌄ menu (sidebar/contextMenus.ts openOverflowMenu): what was closed in the space,
//! what Clean Up put away, and the groups deleted lately.

use bay_state::Browser;
use bay_state::model::TabSnapshot;
use bay_state::store::DELETED_GROUP_MS;

use crate::history_page::host_label;

/// A row of one of the menu's lists: its choice's id, its title, and its symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub symbol: Option<&'static str>,
}

/// "3 Tabs", "1 Tab".
pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// A closed tab's name: its own, its page's title, else its site.
fn snapshot_title(t: &TabSnapshot) -> String {
    if let Some(own) = t.custom_title.as_ref().filter(|t| !t.is_empty()) {
        return own.clone();
    }
    if !t.title.is_empty() {
        return t.title.clone();
    }
    if t.url.is_empty() {
        "New Tab".to_owned()
    } else {
        host_label(&t.url)
    }
}

/// Recently Closed: the space's closed tabs and every closed group, newest first, at most 15.
pub fn recently_closed(b: &Browser, space_id: &str) -> Vec<Entry> {
    let mut closed: Vec<(f64, Entry)> = b
        .closed_tabs
        .iter()
        .filter(|c| c.tab.space_id == space_id)
        .map(|c| {
            let entry = Entry {
                id: format!("restore:{}", c.id),
                title: snapshot_title(&c.tab),
                symbol: Some("clock.arrow.circlepath"),
            };
            (c.closed_at.0, entry)
        })
        .chain(b.closed_groups.iter().map(|c| {
            let entry = Entry {
                id: format!("restore:{}", c.id),
                title: format!("{} ({})", c.group.name, plural(c.tabs.len(), "Tab")),
                symbol: Some("rectangle.stack"),
            };
            (c.closed_at.0, entry)
        }))
        .collect();
    closed.sort_by(|a, b| b.0.total_cmp(&a.0));
    closed.into_iter().take(15).map(|(_, e)| e).collect()
}

/// Recently Cleaned: the window's cleaned tabs, newest first, at most 20; and how many there are in all.
pub fn recently_cleaned(b: &Browser, window_id: &str) -> (Vec<Entry>, usize) {
    let all = b.cleaned_tabs_for(window_id);
    let shown = all
        .iter()
        .rev()
        .take(20)
        .map(|c| Entry {
            id: format!("cleaned:{}", c.id),
            title: snapshot_title(&c.tab),
            symbol: None,
        })
        .collect();
    (shown, all.len())
}

/// Recently Deleted Groups: those still kept, newest first.
pub fn deleted_groups(b: &Browser) -> Vec<Entry> {
    let now = b.now();
    b.deleted_groups
        .iter()
        .filter(|c| now - c.closed_at.0 < DELETED_GROUP_MS)
        .rev()
        .map(|c| Entry {
            id: format!("restore:{}", c.id),
            title: format!("{} ({})", c.group.name, plural(c.tabs.len(), "Tab")),
            symbol: Some("trash"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use bay_state::store::{Clock, CreateWindow, NewTab};

    use super::*;

    fn browser() -> (Browser, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow::default());
        (b, w)
    }

    #[test]
    fn counts_read_as_words() {
        assert_eq!(plural(1, "Tab"), "1 Tab");
        assert_eq!(plural(3, "Tab"), "3 Tabs");
    }

    #[test]
    fn closed_tabs_of_the_space_are_listed_by_their_titles() {
        let (mut b, w) = browser();
        let space = b.windows[&w].space_id.clone();
        let tab = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://example.com/a".into()),
                    ..NewTab::default()
                },
            )
            .unwrap();
        b.close_tab(&tab);
        let closed = recently_closed(&b, &space);
        assert_eq!(closed.len(), 1);
        assert!(closed[0].id.starts_with("restore:"));
        assert_eq!(closed[0].title, "example.com");
        assert!(recently_closed(&b, "elsewhere").is_empty());
    }

    #[test]
    fn nothing_cleaned_or_deleted_lists_nothing() {
        let (b, w) = browser();
        assert_eq!(recently_cleaned(&b, &w), (Vec::new(), 0));
        assert!(deleted_groups(&b).is_empty());
    }
}
