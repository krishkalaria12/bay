//! The back and forward lists (components/window/historyMenu.ts): the page's entries one way from the one it shows, the
//! New Tab page it was opened from at the end of Back's, and what choosing one does.

use serde::Deserialize;

/// One entry of the page's back and forward list, as the engine gives it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub current: bool,
}

/// The engine's list (NNCoreWebView navigationEntries), or none when it can't be read.
pub fn parse_entries(json: Option<&str>) -> Vec<Entry> {
    json.and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default()
}

/// Where an item goes: steps through the page's history, or the New Tab page before it.
#[derive(Clone, Debug, PartialEq)]
pub enum Offset {
    Steps(i32),
    NewTab,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryItem {
    pub title: String,
    pub url: String,
    pub offset: Offset,
}

/// The page shown behind a New Tab page Back showed (the tab's newTabHistory): (url, title).
pub type Kept<'a> = Option<(&'a str, &'a str)>;

/// The list Back (`back`) or Forward holds, nearest first, at most `max` (historyItems).
pub fn history_items(
    entries: &[Entry],
    back: bool,
    kept: Kept,
    back_to_new_tab: bool,
    max: usize,
) -> Vec<HistoryItem> {
    let current = entries.iter().position(|e| e.current);
    let item = |i: usize, current: usize| {
        let e = &entries[i];
        HistoryItem {
            title: if e.title.is_empty() {
                e.url.clone()
            } else {
                e.title.clone()
            },
            url: e.url.clone(),
            offset: Offset::Steps(i as i32 - current as i32),
        }
    };
    // On a New Tab page Back showed, Forward leads to the page kept behind it, then on.
    if let Some((url, title)) = kept {
        if back {
            return Vec::new();
        }
        let from = current.unwrap_or(0);
        let mut items: Vec<HistoryItem> = (from..entries.len())
            .take(max)
            .map(|i| item(i, from))
            .collect();
        if items.is_empty() {
            items.push(HistoryItem {
                title: if title.is_empty() { url } else { title }.to_owned(),
                url: url.to_owned(),
                offset: Offset::Steps(0),
            });
        }
        return items;
    }
    let mut items: Vec<HistoryItem> = match current {
        Some(current) if back => (0..current)
            .rev()
            .take(max)
            .map(|i| item(i, current))
            .collect(),
        Some(current) => (current + 1..entries.len())
            .take(max)
            .map(|i| item(i, current))
            .collect(),
        None => Vec::new(),
    };
    if back && back_to_new_tab && items.len() < max {
        items.push(HistoryItem {
            title: "New Tab".into(),
            url: String::new(),
            offset: Offset::NewTab,
        });
    }
    items
}

/// What choosing an item does (goToHistoryItem).
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryStep {
    /// Back, as the button does: the page's first entry was the current one.
    Back,
    /// Steps through the page's history.
    GoTo(i32),
    /// To the page's first entry, then the New Tab page over it, keeping that entry (url, title) for Forward.
    NewTab {
        offset: i32,
        first: (String, String),
    },
    /// The kept page shows again, then steps on from it.
    Forward(i32),
}

pub fn choose(entries: &[Entry], item: &HistoryItem, kept: bool) -> HistoryStep {
    match item.offset {
        Offset::NewTab => {
            let current = entries.iter().position(|e| e.current).unwrap_or(0);
            match entries.first() {
                Some(first) if current > 0 => HistoryStep::NewTab {
                    offset: -(current as i32),
                    first: (first.url.clone(), first.title.clone()),
                },
                _ => HistoryStep::Back,
            }
        }
        Offset::Steps(steps) if kept => HistoryStep::Forward(steps),
        Offset::Steps(steps) => HistoryStep::GoTo(steps),
    }
}

/// How far a swipe goes for one step, and one row of its history list (SWIPE_UNIT).
pub const SWIPE_UNIT: f64 = 75.;

/// The row a held swipe's list picks, `dy` points down from where the list showed (swipeMotion.ts listSelection).
pub fn list_selection(dy: f64, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (dy / SWIPE_UNIT).round().clamp(0., (count - 1) as f64) as usize
}
