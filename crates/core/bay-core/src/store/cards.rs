//! What the phone's tab view shows of a list of tabs: the words on each card, and how the cards lie on the screen.

use std::collections::{HashMap, HashSet};

use super::BrowserTab;
use super::handle::BrowserStore;
use crate::input::address::{page_title, site_name};
use crate::js;

/// The narrowest and widest a card gets, in points or dp. At least two columns whatever the width.
const COLUMN_MIN: f64 = 150.0;
const COLUMN_MAX: f64 = 260.0;
const MIN_COLUMNS: u32 = 2;

/// The words on one card. All empty for a tab with no page open: the apps say "New tab" there.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CardTitle {
    pub title: String,
    /// A second line, only when another card in the list has the same title.
    pub site: Option<String>,
    /// For screen readers: always the title and the site.
    pub spoken: String,
}

/// The words on the cards of `tabs`, in the same order. A page without a title is named by its site.
#[uniffi::export]
pub fn card_titles(tabs: Vec<BrowserTab>) -> Vec<CardTitle> {
    let titles: Vec<String> = tabs
        .iter()
        .map(|tab| js::trim(&page_title(js::trim(&tab.title), &tab.url)).to_owned())
        .collect();
    let mut shown: HashMap<String, usize> = HashMap::new();
    for title in &titles {
        *shown.entry(title.to_lowercase()).or_default() += 1;
    }
    tabs.iter()
        .zip(titles)
        .map(|(tab, title)| {
            let site = site_name(&tab.url);
            let named_by_site = title.to_lowercase() == site.to_lowercase();
            CardTitle {
                site: (!named_by_site && shown[&title.to_lowercase()] > 1).then(|| site.clone()),
                spoken: if named_by_site {
                    title.clone()
                } else {
                    format!("{title}, {site}")
                },
                title,
            }
        })
        .collect()
}

#[uniffi::export]
impl BrowserStore {
    /// Preload one viewport around the destination Space's remembered tab, starting with that
    /// card. The grid places it near the bottom, so allow one row after it and fill upwards.
    pub fn tab_card_snapshots(&self, space_id: String, columns: u32, rows: u32) -> Vec<String> {
        self.read(|data| {
            let pinned: HashSet<_> = data.pin_tabs.values().collect();
            let cards: Vec<_> = data
                .tabs
                .iter()
                .filter(|tab| tab.space_id == space_id && !tab.private && !pinned.contains(&tab.id))
                .collect();
            let limit = (columns as usize)
                .saturating_mul(rows as usize)
                .min(cards.len());
            if limit == 0 {
                return Vec::new();
            }
            let current = match data.active_tab_ids.get(&space_id) {
                Some(id) => cards.iter().position(|tab| &tab.id == id).unwrap_or(0),
                None => cards.len() - 1,
            };
            let end = current
                .saturating_add(columns as usize)
                .clamp(limit, cards.len());
            cards[end - limit..=current]
                .iter()
                .rev()
                .chain(&cards[current + 1..end])
                .filter_map(|tab| tab.snapshot.clone())
                .collect()
        })
    }
}

/// How many columns of cards fit in `width`, the grid's own without its margins, with `gap` between them. The fewest
/// that keep a card within its widest, so pictures stay large: two on a phone, more on a tablet.
#[uniffi::export]
pub fn tab_grid_columns(width: f64, gap: f64) -> u32 {
    if !width.is_finite() || !gap.is_finite() {
        return MIN_COLUMNS;
    }
    let gap = gap.max(0.0);
    let fewest = ((width + gap) / (COLUMN_MAX + gap)).ceil();
    let most = ((width + gap) / (COLUMN_MIN + gap)).floor();
    (fewest.min(most) as u32).max(MIN_COLUMNS)
}

/// Where the tab view's cards start on a screen they don't fill.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct TabGridPlacement {
    /// The cards, with the pinned tabs right above them, rest at the bottom, above the bar.
    pub at_bottom: bool,
    /// Empty height to leave above everything then; 0 once the view scrolls.
    pub space_above: f64,
    /// Empty cells before the first card then, so an unfinished row is the top one and the newest card, the last,
    /// is always the nearest to the new tab button; 0 once the view scrolls.
    pub leading_cells: u32,
}

/// Places `cards` cards of `card_height` in `columns`. `above` is the height of what sits over them (pinned tabs) and
/// `room` the height between the header and the bar.
#[uniffi::export]
pub fn tab_grid_placement(
    cards: u32,
    columns: u32,
    card_height: f64,
    gap: f64,
    above: f64,
    room: f64,
) -> TabGridPlacement {
    let columns = columns.max(1);
    let rows = f64::from(cards.div_ceil(columns));
    let space = room - above - rows * card_height - (rows - 1.0).max(0.0) * gap;
    if !space.is_finite() || space < 0.0 {
        return TabGridPlacement {
            at_bottom: false,
            space_above: 0.0,
            leading_cells: 0,
        };
    }
    TabGridPlacement {
        at_bottom: true,
        space_above: space,
        leading_cells: (columns - cards % columns) % columns,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::model::{PERSONAL_SPACE_ID, create_tab};

    #[test]
    fn space_preload_is_bounded_and_starts_at_the_remembered_card() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "start".into(), 0);
        let space = PERSONAL_SPACE_ID.to_string();
        store.edit(|data| {
            for i in 1..=100 {
                let id = i.to_string();
                let mut tab = create_tab(&id, i, "https://example.org", false, &space);
                tab.snapshot = Some(id);
                data.tabs.push(tab);
            }
            data.pin_tabs.insert("pin".into(), "69".into());
            data.active_tab_ids.insert(space.clone(), "70".into());
            true
        });
        assert_eq!(
            store.tab_card_snapshots(space.clone(), 2, 3),
            ["70", "68", "67", "66", "65", "71"]
        );
        assert!(store.tab_card_snapshots(space.clone(), 0, 3).is_empty());
        assert!(store.tab_card_snapshots("other".into(), 2, 3).is_empty());
        store.edit(|data| {
            data.active_tab_ids.remove(&space);
            true
        });
        assert_eq!(store.tab_card_snapshots(space, 2, 1), ["100", "99"]);
    }

    fn titles(pages: &[(&str, &str)]) -> Vec<CardTitle> {
        card_titles(
            pages
                .iter()
                .map(|(title, url)| {
                    let mut tab = create_tab(url, 1, url, false, PERSONAL_SPACE_ID);
                    tab.title = (*title).into();
                    tab
                })
                .collect(),
        )
    }

    fn lines(card: &CardTitle) -> (&str, Option<&str>, &str) {
        (&card.title, card.site.as_deref(), &card.spoken)
    }

    #[test]
    fn the_site_shows_only_when_two_titles_match_and_is_always_spoken() {
        let cards = titles(&[
            ("Inbox", "https://mail.example/a"),
            ("Tide times", "https://www.tides.example/"),
            (" inbox ", "https://post.example/b"),
        ]);
        assert_eq!(
            lines(&cards[0]),
            ("Inbox", Some("mail.example"), "Inbox, mail.example")
        );
        assert_eq!(
            lines(&cards[1]),
            ("Tide times", None, "Tide times, tides.example")
        );
        assert_eq!(
            lines(&cards[2]),
            ("inbox", Some("post.example"), "inbox, post.example")
        );
        // The list shown decides, so a filter that leaves one of them drops its second line.
        assert_eq!(titles(&[("Inbox", "https://mail.example/a")])[0].site, None);
    }

    #[test]
    fn a_page_without_a_title_is_its_site_once() {
        let cards = titles(&[
            ("", "https://www.example.com/a"),
            ("https://www.example.com/b", "https://www.example.com/b"),
            ("", ""),
            ("", ""),
        ]);
        for card in &cards[..2] {
            assert_eq!(lines(card), ("example.com", None, "example.com"));
        }
        for card in &cards[2..] {
            assert_eq!(lines(card), ("", None, ""));
        }
    }

    #[test]
    fn columns_stay_between_their_narrowest_and_widest_from_two_up() {
        assert_eq!(tab_grid_columns(328.0, 12.0), 2);
        assert_eq!(tab_grid_columns(398.0, 12.0), 2);
        assert_eq!(tab_grid_columns(200.0, 12.0), 2);
        assert_eq!(tab_grid_columns(768.0, 12.0), 3);
        assert_eq!(tab_grid_columns(1_148.0, 12.0), 5);
        for bad in [f64::NAN, f64::INFINITY, 0.0, -40.0] {
            assert_eq!(tab_grid_columns(bad, 12.0), 2);
        }
        for width in 312..2_400 {
            let columns = f64::from(tab_grid_columns(f64::from(width), 12.0));
            let card = (f64::from(width) - (columns - 1.0) * 12.0) / columns;
            assert!((COLUMN_MIN..=COLUMN_MAX).contains(&card), "{width}: {card}");
        }
    }

    #[test]
    fn a_few_cards_rest_at_the_bottom_with_the_newest_in_the_last_cell() {
        let place = |cards, room| tab_grid_placement(cards, 2, 200.0, 12.0, 60.0, room);
        assert_eq!(
            place(3, 600.0),
            TabGridPlacement {
                at_bottom: true,
                space_above: 128.0,
                leading_cells: 1
            }
        );
        assert_eq!(place(4, 600.0).leading_cells, 0);
        assert_eq!(place(4, 472.0).space_above, 0.0);
        assert!(place(4, 472.0).at_bottom);
        for full in [place(4, 471.0), place(5, 600.0), place(1, f64::NAN)] {
            assert_eq!(
                (full.at_bottom, full.space_above, full.leading_cells),
                (false, 0.0, 0)
            );
        }
        let none = place(0, 600.0);
        assert_eq!((none.space_above, none.leading_cells), (540.0, 0));
    }
}
